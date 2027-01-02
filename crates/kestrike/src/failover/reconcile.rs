//! The reconciler's store writes: the volume record before its attach, the attach event before the attach request,
//! the shard record with its coverage pages, the spare, and the retired state after the flip or the spare's
//! removal; the gated generation flips: the flip to a replacement after actual volume loss ([`Reconciler::flip_to`])
//! and the flip that serves a host's retirement request under an operator's release ([`Reconciler::flip_for`]);
//! and the gated standby writes on the active volume: a standby's attach event before its attach
//! request ([`Reconciler::record_standby`]), its pair's enrollment before its Register ([`enroll_standby`]), the
//! reservation of the shard's slot in its AZ's standby census ([`Reconciler::reserve`], [`Reconciler::release`]),
//! the shard record's designation of the enrolled host as its standby ([`Reconciler::designate`]), and the
//! replacement receipt of an actual volume loss with the provider create it records ([`Reconciler::replacement`],
//! [`Reconciler::create_replacement`], [`Reconciler::abandon`]), whose correlated hold only the operator's
//! [`Reconciler::release_hold`] releases; and the gated steps that end an attach and free its slot: the end of a
//! third host's attach ([`Reconciler::end_attach`]) and the gone mark after two settled listings
//! ([`Reconciler::release_attach`]), between which [`Reconciler::detachable`] reads the detach witness outside the
//! gate, and after which [`Reconciler::relisted`] reads, outside the gate, the detach witness of a gone entry whose
//! instance lists again.
//!
//! - SINGLE-REACH-ONE-HOST: [`Reconciler::reserve`], [`Reconciler::designate`], [`Reconciler::add_spare`] and
//!   [`Reconciler::replacement`] return [`ReconcileError::SingleReach`] directly behind their shard read,
//!   [`enroll_standby`] and [`Reconciler::record_standby`] at their first shard read, and the flip read of
//!   `Reconciler::flip`, [`Reconciler::flip_to`] and [`Reconciler::flip_for`] on the read its caller checked, for
//!   a shard record of
//!   `Instance` or `Attached` reach, each before any write.
//!   [`Reconciler::detachable`], [`Reconciler::relisted`] and [`Reconciler::release_attach`] return
//!   [`ReconcileError::SingleReach`] ahead of the volume read when the shard record their caller read has
//!   `Instance` or `Attached` reach. A successor keeps its record's reach, so a record read earlier in the tick
//!   gives the stored reach.
//!   [`Reconciler::release`] returns it behind its census read and its shard read, before any write.
//!   RETIRED-IS-FINAL, RETIRE-AFTER-ISSUED-CREATE and SUPERSESSION-FENCE below apply to `Shared` reach.
//! - END-RECORDED-FIRST: the end write precedes every other effect on the attach it ends. [`Reconciler::end_attach`]
//!   ends only an attach of a host the shard record names neither owner nor standby at `E > 0`, keeps its pair
//!   recorded.
//!   [`Reconciler::end_deposed`] ends the attachment for the host named by [`Deposition`] while the shard record names
//!   the witness's `(g, owner, E)`, standby and active volume, ahead of the takeover fence's detach and mark
//!   (TAKEOVER-FENCE). The loss flip's mark (FLIP-MARK) is the other end of an owner: it ends the displaced
//!   owner's entry in the flip's displaced write, behind the fence's detach and its two settled listings.
//!   The owner drops the pair only after a Report shows its key absent ([`VolumeRecord::dropped`]), under the fence
//!   the record holds; the record's successor rule admits that drop because the prior record holds the entry ended.
//! - END-BINDS: every entry an end leaves ended names an instance, the one its detach witness and its gone mark are
//!   judged against. [`Reconciler::end_attach`] keeps live an entry that binds none, and
//!   [`Reconciler::end_attach_bound`] ends such an entry only with the instance its caller's directory lists for
//!   the host, bound in the one write that ends it, where no attach or ended entry of the record binds that
//!   instance ([`end_binds`]). An ended entry that names no instance, which no end of this module leaves and a
//!   stored record can still hold, takes no detach witness and no gone mark and never takes an instance: its
//!   host's own entry closes every later attach of it, and the owner's judges admit its host's listed instance
//!   through the owner's own lookup alone (`VolumeRecord::bound_by_lookup`).
//! - DETACH-AFTER-DROP: the control-plane detach of an enrolled attach follows the owner's drop of its pair: the
//!   caller detaches an ended entry only with a [`Detachable`], which a read showing the entry ended with no pair
//!   makes. The caller detaches an instance that lists again after its entry's gone mark only with a [`Relisted`],
//!   which a read showing the host's latest entry gone and no attach or ended entry bound to its instance makes
//!   (DETACH-RELISTED). [`Reconciler::displacement`] supplies the [`Displacement`] witness for FLIP-FENCE, which
//!   ties attachment evidence from a loss flip's displaced active volume to the receipt's request and attempt.
//!   [`Deposition::ended`] supplies the takeover fence's detach witness for its host's ended entry, whose pair stays
//!   recorded until the new owner drops it.
//! - TAKEOVER-FENCE: [`Reconciler::mark_deposed`] appends the mark, a detach of the witness's host with no instance
//!   behind its ended entry, only for two listings at least the settle time apart, both at least the settle time
//!   after the caller's last request for the instance, both omitting it, while the shard record names the
//!   witness's `(g, owner, E)`, standby and active volume. The mark leaves the entry ended with its pair, and
//!   reclaim reads the entry behind the mark (`VolumeRecord::latest_entry`) once the new owner drops the pair.
//! - GONE-AFTER-CLEAN-LISTINGS: [`Reconciler::release_attach`] records an ended entry gone only for two listings at
//!   least the settle time apart, both at least the settle time after the caller's last attach or detach request for
//!   the instance, both omitting it; a gone entry's host may attach again (ATTACH-AFTER-GONE). The caller meets the
//!   timing premises of [`Settle`]: every request that can land falls before `requested`, and an owner's poll judges
//!   its listing within the settle time.
//!
//! - ACKNOWLEDGED-ONLY: every witness this module returns, [`AttachRecorded`], [`StandbyRecorded`], [`Retired`]
//!   and the client's [`Flipped`], comes from the reconciler's own acknowledged write or from a read that shows the written value, so
//!   a timeout or a failure that may have committed yields [`StoreError::Unknown`] and no witness. A caller retries
//!   the same step, which reads the record again and finds the earlier write or makes it; a retry that finds another
//!   writer's value refuses. A condition refusal on a retry shows only that the record moved; the step's earlier
//!   write may have committed, and a later retry on a fresh read finds it.
//! - WRITE-ORDER: the caller obligation is to make the attach request only after it holds the volume's
//!   [`AttachRecorded`], and a detach or delete of a retiring volume only after it holds the volume's [`Retired`], so the volume record
//!   and its attach event exist before the attach and the retired state before the detach or delete. The new owner's
//!   first command needs the shard record the flip wrote.
//! - STANDBY-WRITE-ORDER: the caller makes a standby's attach request only after it holds the volume's
//!   [`StandbyRecorded`] or a volume record read that shows the host's live entry bound to the requested instance and
//!   passes `bindings_hold`,
//!   and the standby issues Register only after [`enroll_standby`] returns, for the pair it
//!   returns, which its durable local record carries. The attach entry [`Reconciler::record_standby`] writes binds the
//!   host's verified instance, and the same write binds each live entry that binds none, so every judge of OWNER-EVENTS
//!   and of the listing, the owner's poll and restart and a running takeover, admits the standby's attachment from the
//!   record (BIND-AT-ATTACH); the entry's instance replaces the caller obligation to bind the host in every judge's
//!   peers, and every live entry the write leaves binds an instance. An owner poll whose volume record read fails
//!   admits only its caller's peers. The owner's caller keeps, from its last volume read, the peers its own instance
//!   lookup bound and, with its host, each instance an attach or ended entry bound, so that poll admits a standby
//!   whose entry binds its instance.
//!   BIND-LISTED: [`Reconciler::record_standby`] propagates [`ReconcileError::RowUnlisted`] from
//!   `standby_successor` before writing.
//!   ATTACH-AFTER-GONE: an ended entry of a host, or a format-2 detach or force-detach as its latest event, closes
//!   the host to a new entry.
//!   [`Reconciler::designate`] names the host standby only while the volume record enrolls a
//!   pair for its live attach, so the named standby's takeover finds its pair, and only at the `(g, owner, E)` of a
//!   census slot [`Reconciler::reserve`] wrote or read, so the designations of every reconciler stay under the AZ's
//!   cap (`failover::standbys`, POPULATION-CAP).
//! - SPARE-CLOSES-ATTACH: a named spare that the shard's replacement receipt records as created, at the generation
//!   after the shard record's, closes the active volume to new attach entries and attach requests within one
//!   loop's steps; across loops, the barrier on the shard record's version that the fence across loops builds
//!   closes it. [`Reconciler::record_standby`] reads the volume record, then the shard record, then the replacement
//!   receipt if the shard names a spare. For a named spare whose receipt records it as created at the generation
//!   after the shard record's (`Reconciler::spare_pending`), `record_standby` returns [`ReconcileError::Conflict`]
//!   before writing; a receipt at any other generation names no flip of the tenure and closes nothing. The zone
//!   loop's `Attach` step waits `Moved` with no request while `spare_pending` observes that condition in the
//!   shard record and the receipt. A step of another loop that read the records before the naming can still send
//!   its attach request behind the naming, which the fence of this loop does not see. The receipt leaves the
//!   created phase only after a write of the shard record (SUPERSESSION-FENCE, RETIRED-IS-FINAL), so the condition
//!   holds from the fenced flip's shard read to its exact-version shard write. The fenced flip writes the displaced
//!   volume's record by exact version between the shard read and the shard write. An attach entry that reads the
//!   displaced volume before the flip writes its record either commits first or loses its version condition. If
//!   the entry commits first, the fence's witness includes it or the flip fails. If `record_standby` reads the
//!   displaced volume after the flip's volume write, it returns [`ReconcileError::Conflict`].
//!   `Reconciler::end_attach_bound` reads no receipt, so it can still give an attach or ended entry that binds no
//!   instance its directory instance behind the flip's write of the displaced record. The entries of the fence's
//!   witness are therefore the displaced record's entries at the flip's shard write (FLIP-FENCE), except for such a
//!   binding, whose instance is the one the witness looked up for the entry's host (`Displacement::looked_up`,
//!   ONE-IDENTITY in `zone_loop::directory`).
//! - LISTED-SPARE: the caller flips only to a spare whose control-plane attachment listing holds its standby's
//!   instance alone ([`check`] against that instance), and retires a spare whose listing shows another attachment
//!   with [`Reconciler::retire_spare`].
//! - RETIRED-IS-FINAL: [`Retired`] comes only from an acknowledged exact-version write of the shard record that
//!   names the volume in no role, made after the volume record shows retired. A shard write conditioned on an earlier
//!   version then fails, and a later [`Reconciler::add_spare`] reads the volume record after the shard record and
//!   refuses the retired volume, so no write names the volume again once its witness exists. For a volume already
//!   retired that the shard record does not name active, [`Reconciler::retire_spare`] makes that shard write where
//!   the shard record names the volume spare, and both retirement steps make it where the volume record names the
//!   step's shard (RETIRE-UNDER-NAMED-SHARD), which also clears a spare a racing write left naming it.
//! - ACTIVATION-FENCE: `Reconciler::flip` and [`Reconciler::flip_for`] raise the spare's volume version before
//!   they activate the spare, by an exact-version write that stores the record as they read it, and
//!   both retirement steps read the volume record before the shard record, so a retired-state write conditioned on a
//!   read from before the flip fails, and one conditioned on a later read follows a shard read that shows the flip.
//!   The write changes no field, so a flip that fails behind it leaves the spare's record at the value it read.
//! - SUPERSESSION-FENCE: a receipt of an earlier replacement that records a volume short of retired is superseded
//!   only while the shard record names that volume. To supersede a receipt whose recorded volume its shard read names,
//!   [`Reconciler::replacement`] reads the shard record, then the receipt, writes the unchanged shard record back over
//!   that read, and then writes the later receipt over its receipt read; when the shard write loses its version
//!   condition it starts again from fresh reads. `Reconciler::flip` and [`Reconciler::flip_for`], for the active
//!   volume they displace, and
//!   [`Reconciler::retire_spare`], for the spare it removes, read the receipt after the shard record and write a
//!   receipt that records that volume back unchanged before their shard write. A shard write that un-names the
//!   recorded volume between the replacement's shard read and its receipt write commits either before the
//!   replacement's shard write, which then fails its condition, or after it. In the second case its step read the
//!   shard record, and then the receipt, after the replacement's receipt read, so the step's receipt write, or an
//!   earlier write that moved the receipt off that volume, commits before the replacement's receipt write, which then
//!   fails its condition. Every other shard write of this module that un-names a volume follows a read of its record
//!   that shows it at or beyond [`VolumeState::Retired`].
//! - ONE-TENURE-PER-VOLUME: `Reconciler::flip` and [`Reconciler::flip_for`] raise the displaced active volume's
//!   record to at least active before the flip, and [`Reconciler::add_spare`] and both flip steps require the spare
//!   they name or activate unused, so a
//!   volume that held a tenure is never named again (`RetiredVolumeNeverReturns`). [`Reconciler::create_shard`]
//!   requires `FirstProvisioned` to match `record.shard`, `record.active`, and `record.reach`. [`Reconciler`] flips only through those two
//!   steps, which share one unused-spare check, and [`Reconciler::retire_spare`] admits only a spare's removal.
//!   A record reads unused while a shard names its volume spare, and from the flip that activates it until a
//!   later flip displaces it, so the unused check alone does not show another shard's naming:
//!   NAME-UNDER-NAMED-SHARD shows it for every record that names a shard.
//! - SHARD-FROM-RECORDS: the shard a volume record names is one its writing step read from a record. The create
//!   under a replacement receipt ([`Reconciler::create_replacement`], [`Reconciler::create_attempt`]) names the
//!   shard its receipt names on the volume record it creates, and its retry names that shard on a stored record
//!   that lacks one and is otherwise the record it creates. Both hold under a receipt that reads issued. Under a
//!   receipt that records its created volume the create returns that volume's record as stored and names nothing,
//!   so a record whose create finished without a shard holds none, and no later step names one on it. Where
//!   `Layout::check_listed` refuses that record's layout against the capacity and layout tag that
//!   `Provider::read_volume` gives for its volume, `Reconciler::create_replacement` returns
//!   [`ReconcileError::Layout`] in place of the record, and [`ReconcileError::Unlisted`] where that read fails.
//!   `Reconciler::flip` and [`Reconciler::flip_for`] name the shard of the shard record they read on one volume
//!   that read names, the active volume they displace, in the write that leaves it active
//!   (ONE-TENURE-PER-VOLUME). They refuse [`ReconcileError::ForeignVolume`], before any write, for a spare whose
//!   record names another shard or none and for a displaced volume whose record names another shard
//!   (NAME-UNDER-NAMED-SHARD), so the spare they activate names that shard before the flip, and their write of its
//!   record stores it as they read it (ACTIVATION-FENCE).
//!   Every step judges its volume against the record of the shard its caller names.
//! - RETIRE-UNDER-NAMED-SHARD: a retirement step writes for a volume that its shard read names in no role only
//!   if the volume record names the step's shard.
//! - ACTIVE-NOT-RETIRED: the reconciler writes a volume's retired state only while every shard record names
//!   another volume active. [`Reconciler::retire`] and [`Reconciler::retire_spare`] make that write.
//!   Each step makes the write only for a volume record that names the step's shard.
//!   `retire` and the third case of `retire_spare` hold that check under RETIRE-UNDER-NAMED-SHARD.
//!   In its second case, `retire_spare` checks the shard name in the volume record before removing the named
//!   spare.
//!   The step's shard read shows that the step's shard names another volume active (`Named`).
//!   A flip of the step's shard that writes the volume record after the step's volume read fails the
//!   retired-state write's version condition (ACTIVATION-FENCE).
//!   If the flip writes the volume before the step's volume read and commits its shard write before the step's
//!   shard read, `retire_spare` returns `Named` because the shard now names the volume active.
//!   Otherwise the removal's shard write, which precedes the retired-state write, and the flip's shard write
//!   condition on one shard version. At most one of the two exact-version shard writes can commit.
//!   For each other shard, the step's evidence is the shard name on the volume record.
//!   A flip activates only a spare whose record names its shard, and names its shard on no spare
//!   (NAME-UNDER-NAMED-SHARD), and a record keeps the shard it names.
//!   If a flip activated a volume whose record names the step's shard, the flip belonged to that shard.
//!   A record with its shard unset can belong to a volume that a shard record names active.
//!   Such a record leaves open which shard record names the volume active.
//!   A retirement step reads the record of its own shard alone.
//!   The step therefore treats a record with its shard unset as a volume that another shard may serve.
//!   The spare slot of the step's shard is weaker evidence than the name on the volume record.
//!   [`Reconciler::add_spare`] writes the slot for a volume record that names the shard.
//!   A writer of the shard record that skips the volume read can write the slot over another shard's first volume.
//! - RETIRE-AFTER-ISSUED-CREATE: a retirement step writes the retired state of a volume that its shard read names
//!   in no role, and whose record reads short of active, only after a read of the shard's replacement receipt
//!   that does not read issued. A create under a receipt stores its volume record before the receipt records the
//!   volume, so an issued receipt names no volume while a record its create stored can stand. That create's retry
//!   is answered with the same volume and takes only the record the create stores, or that record with no shard
//!   named (IDEMPOTENT-PROVISIONING in [`loss`](crate::failover::loss), SHARD-FROM-RECORDS): over a retired record
//!   it refuses [`ReconcileError::Conflict`] on every repeat, the receipt stays issued, and
//!   [`Reconciler::replacement`] starts no later receipt over an issued one.
//!   [`Reconciler::retire`] and the third case of [`Reconciler::retire_spare`] make the read after the check of
//!   RETIRE-UNDER-NAMED-SHARD and before any write, and refuse `Conflict` while the receipt reads issued. The
//!   receipt is that of the shard the volume record names, the shard whose receipt the create that stored the
//!   record read (SHARD-FROM-RECORDS), so a record that names no shard meets no receipt read: the earlier check
//!   refuses it. The read follows the step's volume read, a create stores its record only after its issue write,
//!   and a receipt leaves an issued attempt only by recording a volume or for a later attempt or generation
//!   (`Receipt::succeeds`). So where the read finds no issued receipt, the attempt whose create stored the record
//!   has recorded a volume or lies behind the receipt, and no retry of it is left to refuse the retired record
//!   under a receipt that stays issued.
//!   The step judges the record's state and compares no record with the one a create stores, so beside an issued
//!   receipt it refuses every volume short of active whose record names the shard and that no role names, until
//!   the create's retry records its volume. A record at or past active takes no receipt read: a volume record's
//!   state never moves back (SUCCESSOR-RULES of [`records`](crate::failover::records)) and a create stores a
//!   provisioning record, so no create's retry takes it. The removal of a spare the shard record names (the
//!   second case of `retire_spare`) uses its receipt read for both SUPERSESSION-FENCE and the issued-create check.
//!   `retire_spare` returns `Conflict` when the named spare's record reads provisioning and the receipt reads
//!   issued.
//!   A spare that [`Reconciler::add_spare`] named took an attach event first and reads fresh, so that removal
//!   proceeds beside an issued receipt.
//! - NAME-UNDER-NAMED-SHARD: no step names a volume spare, activates it or displaces it for another shard than the
//!   one its record names. [`Reconciler::add_spare`] writes the spare slot only for a volume whose record names
//!   the shard the step was given. It judges the volume read it already made, after its `Stale` and `Conflict`
//!   refusals and before its receipt read and its write, and refuses [`ReconcileError::ForeignVolume`] for a
//!   record that names another shard and for a record that names none. A record names none for a replacement
//!   whose receipt read `Created` while the replacement's volume record still lacked the shard's name
//!   (SHARD-FROM-RECORDS);
//!   such a volume is named spare by no call of this step, and no receipt stands in for the name. A shard record
//!   that already names the volume spare returns as it is, with no write, whatever the volume record names. So no
//!   call of this step names a volume spare that another shard's create made, or that another shard's flip
//!   activated or displaced, and none names another shard's first volume.
//!   [`Reconciler::record_standby`], [`enroll_standby`] and [`Reconciler::designate`] judge the active volume they
//!   are given by `flip::volume_state`, which refuses a record that names another shard (HOLD-UNDER-NAMED-SHARD in
//!   [`flip`](crate::failover::flip)): `serving` is false for such a volume, so each refuses it before its write,
//!   and [`Reconciler::reserve`] refuses it before its census write. The steps on an attach entry of the active
//!   volume ask the same of the volume record they read: [`Reconciler::end_attach`] and
//!   [`Reconciler::end_attach_bound`] end no entry, [`Reconciler::detachable`] and [`Reconciler::relisted`] return
//!   no witness of a detach, and [`Reconciler::release_attach`] marks no entry gone, each refusing
//!   [`ReconcileError::ForeignVolume`]: an entry of such a volume may be the attach of a host that the other
//!   shard's record names owner or standby. One entry has an exit there, the attach of the shard's own candidate,
//!   which the shard that runs the exit can never enroll on such a volume: the steps that take a zone
//!   (`end_attach_bound`, `detachable`, `relisted`, and `release_attach` through its witness) act on an entry that
//!   binds its instance, of a host that holds no pair in the record, the host that the zone's census lists on the
//!   shard's slot and not on the named shard's, where the named shard's record names that host in no role,
//!   neither owner, standby nor holder of its spare (`Reconciler::entry_exits`). A fenced end takes no such
//!   entry.
//! - FLIP-ONCE-PER-TENURE: `Reconciler::flip` flips the shard from the `(g, owner, E)` its caller names, and
//!   [`Reconciler::flip_for`] writes each flip over a read its request admits, rereading after a lost version
//!   condition. A retry after an unknown outcome therefore repeats the same flip, refuses on a record that moved
//!   within `g`, or finds the shard past `g`
//!   (`OneActiveVolumePerShard`, `OneFlipPerGeneration`). A recovering request admits `E + 1` under the
//!   STALE-REQUEST-REFUSED exception stated in [`retire`](crate::failover::retire).
//! - Every write is an exact-version compare-and-swap or a conditional create through the store client, raising the
//!   record's version. Shard creation requires no spare, no named checkpoint, no cut, no ancestry and `E = 0`, the flip clears `ck`,
//!   and every other reconciler shard write copies the read `ck` under an exact-version compare-and-swap, so no
//!   reconciler write changes `ck` to a slot.
//!
//! [`Reconciler`] makes no check of which principal its client runs under. The deployment gives the long-running
//! reconciler principal no write on any coverage page, so its client's page creates are denied, and runs
//! [`Reconciler::create_shard`] under the shard-provisioning principal, which creates the empty pages.
//!
//! STANDBY-GATE: crate tests construct a [`StandbyGate`] or an [`OperatorRelease`], and a build under the lab cfg
//! constructs a `StandbyGate` through `StandbyGate::lab`, from a qualification, which names the instance and the
//! volume of an assignment that verified under the key its caller passed (`host::gate`); that the key is the
//! host's own and the names are the running host's is the caller's to show. The operator's release has no lab
//! constructor. A default build compiles no constructor
//! of either type, and naming the lab constructor there fails to compile:
//!
//! ```compile_fail,E0599
//! let _ = kestrike::failover::reconcile::StandbyGate::lab;
//! ```
//!
//! [`check`]: crate::failover::attachments::check

use core::ops::Range;
use std::collections::BTreeSet;

use crate::failover::admission::AdmissionError;
use crate::failover::attachments::{InstanceId, Peer, Unlisted};
use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::flip::{flipped, next_generation as next_generation_of, volume_state};
use crate::failover::identity::Key as ReservationKey;
use crate::failover::loss::{
    self, Cause, CreateError, Decision, Evidence, FenceMark, Health, HoldId, JudgedTenure, Phase,
    Provider, Receipt, Request, SettleError, decide, judged_written, settles_by_read, single_reach,
};
use crate::failover::poll::Holder;
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    AttachmentEvent, CoveragePage, CreationSource, Enrollment, EventKind, Host, Layout,
    LayoutRefusal, Lineage, MAX_EVENTS, MIN_ERA, Reach, ShardRecord, SuccessorRule, VolumeId,
    VolumeRecord, VolumeState, attachment_key,
};
use crate::failover::records::{CodecError, SmallPages};
use crate::failover::report::HostReport;
use crate::failover::retire::{Retirement, Role, Target};
use crate::failover::standbys::{
    ActiveVolume, Attach, Census, Entry, Population, Refusal as PopulationRefusal, Slot, Zone,
    own_entry_closed, standby_ended,
};
use crate::failover::zone_loop::evidence::HostEvidence;
#[cfg(kestrike_lab)]
use crate::host::gate::LabQualification;
use crate::net::ownership::Shard;
use crate::storage::Session;
use crate::storage::page_coverage::{Fencing, Limits, SPREAD_ENTRIES, capacity, well_formed};
use crate::storage::store::{
    Alarm, Client, Flipped, Key, Read, Refusal, Resends, Store, StoreError, Tally, Tracked,
    Version, WatermarkLog,
};

const CONFLICT: ReconcileError = ReconcileError::Conflict;
const FLIP_ROUNDS: usize = 4;
const REPLACEMENT_ROUNDS: usize = 4;
pub(crate) const HOLD_ROUNDS: usize = 4;

/// The volume record of `volume` held `host`'s one attach event, with the volume fresh, when the witness was made.
#[derive(Debug, PartialEq, Eq)]
pub struct AttachRecorded {
    volume: VolumeId,
    host: Host,
}

#[derive(Debug, PartialEq, Eq)]
pub struct FirstProvisioned {
    shard: Shard,
    volume: VolumeId,
    reach: Reach,
}

/// The volume record of the shard's active volume held `host`'s live attach event when the witness was made.
#[derive(Debug, PartialEq, Eq)]
pub struct StandbyRecorded {
    volume: VolumeId,
    host: Host,
    removed: usize,
}

impl StandbyRecorded {
    /// `removed` counts the gone entries the standby write removed from the volume record.
    /// A retry that finds the entry recorded counts 0.
    pub fn removed(&self) -> usize {
        self.removed
    }
}

/// The reconciler makes this witness of `host`'s entry `seq` of `volume` after its own acknowledged end write, or
/// after a volume record read shows the entry ended (END-RECORDED-FIRST).
#[derive(Debug, PartialEq, Eq)]
pub struct AttachEnded {
    volume: VolumeId,
    host: Host,
    seq: u32,
    named: bool,
}

impl AttachEnded {
    /// A caller that reads `true` stops reclaiming this attach and replans from fresh records.
    pub fn named(&self) -> bool {
        self.named
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judged {
    Unpaired,
    Served(Target),
    Exempt,
}

impl Judged {
    fn ends_paired(self, tenure: &ShardRecord) -> bool {
        match self {
            Self::Unpaired => false,
            Self::Served(target) => Target::of(tenure) == target,
            Self::Exempt => true,
        }
    }
}

/// DETACH-AFTER-DROP: a volume record read showed `host`'s entry `seq` of `volume`, bound to `instance`, ended with
/// no recorded pair. The control-plane detach of that attachment takes this witness, and
/// [`Reconciler::release_attach`] marks the entry `seq` alone gone. Once that entry is gone, the host may attach the
/// same `instance` again under a later number, so the caller rereads the volume record before the detach request
/// and proceeds only while the host's latest entry is still `seq`, ended with no pair. That reread orders the request
/// after the pair drop. After the reread, an authorized detach can still await dispatch or remain in flight, so the
/// caller serializes each such detach across all reconcilers and restarts with the gone mark of `seq` and the next
/// attach of `instance`, and sends the detach only if it establishes that order. The witness keeps the zone it was
/// given in, whose census [`Reconciler::release_attach`] reads where the volume record names another shard
/// (`Reconciler::entry_exits`). Under that exit the witness covers an entry of a volume that the named shard's
/// steps act on as well, and no store version orders the detach request against that shard's next record and
/// attach of `instance`: the caller's order is what holds between the two shards. One zone loop keeps it, since
/// it serves both shards and keeps its detach times by volume and instance. Two reconcilers of one zone with
/// overlapping lives are outside it, as they are for one shard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detachable {
    zone: Zone,
    volume: VolumeId,
    host: Host,
    seq: u32,
    instance: InstanceId,
}

impl Detachable {
    pub fn volume(&self) -> VolumeId {
        self.volume
    }

    pub fn host(&self) -> Host {
        self.host
    }

    pub fn seq(&self) -> u32 {
        self.seq
    }

    pub fn instance(&self) -> InstanceId {
        self.instance
    }
}

#[cfg(test)]
impl Detachable {
    pub(crate) fn forged(
        zone: Zone,
        volume: VolumeId,
        host: Host,
        seq: u32,
        instance: InstanceId,
    ) -> Self {
        Self {
            zone,
            volume,
            host,
            seq,
            instance,
        }
    }
}

/// DETACH-RELISTED: a volume record read showed `host`'s latest entry `seq` of `volume` gone and bound to
/// `instance`, with no attach or ended entry of the record bound to that instance. The control-plane detach of an
/// attachment of `instance` that landed after the gone mark takes this witness. The caller rereads the witness before
/// each detach request, so the request follows a read in which no entry of the record binds the instance live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Relisted {
    volume: VolumeId,
    host: Host,
    seq: u32,
    instance: InstanceId,
}

impl Relisted {
    pub fn volume(&self) -> VolumeId {
        self.volume
    }

    pub fn host(&self) -> Host {
        self.host
    }

    pub fn seq(&self) -> u32 {
        self.seq
    }

    pub fn instance(&self) -> InstanceId {
        self.instance
    }
}

/// [`Reconciler::leftover`] returns this result for a volume outside every surveyed shard's active and spare slots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leftovers {
    /// Each witness identifies a listed instance bound by the volume's retired record. The list is empty when the
    /// store holds no record of the volume or of the shard its record names.
    Witnessed(Vec<Leftover>),
    /// The volume's active record names this shard, and the volume lies outside the shard's active and spare slots.
    Unretired(Shard),
}

/// LEFTOVER-DETACH: an attachment of a displaced volume that remains after the loss flip. One read of the volume
/// record showed it retired, naming `shard`, with `host`'s entry `seq` bound to `instance`. A subsequent read of
/// `shard`'s record showed `volume` outside the shard's active and spare slots. If `instance` relists on `volume`
/// after the fence's listings, graceful detach uses the witness to detach the listed attachment after the flip. A
/// retired record stays retired and outside every shard's slots, so the two reads hold for every later step that
/// takes the witness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leftover {
    shard: Shard,
    volume: VolumeId,
    host: Host,
    seq: u32,
    instance: InstanceId,
}

impl Leftover {
    pub fn shard(&self) -> Shard {
        self.shard
    }

    pub fn volume(&self) -> VolumeId {
        self.volume
    }

    pub fn host(&self) -> Host {
        self.host
    }

    pub fn seq(&self) -> u32 {
        self.seq
    }

    pub fn instance(&self) -> InstanceId {
        self.instance
    }
}

/// A volume record entry as its `AttachmentEvent`'s `(host, seq, instance)`.
pub type BoundEntry = (Host, u32, Option<InstanceId>);

/// A `Displacement` ties a shard's displaced volume to a request and attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Displacement {
    shard: Shard,
    target: Target,
    request: Request,
    attempt: u32,
    volume: VolumeId,
    spare: (VolumeId, Host),
    entries: Vec<BoundEntry>,
    attached: Vec<Host>,
    looked_up: Vec<(Host, u32, InstanceId)>,
    contradicted: Vec<(InstanceId, bool, Option<InstanceId>)>,
    /// The version of the shard record read this witness was made from, or the version the barrier's write-back
    /// of that record committed ([`Reconciler::bar`]).
    shard_version: Version,
    /// The version of the replacement receipt, by the same rule.
    receipt_version: Version,
    /// The version of the displaced volume's record that the witness read, or the version that
    /// [`Reconciler::end_named`] committed. [`Reconciler::bar`] preserves it.
    displaced_version: Version,
    deposed: bool,
}

impl Displacement {
    pub fn shard(&self) -> Shard {
        self.shard
    }

    pub fn target(&self) -> Target {
        self.target
    }

    pub fn request(&self) -> Request {
        self.request
    }

    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    pub fn volume(&self) -> VolumeId {
        self.volume
    }

    pub fn spare(&self) -> (VolumeId, Host) {
        self.spare
    }

    pub fn entries(&self) -> &[BoundEntry] {
        &self.entries
    }

    pub(crate) fn attached(&self, host: Host) -> bool {
        self.attached.contains(&host)
    }

    pub(crate) fn hosts(&self) -> &[Host] {
        &self.attached
    }

    pub(crate) fn shard_version(&self) -> Version {
        self.shard_version
    }

    pub(crate) fn deposed(&self) -> bool {
        self.deposed
    }

    fn instance_of(&self, entry: &AttachmentEvent) -> Option<InstanceId> {
        let own = |row: &&(Host, u32, InstanceId)| (row.0, row.1) == (entry.host, entry.seq);
        let looked_up = || self.looked_up.iter().find(own).map(|row| row.2);
        entry.instance.or_else(looked_up)
    }

    /// Two witnesses name one fence when their fields match or only the displaced record's version differs.
    pub(crate) fn fences_as(&self, other: &Self) -> bool {
        let displaced_version = other.displaced_version;
        let read = Self {
            displaced_version,
            ..self.clone()
        };
        read == *other
    }

    /// `bound` returns a [`DisplacedInstance`] when `listed` parses as an `InstanceId` that matches an instance in
    /// `entries` or `looked_up`, and `None` otherwise.
    pub fn bound(&self, listed: &str) -> Option<DisplacedInstance<'_>> {
        let instance = InstanceId::new(listed)?;
        let bound = self.instances().any(|held| held == instance);
        bound.then_some(DisplacedInstance {
            witness: self,
            instance,
        })
    }

    pub(crate) fn instances(&self) -> impl Iterator<Item = InstanceId> + '_ {
        let entries = self.entries.iter().filter_map(|entry| entry.2);
        entries.chain(self.looked_up.iter().map(|entry| entry.2))
    }

    pub fn contradicted(&self, listed: &str) -> bool {
        (self.contradicted.iter()).any(|(instance, ..)| instance.as_str() == listed)
    }

    pub fn stated(&self, listed: &str) -> bool {
        let stated = self.contradicted.iter().filter_map(|&(.., stated)| stated);
        stated
            .into_iter()
            .any(|instance| instance.as_str() == listed)
    }

    pub(crate) fn mark_contradicted(&self) -> bool {
        self.contradicted.iter().any(|&(_, marked, _)| marked)
    }
}

#[cfg(test)]
impl Displacement {
    pub(crate) fn forged(
        (shard, target): (Shard, Target),
        (request, attempt): (Request, u32),
        (volume, spare): (VolumeId, (VolumeId, Host)),
        entries: Vec<BoundEntry>,
    ) -> Self {
        Self {
            shard,
            target,
            request,
            attempt,
            volume,
            spare,
            attached: entries.iter().map(|entry| entry.0).collect(),
            entries,
            looked_up: Vec::new(),
            contradicted: Vec::new(),
            shard_version: Version::FIRST,
            receipt_version: Version::FIRST,
            displaced_version: Version::FIRST,
            deposed: false,
        }
    }

    pub(crate) fn emptied(&self, at: [u64; 2]) -> [DisplacedListing<'static>; 2] {
        at.map(|at| DisplacedListing {
            volume: self.volume,
            request: self.request,
            attempt: self.attempt,
            listing: Listing { at, instances: &[] },
        })
    }
}

/// DETACH-ENDS-FIRST: the witness at the version that [`Reconciler::end_named`] committed. `end_named` is the one
/// constructor, and [`Reconciler::barred_stands`] takes this type ahead of each detach request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndsRecorded(Displacement);

impl EndsRecorded {
    pub fn witness(&self) -> &Displacement {
        &self.0
    }
}

/// `Displacement::bound` returns this type only for an `InstanceId` found in the witness's `entries` or `looked_up`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplacedInstance<'a> {
    witness: &'a Displacement,
    instance: InstanceId,
}

impl DisplacedInstance<'_> {
    pub fn volume(&self) -> VolumeId {
        self.witness.volume
    }

    pub fn instance(&self) -> InstanceId {
        self.instance
    }
}

/// A [`Fence`] requires each `DisplacedListing` to match its witness on `volume`, `request`, and `attempt`, and its
/// `listing` to be empty.
#[derive(Debug, Clone, Copy)]
pub struct DisplacedListing<'a> {
    pub volume: VolumeId,
    pub request: Request,
    pub attempt: u32,
    pub listing: Listing<'a>,
}

/// A `Fence` requires each `DisplacedListing` to match the `witness` on `volume`, `request`, and `attempt`.
#[derive(Debug, Clone, Copy)]
pub struct Fence<'a> {
    pub witness: &'a Displacement,
    pub listings: &'a [DisplacedListing<'a>],
    pub timing: Settle,
}

/// `entries` represents events for `host`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deposition {
    shard: Shard,
    target: Target,
    standby: Host,
    volume: VolumeId,
    host: Host,
    entries: Vec<DeposedEntry>,
    lapsed: Option<(Request, u32)>,
}

/// A `DeposedEntry` represents an event for the witness's host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeposedEntry {
    pub seq: u32,
    pub kind: EventKind,
    pub instance: Option<InstanceId>,
    pub pair: Option<Pair>,
}

impl Deposition {
    pub fn shard(&self) -> Shard {
        self.shard
    }

    pub fn target(&self) -> Target {
        self.target
    }

    pub fn owner(&self) -> Host {
        self.target.owner
    }

    pub fn host(&self) -> Host {
        self.host
    }

    pub fn standby(&self) -> Host {
        self.standby
    }

    pub fn volume(&self) -> VolumeId {
        self.volume
    }

    pub fn entries(&self) -> &[DeposedEntry] {
        &self.entries
    }

    pub fn latest(&self) -> Option<&DeposedEntry> {
        self.entries.last()
    }

    pub(crate) fn behind_lapse(self, lapsed: Option<(Request, u32)>) -> Self {
        Self { lapsed, ..self }
    }

    /// `ended` returns `Some` when an `Ended` entry binds an instance and holds its pair. That entry must be the
    /// owner's final entry or immediately precede a final `Detach` with `instance == None`.
    pub fn ended(&self) -> Option<DeposedInstance<'_>> {
        let mut own = self.entries.iter().rev();
        let latest = own.next()?;
        let entry = match own.next() {
            Some(entry) if latest.kind == EventKind::Detach && latest.instance.is_none() => entry,
            _ => latest,
        };
        let held = entry.kind == EventKind::Ended && entry.pair.is_some();
        held.then_some(DeposedInstance {
            witness: self,
            seq: entry.seq,
            instance: entry.instance?,
        })
    }
}

/// [`Deposition::ended`] returns this type only for the owner's `Ended` entry that binds `instance` and holds its
/// pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeposedInstance<'a> {
    witness: &'a Deposition,
    seq: u32,
    instance: InstanceId,
}

impl DeposedInstance<'_> {
    pub fn volume(&self) -> VolumeId {
        self.witness.volume
    }

    pub fn seq(&self) -> u32 {
        self.seq
    }

    pub fn instance(&self) -> InstanceId {
        self.instance
    }
}

/// One complete control-plane attachment listing of the witnessed volume, with `at`, a reading of the caller's
/// clock ([`Settle`]): the earlier of two listings carries the reading of the survey that follows it, and the later
/// its own survey's, taken before its listing request is sent; `instances` holds every record the listing returned.
/// The earlier listing's `at` so bounds its read from above and not from below. The reconciler checks the readings
/// it is handed: the two [`Settle::settle`] apart, and the earlier that far behind [`Settle::requested`]. That the
/// earlier listing's own survey stands that far behind the request is the caller's to hold: the zone loop keeps a
/// first listing only at a survey that does, in its fence step (`ZoneLoop::fence`) and in its release step
/// (`ZoneLoop::release`).
/// A listing shows an instance absent only when every record it returned is a canonical instance ID other than that
/// instance.
#[derive(Debug, Clone, Copy)]
pub struct Listing<'a> {
    pub at: u64,
    pub instances: &'a [String],
}

/// An unparseable record may name any instance, so a listing shows `instance` absent only when it identifies every
/// instance it lists.
fn omits(listing: &[String], instance: Option<InstanceId>) -> bool {
    listing
        .iter()
        .all(|listed| InstanceId::new(listed).is_some_and(|id| Some(id) != instance))
}

/// What [`Reconciler::mark_deposed`] asks of each of its two listings: every row is a canonical instance ID other
/// than `deposed`, the instance of the owner's ended entry, that an attach or ended entry of `held` binds
/// ([`admits`]). The listing then shows `deposed` absent, as [`omits`] reads it, and shows no attachment the
/// record's events never recorded (ATTACH-OUTSIDE-DESIRED-STATE).
fn recorded(held: &VolumeRecord, peers: &[Peer], listing: &[String], deposed: InstanceId) -> bool {
    let admitted = |id: InstanceId| id != deposed && admits(held, peers, id);
    listing
        .iter()
        .all(|listed| InstanceId::new(listed).is_some_and(admitted))
}

/// Whether an attach or ended entry of `held` binds `instance` for the takeover fence's listing rule: by its own
/// field ([`bound`]), or, for a host whose newest attach, ended or gone entry is an attach or ended entry that
/// binds none (`VolumeRecord::bound_by_lookup`), by the caller's lookup, as the owner's judges read such an
/// entry. The lookup binds `instance` to a host when every row of `peers` for that host names it, so a host that
/// two rows give different instances binds none.
pub(crate) fn admits(held: &VolumeRecord, peers: &[Peer], instance: InstanceId) -> bool {
    let looked_up = |host: Host| {
        let mut rows = peers.iter().filter(|peer| peer.host == host);
        rows.all(|peer| peer.instance == instance) && held.bound_by_lookup(host)
    };
    let mut named = peers.iter().filter(|peer| peer.instance == instance);
    bound(held, instance) || named.any(|peer| looked_up(peer.host))
}

fn listed_last(
    held: &VolumeRecord,
    peers: &[Peer],
    stated: &[Peer],
    own: InstanceId,
    newest: impl FnOnce() -> Result<Vec<String>, Unlisted>,
) -> Result<Vec<String>, ReconcileError> {
    let newest = newest().map_err(|Unlisted| ReconcileError::Unlisted)?;
    let clear = clear(held, peers, &newest, own);
    if clear && fence_misstated(held, peers, &newest, stated) {
        return Err(ReconcileError::RowMismatch);
    }
    clear.then_some(newest).ok_or(ReconcileError::Conflict)
}

fn clear(held: &VolumeRecord, peers: &[Peer], listing: &[String], own: InstanceId) -> bool {
    recorded(held, peers, listing, own) && !shows_marked(held, listing.iter())
}

/// The takeover fence checks ATTACH-OUTSIDE-DESIRED-STATE against the attachment listing for `held`'s volume.
pub(crate) fn unrecorded<'a>(
    held: &VolumeRecord,
    peers: &[Peer],
    mut rows: impl Iterator<Item = &'a String>,
) -> bool {
    rows.any(|row| InstanceId::new(row).is_some_and(|listed| !admits(held, peers, listed)))
}

/// The longest span from the request of an attachment listing to the volume read of the owner's poll that judges
/// that listing. [`Periods::new`](crate::host::duties::Periods::new) admits only periods whose span stays below it,
/// and a settle time covers that span only above it ([`Settle::settle`]).
pub const LISTING_HOLD_US: u64 = 120_000_000;

/// The timing [`Reconciler::release_attach`] requires of two listings. Every reading comes from one clock of one run
/// of the calling process, a clock that never steps back and counts time in suspend, such as `CLOCK_BOOTTIME`, in
/// microseconds. A caller that loses its run's readings, as at a restart, takes a fresh request time and fresh
/// listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settle {
    /// Read after the last attach or detach request for the instance on this volume returned or reached its
    /// deadline. The caller accounts for every request still in flight from any reconciler, including pre-restart
    /// requests, and every request a sender can still dispatch under authorization from a reread or
    /// [`StandbyRecorded`].
    pub requested: u64,
    /// The settle time, above zero. It covers one listing call's duration, the control plane's consistency lag, the
    /// landing delay of a request made before `requested`, and the span an owner's poll holds a listing before it
    /// reads the volume record, so a poll that listed the instance judges it against a record that still holds the
    /// entry ended. The periods an owner's duties admit keep that span below [`LISTING_HOLD_US`] while each call
    /// meets its deadline and the owner's lane thread and owner thread run, so the settle time covers it only above
    /// that constant. The caller chooses the settle time, and [`Reconciler::release_attach`] checks the readings
    /// against it.
    pub settle: u64,
}

/// What [`Reconciler::record_standby`] binds and judges beside the host it records: the host's verified instance,
/// which its new entry binds (BIND-AT-ATTACH); the verified instance of each live host whose entry binds none, the
/// owner's first attach included, which the same write binds; and the control plane's attachment listing of the
/// volume. The caller passes `Some` only for a complete listing: the rows of one successful attachment listing
/// call for this volume made in this tick, as the control plane returned them. A listing that shows the host's
/// instance refuses the new entry; with `None`, the caller establishes that absence.
/// For a supplied listing, [`Reconciler::record_standby`] propagates [`ReconcileError::RowUnlisted`] from
/// `standby_successor` before writing.
#[derive(Debug, Clone, Copy)]
pub struct Binding<'a> {
    pub instance: InstanceId,
    pub unbound: &'a [Peer],
    pub listing: Option<&'a [String]>,
    pub stated: &'a [Peer],
}

/// The version of the shard's replacement receipt that a survey read, `None` for an absent receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SurveyedReceipt(pub(crate) Option<Version>);

/// STANDBY-GATE: a `StandbyGate` authorizes the automated writes [`Reconciler::record_standby`],
/// [`enroll_standby`], [`Reconciler::reserve`], [`Reconciler::release`], [`Reconciler::designate`],
/// [`Reconciler::end_attach`], [`Reconciler::release_attach`], [`Reconciler::replacement`],
/// [`Reconciler::create_replacement`], [`Reconciler::create_attempt`], [`Reconciler::latch`],
/// [`Reconciler::abandon`], `Reconciler::flip` and [`Reconciler::flip_to`], and the owner's planned transfer
/// (`Client::transfer`), which the gate's holder issues after its withdrawal. An [`OperatorRelease`] authorizes the
/// operator steps [`Reconciler::release_hold`] and [`Reconciler::flip_for`]. Only crate tests and a build under
/// the lab cfg can authorize a `Reconciler` flip: `StandbyGate` has a test-only constructor and a lab-only one,
/// and `OperatorRelease` a test-only constructor alone.
/// `Reconciler::flip` activates a replacement after actual volume loss. Its caller invokes it only under the
/// replacement receipt started on that loss: the gate authorizes the step, and the receipt records the loss
/// decision. [`Reconciler::flip_for`] serves a host's retirement request under an operator's release: the request
/// alone leaves the shard on its active volume (HOST-LOSS-KEEPS-VOLUME).
///
/// ```compile_fail,E0423
/// # use kestrike::failover::reconcile::StandbyGate;
/// let forged = StandbyGate(());
/// ```
///
/// ```compile_fail,E0599
/// # use kestrike::failover::reconcile::StandbyGate;
/// let qualified = StandbyGate::qualified();
/// ```
#[derive(Debug)]
pub struct StandbyGate(());

impl StandbyGate {
    /// Public visibility makes `#[cfg(test)]` the access boundary for the external `compile_fail` doctest on
    /// [`StandbyGate`]. Removing the attribute lets the constructor call compile, which fails the doctest.
    #[cfg(test)]
    pub fn qualified() -> Self {
        Self(())
    }

    /// The gate of a lab build. The constructor requires a qualification as its evidence and keeps nothing of it:
    /// the gate names no host and no volume. Public visibility makes `#[cfg(kestrike_lab)]` the access boundary:
    /// the `compile_fail` doctest in the module documentation names this constructor and passes only while no
    /// default build compiles it. The crate's source rule (`gates_closed_tests`) holds the attribute to that one
    /// predicate.
    #[cfg(kestrike_lab)]
    pub fn lab(_qualification: &LabQualification) -> Self {
        Self(())
    }
}

/// An operator's authorization, after diagnosis, to release a correlated-impairment hold
/// ([`Reconciler::release_hold`]) or to serve a host's retirement request with a generation flip
/// ([`Reconciler::flip_for`]), distinct from the [`StandbyGate`] of the automated writes; its constructor is
/// restricted to test builds.
///
/// ```compile_fail,E0423
/// # use kestrike::failover::reconcile::OperatorRelease;
/// let forged = OperatorRelease(());
/// ```
///
/// ```compile_fail,E0599
/// # use kestrike::failover::reconcile::OperatorRelease;
/// let diagnosed = OperatorRelease::diagnosed();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorRelease(());

impl OperatorRelease {
    /// Public visibility makes `#[cfg(test)]` the access boundary for the external `compile_fail` doctest on
    /// [`OperatorRelease`]. Removing the attribute lets the constructor call compile, which fails the doctest.
    #[cfg(test)]
    pub fn diagnosed() -> Self {
        Self(())
    }
}

/// Why [`enroll_standby`] refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StandbyRefusal {
    /// A read failed: the volume record, the shard record or coverage page 0 before the enrollment write, or page 0
    /// after that write commits.
    Records(StoreError),
    /// The shard record does not name the holder's volume active under another owner at `E > 0`, or the volume
    /// record fails `serving`, before the enrollment write or after it commits; or the shard record's version
    /// moved between the step's read and write-back of the shard record.
    Tenure,
    /// `persist` failed.
    Persist(AdmissionError),
    /// Before `persist`, the holder's live attach entry binds an instance other than the holder's. After `persist`,
    /// the persisted record's instance or volume differs from the corresponding value in the holder's binding.
    Binding,
    /// The volume record refuses the pair. `Unattached` and `Full` precede `persist`. For a live attach on an
    /// unenrolled host, `Key` also precedes `persist` when [`VolumeRecord::enrollment_key`] returns `None`, and
    /// `Shared` when a recorded pair holds that key.
    Enrollment(Enrollment),
    /// The enrollment write, or the shard write-back behind it, failed or returned no acknowledgment, after which
    /// it may have committed.
    Write(StoreError),
    /// The shard read before the enrollment write shows `Instance` or `Attached` reach.
    SingleReach,
}

/// [`enroll_standby`] records any supplied `StatedLimits` in the pair it adds for the holder.
pub struct Enrolling<'h>(&'h Holder, Option<crate::failover::records::StatedLimits>);

impl<'h> From<&'h Holder> for Enrolling<'h> {
    fn from(holder: &'h Holder) -> Self {
        Self(holder, None)
    }
}

impl<'h> From<(&'h Holder, crate::failover::records::StatedLimits)> for Enrolling<'h> {
    fn from((holder, limits): (&'h Holder, crate::failover::records::StatedLimits)) -> Self {
        Self(holder, Some(limits))
    }
}

/// Enrolls the standby `holder`'s pair for its live attach in the record of the shard's active volume, and returns
/// that pair. It reads the volume record, then the shard record, refuses unless they pass STANDBY-TENURE and
/// `serving`, refuses before `persist` when the host has no live attach or the record holds [`Bounds::pair_cap`]
/// pairs and none for that attach, then calls `persist` with the key of the pair already recorded for that attach, or
/// else the key of that attach ([`VolumeRecord::attach_key`], KEY-PER-ATTACH), so a recorded pair replays under the
/// key it carries. `persist` makes the standby's local record durable under that key
/// and keeps its pair across retries of the same attachment. The step then writes the enrollment by an exact-version
/// replace of the read volume record, which refuses a pair under any other key with no write. Behind that write
/// the step writes the shard record back unchanged at the version its read returned. A write-back that loses its
/// version condition refuses `Tenure` with the enrollment written, and so does a `serving` check that fails behind
/// it. The write-back raises the shard record's version, so a loss flip that read the
/// earlier version fails its commit condition (SHARD-BARRIER). A retry that finds the pair enrolled writes the
/// shard record back and rechecks `serving` before returning the pair. `bounds` carries the owner's `N_reg`.
///
/// # Errors
///
/// In check order: `Records`, `SingleReach`, `Tenure`, `Enrollment(Unattached)`, `Binding` for a live attach entry bound to an
/// instance other than the holder's, `Enrollment(Full)`, `Enrollment(Key)` for an unenrolled host whose key lookup
/// returns `None`, `Enrollment(Shared)` for an unenrolled host whose derived key a recorded pair holds, `Persist`,
/// `Binding` for a persisted record whose instance or volume differs from the holder's, the other `Enrollment`
/// refusals of [`VolumeRecord::enroll`], then `Write`. After enrollment, the shard write-back returns `Tenure` for a
/// lost version condition and `Write` for any other store error, and the page 0 check can return `Records` or
/// `Tenure`. A full record returns `Binding` if its live attach entry binds an instance other than the holder's.
pub fn enroll_standby<'h, S: Store, L: WatermarkLog>(
    _gate: &StandbyGate,
    shard: Shard,
    holder: impl Into<Enrolling<'h>>,
    bounds: &Bounds,
    client: &mut Client<S, L>,
    persist: impl FnOnce(ReservationKey) -> Result<LocalRecord, AdmissionError>,
) -> Result<Pair, StandbyRefusal> {
    let Enrolling(holder, limits) = holder.into();
    let read = client
        .read::<VolumeRecord>(Key::Volume(holder.volume))
        .map_err(StandbyRefusal::Records)?;
    let held = read.value();
    let tenure =
        (client.read::<ShardRecord>(Key::Shard(shard))).map_err(StandbyRefusal::Records)?;
    standing(client, tenure.value(), held, holder.host)
        .map_err(StandbyRefusal::Records)?
        .standby()?;
    let live = held
        .live(holder.host)
        .ok_or(StandbyRefusal::Enrollment(Enrollment::Unattached))?;
    if held
        .event(live)
        .and_then(|entry| entry.instance)
        .is_some_and(|bound| bound != holder.instance)
    {
        return Err(StandbyRefusal::Binding);
    }
    let recorded = held.enrolled(holder.host);
    if recorded.is_none() && held.pairs.len() >= bounds.pair_cap() {
        return Err(StandbyRefusal::Enrollment(Enrollment::Full));
    }
    let key = held
        .enrollment_key(holder.host)
        .ok_or(StandbyRefusal::Enrollment(Enrollment::Key))?;
    if recorded.is_none() && held.pairs.iter().any(|pair| pair.pair.key == key) {
        return Err(StandbyRefusal::Enrollment(Enrollment::Shared));
    }
    let record = persist(key).map_err(StandbyRefusal::Persist)?;
    if !holder.binds(record.binding()) {
        return Err(StandbyRefusal::Binding);
    }
    let pair = record.pair();
    let enrolled = (read.value())
        .enroll_stating(holder.host, pair, limits, bounds)
        .map_err(StandbyRefusal::Enrollment)?;
    let written = match enrolled {
        Some(next) => Some(client.replace(&read, next).map_err(StandbyRefusal::Write)?),
        None => None,
    };
    let held = written.as_ref().map_or(read.value(), Read::value);
    let after = (client.replace(&tenure, *tenure.value())).map_err(|error| match error {
        StoreError::Refused(Refusal::Condition) => StandbyRefusal::Tenure,
        error => StandbyRefusal::Write(error),
    })?;
    let standing =
        standing(client, after.value(), held, holder.host).map_err(StandbyRefusal::Records)?;
    if standing != Standing::Serving {
        return Err(StandbyRefusal::Tenure);
    }
    Ok(pair)
}

/// The volume record of `volume` shows it retired or deleted, and the shard record names it in no role and never
/// will again (RETIRED-IS-FINAL). The volume may already be deleted.
#[derive(Debug, PartialEq, Eq)]
pub struct Retired {
    shard: Shard,
    volume: VolumeId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// `No` covers a read-only access or a write error that rules out a commit.
    No,
    At(Version),
    /// The store error leaves the write's commit outcome unresolved.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Touched {
    pub read: Version,
    pub written: Written,
}

impl Touched {
    pub(crate) fn read(read: Version) -> Self {
        let written = Written::No;
        Self { read, written }
    }

    pub(crate) fn wrote<R>(over: &Read<R>, answer: &Result<Read<R>, StoreError>) -> Self {
        let written = match answer {
            Ok(committed) => Written::At(committed.version()),
            Err(error) if error.may_commit() => Written::Unknown,
            Err(_) => Written::No,
        };
        let read = over.version();
        Self { read, written }
    }
}

/// Each field is `Some` when the act read the corresponding record and `None` otherwise.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Noted {
    pub volume: Option<Touched>,
    pub shard: Option<Touched>,
    pub page: Option<Touched>,
    pub receipt: Option<Touched>,
}

/// Why a reconciler step refused or failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileError {
    Store(StoreError),
    /// A record holds another value than the step writes or requires: another creation, layout, attachment event,
    /// state or spare; a layout [`Layout::check_floor`] refuses; a creation source other than provisioning, a lineage,
    /// a modification record, a compacted attachment history, a recorded pair or a nonzero fence; a shard record of
    /// another namespace than the one [`Reconciler::create_shard`] creates; a shard record that names the volume
    /// active or another spare; a standby attach whose tenure, serving volume, attach rule or binding
    /// [`Reconciler::record_standby`] refuses; when [`Reconciler::create_shard`]
    /// finds the shard record absent, a coverage page past `Version::FIRST`, one that fails decoding, or one holding a
    /// nonzero fence, `saturated: true` or entries; a spare's removal requested for the active role; a designation
    /// whose census slot, standby tenure, serving volume or enrolled pair [`Reconciler::designate`] refuses; a
    /// replacement receipt of another layout than the caller's ([`Reconciler::replacement`]); an attempt counter at
    /// `u32::MAX`; or, for a retirement of a volume short of active that the shard record names in no role, a
    /// replacement receipt of the shard that reads issued (RETIRE-AFTER-ISSUED-CREATE).
    Conflict,
    /// The shard record holds another `(g, owner, E)` than the step names; or a retirement request was issued for
    /// another shard than the step's, also where that shard's record holds the request's exact `(g, owner, E)`
    /// ([`Reconciler::flip_for`], [`Reconciler::retire_spare`]; STALE-REQUEST-REFUSED in
    /// [`retire`](crate::failover::retire)); or a replacement receipt names another replacement or attempt than
    /// the step's, moved off the step's read, or names a generation the shard record already holds
    /// ([`Reconciler::release_hold`], [`Reconciler::create_replacement`], [`Reconciler::abandon`]).
    Stale,
    Retry,
    /// The shard record names the volume active, or spare before its removal, so it retires only after the flip or
    /// the spare's removal.
    Named,
    /// The shard record to create names a spare, a checkpoint, a cut, an ancestry, an attempt, a label or a binding.
    Unclean,
    /// `Layout::check_floor` rejects the layout `provision` was asked to record or the layout of an issued
    /// replacement receipt; or [`Layout::check_created`] rejects the layout of a replacement receipt to start, or
    /// the stored layout of an open receipt to issue; or [`Provider::admits`] rejects the stored layout of an open
    /// receipt to issue. Each layout check rejects the same layout on retry.
    /// [`Layout::check_listed`] rejects the volume record's layout at step 6 of [`Reconciler::create_replacement`].
    /// That check reads the capacity and layout tag [`Provider::read_volume`] returns for the recorded volume.
    Layout(LayoutRefusal),
    /// The standby population refuses the candidate or the slot.
    Population(PopulationRefusal),
    /// The replacement receipt is held for an operator (CORRELATED-HOLD).
    Held,
    HoldLost,
    /// The active volume is lost at the last generation a replacement can activate, so no replacement exists and an
    /// operator diagnoses the shard.
    Exhausted,
    /// The provider's create returned no volume; a `Failed` attempt raised the receipt's attempt. `Failed` also
    /// follows a [`Provider::settle`] that returned `Ok(None)` for an issued receipt of a refused layout: the
    /// attempt is raised on that listing, and a volume can still appear under the earlier token afterwards.
    Create(CreateError),
    /// [`Provider::settle`] returned this error for an issued receipt whose layout [`Provider::admits`] refuses.
    /// The receipt keeps its issued token (SETTLE-AFTER-REFUSAL in `failover::loss`).
    Settle(SettleError),
    /// The step ends before any write when the shard read shows `Instance` or `Attached` reach.
    SingleReach,
    /// A step refuses the volume record it read for the shard that record names, or for naming none. A retirement
    /// step and [`Reconciler::add_spare`] refuse a record that names another shard than the one they were given
    /// or none (RETIRE-UNDER-NAMED-SHARD, NAME-UNDER-NAMED-SHARD); a flip refuses a spare whose record names another
    /// shard or none, and a displaced volume whose record names another shard; the steps on an attach entry of the
    /// active volume ([`Reconciler::end_attach`], [`Reconciler::end_attach_bound`], [`Reconciler::detachable`],
    /// [`Reconciler::relisted`] and [`Reconciler::release_attach`]) refuse a record that names another shard
    /// (HOLD-UNDER-NAMED-SHARD in [`flip`](crate::failover::flip)), but for the entry of the shard's own candidate,
    /// which the four of them that take a zone prove by `Reconciler::entry_exits` and act on.
    /// The `Step::Replace` of the zone loop refuses an active volume whose record names another shard.
    /// The step wrote nothing; for [`Reconciler::flip_for`], nothing in the round that refused.
    ForeignVolume,
    /// `Unlisted` indicates that [`Provider::read_volume`] returned incomplete information about the volume's
    /// capacity or tagged layout.
    /// If [`Provider::read_volume`] fails, [`Reconciler::create_replacement`] returns `Unlisted` and the receipt
    /// retains the recorded volume.
    Unlisted,
    RowUnlisted,
    RowMismatch,
    VolumeRecorded(VolumeId),
}

impl From<StoreError> for ReconcileError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<Unsettled> for ReconcileError {
    /// The conversion keeps the error of the write that ended the call and drops [`Unsettled::retires`]. A caller
    /// that needs to know whether the retired-state write can still commit reads [`Unsettled::retires`] before the
    /// conversion.
    fn from(unsettled: Unsettled) -> Self {
        unsettled.error
    }
}

impl ReconcileError {
    /// Whether the store's answer leaves a write's commit open: the write may have committed, or can still commit
    /// after the call returns.
    pub(crate) fn may_commit(&self) -> bool {
        matches!(self, Self::Store(error) if error.may_commit())
    }
}

/// Why [`Reconciler::witness`] gave no witness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unwitnessed {
    /// The witness's shard read holds another `(g, owner, E)` than the step's target and names `active` as the
    /// shard's active volume.
    Stale { active: VolumeId },
    /// Any other refusal of [`Reconciler::displacement`].
    Refused(ReconcileError),
}

impl Unwitnessed {
    /// The refusal [`Reconciler::displacement`] returns for it.
    pub(crate) fn error(self) -> ReconcileError {
        match self {
            Self::Stale { .. } => ReconcileError::Stale,
            Self::Refused(error) => error,
        }
    }
}

impl From<ReconcileError> for Unwitnessed {
    fn from(error: ReconcileError) -> Self {
        Self::Refused(error)
    }
}

impl From<StoreError> for Unwitnessed {
    fn from(error: StoreError) -> Self {
        Self::Refused(error.into())
    }
}

/// A refusal of [`Reconciler::flip_to`]: its error, and whether it came ahead of every store write of the flip,
/// where the store holds what it held before the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unflipped {
    pub(crate) error: ReconcileError,
    pub(crate) unwritten: bool,
}

impl Unflipped {
    fn ahead(error: impl Into<ReconcileError>) -> Self {
        Self {
            error: error.into(),
            unwritten: true,
        }
    }
}

/// The outcome of a flip of one tenure.
#[derive(Debug, PartialEq, Eq)]
pub enum Flip {
    /// The reconciler's own acknowledged flip.
    Flipped(Flipped),
    /// The shard record is past the tenure's generation; a flip of it committed earlier, by this reconciler or
    /// another.
    Past,
}

/// The reconciler's record writes over one store client, whose principal the caller chooses: the shard-provisioning
/// principal for [`Reconciler::create_shard`] and the long-running reconciler principal for every other step.
/// Each step takes the shard and the volume it acts on as separate inputs and judges the volume against that shard's
/// record, so the caller supplies a volume the shard owns. The create and the flip write the shard a volume record
/// names (SHARD-FROM-RECORDS), and the other steps read it: for a volume the shard's record names in no role the
/// retirement steps and the spare naming write only where the volume record names that shard
/// (RETIRE-UNDER-NAMED-SHARD), and the retirement steps, for one short of active, only once that shard's receipt
/// does not read issued (RETIRE-AFTER-ISSUED-CREATE); the flip writes only where the record of the spare it
/// activates names that shard and the record of the volume it displaces names that shard or none
/// (NAME-UNDER-NAMED-SHARD).
pub struct Reconciler<S, L> {
    client: Client<S, L>,
    /// `Census::decode_like` uses this census, retained from an earlier read or write, as its decoding memo.
    census: Option<Census>,
}

impl<S: Store, L: WatermarkLog> Reconciler<S, L> {
    pub fn new(client: Client<S, L>) -> Self {
        let census = None;
        Self { client, census }
    }

    /// The store client's watermark alarm and its tallied outcomes, which the reconciler status reports.
    pub(crate) fn store_state(&self) -> (Alarm, Tally) {
        (self.client.alarm(), self.client.outcomes())
    }

    pub(crate) fn read<R: Tracked>(&mut self, key: Key) -> Result<Read<R>, StoreError> {
        self.client.read(key)
    }

    pub(crate) fn read_resent<R: Tracked>(
        &mut self,
        key: Key,
        resends: &mut Resends<'_>,
    ) -> Result<Read<R>, StoreError> {
        self.client.read_resent(key, resends)
    }

    pub(crate) fn read_all_resent<R: Tracked>(
        &mut self,
        keys: &[Key],
        bytes: usize,
        resends: &mut Resends<'_>,
    ) -> Vec<Result<Read<R>, StoreError>> {
        self.client.read_all_resent(keys, bytes, resends)
    }

    pub(crate) fn width(&self, bytes: usize) -> usize {
        self.client.width(bytes)
    }

    /// The reconciler supplies its cached census to `Client::read_census` as the decoding memo and replaces the cache
    /// only on success.
    pub(crate) fn read_census(&mut self, zone: Zone) -> Result<Read<Census>, StoreError> {
        self.read_census_resent(zone, &mut Resends::none())
    }

    pub(crate) fn read_census_resent(
        &mut self,
        zone: Zone,
        resends: &mut Resends<'_>,
    ) -> Result<Read<Census>, StoreError> {
        let key = Key::Standbys(zone);
        let read = (self.client).read_census_resent(key, &self.census, resends)?;
        self.census = Some(read.value().clone());
        Ok(read)
    }

    /// # Errors
    ///
    /// [`ReconcileError::Unclean`] before any request for a record that names a spare, a standby, a checkpoint, a cut,
    /// an ancestry, `E > 0`, a label or a binding, so every spare enters through [`Reconciler::add_spare`];
    /// if the shard has at least two pages and each holds fewer than [`SPREAD_ENTRIES`] entries, the reconciler
    /// returns [`CodecError::SmallPages`] before issuing any store request;
    /// if the shard has one page and its `C_page` is smaller than an encoded empty page, the reconciler returns
    /// [`CodecError::Field`] before issuing any store request, since no tenure could open the shard
    /// ([`Fencing::page_bytes`]);
    /// the store client's errors; [`ReconcileError::Conflict`] for a shard record of another shard, generation,
    /// active volume, owner, `B`, `C_page`, namespace or reach, or a coverage page that is not empty at its first
    /// version while the shard record is absent.
    /// Spare bookkeeping and the owner's `E`, `ck`, cut and ancestry may differ.
    pub fn create_shard(
        &mut self,
        first: &FirstProvisioned,
        record: ShardRecord,
    ) -> Result<Read<ShardRecord>, ReconcileError> {
        clean(&record)?;
        if (first.shard, first.volume, first.reach) != (record.shard, record.active, record.reach) {
            return Err(ReconcileError::Conflict);
        }
        spread(&record)?;
        let key = Key::Shard(record.shard);
        match self.client.read::<ShardRecord>(key) {
            Err(StoreError::Absent) => {}
            held => return created(held?, &record),
        }
        match self.client.create_shard(record) {
            Err(StoreError::Refused(Refusal::Condition)) => match self.client.read(key) {
                Err(StoreError::Absent) => Err(ReconcileError::Conflict),
                held => created(held?, &record),
            },
            done => Ok(done?),
        }
    }

    pub fn create_first(
        &mut self,
        record: ShardRecord,
        layout: Layout,
        era: u32,
        instance: Option<InstanceId>,
    ) -> Result<Read<ShardRecord>, ReconcileError> {
        clean(&record)?;
        creatable(&layout, era)?;
        first_instance(record.reach, instance)?;
        self.client.check_shard(&record)?;
        spread(&record)?;
        match self.client.read::<ShardRecord>(Key::Shard(record.shard)) {
            Err(StoreError::Absent) => {}
            held => return created(held?, &record),
        }
        let volume = record.active;
        let first = self
            .provision_first(
                record.shard,
                volume,
                layout,
                (record.owner, era),
                record.reach,
                instance,
            )
            .map_err(|error| match error {
                ReconcileError::Conflict => ReconcileError::VolumeRecorded(volume),
                error => error,
            })?;
        self.create_shard(&first, record)
    }

    #[cfg(test)]
    pub(crate) fn create_shard_witnessed(
        &mut self,
        record: ShardRecord,
    ) -> Result<Read<ShardRecord>, ReconcileError> {
        let first = FirstProvisioned {
            shard: record.shard,
            volume: record.active,
            reach: record.reach,
        };
        self.create_shard(&first, record)
    }

    pub fn provision_first(
        &mut self,
        shard: Shard,
        volume: VolumeId,
        layout: Layout,
        (host, era): (Host, u32),
        reach: Reach,
        instance: Option<InstanceId>,
    ) -> Result<FirstProvisioned, ReconcileError> {
        layout.check_floor().map_err(ReconcileError::Layout)?;
        first_instance(reach, instance)?;
        let record = first_volume((shard, volume), layout, (host, era), instance);
        match self.client.create(Key::Volume(volume), record) {
            Err(StoreError::Refused(Refusal::Condition)) => Err(ReconcileError::Conflict),
            created => {
                created?;
                Ok(FirstProvisioned {
                    shard,
                    volume,
                    reach,
                })
            }
        }
    }

    /// `provision` creates a record for `volume` that names `shard`. With [`Reach::Shared`], a retry also names
    /// `shard` on a stored record that names none and otherwise equals the new one.
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Conflict`] for an existing record of another value.
    /// `provision` returns [`ReconcileError::Layout`] before issuing any request when `Layout::check_floor` rejects `layout`.
    pub fn provision(
        &mut self,
        shard: Shard,
        volume: VolumeId,
        layout: Layout,
        reach: Reach,
    ) -> Result<Read<VolumeRecord>, ReconcileError> {
        layout.check_floor().map_err(ReconcileError::Layout)?;
        let record = provisioning(shard, volume, layout);
        match self.client.create(Key::Volume(volume), record.clone()) {
            Err(StoreError::Refused(Refusal::Condition)) => {
                let held = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
                if *held.value() == record {
                    return Ok(held);
                }
                let unnamed = VolumeRecord {
                    shard: None,
                    ..record.clone()
                };
                if reach != Reach::Shared || *held.value() != unnamed {
                    return Err(ReconcileError::Conflict);
                }
                Ok(self.client.replace(&held, record)?)
            }
            done => Ok(done?),
        }
    }

    pub fn name_active(
        &mut self,
        _release: &OperatorRelease,
        shard: Shard,
        volume: VolumeId,
    ) -> Result<Read<VolumeRecord>, ReconcileError> {
        let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        if record.value().active != volume {
            return Err(ReconcileError::Conflict);
        }
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        match read.value().shard {
            Some(named) if named == shard => Ok(read),
            Some(_) => Err(ReconcileError::ForeignVolume),
            None => {
                let named = VolumeRecord {
                    shard: Some(shard),
                    ..read.value().clone()
                };
                Ok(self.client.replace(&read, named)?)
            }
        }
    }

    /// Records the attach event of `host`, running a binary of era `era`, in the volume record and moves it to
    /// fresh, before the attach request. A volume takes one attach event for life. The record must be a provisioned
    /// one with no lineage and no modification record; a provisioning record with no event takes the event, and a
    /// fresh record that holds exactly this event, era included, returns its witness.
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Conflict`] for a record in any other state, with another event,
    /// another source or lineage, a modification record, a compacted attachment history, a recorded pair, a nonzero
    /// fence, or a layout [`Layout::check_floor`] refuses.
    pub fn record_attach(
        &mut self,
        volume: VolumeId,
        host: Host,
        era: u32,
    ) -> Result<AttachRecorded, ReconcileError> {
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        self.attach_first(&read, first_attach(host, era, None))
    }

    pub fn record_attach_bound(
        &mut self,
        shard: Shard,
        volume: VolumeId,
        (host, era): (Host, u32),
        instance: InstanceId,
    ) -> Result<AttachRecorded, ReconcileError> {
        let (record, receipt) = self.marked(shard)?;
        if receipt.value().held {
            return Err(ReconcileError::Held);
        }
        if receipt.value().phase != Phase::Created(volume) {
            return Err(ReconcileError::Stale);
        }
        let read = self.created_volume(record.value().reach, receipt.value(), volume)?;
        self.attach_first(&read, first_attach(host, era, Some(instance)))
    }

    fn created_volume(
        &mut self,
        reach: Reach,
        receipt: &Receipt,
        volume: VolumeId,
    ) -> Result<Read<VolumeRecord>, ReconcileError> {
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        let held = read.value();
        let own = held.shard == Some(receipt.request.shard) && held.layout == receipt.layout;
        (own || reach == Reach::Shared)
            .then_some(read)
            .ok_or(ReconcileError::Conflict)
    }

    fn attach_first(
        &mut self,
        read: &Read<VolumeRecord>,
        attach: AttachmentEvent,
    ) -> Result<AttachRecorded, ReconcileError> {
        let held = read.value();
        let recorded = AttachRecorded {
            volume: held.volume,
            host: attach.host,
        };
        match (held.state, held.events.as_slice()) {
            (VolumeState::Fresh, [event]) if *event == attach && provisioned(held) => Ok(recorded),
            (VolumeState::Provisioning, []) if provisioned(held) => {
                let next = VolumeRecord {
                    state: VolumeState::Fresh,
                    next: attach.seq + 1,
                    events: Vec::from([attach]),
                    ..held.clone()
                };
                self.client.replace(read, next)?;
                Ok(recorded)
            }
            _ => Err(ReconcileError::Conflict),
        }
    }

    /// Appends the attach entry of standby `host` at era `era`, bound to `binding.instance`, to the record of the
    /// shard's active volume, before the standby's attach request (STANDBY-WRITE-ORDER), and binds in the same write
    /// the instance `binding.unbound` names for each live entry that binds none. A retry that finds the host's live
    /// entry at `era` bound to the same instance, on a record that still passes STANDBY-TENURE, `serving` and
    /// `bindings_hold`, reuses the recorded entry: `confirm_standby` writes the shard record back and rechecks
    /// `serving` before the retry returns its witness. The write removes the gone entries [`shed_of`] selects
    /// (FENCE-ROOM) and retains unbound gone entries and all live and ended entries.
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Conflict`] when the shard record fails STANDBY-TENURE, when the
    /// volume record fails the `serving` check, which requires a provisioned, unmodified fresh or active volume whose
    /// record names no other shard, with the owner's pair recorded and coverage page 0 fenced in the shard record's
    /// generation at an attempt at or below the record's `E`, when `host`'s live entry
    /// differs in era or instance or binds none, when a retry's record fails `bindings_hold` or its live entry does
    /// not read [`Attach::Live`], or when a
    /// new attach does not read [`Attach::Open`], at the first check `Closed::of` names: `host` holds an ended entry
    /// or its latest event is a detach or force-detach (ATTACH-AFTER-GONE), the record is at `MAX_ATTACHED` live
    /// attaches, or at `MAX_EVENTS` entries with no gone entry `removable_gone` yields, its next sequence number has
    /// no attachment key or a recorded pair holds that key, or its pairs and its live attaches that await enrollment
    /// reach [`Bounds::pair_cap`]: each recorded attach takes one pair at its enrollment, and [`enroll_standby`]
    /// refuses `Full`, leaving the attach recorded; when `binding.unbound` names no instance, or two different ones,
    /// for a live entry that binds none; when two attach or ended entries would bind one instance; when a supplied
    /// listing holds a row that is no instance ID or shows `binding.instance`; and, at `MAX_EVENTS` entries, when the
    /// listing is absent or leaves no gone entry removable. Each of these refusals precedes the write and writes
    /// nothing. The pre-write checks use only the current call's reads, so an earlier call whose write returned
    /// [`StoreError::Unknown`] stays unsettled until a later call's read shows its entry. After the write, the step
    /// writes the shard record back unchanged at the version its read returned. A write-back that loses its version
    /// condition conflicts, as does a `serving` check that fails behind it (the owner's pair or page 0's fence), and
    /// a write-back or page 0 read that fails returns its store error; in each case the volume record keeps the entry and the
    /// step returns no witness. The write-back raises the shard record's version, so a loss flip that read the
    /// earlier version loses its commit's condition (SHARD-BARRIER). A retry that finds the recorded entry advances
    /// the shard record's version again, and a loss flip that read the version the retry replaced fails its commit
    /// condition. `bounds` carries the owner's `N_reg`.
    /// `record_standby` also returns [`ReconcileError::Conflict`] before its write when the shard record names a
    /// spare that the replacement receipt records as created at the generation after the shard record's
    /// (SPARE-CLOSES-ATTACH).
    /// `record_standby` propagates [`ReconcileError::RowUnlisted`] from `standby_successor` before writing
    /// (BIND-LISTED).
    /// `record_standby` returns [`ReconcileError::Conflict`] when the [`Attach::reserving`] result differs from
    /// [`Attach::Open`], or when `attach_fits` returns false and either the owner has no live attach or the surveyed
    /// receipt pends.
    #[expect(clippy::too_many_arguments)]
    pub fn record_standby(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        volume: VolumeId,
        host: Host,
        era: u32,
        bounds: &Bounds,
        binding: &Binding<'_>,
    ) -> Result<StandbyRecorded, ReconcileError> {
        self.record_standby_over(gate, (shard, volume, host, era), bounds, binding, None)
    }

    pub(crate) fn record_standby_over(
        &mut self,
        _gate: &StandbyGate,
        (shard, volume, host, era): (Shard, VolumeId, Host, u32),
        bounds: &Bounds,
        binding: &Binding<'_>,
        surveyed: Option<(SurveyedReceipt, Option<u32>)>,
    ) -> Result<StandbyRecorded, ReconcileError> {
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        let held = read.value();
        let tenure = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        let receipt = self.receipt_stands(shard, surveyed.map(|(receipt, _)| receipt))?;
        standing(&mut self.client, tenure.value(), held, host)?.reconciled()?;
        if self.spare_pending(tenure.value())? {
            return Err(ReconcileError::Conflict);
        }
        if let Some((_, latest)) = held
            .latest(host)
            .filter(|(_, event)| event.kind == EventKind::Attach)
        {
            let recorded = latest.era == era
                && latest.instance == Some(binding.instance)
                && bindings_hold(held)
                && Attach::of(held, host, bounds) == Attach::Live;
            if !recorded {
                return Err(ReconcileError::Conflict);
            }
            self.confirm_standby(&tenure, held, host)?;
            let removed = 0;
            return Ok(StandbyRecorded {
                volume,
                host,
                removed,
            });
        }
        let latest = held.latest_entry(host).map(|(seq, _)| seq);
        if surveyed.is_some_and(|(_, surveyed)| surveyed != latest) {
            return Err(ReconcileError::Stale);
        }
        let candidate = (host, Some(binding.instance));
        if Attach::reserving(held, tenure.value(), candidate, bounds) != Attach::Open {
            return Err(ReconcileError::Conflict);
        }
        let (generation, owner) = (tenure.value().generation, tenure.value().owner);
        let pends = receipt.is_some_and(|read| read.value().request.generation > generation);
        let fence = (tenure.value(), !pends && held.live(owner).is_some());
        let (next, removed) = standby_successor(held, fence, host, era, binding)?;
        // BIND-AT-ATTACH: the successor rule judges each instance this write gives an entry, so the write that
        // commits walks the successor for it once. Behind the rule's refusal the step judges the whole successor
        // itself and refuses as it does for a record whose own entries share an instance.
        let twice_bound = || {
            let again = standby_successor(held, fence, host, era, binding).ok();
            again.is_none_or(|(next, _)| !bindings_hold(&next))
        };
        let written = (self.client.replace(&read, next))
            .map_err(|refused| binding_refusal(refused, twice_bound))?;
        self.confirm_standby(&tenure, written.value(), host)?;
        Ok(StandbyRecorded {
            volume,
            host,
            removed,
        })
    }

    fn receipt_stands(
        &mut self,
        shard: Shard,
        surveyed: Option<SurveyedReceipt>,
    ) -> Result<Option<Read<Receipt>>, ReconcileError> {
        let Some(SurveyedReceipt(version)) = surveyed else {
            return Ok(None);
        };
        let read = self.receipt(shard)?;
        let stands = read.as_ref().map(Read::version) == version;
        stands.then_some(read).ok_or(ReconcileError::Stale)
    }

    fn confirm_standby(
        &mut self,
        tenure: &Read<ShardRecord>,
        held: &VolumeRecord,
        host: Host,
    ) -> Result<(), ReconcileError> {
        let after = (self.client.replace(tenure, *tenure.value())).map_err(written_back)?;
        if standing(&mut self.client, after.value(), held, host)? != Standing::Serving {
            return Err(ReconcileError::Conflict);
        }
        Ok(())
    }

    /// `standby_ready` evaluates standby readiness against `volume`'s record as read at call time.
    pub(crate) fn standby_ready(
        &mut self,
        shard: Shard,
        volume: VolumeId,
        host: Host,
    ) -> Result<Readiness, StoreError> {
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        let tenure = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        let (tenure, held) = (tenure.value(), read.value());
        if !records_admit_standby(tenure, held, host) {
            return Ok(Readiness::Refused);
        }
        let fence = page_fence(&mut self.client, tenure.shard)?;
        Ok(Readiness::of(fence, tenure))
    }

    /// A successful call ends only the attach identified by `seq`, even if `host` later reattaches to `volume`: a
    /// retry that finds a later entry for `host` returns [`ReconcileError::Conflict`] before writing.
    ///
    /// A live entry that binds no instance keeps its slot here until a [`Reconciler::record_standby`] write binds it
    /// or [`Reconciler::end_attach_bound`] ends it with its instance, because the detach and the gone mark check
    /// listings against the entry's instance (END-BINDS). A live entry keeps its slot
    /// when its recorded pair's key differs from [`attachment_key`] of its number and is no spent key. A spent key
    /// (`VolumeRecord::spent_key`) is the [`attachment_key`] of a number below `next` that no live attach holds and
    /// whose retained event, when the record keeps one, is an attach, ended or gone entry; the key of a retained
    /// detach or force-detach event's number and a key of another epoch are no spent keys. Once its pair drops, a late
    /// Register under a spent key reads as an ended attach's ([`VolumeRecord::registrant`], ENDED-NEVER-RETIRES), and
    /// KEY-PER-ATTACH gives the key to no later attach; a late Register under any other key reads `Unknown`, and the
    /// key of a number at or above `next` is one a later attach derives.
    ///
    /// The binding write records another host's attach, which needs a free live slot. At `MAX_ATTACHED` live
    /// attaches an unbound entry therefore keeps its slot until another live attach of the volume ends or
    /// [`Reconciler::end_attach_bound`] ends the entry with its instance.
    ///
    /// # Errors
    ///
    /// The store client's errors, a lost version condition included, after which the caller retries on a fresh read;
    /// [`ReconcileError::Conflict`] with no write when the shard record holds `E = 0`, when the host's latest entry is
    /// neither live nor ended, or when its live entry is the owner's or the named standby's, binds no instance or
    /// carries a pair whose key differs from [`attachment_key`] of the entry's number and is no spent key.
    /// If the shard's active volume differs from `volume` or `host` has no latest entry matching `seq`, `end_attach`
    /// returns [`ReconcileError::Conflict`] before writing.
    /// [`ReconcileError::ForeignVolume`] with no write, and with no success for an entry that reads ended, when the
    /// volume's record names another shard than `shard` (HOLD-UNDER-NAMED-SHARD in [`flip`](crate::failover::flip)):
    /// the host may be one that the other shard's record names owner or standby. This step takes no zone and reads
    /// no census, so it proves no candidate's entry there; [`Reconciler::end_attach_bound`] holds that exit.
    /// A shard record of `Instance` or `Attached` reach returns [`ReconcileError::SingleReach`] ahead of every write.
    pub fn end_attach(
        &mut self,
        _gate: &StandbyGate,
        shard: Shard,
        volume: VolumeId,
        host: Host,
        seq: u32,
    ) -> Result<AttachEnded, ReconcileError> {
        self.end(shard, volume, host, seq, None, None, Judged::Exempt)
    }

    /// [`Reconciler::end_attach`] for an entry that may bind no instance. END-BINDS: every entry an end leaves
    /// ended names the instance that its detach witness ([`Reconciler::detachable`]) and its gone mark
    /// ([`Reconciler::release_attach`]) are judged against, so the entry's attachment is detached, the entry turns
    /// gone and its host's own entry closes no later attach of it for good (ATTACH-AFTER-GONE). An entry ended
    /// with no instance would leave its host's attachment listed with no step to detach it, admitted by the owner's
    /// poll through the owner's own instance lookup alone (`VolumeRecord::bound_by_lookup`): a lookup that names
    /// no instance leaves it outside the owner's admitted set, and the poll retires the active volume.
    ///
    /// For an entry that binds no instance, the write that ends it binds the instance [`row_of`] gives `host`.
    /// Ending a bound entry preserves its instance. Only the unbound path consults `rows` and `listing`.
    ///
    /// Where the volume's record names another shard than `shard`, the step ends one entry alone: that of the
    /// shard's own candidate, as `Reconciler::entry_exits` proves it over the census of `zone`, the caller's zone.
    /// `shard` can never enroll that candidate on such a volume, so without this exit its entry would hold one of
    /// the volume's attach places for as long as the name stands, unless the named shard's record names the volume
    /// active as well: that shard can then enroll the host, and its own stuck rule can end the entry. That exit
    /// takes an entry that binds its instance alone, so an end under another shard's name binds nothing and
    /// consults neither `rows` nor `listing`.
    ///
    /// # Errors
    ///
    /// [`Reconciler::end_attach`] errors also apply, but [`ReconcileError::ForeignVolume`] under another shard's name
    /// is returned for every entry `Reconciler::entry_exits` refuses and for no other. Ending an unbound entry can
    /// return:
    /// - [`ReconcileError::Conflict`] when [`row_of`] gives `host` no instance;
    /// - [`ReconcileError::Conflict`] when `listing` holds a row that is no instance ID;
    /// - [`ReconcileError::RowUnlisted`] when [`end_refused`] is true;
    /// - [`ReconcileError::Conflict`] when an attach or ended entry of the record binds the instance.
    #[expect(clippy::too_many_arguments)]
    pub fn end_attach_bound(
        &mut self,
        _gate: &StandbyGate,
        zone: Zone,
        shard: Shard,
        volume: VolumeId,
        host: Host,
        seq: u32,
        rows: &[Peer],
        listing: &[String],
        stated: &[Peer],
        judged: Judged,
    ) -> Result<AttachEnded, ReconcileError> {
        let unbound = Some((zone, rows, listing, stated));
        self.end(shard, volume, host, seq, unbound, None, judged)
    }

    /// `end_deposed` checks the witness before ending its host's latest entry (END-RECORDED-FIRST).
    ///
    /// If [`mark_room`]
    /// rejects the volume record the end step reads for a live attach, or `listing` shows an instance that no
    /// attach or ended entry of that record binds ([`unrecorded`]), `end_deposed` returns
    /// [`ReconcileError::Conflict`] before the end write. `mark_room` checks that record with `peers` and with
    /// `listing`, the caller's listing of the witnessed volume or [`UNREAD`].
    ///
    /// The end of a live attach also requires that record to retain the enrollment of the witness's standby
    /// (`VolumeRecord::enrolled`).
    ///
    /// BIND-STATED: where the end binds `lookup` to the owner's entry and `stated` contradicts that row
    /// ([`misstated`]), `end_deposed` returns [`ReconcileError::RowMismatch`] before the end write.
    /// `end_deposed` also returns [`ReconcileError::RowMismatch`] when the volume record and `peers` account for
    /// all of `listing` but removing the rows that `stated` contradicts leaves a listed instance unaccounted for
    /// ([`fence_misstated`]).
    ///
    /// If `nameable` rejects the volume record for `witness.shard`, `end_deposed` returns
    /// [`ReconcileError::ForeignVolume`] before any write.
    ///
    /// If the witnessed host's entry binds no instance and `lookup` is an instance of another host
    /// ([`of_another`] checks the end step's volume record, `peers`, and `listing`), `end_deposed` returns
    /// [`ReconcileError::RowUnlisted`] before the end write (BIND-LISTED).
    ///
    /// `end_deposed` takes `listing` as it is handed. Where it shows neither the standby's instance nor the
    /// owner's, that it is the later of two such listings `detach_settle_us` or more apart is the caller's to
    /// hold: the zone loop's end says so of its listing, with the entry and the instance that its two listings
    /// spoke of, and is refused [`ReconcileError::Stale`] where it does not (END-SETTLED in
    /// `zone_loop::reclaim`). This function says it of the latest entry of `witness` and the instance that entry
    /// binds or takes from `lookup`, so the pair stays open here by the function's own contract: the write
    /// checks the entry and the instance and no listing of the caller's.
    pub fn end_deposed(
        &mut self,
        gate: &StandbyGate,
        witness: &Deposition,
        lookup: Option<InstanceId>,
        peers: &[Peer],
        listing: &[String],
        said: (&[Peer], &[Peer]),
    ) -> Result<(), ReconcileError> {
        let latest = witness.latest();
        let pair = latest.and_then(|entry| Some((entry.seq, entry.instance.or(lookup)?)));
        let listed = (peers, listing, pair);
        self.end_deposed_over(gate, witness, lookup, listed, said, &mut || true)
    }

    /// [`Reconciler::end_deposed`] for a caller that holds the two listings of END-SETTLED. `settled` names the
    /// end that the caller's pair of listings spoke of, by the sequence number of its entry and the instance it
    /// binds, and is `None` where `listing` is not the later of such a pair. `stands` is asked last, ahead of the
    /// end's write.
    pub(crate) fn end_deposed_over(
        &mut self,
        _gate: &StandbyGate,
        witness: &Deposition,
        lookup: Option<InstanceId>,
        (peers, listing, settled): (&[Peer], &[String], Option<(u32, InstanceId)>),
        (stated, last): (&[Peer], &[Peer]),
        stands: &mut dyn FnMut() -> bool,
    ) -> Result<(), ReconcileError> {
        let seq = witness.latest().ok_or(ReconcileError::Conflict)?.seq;
        let (shard, volume, host) = (witness.shard, witness.volume, witness.host);
        let fenced = FencedEnd {
            witness,
            lookup,
            peers,
            listing,
            settled,
            stated,
            last,
            stands,
        };
        let ended = self.end(shard, volume, host, seq, None, Some(fenced), Judged::Exempt);
        ended.map(drop)
    }

    /// The end step of [`Reconciler::end_attach`], [`Reconciler::end_attach_bound`] and
    /// [`Reconciler::end_deposed`]. `listed` is what `end_attach_bound` alone brings: the caller's zone, whose census
    /// proves the exit under another shard's name, and the rows and the listing that bind an unbound entry.
    // The attribute asks the compiler for the step in each body that calls it, so the end of an entry that binds
    // its own instance passes no instance and carries no branch for one.
    #[inline(always)]
    #[expect(clippy::too_many_arguments)]
    fn end(
        &mut self,
        shard: Shard,
        volume: VolumeId,
        host: Host,
        seq: u32,
        listed: Option<Listed<'_>>,
        fenced: Option<FencedEnd<'_>>,
        judged: Judged,
    ) -> Result<AttachEnded, ReconcileError> {
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume));
        let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        let tenure = record.value();
        shared(tenure)?;
        if tenure.attempts == 0 || tenure.active != volume {
            return Err(ReconcileError::Conflict);
        }
        let deposes = |fenced: &FencedEnd<'_>| deposes(tenure, fenced.witness);
        if !fenced.as_ref().is_none_or(deposes) {
            return Err(ReconcileError::Stale);
        }
        let read = read?;
        let held = read.value();
        if let Some(fenced) = &fenced {
            self.stands_down(tenure, held, fenced.witness)?;
        }
        // HOLD-UNDER-NAMED-SHARD: a fenced end and an end with no zone take no entry of a volume whose record
        // names another shard. The end that brings a zone, `end_attach_bound`, takes the shard's own candidate's.
        match (listed, &fenced) {
            (Some((zone, ..)), None) => self.entry_exits(zone, tenure.shard, held, host)?,
            _ => nameable(held, tenure.shard)?,
        }
        let (_, event) = held
            .latest(host)
            .filter(|&(latest, _)| latest == seq)
            .ok_or(ReconcileError::Conflict)?;
        let named = fenced.is_none() && names(tenure, host);
        match event.kind {
            EventKind::Attach => {
                if named {
                    return Err(ReconcileError::Conflict);
                }
                let paired = held.enrolled(host).is_some();
                if paired && !judged.ends_paired(tenure) {
                    return Err(ReconcileError::Conflict);
                }
                // END-BINDS: the entry ends as it stands where it binds an instance, and with `lookup` bound in
                // the same write where it binds none. Each branch writes its own successor, so the end of an
                // entry that binds its instance holds no place for the other's.
                let names_instance = |next: &VolumeRecord| {
                    let ended = next.event(seq);
                    ended.is_some_and(|ended| ended.instance.is_some())
                };
                if let Some(fenced) = fenced {
                    // The fence witness remains valid only while `held` retains the standby's enrollment.
                    let standby = fenced.witness.standby;
                    let lookup = fenced.lookup;
                    let own = event.instance.or(lookup);
                    let (rows, listing) = (fenced.peers, fenced.listing);
                    let listed = |stated| standby_listed(held, standby, own, rows, listing, stated);
                    if held.enrolled(standby).is_none() {
                        return Err(ReconcileError::Stale);
                    }
                    if !listed(fenced.stated) {
                        return Err(match listed(&[]) {
                            true => ReconcileError::RowMismatch,
                            false => ReconcileError::Stale,
                        });
                    }
                    // END-SETTLED: past the check above, a listing that does not show the standby's instance
                    // omits the owner's, and ends the attach only as the later of the caller's two, which spoke
                    // of this entry and of the instance that this write binds to it.
                    let shown = || standby_shown(held, standby, rows, listing, fenced.stated);
                    let paired = own.is_some_and(|own| fenced.settled == Some((seq, own)));
                    if !paired && !shown() {
                        return Err(ReconcileError::Stale);
                    }
                    let elsewhere = |own| {
                        // `held_elsewhere` consults `last` only when the owner's entry already binds the instance.
                        let last = event.instance.map_or(&[][..], |_| fenced.last);
                        held_elsewhere(held, fenced.peers, last, (host, seq), own)
                    };
                    let disputes =
                        |peer: &Peer| peer.host == host && Some(peer.instance) != fenced.lookup;
                    let disputed = event.instance.is_none() && fenced.peers.iter().any(disputes);
                    // A fenced write requires room in `held` for the fence's mark.
                    if own.is_some_and(elsewhere)
                        || disputed
                        || unrecorded(held, fenced.peers, fenced.listing.iter())
                        || !mark_room(held, (standby, host), own, fenced.peers, fenced.listing)
                    {
                        return Err(ReconcileError::Conflict);
                    }
                    let another = |lookup| {
                        let (rows, listing) = (fenced.peers, fenced.listing);
                        of_another(held, rows, listing, fenced.stated, host, lookup)
                    };
                    if event.instance.is_none() && lookup.is_some_and(another) {
                        return Err(ReconcileError::RowUnlisted);
                    }
                    let given = lookup.filter(|_| event.instance.is_none());
                    let disowned = given.is_some_and(|row| misstated(fenced.stated, host, row));
                    let (rows, listing) = (fenced.peers, fenced.listing);
                    if disowned || fence_misstated(held, rows, listing, fenced.stated) {
                        return Err(ReconcileError::RowMismatch);
                    }
                    let set = (tenure.owner, standby);
                    let said = (fenced.stated, fenced.last);
                    if set_barred(held, set, (host, lookup), rows, listing, said) {
                        return Err(ReconcileError::Conflict);
                    }
                    let next = deposed_end(held, seq, lookup).ok_or(ReconcileError::Conflict)?;
                    let twice = || lookup.is_some_and(|lookup| bound(held, lookup));
                    if !(fenced.stands)() {
                        return Err(ReconcileError::Stale);
                    }
                    (self.client.replace(&read, next))
                        .map_err(|refused| binding_refusal(refused, twice))?;
                } else if end_ready(held, host).is_none() {
                    let (_, rows, listing, stated) = listed.ok_or(ReconcileError::Conflict)?;
                    let lookup = row_of(rows, host).ok_or(ReconcileError::Conflict)?;
                    let next = ended_bound(held, host, lookup).ok_or(ReconcileError::Conflict)?;
                    if listing.iter().any(|id| InstanceId::new(id).is_none()) || bound(held, lookup)
                    {
                        return Err(ReconcileError::Conflict);
                    }
                    if end_refused(held, rows, listing, stated, host) {
                        return Err(ReconcileError::RowUnlisted);
                    }
                    if end_misstated(held, rows, listing, stated, host) {
                        return Err(ReconcileError::RowMismatch);
                    }
                    debug_assert!(
                        names_instance(&next),
                        "END-BINDS: an end binds its instance"
                    );
                    // The successor rule judges whether another attach or ended entry binds `lookup`, so the
                    // write that commits walks the record for it once. Behind the rule's refusal the step asks
                    // the clause of `end_binds` itself and refuses as `end_binds` does.
                    (self.client.replace(&read, next))
                        .map_err(|refused| binding_refusal(refused, || bound(held, lookup)))?;
                } else {
                    let next =
                        moved(held, seq, EventKind::Ended).ok_or(ReconcileError::Conflict)?;
                    debug_assert!(
                        names_instance(&next),
                        "END-BINDS: an end keeps its instance"
                    );
                    self.client.replace(&read, next)?;
                }
            }
            EventKind::Ended => {}
            _ => return Err(ReconcileError::Conflict),
        }
        (self.client.replace(&record, *tenure)).map_err(written_back)?;
        Ok(AttachEnded {
            volume,
            host,
            seq,
            named,
        })
    }

    pub fn confirm_ends(
        &mut self,
        _gate: &StandbyGate,
        shard: Shard,
        volume: VolumeId,
    ) -> Result<(), ReconcileError> {
        let read = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        reclaims(read.value(), volume)?;
        (self.client.replace(&read, *read.value())).map_err(written_back)?;
        Ok(())
    }

    /// DETACH-AFTER-DROP: the witness a control-plane detach of `host`'s attachment of `volume` requires, from a read
    /// of the volume record that shows the host's latest entry ended, bound to an instance, with no pair recorded
    /// for it (`detach_ready`). Another attach entry or another entry with a recorded pair blocks the witness if it
    /// binds the same instance, and so does another live or paired host whose rows of `peers`, the caller's
    /// directory lookup, name the same instance. A caller can obtain the witness before acquiring the gate; the
    /// detach call that takes the witness runs under [`StandbyGate`].
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Conflict`] when the host's latest entry is not ended, binds no
    /// instance or still has its pair recorded, or when another attach entry, another entry with a recorded pair, or
    /// another live or paired host through `peers` binds its instance.
    /// [`ReconcileError::SingleReach`] for a shard record of `Instance` or `Attached` reach, and
    /// [`ReconcileError::Conflict`] for one that names another active volume, each ahead of the volume read.
    /// [`ReconcileError::ForeignVolume`], with no witness, when the volume's record names another shard than the
    /// shard record's (HOLD-UNDER-NAMED-SHARD in [`flip`](crate::failover::flip)) and the entry is not the exit of
    /// the shard's own candidate that `Reconciler::entry_exits` proves over the census of `zone`.
    pub fn detachable(
        &mut self,
        zone: Zone,
        record: &ShardRecord,
        volume: VolumeId,
        host: Host,
        peers: &[Peer],
        last: &[Peer],
    ) -> Result<Detachable, ReconcileError> {
        let read = self.detachable_read(zone, record, volume, host, peers, last);
        read.map(|(witness, _)| witness)
    }

    /// [`Reconciler::detachable`] with the volume record that its one read returned, the record the witness was
    /// judged on. The zone loop's detach step judges its listing and the host's own entries by that record
    /// (RECORD-AFTER-LISTING in `zone_loop::reclaim`), so the step reads the record once.
    pub(crate) fn detachable_read(
        &mut self,
        zone: Zone,
        record: &ShardRecord,
        volume: VolumeId,
        host: Host,
        peers: &[Peer],
        last: &[Peer],
    ) -> Result<(Detachable, VolumeRecord), ReconcileError> {
        reclaims(record, volume)?;
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        self.entry_exits(zone, record.shard, read.value(), host)?;
        let (seq, instance) =
            detach_ready(read.value(), host, peers, last).ok_or(ReconcileError::Conflict)?;
        let witness = Detachable {
            zone,
            volume,
            host,
            seq,
            instance,
        };
        Ok((witness, read.into_value()))
    }

    /// DETACH-RELISTED: the witness a control-plane detach of `host`'s gone attachment of `volume` requires, from a
    /// read of the volume record that shows the host's latest entry gone and bound to an instance (`relist_ready`).
    /// An attach or ended entry of the record that binds the same instance blocks the witness, and so does another
    /// live or paired host whose rows of `peers`, the caller's directory lookup, name the same instance. The detach
    /// call that takes the witness runs under [`StandbyGate`].
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Conflict`] when the host's latest entry is not gone or binds no
    /// instance, or when an attach or ended entry of the record, or another live or paired host through `peers`,
    /// binds its instance.
    /// [`ReconcileError::SingleReach`] for a shard record of `Instance` or `Attached` reach, and
    /// [`ReconcileError::Conflict`] for one that names another active volume, each ahead of the volume read.
    /// [`ReconcileError::ForeignVolume`], with no witness, when the volume's record names another shard than the
    /// shard record's (HOLD-UNDER-NAMED-SHARD in [`flip`](crate::failover::flip)) and the entry is not the exit of
    /// the shard's own candidate that `Reconciler::entry_exits` proves over the census of `zone`.
    #[expect(clippy::too_many_arguments)]
    pub fn relisted(
        &mut self,
        zone: Zone,
        record: &ShardRecord,
        volume: VolumeId,
        host: Host,
        peers: &[Peer],
        stated: &[Peer],
        last: &[Peer],
    ) -> Result<Relisted, ReconcileError> {
        let read = self.relisted_read(zone, record, volume, host, peers, stated, last);
        read.map(|(witness, _)| witness)
    }

    /// [`Reconciler::relisted`] with the volume record that its one read returned, as
    /// [`Reconciler::detachable_read`] hands out its own.
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn relisted_read(
        &mut self,
        zone: Zone,
        record: &ShardRecord,
        volume: VolumeId,
        host: Host,
        peers: &[Peer],
        stated: &[Peer],
        last: &[Peer],
    ) -> Result<(Relisted, VolumeRecord), ReconcileError> {
        reclaims(record, volume)?;
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        self.entry_exits(zone, record.shard, read.value(), host)?;
        let ready = relist_ready(read.value(), host, peers, stated, last);
        let (seq, instance) = ready.ok_or(ReconcileError::Conflict)?;
        let witness = Relisted {
            volume,
            host,
            seq,
            instance,
        };
        Ok((witness, read.into_value()))
    }

    /// LEFTOVER-DETACH: `leftover` returns the witnesses for detaching `volume`'s listed attachments of `instances`.
    /// It reads the volume record once and requires it retired and naming a shard, then reads that shard's record
    /// once and requires `volume` outside the shard's active and spare slots. Each instance that an entry of the
    /// volume record binds gets one witness with the host and sequence number of the latest such entry, in the order
    /// of `instances`; `leftover` skips an instance that no entry binds. The detach call that takes a witness runs
    /// under [`StandbyGate`].
    /// If either record read returns `StoreError::Absent`, `leftover` returns [`Leftovers::Witnessed`] with an empty
    /// list. If the volume record is at least active and short of retired, `shared(&record)` succeeds, and `volume`
    /// lies outside both shard slots, `leftover` returns `Leftovers::Unretired(shard)`.
    ///
    /// # Errors
    ///
    /// `leftover` propagates store errors other than `StoreError::Absent`. It returns [`ReconcileError::Conflict`]
    /// if `held.state < VolumeState::Active`, `held.shard` is `None`, or the shared shard lists `volume` as active or
    /// spare.
    pub fn leftover(
        &mut self,
        _gate: &StandbyGate,
        volume: VolumeId,
        instances: &[InstanceId],
    ) -> Result<Leftovers, ReconcileError> {
        let read = match self.client.read::<VolumeRecord>(Key::Volume(volume)) {
            Err(StoreError::Absent) => return Ok(Leftovers::Witnessed(Vec::new())),
            read => read?,
        };
        let held = read.value();
        let shard = held.shard.ok_or(ReconcileError::Conflict)?;
        if held.state < VolumeState::Active {
            return Err(ReconcileError::Conflict);
        }
        let record = match self.client.read::<ShardRecord>(Key::Shard(shard)) {
            Err(StoreError::Absent) => return Ok(Leftovers::Witnessed(Vec::new())),
            read => *read?.value(),
        };
        if record.reach != Reach::Shared {
            return Ok(Leftovers::Witnessed(Vec::new()));
        }
        shared(&record)?;
        let spare = record.spare.is_some_and(|(spare, _)| spare == volume);
        if record.active == volume || spare {
            return Err(ReconcileError::Conflict);
        }
        if held.state < VolumeState::Retired {
            return Ok(Leftovers::Unretired(shard));
        }
        let bound = |&instance: &InstanceId| {
            let entry = held
                .events
                .iter()
                .rev()
                .find(|entry| entry.instance == Some(instance))?;
            Some(Leftover {
                shard,
                volume,
                host: entry.host,
                seq: entry.seq,
                instance,
            })
        };
        Ok(Leftovers::Witnessed(
            instances.iter().filter_map(bound).collect(),
        ))
    }

    /// FLIP-FENCE: the witness ties attachment evidence from the displaced active volume to a specific request and
    /// attempt.
    ///
    /// # Errors
    ///
    /// [`ReconcileError::ForeignVolume`] when the spare's record names another shard or none, or when the displaced
    /// volume's record names another shard (NAME-UNDER-NAMED-SHARD).
    pub fn displacement(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        target: Target,
        spare: (VolumeId, Host),
        peers: &[Peer],
        stated: &[Peer],
    ) -> Result<Displacement, ReconcileError> {
        let witnessed = self.witness(gate, shard, target, spare, peers, stated);
        let witness = witnessed.map_err(Unwitnessed::error)?;
        match witness.mark_contradicted() {
            true => Err(ReconcileError::RowMismatch),
            false => Ok(witness),
        }
    }

    /// [`Reconciler::displacement`], whose [`ReconcileError::Stale`] carries the active volume its shard read names
    /// ([`Unwitnessed::Stale`]), so the caller judges a displaced volume by that read alone.
    pub(crate) fn witness(
        &mut self,
        _gate: &StandbyGate,
        shard: Shard,
        target: Target,
        spare: (VolumeId, Host),
        peers: &[Peer],
        stated: &[Peer],
    ) -> Result<Displacement, Unwitnessed> {
        let read = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        shared(read.value())?;
        if Target::of(read.value()) != target {
            return Err(Unwitnessed::Stale {
                active: read.value().active,
            });
        }
        if read.value().spare != Some(spare) {
            return Err(ReconcileError::Conflict.into());
        }
        self.witnessed(&read, spare, (peers, stated), true)
            .map(|(witness, _)| witness)
    }

    pub(crate) fn pending_witness(
        &mut self,
        _gate: &StandbyGate,
        shard: Shard,
        (peers, stated): (&[Peer], &[Peer]),
        listed: impl Fn(VolumeId) -> bool,
    ) -> Result<Option<(Displacement, Option<HoldId>)>, Unwitnessed> {
        let read = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        shared(read.value())?;
        let Some(spare) = read.value().spare else {
            return Ok(None);
        };
        if !listed(read.value().active) {
            let held = |receipt: &Read<Receipt>| {
                receipt.value().held && receipt.value().phase == Phase::Created(spare.0)
            };
            if !self.receipt(shard)?.as_ref().is_some_and(held) {
                return Ok(None);
            }
        }
        self.witnessed(&read, spare, (peers, stated), false)
            .map(Some)
    }

    fn witnessed(
        &mut self,
        read: &Read<ShardRecord>,
        spare: (VolumeId, Host),
        (peers, stated): (&[Peer], &[Peer]),
        made: bool,
    ) -> Result<(Displacement, Option<HoldId>), Unwitnessed> {
        let (record, shard_version) = (*read.value(), read.version());
        let (shard, target) = (record.shard, Target::of(&record));
        let receipt = self.receipt(shard)?.ok_or(ReconcileError::Conflict)?;
        let receipt_version = receipt.version();
        let receipt = receipt.value();
        let created = receipt.phase == Phase::Created(spare.0);
        if created && receipt.held && made {
            return Err(ReconcileError::Held.into());
        }
        if !created || !next_generation(&record, receipt.request) {
            return Err(ReconcileError::Conflict.into());
        }
        let (request, attempt) = (receipt.request, receipt.attempt);
        let sealed = self.sealed(receipt, &record)?;
        #[cfg(test)]
        let sealed = sealed
            || (receipt.cause != Cause::Loss
                && loss::tests::planted(loss::tests::Plant::SkipsSeal));
        if !sealed {
            return Err(ReconcileError::Conflict.into());
        }
        let volume = record.active;
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        if read.value().state >= VolumeState::Retired {
            return Err(ReconcileError::Conflict.into());
        }
        let held = read.value();
        nameable(held, shard)?;
        if made {
            let made = self.client.read::<VolumeRecord>(Key::Volume(spare.0))?;
            if !unused(made.value(), spare.1) {
                return Err(ReconcileError::Conflict.into());
            }
            belongs(made.value(), shard)?;
        }
        let (looked_up, contradicted) = contradicted_rows(held, peers, stated);
        let witness = Displacement {
            shard,
            target,
            request,
            attempt,
            volume,
            spare,
            entries: bound_entries(held),
            attached: attached_hosts(held),
            looked_up,
            contradicted,
            shard_version,
            receipt_version,
            displaced_version: read.version(),
            deposed: held.deposed(target.owner).is_some(),
        };
        Ok((witness, receipt.held.then(|| HoldId::from(receipt))))
    }

    /// SHARD-BARRIER: writes the shard record, then the unheld receipt, back unchanged, each by an exact-version
    /// write at the version `witness` holds. An `Ok` return advances the shard record past that version, so every
    /// shard write conditioned on it fails its condition, and carries the witness at the two committed versions:
    /// the caller's later fence steps and its `flip_to` take that witness, since `flip_to` refuses the versions this
    /// call replaced.
    ///
    /// # Errors
    ///
    /// [`ReconcileError::Conflict`] where the shard record or the receipt moved since `witness`, at the read or at
    /// the write-back's version condition, or the receipt is absent, and the store client's other errors;
    /// [`ReconcileError::Held`] for a held receipt and [`ReconcileError::SingleReach`] for a shard record of
    /// another reach. A receipt refusal, `Held` included, follows the committed shard write-back.
    pub fn bar(
        &mut self,
        gate: &StandbyGate,
        witness: &Displacement,
    ) -> Result<Displacement, ReconcileError> {
        self.bar_marked(gate, witness, None)
    }

    /// Like [`Reconciler::bar`], but `bar_marked` fills an empty receipt fence with `mark` and keeps a mark the
    /// receipt already holds.
    ///
    /// # Errors
    ///
    /// `bar_marked` can return any error from [`Reconciler::bar`]. It returns [`ReconcileError::Conflict`] before
    /// any write if `mark` names another volume than the witness's displaced one.
    pub fn bar_marked(
        &mut self,
        _gate: &StandbyGate,
        witness: &Displacement,
        mark: Option<FenceMark>,
    ) -> Result<Displacement, ReconcileError> {
        if mark.is_some_and(|mark| mark.volume != witness.volume) {
            return Err(ReconcileError::Conflict);
        }
        if mark.is_some() && !crate::failover::loss::marks_written() {
            return Err(ReconcileError::Store(StoreError::Successor(
                SuccessorRule::State,
            )));
        }
        let read = self.client.read::<ShardRecord>(Key::Shard(witness.shard))?;
        shared(read.value())?;
        if read.version() != witness.shard_version {
            return Err(ReconcileError::Conflict);
        }
        let written = (self.client.replace(&read, *read.value())).map_err(written_back)?;
        let receipt = self.unheld(witness.shard, witness.spare.0)?;
        let receipt = receipt.ok_or(ReconcileError::Conflict)?;
        if receipt.version() != witness.receipt_version {
            return Err(ReconcileError::Conflict);
        }
        let current = receipt.value();
        let next = Receipt {
            fence: current.fence.or(mark),
            ..current.clone()
        };
        let held = (self.client.replace(&receipt, next)).map_err(written_back)?;
        let barred = Displacement {
            shard_version: written.version(),
            receipt_version: held.version(),
            ..witness.clone()
        };
        self.versions_stand(&barred)?;
        Ok(barred)
    }

    pub fn end_named(
        &mut self,
        _gate: &StandbyGate,
        barred: &Displacement,
        named: &[InstanceId],
    ) -> Result<EndsRecorded, ReconcileError> {
        let owner = barred.target.owner;
        let read = (self.client).read::<VolumeRecord>(Key::Volume(barred.volume))?;
        let held = read.value();
        if read.version() != barred.displaced_version || held.deposed(owner).is_some() {
            return Err(ReconcileError::Conflict);
        }
        let next = named_ends(held, barred, named).ok_or(ReconcileError::Conflict)?;
        let ended = (self.client.replace(&read, next)).map_err(written_back)?;
        Ok(EndsRecorded(Displacement {
            entries: bound_entries(ended.value()),
            attached: attached_hosts(ended.value()),
            displaced_version: ended.version(),
            ..barred.clone()
        }))
    }

    /// The last check ahead of a detach request: `barred_stands` reads the receipt, the shard record and the displaced
    /// volume's record, in that order, and compares each version with the version in `EndsRecorded`.
    ///
    /// # Errors
    ///
    /// `barred_stands` returns [`ReconcileError::Conflict`] on any version mismatch and propagates store read errors.
    pub fn barred_stands(
        &mut self,
        _gate: &StandbyGate,
        EndsRecorded(witness): &EndsRecorded,
    ) -> Result<(), ReconcileError> {
        self.versions_stand(witness)?;
        let displaced = (self.client).read::<VolumeRecord>(Key::Volume(witness.volume))?;
        let same = displaced.version() == witness.displaced_version;
        same.then_some(()).ok_or(ReconcileError::Conflict)
    }

    fn versions_stand(&mut self, witness: &Displacement) -> Result<(), ReconcileError> {
        let receipt = self.receipt(witness.shard)?;
        if receipt.map(|receipt| receipt.version()) != Some(witness.receipt_version) {
            return Err(ReconcileError::Conflict);
        }
        let read = self.client.read::<ShardRecord>(Key::Shard(witness.shard))?;
        if read.version() != witness.shard_version {
            return Err(ReconcileError::Conflict);
        }
        Ok(())
    }

    /// `deposition` returns the active volume's events for `host` when the shard record holds `target`, names
    /// `standby`, `host != standby`, `record.attempts > 0`, and the active volume has a pinned pair for
    /// `standby`'s live sequence and a state below `VolumeState::Retired`. `deposition` returns
    /// [`ReconcileError::Conflict`] if detaching `host`'s instance would also detach another host's attachment. If
    /// `nameable` rejects the volume record for `shard`, `deposition` returns [`ReconcileError::ForeignVolume`].
    #[expect(clippy::too_many_arguments)]
    pub fn deposition(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        target: Target,
        standby: Host,
        host: Host,
        peers: &[Peer],
        last: &[Peer],
    ) -> Result<Deposition, ReconcileError> {
        let read = self.deposition_read(gate, shard, target, standby, host, peers, last);
        read.map(|(witness, _)| witness)
    }

    /// [`Reconciler::deposition`] with the volume record that its one read returned, as
    /// [`Reconciler::detachable_read`] hands out its own.
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn deposition_read(
        &mut self,
        _gate: &StandbyGate,
        shard: Shard,
        target: Target,
        standby: Host,
        host: Host,
        peers: &[Peer],
        last: &[Peer],
    ) -> Result<(Deposition, VolumeRecord), ReconcileError> {
        let record = *self.client.read::<ShardRecord>(Key::Shard(shard))?.value();
        shared(&record)?;
        if Target::of(&record) != target {
            return Err(ReconcileError::Stale);
        }
        if record.attempts == 0 || record.standby != Some(standby) || host == standby {
            return Err(ReconcileError::Conflict);
        }
        let volume = record.active;
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        let held = read.value();
        nameable(held, shard)?;
        let enrolled = held.enrolled(standby);
        if enrolled.is_none() || held.state >= VolumeState::Retired {
            return Err(ReconcileError::Conflict);
        }
        if owner_shares_instance(held, host, peers, last) {
            return Err(ReconcileError::Conflict);
        }
        let entry = |event: &AttachmentEvent| DeposedEntry {
            seq: event.seq,
            kind: event.kind,
            instance: event.instance,
            pair: held.pinned(host, event.seq),
        };
        let own = held.events.iter().filter(|event| event.host == host);
        let witness = Deposition {
            shard,
            target,
            standby,
            volume,
            host,
            entries: own.map(entry).collect(),
            lapsed: None,
        };
        Ok((witness, read.into_value()))
    }

    /// `mark_deposed` appends a `Detach` for `witness.host()` when the `Ended` entry identified by
    /// `witness.ended()` is still that host's latest entry, its sequence has a pinned pair, and `listings` contains
    /// exactly two settled listings that omit its instance. A retry that finds `VolumeRecord::deposed` naming that
    /// entry writes nothing.
    ///
    /// ATTACH-OUTSIDE-DESIRED-STATE: each of the two listings holds only instances that an attach or ended entry
    /// of the volume record binds ([`admits`]). An entry binds the instance its own field names. A host whose
    /// newest attach, ended or gone entry is an attach or ended entry that binds none
    /// (`VolumeRecord::bound_by_lookup`) binds the instance that `peers`, the caller's instance lookup, names
    /// for it, as the owner's judges read such an entry; with no row of `peers` for the host, or with rows
    /// that name different instances, it binds none. A listed instance that no such entry binds is an
    /// attachment the record's events never recorded, and the listing is the only evidence of it: the step
    /// refuses [`ReconcileError::Conflict`] and writes no mark while a listing shows one, as the loss flip's
    /// fence alarms on a listed instance outside its witness's bindings. A gone entry binds no instance for
    /// this rule, so the mark waits for the detach of an instance that a listing shows again behind its gone
    /// entry. A row that [`InstanceId::new`] refuses may name any instance and refuses the mark as well.
    ///
    /// BIND-STATED: `mark_deposed` returns [`ReconcileError::RowMismatch`] and writes no mark when the volume
    /// record and `peers` account for all instances in either listing but removing the rows that `stated`
    /// contradicts leaves one of that listing's instances unaccounted for ([`fence_misstated`]).
    ///
    /// If `nameable` rejects the volume record for `witness.shard`, `mark_deposed` returns
    /// [`ReconcileError::ForeignVolume`] before any write.
    #[expect(clippy::too_many_arguments)]
    pub fn mark_deposed(
        &mut self,
        _gate: &StandbyGate,
        witness: &Deposition,
        peers: &[Peer],
        listings: &[Listing<'_>],
        stated: &[Peer],
        timing: Settle,
        newest: impl FnOnce() -> Result<Vec<String>, Unlisted>,
    ) -> Result<(), ReconcileError> {
        let record = self.client.read::<ShardRecord>(Key::Shard(witness.shard))?;
        if !deposes(record.value(), witness) {
            return Err(ReconcileError::Stale);
        }
        let ended = witness.ended().ok_or(ReconcileError::Conflict)?;
        let (seq, instance, host) = (ended.seq, ended.instance, witness.host);
        let read = self
            .client
            .read::<VolumeRecord>(Key::Volume(witness.volume))?;
        let held = read.value();
        self.stands_down(record.value(), held, witness)?;
        nameable(held, witness.shard)?;
        if held.deposed(host) == Some((seq, instance)) {
            return Ok(());
        }
        if held.enrolled(witness.standby).is_none() {
            return Err(ReconcileError::Stale);
        }
        let (latest, entry) = held.latest(host).ok_or(ReconcileError::Conflict)?;
        let current = latest == seq && entry.kind == EventKind::Ended;
        let paired = held.pinned(host, seq).is_some();
        if !current || !paired || entry.instance != Some(instance) {
            return Err(ReconcileError::Conflict);
        }
        let [first, second] = listings else {
            return Err(ReconcileError::Conflict);
        };
        let clean =
            (listings.iter()).all(|listing| recorded(held, peers, listing.instances, instance));
        let later = if first.at > second.at { first } else { second };
        let relisted = shows_marked(held, later.instances.iter());
        if !settled(timing, first.at, second.at) || !clean || relisted {
            return Err(ReconcileError::Conflict);
        }
        let doubted =
            |listing: &Listing<'_>| fence_misstated(held, peers, listing.instances, stated);
        if listings.iter().any(doubted) {
            return Err(ReconcileError::RowMismatch);
        }
        let both = [first.instances, second.instances];
        let next = mark_successor(held, (witness.standby, host), instance, peers, &both)
            .ok_or(ReconcileError::Conflict)?;
        let newest = listed_last(held, peers, stated, instance, newest)?;
        if standby_awaited(held, witness.standby, &newest) {
            return Err(ReconcileError::Stale);
        }
        self.client.replace(&read, next)?;
        Ok(())
    }

    pub fn settle_mark(
        &mut self,
        _gate: &StandbyGate,
        read: &Read<VolumeRecord>,
    ) -> Result<(), ReconcileError> {
        self.pass_version(read)
    }

    /// `pass_version` writes the record of `read` back unchanged. `Ok` shows that the stored version is later than the
    /// version of `read`, so every write conditioned on that version or an earlier one fails its condition.
    fn pass_version(&mut self, read: &Read<VolumeRecord>) -> Result<(), ReconcileError> {
        match (self.client.replace(read, read.value().clone())).map_err(written_back) {
            Ok(_) | Err(ReconcileError::Conflict) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Records the entry `witness` names gone by one exact-version replace, once two settled listings show its
    /// instance detached (GONE-AFTER-CLEAN-LISTINGS): the host's latest entry is still that entry, ended with no
    /// recorded pair; `listings` holds exactly two listings, in either order, at least `timing.settle` apart; the
    /// earlier listing stands at least `timing.settle` after `timing.requested` by the reading it carries
    /// ([`Listing`]); and both listings show the instance
    /// absent ([`Listing`]). A retry that finds that entry gone and bound to the witnessed instance writes nothing.
    /// The gone mark writes the volume record alone.
    ///
    /// An owner's poll retires on a listed instance of a gone entry as a late-landing attach (ATTACH-AFTER-GONE), and
    /// judges a cached listing beside a volume read that follows it. The gap from that listing's request to that
    /// volume read is the listing's deadline, its cache age up to the owner's listing period (`listing_us`), the view
    /// job's queue wait and its store latency, which the owner's periods keep below [`LISTING_HOLD_US`]. Choosing
    /// `settle` above that constant is the caller's obligation, which this step does not check; it makes the listing
    /// of any owner poll that reads the entry gone one requested after the earlier of the two clean listings.
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Conflict`] with no write when the host's latest entry is another
    /// entry, or is the witnessed entry neither ended with no pair nor gone, or binds another instance than the
    /// witness's; when another attach entry, another entry with a recorded pair, or another live or paired host
    /// through `peers` binds the instance, as for
    /// [`Reconciler::detachable`]; or when `timing.settle` is zero, the listings are not two, lie less than
    /// `timing.settle` apart, the earlier precedes `timing.requested + timing.settle`, or a listing contains the
    /// instance or holds a row that [`InstanceId::new`] refuses, since an unreadable row may name the instance.
    /// While the takeover fence waits for the host, the reconciler leaves the volume record unchanged if the listing
    /// taken after the record read shows a marked host's instance or an instance that no attach or ended entry binds.
    /// [`ReconcileError::Stale`] with no write while the takeover fence waits for the host and that listing omits the
    /// instance that the awaited standby's live entry binds ([`standby_awaited`]). `awaited` names `record`'s standby
    /// or is `None` if the caller observed that host as lost. When the write can complete the fence,
    /// `release_attach` reads the stored shard record, and a standby it names that differs from `record`'s standby
    /// is the awaited standby.
    /// [`ReconcileError::SingleReach`] for a shard record of `Instance` or `Attached` reach, and
    /// [`ReconcileError::Conflict`] if the shard record names another active volume or `awaited` names a host other
    /// than `record`'s standby, each ahead of the volume read.
    /// [`ReconcileError::ForeignVolume`] with no write, and with no success for an entry that reads gone, when the
    /// volume's record names another shard than the shard record's (HOLD-UNDER-NAMED-SHARD in
    /// [`flip`](crate::failover::flip)) and the entry is not the exit of the shard's own candidate that
    /// `Reconciler::entry_exits` proves over the census of the witness's zone.
    ///
    /// For a host that the fence waits for, `release_attach` counts a row toward a listed instance only if the
    /// row is consistent with the host's fresh report.
    #[expect(clippy::too_many_arguments)]
    pub fn release_attach(
        &mut self,
        _gate: &StandbyGate,
        record: &ShardRecord,
        awaited: Option<Host>,
        witness: &Detachable,
        listings: &[Listing<'_>],
        timing: Settle,
        peers: &[Peer],
        stated: &[Peer],
        newest: impl FnOnce() -> Result<Vec<String>, Unlisted>,
    ) -> Result<(), ReconcileError> {
        reclaims(record, witness.volume)?;
        if awaited.is_some_and(|host| record.standby != Some(host)) {
            return Err(ReconcileError::Conflict);
        }
        let read = self
            .client
            .read::<VolumeRecord>(Key::Volume(witness.volume))?;
        let held = read.value();
        self.entry_exits(witness.zone, record.shard, held, witness.host)?;
        match held.latest_entry(witness.host) {
            Some((seq, event))
                if seq == witness.seq
                    && event.instance == Some(witness.instance)
                    && event.kind == EventKind::Gone =>
            {
                return Ok(());
            }
            Some((seq, _)) if seq == witness.seq => {}
            _ => return Err(ReconcileError::Conflict),
        }
        let (seq, instance) = detach_ready(held, witness.host, peers, &[])
            .filter(|&(_, instance)| instance == witness.instance)
            .ok_or(ReconcileError::Conflict)?;
        let [first, second] = listings else {
            return Err(ReconcileError::Conflict);
        };
        let settled = settled(timing, first.at, second.at);
        let clean = listings
            .iter()
            .all(|listing| omits(listing.instances, Some(instance)));
        if !settled || !clean {
            return Err(ReconcileError::Conflict);
        }
        let next = moved(held, seq, EventKind::Gone).ok_or(ReconcileError::Conflict)?;
        let hosts = held.events.iter().map(|event| event.host);
        let open: BTreeSet<Host> = hosts
            .filter(|&other| other != witness.host && !held.fenced(other))
            .collect();
        let (owner, standby) = if open.len() < 2 {
            let current = self.client.read::<ShardRecord>(Key::Shard(record.shard))?;
            reclaims(current.value(), witness.volume)?;
            let named = current.value().standby;
            let standby = if named == record.standby {
                awaited
            } else {
                named
            };
            (current.value().owner, standby)
        } else {
            (record.owner, awaited)
        };
        let waits = fence_waits(held, owner, witness.host);
        if foreign(held, record.shard) || waits {
            let later = if first.at > second.at { first } else { second };
            if !clear(held, peers, later.instances, instance) {
                return Err(ReconcileError::Conflict);
            }
            let doubted =
                |listing: &Listing<'_>| fence_misstated(held, peers, listing.instances, stated);
            if listings.iter().any(doubted) {
                return Err(ReconcileError::RowMismatch);
            }
            let newest = listed_last(held, peers, stated, instance, newest)?;
            let unlisted = |standby: Host| standby_awaited(held, standby, &newest);
            if waits && standby.is_some_and(unlisted) {
                return Err(ReconcileError::Stale);
            }
        }
        self.client.replace(&read, next)?;
        Ok(())
    }

    /// HOLD-UNDER-NAMED-SHARD for a step of `shard` on `host`'s attach entry of `held`, the record of the shard's
    /// active volume as the step read it. A record that names `shard` or no shard passes, with no read. A record
    /// that names another shard passes for one entry alone, the exit of the shard's own candidate, which three
    /// tests prove:
    ///
    /// - `held` holds no pair of the host, on its latest entry or on an earlier one, and the host's latest entry
    ///   binds an instance. A standby's attach that holds its enrolled pair, and an owner's once the owner
    ///   enrolled, are refused here, whatever the two reads below return: the write of a step that changes the
    ///   entry, the end of a live entry and the gone mark, stands on the version of `held`, and these reads stand
    ///   on none. The end of an entry that reads ended writes the shard record back alone, and the two witnesses
    ///   of a detach are reads, so no write holds a test of theirs. A pair that an earlier entry of the host still
    ///   pins is refused as
    ///   well: the detach of the later entry's instance would leave that pair recorded. An entry that binds no
    ///   instance has no exit: its end would bind the instance of the directory's row for the host, and the exit
    ///   holds no evidence of its own for that row. An owner's or a standby's attach that binds its instance and
    ///   holds no pair passes this test and is refused by the two below.
    /// - The census of `zone`, read here, lists `shard`'s slot on `host`, and lists the slot of the shard `held`
    ///   names on another host or not at all ([`exit_slot`]). An attach entry names a host and no shard, so the
    ///   census is what shows the entry as the attach this shard's enrollment recorded, and shows, as of this
    ///   read, that the named shard reserved the host for none of its own.
    /// - The record of the shard `held` names, read here as well, names `host` neither owner, standby nor holder
    ///   of its spare ([`exit_unnamed`]).
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::ForeignVolume`] for every other entry of such a record: one
    /// of a host that holds a pair, an entry that binds no instance, a host with no entry, under an absent census,
    /// a slot of `shard` on another host or none, or the named shard's slot on `host`, and under a record of the
    /// named shard that is absent or names `host` in a role.
    fn entry_exits(
        &mut self,
        zone: Zone,
        shard: Shard,
        held: &VolumeRecord,
        host: Host,
    ) -> Result<(), ReconcileError> {
        let Some(named) = held.shard.filter(|&named| named != shard) else {
            return Ok(());
        };
        if exit_entry(held, host).is_none() {
            return Err(ReconcileError::ForeignVolume);
        }
        let census = match self.client.read_census(Key::Standbys(zone), &self.census) {
            Err(StoreError::Absent) => return Err(ReconcileError::ForeignVolume),
            census => census?,
        };
        let own = exit_slot(census.value(), shard, named, host);
        self.census = Some(census.into_value());
        if !own {
            return Err(ReconcileError::ForeignVolume);
        }
        match self.client.read::<ShardRecord>(Key::Shard(named)) {
            Ok(other) if exit_unnamed(other.value(), host) => Ok(()),
            Ok(_) | Err(StoreError::Absent) => Err(ReconcileError::ForeignVolume),
            Err(error) => Err(error.into()),
        }
    }

    /// Reserves the census slot of `shard` in `zone` for designating `candidate`'s writer at `target`, the
    /// `(g, owner, E)` the caller judged the candidate for, under `population`'s cap (POPULATION-CAP,
    /// ONE-HOST-PER-SLOT, FEASIBLE-SLOT), with `lost` the caller's evidence that a host is gone. It reads the census,
    /// then the shard record, which must hold `target`, then the record of its active volume for the candidate's
    /// [`Attach`], so the entry it writes names the judged `(g, owner, E)` and never an earlier one than the entry it
    /// read; it creates the census when the AZ has none, and writes the reservation by an
    /// exact-version write. A census that already lists the slot for this host takes no write, so a retry after an
    /// unknown outcome or a restart converges. The caller supplies a report it accepted and bounds its age, and
    /// `bounds` carries the owner's `N_reg` for the attach rule [`Attach::reserving`] shares with
    /// [`Reconciler::record_standby`]. [`Population::admit`] counts `host` as lost when `lost(host)` returns true or
    /// when either [`standby_ended`] or `own_entry_closed` holds for `host`. `known` gives the generation and active
    /// volume of each other shard's record the caller read, and `None` for a shard whose record it did not read.
    /// HEADROOM (`Census::pending`) credits a census entry of another shard on the candidate's host only when
    /// `known` returns that shard's active volume at the entry's generation or a later one and `candidate` lists the
    /// shard as a standby on that volume, so an entry of a shard the caller did not read counts against the
    /// attachment headroom of a candidate whose attach reads [`Attach::Open`].
    ///
    /// # Errors
    ///
    /// The store client's errors, a lost version condition included, after which the caller retries on a fresh read;
    /// [`ReconcileError::Stale`] before any write when the shard record holds another `(g, owner, E)` than `target`;
    /// [`ReconcileError::Conflict`] before any write when the active volume's record shows a creation other than
    /// provisioning, a lineage, a modification, a layout below the floor or a state other than fresh or active, or
    /// names another shard than `shard` (HOLD-UNDER-NAMED-SHARD in [`flip`](crate::failover::flip)), which
    /// no designation accepts; [`ReconcileError::Population`] when [`Population::admit`] refuses. The refusal judges
    /// the volume record this call reads: a name that lands behind a written reservation releases nothing by itself.
    /// The entry stays, with its place under the population cap, while the shard record holds the entry's
    /// `(g, owner, E)` or names a standby, under which
    /// [`Census::released`](crate::failover::standbys::Census::released) keeps it. Behind a move of that target
    /// [`Self::release`] drops an entry whose host holds no live attach of the active volume. For a shard the
    /// directory lists, the zone loop plans that step only for a host that the moved record names owner, that
    /// reads lost or whose own entry of the volume is closed (`Zone::releasing` in `zone_loop::plan`): the entry
    /// of another live host that never attached stays behind the move as well. For a shard the directory omits,
    /// the loop plans the step with no such test (`Zone::release_outside`), so there that entry is dropped once
    /// the record's target moved and names no standby. The zone loop's plan gives the entry no in-flight unit
    /// meanwhile.
    #[expect(clippy::too_many_arguments)]
    pub fn reserve(
        &mut self,
        _gate: &StandbyGate,
        population: &Population,
        bounds: &Bounds,
        zone: Zone,
        shard: Shard,
        target: Target,
        candidate: &HostReport,
        known: impl Fn(Shard) -> Option<ActiveVolume>,
        lost: impl Fn(&ShardRecord, &VolumeRecord, Host) -> bool,
    ) -> Result<Slot, ReconcileError> {
        let key = Key::Standbys(zone);
        let held = match self.client.read_census(key, &self.census) {
            Err(StoreError::Absent) => None,
            held => Some(held?),
        };
        let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        shared(record.value())?;
        if Target::of(record.value()) != target {
            return Err(ReconcileError::Stale);
        }
        let volume = self
            .client
            .read::<VolumeRecord>(Key::Volume(record.value().active))?;
        let held_volume = volume.value();
        // FEASIBLE-SLOT: `serving` refuses a record that names another shard, so no designation accepts it.
        if !reservable(held_volume) || foreign(held_volume, shard) {
            return Err(ReconcileError::Conflict);
        }
        let host = candidate.writer.host;
        let mut own = held_volume
            .events
            .iter()
            .rev()
            .filter(|event| event.host == host);
        let entry = (host, own.find_map(|event| event.instance));
        let attach = Attach::reserving(held_volume, record.value(), entry, bounds);
        let empty = Census::empty(zone);
        let census = held.as_ref().map_or(&empty, |r| r.value());
        let lost = |host| {
            lost(record.value(), held_volume, host)
                || standby_ended(record.value(), held_volume, host)
                || own_entry_closed(held_volume, host)
        };
        let admitted = population.admit(census, record.value(), candidate, attach, known, lost);
        let listed = match (admitted, held) {
            (Err(refusal), held) => {
                self.census = held.map(Read::into_value).or(self.census.take());
                return Err(ReconcileError::Population(refusal));
            }
            (Ok(Some(next)), Some(held)) => self.client.replace(&held, next)?,
            (Ok(Some(next)), None) => self.client.create(key, next)?,
            // Invariant: `admit` writes nothing only for a census that lists the slot, which an absent one cannot.
            (Ok(None), held) => held.expect("an absent census lists no slot"),
        };
        // Invariant: `listed` is the census `admit` found or wrote listing the slot for the candidate.
        let slot = Slot::held(&listed, shard, candidate.writer.host);
        self.census = Some(listed.into_value());
        Ok(slot.expect("the census lists the reserved slot"))
    }

    /// Drops the census entry of `shard` in `zone` once the shard record, read after the census, names no standby
    /// and holds another `(g, owner, E)` than the entry's, and the entry's host is the owner, is shown lost by
    /// `lost`, the caller's evidence that a host is gone or that its attach failed for good, or holds no live attach
    /// in the record of the active volume read after the shard record (CENSUS-COVERS), and returns whether the census
    /// lists the shard afterwards. While [`exit_awaits`] returns `true` for the entry's host, `release` keeps the
    /// entry for every `lost`.
    /// The entry is eligible for release only while it matches `held`, the entry the caller evaluated. A census that
    /// lists another entry for the shard keeps it, and the call returns after its census read.
    ///
    /// # Errors
    ///
    /// The store client's errors, a lost version condition included, after which the caller retries.
    /// A shard record of `Instance` or `Attached` reach returns [`ReconcileError::SingleReach`] ahead of every write.
    pub fn release(
        &mut self,
        _gate: &StandbyGate,
        zone: Zone,
        shard: Shard,
        held: Entry,
        lost: impl Fn(&ShardRecord, &VolumeRecord, Host) -> bool,
        relisted: impl Fn(&ShardRecord, &VolumeRecord, Host) -> bool,
    ) -> Result<bool, ReconcileError> {
        let census = match self.client.read_census(Key::Standbys(zone), &self.census) {
            Err(StoreError::Absent) => return Ok(false),
            census => census?,
        };
        let listed = census.value().slot(shard);
        if listed != Some(held) {
            self.census = Some(census.into_value());
            return Ok(listed.is_some());
        }
        let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        shared(record.value())?;
        let volume = self
            .client
            .read::<VolumeRecord>(Key::Volume(record.value().active))?;
        let exits = foreign(volume.value(), shard)
            && relisted(record.value(), volume.value(), held.host)
            && match self.entry_exits(zone, shard, volume.value(), held.host) {
                Ok(()) => true,
                Err(ReconcileError::ForeignVolume) => false,
                Err(error) => return Err(error),
            };
        let live = |host| {
            exit_awaits(volume.value(), shard, host)
                || (exits && host == held.host)
                || (!lost(record.value(), volume.value(), host)
                    && volume.value().live(host).is_some())
        };
        let (kept, listed) = match census.value().released(record.value(), live) {
            Some(next) => (self.client.replace(&census, next)?, false),
            None => {
                let listed = census.value().slot(shard).is_some();
                (census, listed)
            }
        };
        self.census = Some(kept.into_value());
        Ok(listed)
    }

    /// Names `slot`'s host the standby of `slot`'s shard at `slot`'s `(g, owner, E)` on its active volume `volume`,
    /// by the exact-version designation write (`Client::designate`) over a shard record read after the volume
    /// record, and only while the census, read after the shard record, still lists the slot for this host
    /// (ONE-HOST-PER-SLOT). The shard record must pass STANDBY-TENURE and the volume record `serving` and enroll a
    /// pair for the host's live attach. A shard record that already names the host on `volume` returns as it is, so
    /// a retry after an unknown outcome writes nothing; one that names another standby is replaced, which fails the
    /// condition of that standby's takeover CAS over the earlier version. The retry also requires the enrolled pair,
    /// so `designate` returns [`ReconcileError::Conflict`] when the named host's attach has ended.
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Stale`] when the shard record holds another `(g, owner, E)`
    /// than the slot's; [`ReconcileError::Conflict`] when the census lists the slot for another host or target or
    /// not at all, the shard record fails STANDBY-TENURE, the volume record fails `serving`, or it enrolls no pair
    /// for the host's live attach, an attach not recorded or not enrolled included.
    pub fn designate(
        &mut self,
        gate: &StandbyGate,
        slot: &Slot,
        volume: VolumeId,
    ) -> Result<Read<ShardRecord>, ReconcileError> {
        self.designate_over(gate, slot, volume, None)
    }

    pub(crate) fn designate_over(
        &mut self,
        _gate: &StandbyGate,
        slot: &Slot,
        volume: VolumeId,
        surveyed: Option<SurveyedReceipt>,
    ) -> Result<Read<ShardRecord>, ReconcileError> {
        let (host, target) = (slot.host(), slot.target());
        let held = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        let read = self.client.read::<ShardRecord>(Key::Shard(slot.shard()))?;
        self.receipt_stands(slot.shard(), surveyed)?;
        let tenure = read.value();
        shared(tenure)?;
        if Target::of(tenure) != target {
            return Err(ReconcileError::Stale);
        }
        let key = Key::Standbys(slot.zone());
        let census = self.client.read_census(key, &self.census)?;
        let listed = census.value().slot(slot.shard());
        self.census = Some(census.into_value());
        if listed != Some(Entry { target, host }) {
            return Err(ReconcileError::Conflict);
        }
        let held = held.value();
        if !standby_tenure(tenure, volume, host)
            || held.enrolled(host).is_none()
            || !designable(held, tenure, host)
            || !serving(&mut self.client, held, tenure)?
        {
            return Err(ReconcileError::Conflict);
        }
        if tenure.standby == Some(host) && tenure.active == volume {
            return Ok(read);
        }
        Ok(self.client.designate(&read, target, host)?)
    }

    /// The replacement receipt of `shard` for the decision [`decide`] returns over the shard record this step reads,
    /// `evidence` and `others` (CORRELATED-HOLD, IDEMPOTENT-PROVISIONING in `failover::loss`), read and written by
    /// conditional create or exact-version write. A `Provision` or `Hold` of a replacement the receipt does not hold
    /// starts its receipt at attempt 1 of `layout`, held for a `Hold`; a `Hold` of the receipt's replacement latches
    /// an unreleased receipt that is not held, keeping a recorded volume, whatever layout the caller passes; and a held
    /// receipt stays held under any later decision for its replacement until [`Reconciler::release_hold`]. `Retain`
    /// writes nothing and returns `None`. A receipt started over one whose recorded volume the shard record names
    /// follows an exact-version write of that unchanged shard record over this step's read (SUPERSESSION-FENCE).
    /// When that write loses its version condition the step reads the shard record and the receipt again and decides
    /// over the fresh reads.
    ///
    /// # Errors
    ///
    /// [`ReconcileError::Exhausted`] for a loss at the last generation a replacement can activate, with no write;
    /// [`ReconcileError::Layout`] before any receipt write for a layout [`Layout::check_created`] refuses, when the
    /// step starts a receipt; [`ReconcileError::Conflict`] when a receipt of this replacement that this step does not latch
    /// records another layout, and before starting a receipt over one that records a volume the shard record names in
    /// no role and whose record is not yet retired, so the caller retires that volume first; the store client's
    /// errors; [`ReconcileError::Retry`] with no receipt write after `REPLACEMENT_ROUNDS` rounds in each of which
    /// the shard record moved after the step read it. Returns [`ReconcileError::Conflict`] for an earlier issued
    /// receipt until
    /// [`Reconciler::create_replacement`] records the volume created with that receipt's token.
    pub fn replacement(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        evidence: (VolumeId, Health),
        others: usize,
        layout: Layout,
    ) -> Result<Option<Read<Receipt>>, ReconcileError> {
        self.start(gate, shard, layout, |_, record| {
            let (request, hold) = match decide(record, evidence, others) {
                Decision::Provision(request) => (request, false),
                Decision::Hold(Some(request)) => (request, true),
                Decision::Hold(None) => return Err(ReconcileError::Exhausted),
                Decision::Retain => return Ok(None),
            };
            Ok(Some((request, hold, Cause::Loss, None)))
        })
    }

    /// The caller judges `target`'s owner lost; `unfenced_exit` records that judgment as
    /// [`Cause::OwnerLostUnfenced`] in the replacement receipt. `unfenced_exit` writes only when the shard record
    /// holds `target`, [`replaced`] admits the shard record, the active volume's record and the receipt, coverage
    /// page 0 reads [`PageZero::Unfenced`] and [`loss::unfenced`] returns a request. The receipt starts held when
    /// `hold` is true or its run is above 1.
    ///
    /// # Errors
    ///
    /// [`ReconcileError::Stale`] when the shard record holds another `(g, owner, E)` than `target`.
    /// [`loss::unfenced`] returning `Decision::Hold(None)` yields [`ReconcileError::Exhausted`].
    pub fn unfenced_exit(
        &mut self,
        gate: &StandbyGate,
        _release: &OperatorRelease,
        (shard, target): (Shard, Target),
        hold: bool,
        layout: Layout,
    ) -> Result<Option<Read<Receipt>>, ReconcileError> {
        if !loss::causes_written() {
            return Err(StoreError::Successor(SuccessorRule::State).into());
        }
        self.start(gate, shard, layout, |this, record| {
            if Target::of(record) != target {
                return Err(ReconcileError::Stale);
            }
            let read = this.receipt(shard)?;
            let active = this
                .client
                .read::<VolumeRecord>(Key::Volume(record.active))?;
            let prior = read.as_ref().map(Read::value);
            if !replaced(record, active.value(), prior) {
                return Ok(None);
            }
            if this.page_zero(shard, record, false)? != PageZero::Unfenced {
                return Ok(None);
            }
            let run = prior.map_or(0, |prior| prior.cause.run()).checked_add(1);
            let run = run.ok_or(ReconcileError::Conflict)?;
            let cause = Cause::OwnerLostUnfenced {
                owner: record.owner,
                attempts: record.attempts,
                run,
            };
            let (request, hold) = match loss::unfenced(record, HostEvidence::Lost, hold || run > 1)
            {
                Decision::Provision(request) => (request, false),
                Decision::Hold(held) => (held.ok_or(ReconcileError::Exhausted)?, true),
                Decision::Retain => return Ok(None),
            };
            Ok(Some((request, hold, cause, Some(read))))
        })
    }

    /// `start` runs the rounds of [`Reconciler::replacement`] with the request, hold and cause that `judge`
    /// returns for each round's shard read. When `judge` returns `Ok(None)`, `start` returns `Ok(None)` and leaves
    /// the store unchanged.
    fn start(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        layout: Layout,
        judge: impl Fn(&mut Self, &ShardRecord) -> Result<Option<Starting>, ReconcileError>,
    ) -> Result<Option<Read<Receipt>>, ReconcileError> {
        for _ in 0..REPLACEMENT_ROUNDS {
            let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
            shared(record.value())?;
            let Some((request, hold, cause, read)) = judge(self, record.value())? else {
                return Ok(None);
            };
            let read = match read {
                Some(read) => read,
                None => self.receipt(shard)?,
            };
            let next = match &read {
                Some(read) if read.value().request == request => {
                    let current = read.value();
                    let latch = hold && !current.released && !current.held;
                    let latch = latch
                        && current.cause == cause
                        && self.holdable(current, cause == Cause::Loss)?;
                    if !latch {
                        if current.layout != layout {
                            return Err(ReconcileError::Conflict);
                        }
                        self.bar_created(gate, current, &mut false)?;
                        return Ok(Some(read.clone()));
                    }
                    Receipt {
                        held: true,
                        ..current.clone()
                    }
                }
                _ => {
                    layout.check_created().map_err(ReconcileError::Layout)?;
                    if let Some(prior) = &read {
                        match self.prior(record.value(), prior.value())? {
                            Prior::Unresolved => return Err(ReconcileError::Conflict),
                            Prior::Named => {
                                match self.client.replace(&record, *record.value()) {
                                    Err(StoreError::Refused(Refusal::Condition)) => continue,
                                    fenced => fenced?,
                                };
                            }
                            Prior::Settled => {}
                        }
                    }
                    Receipt {
                        request,
                        layout,
                        attempt: 1,
                        phase: Phase::Open,
                        held: hold,
                        released: false,
                        fence: None,
                        cause,
                        judged: None,
                    }
                }
            };
            let written = match read {
                Some(read) => self.client.replace(&read, next)?,
                None => self.client.create(Key::Replacement(shard), next)?,
            };
            self.bar_created(gate, written.value(), &mut false)?;
            return Ok(Some(written));
        }
        Err(ReconcileError::Retry)
    }

    /// The operator releases the held receipt of `request`, preserving its phase and clearing its hold. The receipt is
    /// marked released, and later holds of `request` leave it unchanged. A receipt that is not held returns unchanged.
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Stale`] when the receipt names another replacement.
    pub fn release_hold(
        &mut self,
        _release: &OperatorRelease,
        request: impl Into<HoldId>,
    ) -> Result<Read<Receipt>, ReconcileError> {
        let hold: HoldId = request.into();
        let request = hold.request;
        let read = self
            .client
            .read::<Receipt>(Key::Replacement(request.shard))?;
        let current = read.value();
        if !identifies(&hold, current) {
            return Err(ReconcileError::Stale);
        }
        if !current.held {
            return Ok(read);
        }
        let next = Receipt {
            held: false,
            released: true,
            ..current.clone()
        };
        Ok(self.client.replace(&read, next)?)
    }

    /// `latch` records a correlated hold on the receipt for `request` using an exact-version write, then writes the
    /// shard record back unchanged by an exact-version write of a read taken behind the hold (HOLD-BARRIER). A
    /// receipt already held keeps its version, and `latch` repeats HOLD-BARRIER for it. A receipt the operator
    /// released retains its version. The caller must have observed the
    /// shard's active volume lost alongside another impaired or lost volume in the same AZ (CORRELATED-HOLD).
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Stale`] when the receipt names another replacement.
    /// `latch` returns [`ReconcileError::Stale`] for a receipt that states another [`Cause`] than `request`
    /// names, and [`ReconcileError::Conflict`] for a receipt of the exit whose page 0 reads [`PageZero::Unjudged`].
    pub fn latch(
        &mut self,
        gate: &StandbyGate,
        request: impl Into<HoldId>,
    ) -> Result<Read<Receipt>, ReconcileError> {
        self.latch_over(gate, request, true)
    }

    pub(crate) fn latch_over(
        &mut self,
        gate: &StandbyGate,
        request: impl Into<HoldId>,
        lost: bool,
    ) -> Result<Read<Receipt>, ReconcileError> {
        let hold: HoldId = request.into();
        let request = hold.request;
        let read = self
            .client
            .read::<Receipt>(Key::Replacement(request.shard))?;
        let current = read.value();
        if !identifies(&hold, current) {
            return Err(ReconcileError::Stale);
        }
        if current.released {
            return Ok(read);
        }
        let latched = match current.held {
            true => read,
            false if current.judged.is_some() => return Err(ReconcileError::SingleReach),
            false => {
                if !self.holdable(current, lost)? {
                    return Ok(read);
                }
                let next = Receipt {
                    held: true,
                    ..current.clone()
                };
                self.client.replace(&read, next)?
            }
        };
        self.bar_hold(gate, latched.value(), &mut false)?;
        Ok(latched)
    }

    fn holdable(&mut self, current: &Receipt, lost: bool) -> Result<bool, ReconcileError> {
        if current.cause == Cause::Loss {
            return Ok(true);
        }
        let shard = current.request.shard;
        let tenure = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        if !current.cause.names(tenure.value()) {
            return Ok(lost);
        }
        match self.page_zero(shard, tenure.value(), true)? {
            PageZero::Unfenced => Ok(true),
            PageZero::Fenced => Ok(lost),
            PageZero::Sealed => Ok(false),
            PageZero::Unjudged => Err(ReconcileError::Conflict),
        }
    }

    /// `page_zero` reads coverage page 0 of `shard` and returns [`PageZero::judge`] of it against `tenure`. With
    /// `bar` set, it replaces a page that reads unfenced with the value it read, by an exact-version write that
    /// raises the page's version (PAGE-BARRIER).
    fn page_zero(
        &mut self,
        shard: Shard,
        tenure: &ShardRecord,
        bar: bool,
    ) -> Result<PageZero, ReconcileError> {
        self.page_noted(shard, tenure, bar, &mut Noted::default())
    }

    fn page_noted(
        &mut self,
        shard: Shard,
        tenure: &ShardRecord,
        bar: bool,
        noted: &mut Noted,
    ) -> Result<PageZero, ReconcileError> {
        let page = self.client.read::<CoveragePage>(Key::Page(shard, 0))?;
        noted.page = Some(Touched::read(page.version()));
        let reading = PageZero::judge(page.value(), tenure);
        if bar && reading == PageZero::Unfenced {
            let written = self.client.replace(&page, page.value().clone());
            noted.page = Some(Touched::wrote(&page, &written));
            written?;
        }
        Ok(reading)
    }

    /// `sealed` returns `true` for a volume-loss receipt. For a receipt of the exit it returns whether the cause
    /// names `record`'s owner and page 0 reads [`PageZero::Sealed`].
    fn sealed(&mut self, receipt: &Receipt, record: &ShardRecord) -> Result<bool, ReconcileError> {
        if receipt.cause == Cause::Loss {
            return Ok(true);
        }
        let read = self.page_zero(record.shard, record, false)?;
        Ok(receipt.cause.names(record) && read == PageZero::Sealed)
    }

    /// HOLD-BARRIER: `Some` identifies the barrier version: the version the write-back committed, or `left` where
    /// the read found that version. `None` means a competing commit refused the write-back, or the read names
    /// another active volume than `displaced`.
    pub(crate) fn hold_barrier(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        displaced: VolumeId,
        left: Option<Version>,
    ) -> Result<Option<Version>, ReconcileError> {
        let read = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        shared(read.value())?;
        if read.value().active != displaced {
            return Ok(None);
        }
        if left == Some(read.version()) {
            return Ok(left);
        }
        self.write_back(gate, &read)
    }

    fn bar_created(
        &mut self,
        gate: &StandbyGate,
        receipt: &Receipt,
        wrote: &mut bool,
    ) -> Result<(), ReconcileError> {
        if receipt.held && !receipt.released && matches!(receipt.phase, Phase::Created(_)) {
            self.bar_hold(gate, receipt, wrote)?;
        }
        Ok(())
    }

    fn bar_hold(
        &mut self,
        gate: &StandbyGate,
        held: &Receipt,
        wrote: &mut bool,
    ) -> Result<(), ReconcileError> {
        let request = held.request;
        for _ in 0..HOLD_ROUNDS {
            let read = self.client.read::<ShardRecord>(Key::Shard(request.shard))?;
            if read.value().generation >= request.generation {
                return Err(ReconcileError::HoldLost);
            }
            drives(held, read.value())?;
            *wrote = true;
            if self.write_back(gate, &read)?.is_some() {
                return Ok(());
            }
        }
        Err(ReconcileError::Retry)
    }

    fn write_back(
        &mut self,
        _gate: &StandbyGate,
        read: &Read<ShardRecord>,
    ) -> Result<Option<Version>, ReconcileError> {
        match self.client.replace(read, *read.value()) {
            Ok(written) => Ok(Some(written.version())),
            Err(StoreError::Refused(Refusal::Condition)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Creates the replacement named by `shard`'s receipt and records its volume:
    ///
    /// 1. A held receipt returns `Held`. While `others` other volumes of the AZ are impaired or lost, the step latches
    ///    an unreleased receipt held and returns `Held`.
    /// 2. A [`Phase::Created`] receipt returns its recorded volume, which covers a reconciler that resumes after
    ///    `record_attach`. A created receipt whose generation the shard record already holds returns `Stale`.
    /// 3. The receipt's layout must meet the floor. An open receipt must name the generation after the shard
    ///    record's, and the step commits [`Phase::Issued`] over it by an exact-version write. An issued receipt keeps
    ///    its token.
    /// 4. The step asks `provider` for the token's volume. For an issued receipt whose layout
    ///    [`Provider::admits`] refuses it calls [`Provider::settle`] (SETTLE-AFTER-REFUSAL in `failover::loss`);
    ///    for every other receipt it calls [`Provider::create`] under the receipt's token and layout. It creates
    ///    the returned volume's provisioned
    ///    record as [`Reconciler::provision`] does, naming the shard the receipt names (SHARD-FROM-RECORDS), and
    ///    records the volume in the receipt by an exact-version write.
    /// 5. The step reads the shard record again. An issued receipt whose generation the shard record holds, before
    ///    step 3 or by this read, returns `Stale` after step 4, with its volume recorded for the caller to retire.
    ///    The second read covers a flip that commits while the provider call is in flight.
    /// 6. Check the layout of the volume record from step 2 or step 4 against the volume's capacity and tagged
    ///    layout, which [`Provider::read_volume`] supplies.
    ///
    /// A `Failed` create opens the next attempt, held while `others` other volumes of the AZ are impaired or lost and
    /// the receipt is unreleased. A [`Provider::settle`] that returns `Ok(None)` opens the next attempt the same
    /// way, and the step returns [`ReconcileError::Create`] with `Failed`.
    ///
    /// # Errors
    ///
    /// [`ReconcileError::Held`] for a held receipt, or one this step latched, before any provider call;
    /// [`ReconcileError::Layout`] before any write or provider call for a layout below the floor, and before the
    /// issue write for an open receipt's layout that [`Layout::check_created`] refuses; an issued receipt keeps its
    /// token under the floor check alone, since its create may have reached the provider. If
    /// [`Provider::admits`] refuses an open receipt's layout, the step returns [`ReconcileError::Layout`] before
    /// the issue write. If step 6's check refuses the layout, `create_replacement` returns
    /// [`ReconcileError::Layout`] with the volume recorded in the receipt;
    /// [`ReconcileError::Unlisted`] if step 6's [`Provider::read_volume`] fails, with the volume recorded in the receipt;
    /// [`ReconcileError::Stale`] for a created receipt whose generation the shard record already holds;
    /// [`ReconcileError::Stale`] for an open receipt past its generation before any write or provider call, and for an
    /// issued receipt past its generation after step 4, by either shard read; [`ReconcileError::Create`]
    /// with `Unknown`, after which a retry repeats the token, and with `Failed` after the exact-version write that
    /// raised the attempt; [`ReconcileError::Settle`] with the error of [`Provider::settle`], after which the
    /// receipt holds the issue this step read; [`ReconcileError::Conflict`] for an attempt at `u32::MAX`; the
    /// store client's errors, a
    /// lost version condition on the issue write included; and [`Reconciler::provision`]'s, where a stored record
    /// that differs from the step's by a missing shard alone is no conflict: the step names the receipt's shard on
    /// it. After its `Conflict` the
    /// step reads the receipt again: one that still holds the issue this step read refuses `Conflict`, so a volume
    /// record of another value under the returned name refuses `Conflict` on every repeat; one that records the
    /// returned volume, as after another reconciler finished the same create and its caller ran `record_attach`,
    /// returns that volume record; and one that moved otherwise refuses [`ReconcileError::Stale`].
    pub fn create_replacement(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        others: usize,
        provider: &mut impl Provider,
    ) -> Result<Read<VolumeRecord>, ReconcileError> {
        let record = self.create_at(gate, shard, (others, false), None, provider, &mut false)?;
        let volume = record.value();
        let listed = (provider.read_volume(volume.volume)).map_err(|_| ReconcileError::Unlisted)?;
        (volume.layout.check_listed(listed.units, listed.layout))
            .map_err(ReconcileError::Layout)?;
        Ok(record)
    }

    /// Creates the replacement for the `request` and `attempt` the caller admitted. `create_attempt` sends only the
    /// admitted token: it returns [`ReconcileError::Stale`] before any write or provider call when the stored
    /// receipt names another request or attempt. For every receipt phase, `create_attempt` returns
    /// [`ReconcileError::Stale`] before any provider call if the shard record's generation differs from the
    /// request's predecessor generation. When the shard record already holds the issued receipt's generation, the
    /// receipt retains its token for settlement by [`Reconciler::create_replacement`]. When the shard record reaches
    /// that generation while the provider call is in flight, `create_attempt` records the returned volume in the
    /// receipt and returns [`ReconcileError::Stale`], as step 5 of [`Reconciler::create_replacement`] states.
    /// `create_attempt` returns the volume record from step 2 or step 4 whether or not [`Provider::admits`]
    /// admits its layout, and the zone loop judges the volume by its row of the zone listing (LAYOUT-LISTED).
    /// The second value is `true` exactly when `create_attempt` attempts a store write.
    ///
    /// # Errors
    ///
    /// [`ReconcileError::Stale`] for a stored receipt of another request or attempt, and for a shard record whose
    /// generation differs from the request's predecessor generation, before the provider call or by the read after
    /// it; otherwise, errors from steps 1 to 5 of
    /// [`Reconciler::create_replacement`].
    pub fn create_attempt(
        &mut self,
        gate: &StandbyGate,
        (request, attempt): (Request, u32),
        others: usize,
        provider: &mut impl Provider,
    ) -> (Result<Read<VolumeRecord>, ReconcileError>, bool) {
        let mut wrote = false;
        let admitted = Some((request, attempt, None));
        let beside = (others, false);
        let created = self.create_at(gate, request.shard, beside, admitted, provider, &mut wrote);
        (created, wrote)
    }

    pub(crate) fn create_planned(
        &mut self,
        gate: &StandbyGate,
        planned: &Receipt,
        beside: (usize, bool),
        provider: &mut impl Provider,
    ) -> (Result<Read<VolumeRecord>, ReconcileError>, bool) {
        let mut wrote = false;
        let (request, attempt) = (planned.request, planned.attempt);
        let admitted = Some((request, attempt, Some(planned.cause)));
        let created = self.create_at(gate, request.shard, beside, admitted, provider, &mut wrote);
        (created, wrote)
    }

    fn create_at(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        (others, lost): (usize, bool),
        admitted: Option<(Request, u32, Option<Cause>)>,
        provider: &mut impl Provider,
        wrote: &mut bool,
    ) -> Result<Read<VolumeRecord>, ReconcileError> {
        let read = self.client.read::<Receipt>(Key::Replacement(shard))?;
        let current = read.value();
        let planned = |(request, attempt, cause): (Request, u32, Option<Cause>)| {
            (request, attempt) == (current.request, current.attempt)
                && cause.is_none_or(|cause| cause == current.cause)
        };
        if admitted.is_some_and(|admitted| !planned(admitted)) {
            return Err(ReconcileError::Stale);
        }
        let marked = match current.judged {
            Some(_) => {
                let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
                if record.value().reach != Reach::Shared {
                    marks(current, record.value())?;
                    if current.held || (others > 0 && !current.released) {
                        return Err(ReconcileError::Held);
                    }
                }
                Some(record)
            }
            None => None,
        };
        if current.held {
            self.bar_created(gate, current, wrote)?;
            return Err(ReconcileError::Held);
        }
        if others > 0 && !current.released && self.holdable(current, lost)? {
            *wrote = true;
            let next = Receipt {
                held: true,
                ..current.clone()
            };
            let latched = self.client.replace(&read, next)?;
            self.bar_created(gate, latched.value(), wrote)?;
            return Err(ReconcileError::Held);
        }
        let record = match marked {
            Some(record) => record,
            None => self.client.read::<ShardRecord>(Key::Shard(shard))?,
        };
        drives(current, record.value())?;
        let reach = record.value().reach;
        let due = next_generation(record.value(), current.request);
        if admitted.is_some() && !due {
            return Err(ReconcileError::Stale);
        }
        if let Phase::Created(volume) = current.phase {
            if !due {
                return Err(ReconcileError::Stale);
            }
            return self.created_volume(reach, current, volume);
        }
        current
            .layout
            .check_floor()
            .map_err(ReconcileError::Layout)?;
        let ended = current.cause != Cause::Loss && !current.cause.names(record.value());
        let refused = current.phase == Phase::Issued
            && (ended || settles_by_read(&*provider, &current.layout));
        let read = match current.phase {
            Phase::Issued => read,
            _ if !due || ended => return Err(ReconcileError::Stale),
            _ => {
                current
                    .layout
                    .check_created()
                    .map_err(ReconcileError::Layout)?;
                provider
                    .admits(&current.layout)
                    .map_err(ReconcileError::Layout)?;
                *wrote = true;
                let next = Receipt {
                    phase: Phase::Issued,
                    ..current.clone()
                };
                self.client.replace(&read, next)?
            }
        };
        let current = read.value();
        let token = current.token();
        let answer = if refused {
            match provider.settle(&token, current.layout) {
                Ok(Some(volume)) => Ok(volume),
                Ok(None) => Err(CreateError::Failed),
                Err(unsettled) => return Err(ReconcileError::Settle(unsettled)),
            }
        } else {
            provider.create(&token, current.layout)
        };
        let volume = match answer {
            Ok(volume) => volume,
            Err(CreateError::Failed) => {
                let next = next_attempt(current, others)?;
                *wrote = true;
                self.client.replace(&read, next)?;
                return Err(ReconcileError::Create(CreateError::Failed));
            }
            Err(unknown) => return Err(ReconcileError::Create(unknown)),
        };
        *wrote = true;
        let named = current.request.shard;
        let record = match self.provision(named, volume, current.layout, reach) {
            Err(ReconcileError::Conflict) => {
                let now = self.client.read::<Receipt>(Key::Replacement(shard))?;
                let recorded = now.value().phase == Phase::Created(volume) && !now.value().held;
                if !recorded {
                    let moved = now != read;
                    return Err(if moved {
                        ReconcileError::Stale
                    } else {
                        ReconcileError::Conflict
                    });
                }
                self.created_volume(reach, current, volume)?
            }
            provisioned => {
                let record = provisioned?;
                let next = Receipt {
                    phase: Phase::Created(volume),
                    ..current.clone()
                };
                self.client.replace(&read, next)?;
                record
            }
        };
        if !due {
            return Err(ReconcileError::Stale);
        }
        let shard = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        if !next_generation(shard.value(), read.value().request) {
            return Err(ReconcileError::Stale);
        }
        Ok(record)
    }

    /// Moves the receipt of `shard` past `observed`, the caller's read of it recording its created volume, which
    /// `retired` shows retired for this shard on the caller's evidence of a known terminal failure, while `others`
    /// other volumes of the AZ are impaired or lost: the receipt moves to the next attempt, whose token creates another
    /// volume, held beside another impaired or lost volume unless the operator released this replacement
    /// (CORRELATED-HOLD), and open otherwise. The retirement, by [`Reconciler::retire`] or
    /// [`Reconciler::retire_spare`], refuses a volume a flip activated and removes it as the shard's spare, so the
    /// failed volume is never activated and stays recorded as retired for its cleanup. The step reads the receipt,
    /// then the shard record, and refuses unless the receipt names the generation after the record's, since a
    /// replacement already active is an active volume's loss for [`Reconciler::replacement`] to judge. A receipt of
    /// the same replacement already at the next attempt, open or held with no volume, returns as it is, so a retry
    /// after an unknown outcome converges. A flip that commits between the shard read and the receipt write leaves the
    /// receipt at its next attempt, whose create then refuses `Stale`.
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Held`] while a hold latched over `observed` keeps its volume;
    /// [`ReconcileError::Stale`] when `retired` is another shard's or names another volume than `observed` records, the receipt moved off `observed` otherwise, or the receipt names another generation
    /// than the one after the shard record's; [`ReconcileError::Conflict`] for an attempt at `u32::MAX`.
    pub fn abandon(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        observed: &Receipt,
        retired: &Retired,
        others: usize,
        hold: bool,
    ) -> Result<Read<Receipt>, ReconcileError> {
        let noted = &mut Noted::default();
        self.abandon_noted(gate, shard, (observed, retired), (others, hold), noted)
    }

    pub(crate) fn abandon_noted(
        &mut self,
        _gate: &StandbyGate,
        shard: Shard,
        (observed, retired): (&Receipt, &Retired),
        counted: (usize, bool),
        noted: &mut Noted,
    ) -> Result<Read<Receipt>, ReconcileError> {
        if retired.shard != shard {
            return Err(ReconcileError::Stale);
        }
        let judged = (observed, retired.volume);
        let (read, next) = self.judge_abandon(shard, judged, counted, true, noted)?;
        let Some(next) = next else {
            return Ok(read);
        };
        let written = self.client.replace(&read, next);
        noted.receipt = Some(Touched::wrote(&read, &written));
        Ok(written?)
    }

    pub(crate) fn judge_abandon(
        &mut self,
        shard: Shard,
        (observed, volume): (&Receipt, VolumeId),
        (others, hold): (usize, bool),
        bars: bool,
        noted: &mut Noted,
    ) -> Result<(Read<Receipt>, Option<Receipt>), ReconcileError> {
        let created = Phase::Created(volume);
        if observed.held || observed.phase != created {
            return Err(ReconcileError::Stale);
        }
        let read = self.client.read::<Receipt>(Key::Replacement(shard))?;
        noted.receipt = Some(Touched::read(read.version()));
        let current = read.value();
        let replayed = current.request == observed.request
            && observed.attempt.checked_add(1) == Some(current.attempt)
            && current.phase == Phase::Open;
        if replayed {
            return Ok((read, None));
        }
        if (
            current.request,
            current.attempt,
            current.phase,
            current.held,
        ) == (observed.request, observed.attempt, created, true)
        {
            return Err(ReconcileError::Held);
        }
        if current != observed {
            return Err(ReconcileError::Stale);
        }
        let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        drives(current, record.value())?;
        if !next_generation(record.value(), current.request) {
            return Err(ReconcileError::Stale);
        }
        let holds = bars && others > 0 && !current.released;
        let (ended, beside) = match current.cause {
            Cause::Loss => (false, others),
            cause if !cause.names(record.value()) => (true, 0),
            _ => match self.page_noted(shard, record.value(), holds, noted)? {
                PageZero::Fenced => (true, 0),
                PageZero::Sealed => (false, 0),
                PageZero::Unfenced => (false, others),
                PageZero::Unjudged => return Err(ReconcileError::Conflict),
            },
        };
        let next = next_attempt(current, beside)?;
        let next = match ended {
            true => Receipt {
                held: hold && current.released,
                released: false,
                cause: Cause::Loss,
                ..next
            },
            false => next,
        };
        Ok((read, Some(next)))
    }

    pub fn end_exit(
        &mut self,
        _gate: &StandbyGate,
        shard: Shard,
        observed: &Receipt,
        lost: bool,
        hold: bool,
    ) -> Result<Read<Receipt>, ReconcileError> {
        let read = self.client.read::<Receipt>(Key::Replacement(shard))?;
        let current = read.value();
        let open = current.phase == Phase::Open && !current.held && current.cause != Cause::Loss;
        if current != observed || !open {
            return Err(ReconcileError::Stale);
        }
        let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        shared(record.value())?;
        if !next_generation(record.value(), current.request) {
            return Err(ReconcileError::Stale);
        }
        let over = !current.cause.names(record.value())
            || match self.page_zero(shard, record.value(), false)? {
                PageZero::Fenced => true,
                PageZero::Unfenced => lost,
                PageZero::Sealed | PageZero::Unjudged => false,
            };
        if !over {
            return Err(ReconcileError::Conflict);
        }
        let next = Receipt {
            held: hold,
            released: false,
            cause: Cause::Loss,
            ..current.clone()
        };
        Ok(self.client.replace(&read, next)?)
    }

    /// Names the attached volume the spare of the shard's tenure `target`, held by its attaching host. The shard
    /// record must hold `target`, and the volume record, read after the shard record, must show the volume unused:
    /// provisioned and fresh, retaining the lineage and modification state provisioning wrote, with a layout at or
    /// above its floor and exactly the attaching host's attach event. The volume record must also name `shard`, as
    /// the create under the shard's replacement receipt leaves it (NAME-UNDER-NAMED-SHARD): a record that names no
    /// shard is refused as one that names another shard is, whatever the shard's receipt records, so this step names
    /// neither a shard's first volume nor a replacement that no write named. A retry after a flip, a retirement or a
    /// tenure change names nothing, and a shard record that already names this spare returns as it is, whatever
    /// shard the volume record names.
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Stale`] when the shard record holds another `(g, owner, E)`;
    /// [`ReconcileError::Conflict`] when the shard record names another spare or this volume active, or the volume
    /// record does not show the volume unused: provisioned and fresh, with no lineage, modification record, recorded
    /// pair or fence, and a whole history of exactly the attaching host's attach event; then, for a spare the shard
    /// record does not name yet, [`ReconcileError::ForeignVolume`], before the receipt read and any write, for a
    /// volume record that names another shard or none.
    pub fn add_spare(
        &mut self,
        shard: Shard,
        target: Target,
        attached: &AttachRecorded,
    ) -> Result<Read<ShardRecord>, ReconcileError> {
        let read = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        shared(read.value())?;
        if Target::of(read.value()) != target {
            return Err(ReconcileError::Stale);
        }
        let spare = (attached.volume, attached.host);
        let held = read.value().spare;
        if read.value().active == attached.volume || held.is_some_and(|current| current != spare) {
            return Err(ReconcileError::Conflict);
        }
        let candidate = self
            .client
            .read::<VolumeRecord>(Key::Volume(attached.volume))?;
        if !unused(candidate.value(), attached.host) {
            return Err(ReconcileError::Conflict);
        }
        if held == Some(spare) {
            return Ok(read);
        }
        belongs(candidate.value(), shard)?;
        self.unheld(shard, attached.volume)?;
        let next = ShardRecord {
            spare: Some(spare),
            ..*read.value()
        };
        Ok(self.client.replace(&read, next)?)
    }

    /// Serves a retirement request a host raised for the shard's active volume by flipping the shard to its spare,
    /// under an operator's release (HOST-LOSS-KEEPS-VOLUME). When its first shard read is past the request's
    /// generation, it returns [`Flip::Past`] before any store write; a `Past` on a later round can follow the
    /// volume-record and receipt writes of earlier rounds.
    /// The caller has checked the spare's attachment listing (LISTED-SPARE), as required by `Self::flip`.
    /// Version-condition losses use fresh reads, so every flip write conditions on a record the request admits:
    /// its exact `(g, owner, E)`, or `E + 1` for a recovering request.
    ///
    /// # Errors
    ///
    /// [`ReconcileError::Conflict`] before any request for a request of another role than active, whichever shard
    /// issued it, and when the shard record's spare changes between rounds; [`ReconcileError::Stale`] before any
    /// request for a request of the active role that another shard than `shard` issued, whatever the two shard
    /// records hold, and when [`Retirement::admit`] refuses the read record; [`ReconcileError::Retry`] after
    /// `FLIP_ROUNDS` version-condition losses; otherwise the errors of `Reconciler::flip`. A later round's refusal
    /// can follow volume-record writes of earlier rounds.
    pub fn flip_for(
        &mut self,
        _release: &OperatorRelease,
        shard: Shard,
        request: &Retirement,
    ) -> Result<Flip, ReconcileError> {
        self.flip_rounds(shard, request, None)
    }

    /// `flip_approved` supplies the operator-approved spare to the reconciliation routine shared with
    /// [`Reconciler::flip_for`].
    #[cfg(test)]
    pub fn flip_approved(
        &mut self,
        _release: &OperatorRelease,
        shard: Shard,
        request: &Retirement,
        approved: (VolumeId, Host),
    ) -> Result<Flip, ReconcileError> {
        self.flip_rounds(shard, request, Some(approved))
    }

    fn flip_rounds(
        &mut self,
        shard: Shard,
        request: &Retirement,
        approved: Option<(VolumeId, Host)>,
    ) -> Result<Flip, ReconcileError> {
        if request.role != Role::Active {
            return Err(ReconcileError::Conflict);
        }
        // STALE-REQUEST-REFUSED: the test stands ahead of the first read, so another shard's request is answered
        // neither `Past` nor from a record of this shard.
        if request.shard != shard {
            return Err(ReconcileError::Stale);
        }
        let mut first_spare = approved.map(Some);
        for _ in 0..FLIP_ROUNDS {
            let read = self.client.read::<ShardRecord>(Key::Shard(shard))?;
            if read.value().generation > request.target.generation {
                return Ok(Flip::Past);
            }
            if *first_spare.get_or_insert(read.value().spare) != read.value().spare {
                return Err(ReconcileError::Conflict);
            }
            request
                .admit(read.value())
                .map_err(|_| ReconcileError::Stale)?;
            match self.flip_read(read) {
                Err(ReconcileError::Store(StoreError::Refused(Refusal::Condition))) => {}
                result => return result,
            }
        }
        Err(ReconcileError::Retry)
    }

    /// Flips the shard from the tenure `target` to its spare after actual loss of the active volume. The caller must
    /// hold the replacement receipt started on that loss; this step checks the tenure, the spare and the hold. A
    /// host's retirement request goes to [`Self::flip_for`]. The caller has checked the spare's attachment listing
    /// (LISTED-SPARE). The spare's volume record must show it unused and must name this shard, as the create under
    /// the shard's replacement receipt leaves it. The step reads that record and then the record of the active
    /// volume it displaces, which must name this shard or none, and refuses otherwise (NAME-UNDER-NAMED-SHARD).
    ///
    /// The flip names its shard only on a spare whose record already names it. Its write of the spare's record is
    /// an exact-version write of the value it read, which raises the record's version before the flip, so a
    /// retired-state write conditioned on an earlier read of it fails and no retirement lands on the volume the
    /// flip activates (ACTIVATION-FENCE). The write changes no field: a flip that fails behind it, at the hold
    /// check, at a lost version condition or behind a lost reply, leaves the spare's record at the value it read,
    /// and every flip refuses a spare whose record names no shard, so that record takes its name from no flip.
    ///
    /// The displaced active volume's record moves to active before the flip from any earlier state, so it never
    /// reads unused again, and names the shard in the same write; a record that already reads active and names the
    /// shard takes no write. Both volumes are the ones the step's shard read names (SHARD-FROM-RECORDS). A receipt
    /// that records the displaced volume is written back unchanged before the flip (SUPERSESSION-FENCE).
    ///
    /// # Errors
    ///
    /// The store client's errors, [`StoreError::Unknown`] included, after which the caller retries the flip of the
    /// same tenure; [`ReconcileError::Stale`] when the shard record holds another `(g, owner, E)` at or below
    /// `target`'s generation; [`ReconcileError::Conflict`] when the spare's record does not show it unused: provisioned
    /// and fresh, with no lineage, modification record, recorded pair or fence, and a whole history of exactly the
    /// spare host's attach event; [`ReconcileError::ForeignVolume`], before any write, when the spare's record
    /// names another shard or none, after the spare's read, or the displaced volume's record names another shard,
    /// after both reads;
    /// [`ReconcileError::Held`] while the shard's replacement receipt holds the spare as
    /// the volume its create returned, after the spare's and the displaced volume's record writes.
    #[cfg(test)]
    pub(crate) fn flip(
        &mut self,
        _gate: &StandbyGate,
        shard: Shard,
        target: Target,
    ) -> Result<Flip, ReconcileError> {
        let read = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        if read.value().generation > target.generation {
            return Ok(Flip::Past);
        }
        if Target::of(read.value()) != target {
            return Err(ReconcileError::Stale);
        }
        self.flip_read(read)
    }

    /// FLIP-FENCE: `flip_to` flips `fence.witness.shard` when the shard and listings satisfy the witness checks.
    /// The shard read must equal the witness's target, active volume and spare and stand at the witness's shard
    /// version, which the flip's exact-version shard commit then expects. `flip_to` requires `fenced(&fence)` and a
    /// receipt at the witness's receipt version, on its first receipt read and on its last, matching
    /// `witness.request`, `witness.attempt` and `Phase::Created(witness.spare.0)`. `fenced` holds the two listings
    /// `fence.timing.settle` apart and the earlier that far behind `fence.timing.requested`, each by the reading it
    /// carries ([`Listing`]). A receipt write behind the last
    /// read leaves the shard commit its condition. Between the spare's write and the shard commit the flip writes
    /// the displaced record with the mark (FLIP-MARK); the three writes commit one by one, so an error behind the
    /// first leaves the earlier ones committed.
    ///
    /// # Errors
    ///
    /// `flip_to` returns [`ReconcileError::Stale`] when `record.generation <= witness.target.generation` and
    /// `Target::of(record) != witness.target`, and [`ReconcileError::Conflict`] for another active volume or spare,
    /// or a fence `fenced` refuses.
    /// `flip_to` also returns `Conflict`, ahead of its first write, for a shard read at another version than the
    /// witness holds, for a first receipt read that is absent, stands at another version or yields a mismatched
    /// attempt or phase, for a displaced record whose `bound_entries` differ from `witness.entries`, and for a mark
    /// FLIP-MARK refuses. Behind the displaced write it returns `Conflict` for a last receipt read at another
    /// version or of another attempt or phase, and [`ReconcileError::Held`] for a held receipt.
    pub fn flip_to(
        &mut self,
        gate: &StandbyGate,
        fence: Fence<'_>,
    ) -> Result<Flip, ReconcileError> {
        self.fenced_flip(gate, fence)
            .map_err(|refused| refused.error)
    }

    /// [`Reconciler::flip_to`], whose refusal states whether it came ahead of every store write of the flip
    /// ([`Unflipped::unwritten`]): each refusal through the checks of the displaced record's entries does, and each
    /// later one, from the spare record's write on, is read as one that can follow a write.
    pub(crate) fn fenced_flip(
        &mut self,
        _gate: &StandbyGate,
        fence: Fence<'_>,
    ) -> Result<Flip, Unflipped> {
        let witness = fence.witness;
        let read = (self.client.read::<ShardRecord>(Key::Shard(witness.shard)))
            .map_err(Unflipped::ahead)?;
        let record = read.value();
        if record.generation > witness.target.generation {
            return Ok(Flip::Past);
        }
        if Target::of(record) != witness.target {
            return Err(Unflipped::ahead(ReconcileError::Stale));
        }
        let named = record.spare == Some(witness.spare);
        if witness.deposed || record.active != witness.volume || !named || !fenced(&fence) {
            return Err(Unflipped::ahead(ReconcileError::Conflict));
        }
        shared(record).map_err(Unflipped::ahead)?;
        if read.version() != witness.shard_version {
            return Err(Unflipped::ahead(ReconcileError::Conflict));
        }
        let receipt = self.receipt(witness.shard).map_err(Unflipped::ahead)?;
        if receipt.as_ref().map(Read::version) != Some(witness.receipt_version) {
            return Err(Unflipped::ahead(ReconcileError::Conflict));
        }
        let attempt = receipt.map(|held| {
            let current = held.value();
            (current.request, current.attempt, current.phase)
        });
        let created = Phase::Created(witness.spare.0);
        if attempt != Some((witness.request, witness.attempt, created)) {
            return Err(Unflipped::ahead(ReconcileError::Conflict));
        }
        if witness.mark_contradicted() {
            return Err(Unflipped::ahead(ReconcileError::RowMismatch));
        }
        let mut writing = false;
        (self.flip_over(read, Some(witness), &mut writing)).map_err(|error| Unflipped {
            error,
            unwritten: !writing,
        })
    }

    pub fn claim(
        &mut self,
        gate: &StandbyGate,
        shard: Shard,
        evidence: &Evidence,
    ) -> Result<Option<Read<Receipt>>, ReconcileError> {
        if !judged_written() {
            return Err(ReconcileError::Store(StoreError::Successor(
                SuccessorRule::State,
            )));
        }
        let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        let tenure = record.value();
        let (request, hold) = match single_reach(tenure, evidence) {
            Decision::Provision(request) => (request, false),
            Decision::Hold(Some(request)) => (request, true),
            Decision::Hold(None) => return Err(ReconcileError::Exhausted),
            Decision::Retain => return Ok(None),
        };
        single(tenure)?;
        let judged = evidence.mark();
        let read = self.receipt(shard)?;
        let next = match &read {
            Some(read) if read.value().request == request => {
                let current = read.value();
                let latch = hold && !current.released && !current.held;
                match current.judged {
                    Some(mark) if mark == judged && !latch => {
                        self.bar_created(gate, current, &mut false)?;
                        return Ok(Some(read.clone()));
                    }
                    Some(mark) if mark != judged && !past(&judged, &mark) => {
                        return Err(ReconcileError::Stale);
                    }
                    Some(_) | None => Receipt {
                        judged: Some(judged),
                        held: current.held || latch,
                        ..current.clone()
                    },
                }
            }
            prior => {
                let displaced = self
                    .client
                    .read::<VolumeRecord>(Key::Volume(tenure.active))?;
                nameable(displaced.value(), shard)?;
                let layout = displaced.value().layout;
                layout.check_created().map_err(ReconcileError::Layout)?;
                if let Some(prior) = prior {
                    match self.prior(tenure, prior.value())? {
                        Prior::Unresolved => return Err(ReconcileError::Conflict),
                        Prior::Named => {
                            self.client.replace(&record, *tenure)?;
                        }
                        Prior::Settled => {}
                    }
                }
                Receipt {
                    request,
                    layout,
                    attempt: 1,
                    phase: Phase::Open,
                    held: hold,
                    released: false,
                    fence: None,
                    judged: Some(judged),
                    cause: Cause::Loss,
                }
            }
        };
        let written = match read {
            Some(read) => self.client.replace(&read, next)?,
            None => self.client.create(Key::Replacement(shard), next)?,
        };
        self.bar_created(gate, written.value(), &mut false)?;
        Ok(Some(written))
    }

    pub fn supersede(
        &mut self,
        _gate: &StandbyGate,
        shard: Shard,
        volume: VolumeId,
    ) -> Result<Flipped, ReconcileError> {
        let (record, receipt) = self.marked(shard)?;
        let current = receipt.value();
        if current.held {
            return Err(ReconcileError::Held);
        }
        if current.phase != Phase::Created(volume) {
            return Err(ReconcileError::Stale);
        }
        let read = self.created_volume(record.value().reach, current, volume)?;
        let held = read.value();
        let attach = (held.events.first())
            .filter(|event| event.instance.is_some() && unused(held, event.host))
            .ok_or(ReconcileError::Conflict)?;
        self.client.replace(&read, held.clone())?;
        Ok(self.client.supersede(&record, volume, attach.host)?)
    }

    fn marked(
        &mut self,
        shard: Shard,
    ) -> Result<(Read<ShardRecord>, Read<Receipt>), ReconcileError> {
        let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        let receipt = self.client.read::<Receipt>(Key::Replacement(shard))?;
        marks(receipt.value(), record.value())?;
        Ok((record, receipt))
    }

    fn flip_read(&mut self, read: Read<ShardRecord>) -> Result<Flip, ReconcileError> {
        shared(read.value())?;
        self.flip_over(read, None, &mut false)
    }

    /// The flip's reads and checks, then its writes. `writing` turns true ahead of the first write, the spare
    /// record's, so a refusal with `writing` false came ahead of every write of the flip.
    fn flip_over(
        &mut self,
        read: Read<ShardRecord>,
        witness: Option<&Displacement>,
        writing: &mut bool,
    ) -> Result<Flip, ReconcileError> {
        let after = flipped(read.value()).map_err(StoreError::Flip)?;
        let spare = self
            .client
            .read::<VolumeRecord>(Key::Volume(after.active))?;
        if !unused(spare.value(), after.owner) {
            return Err(ReconcileError::Conflict);
        }
        belongs(spare.value(), after.shard)?;
        let active = self
            .client
            .read::<VolumeRecord>(Key::Volume(read.value().active))?;
        nameable(active.value(), after.shard)?;
        let entries = witness.map(|witness| witness.entries.as_slice());
        if entries.is_some_and(|entries| bound_entries(active.value()) != entries) {
            return Err(ReconcileError::Conflict);
        }
        let shard = Some(after.shard);
        let (owner, standby) = (read.value().owner, read.value().standby);
        // FLIP-MARK: a witnessed flip writes the mark as its displaced record. Where `marked` returns `None`, the flip
        // returns `ReconcileError::Conflict` before writing to `spare`.
        // FLIP-MARK: `marked` preserves live entries for the shard's standby and for each non-owner host whose live
        // attach `held` enrolls.
        let witness = match witness {
            Some(witness) => {
                let held = active.value();
                let enrolled = (held.live_hosts())
                    .filter(|&host| host != owner && held.enrolled(host).is_some())
                    .map(Some);
                let kept: Vec<Option<Host>> = core::iter::once(standby).chain(enrolled).collect();
                let mark = marked(held, witness, owner, &kept).ok_or(ReconcileError::Conflict)?;
                Some((witness, mark))
            }
            None => None,
        };
        *writing = true;
        // ACTIVATION-FENCE: the write stores the spare's record as read, so it raises the version and names nothing.
        self.client.replace(&spare, spare.value().clone())?;
        if let Some(witness) = witness {
            let (witness, mut displaced) = witness;
            let reread = self.client.read::<ShardRecord>(Key::Shard(after.shard))?;
            if reread.version() != read.version() {
                return Err(ReconcileError::Conflict);
            }
            displaced.state = displaced.state.max(VolumeState::Active);
            displaced.shard = shard;
            // The exact-version replace rejects the flip if a binding changes `active` between the read and the
            // version check.
            self.client.replace(&active, displaced)?;
            let held = self.unheld(after.shard, after.active)?;
            // The receipt the flip reads last stands at the version the fence kept. A receipt write behind this
            // read leaves the shard commit its condition.
            if held.as_ref().map(Read::version) != Some(witness.receipt_version) {
                return Err(ReconcileError::Conflict);
            }
            let attempt = held.as_ref().map(|held| {
                let current = held.value();
                (current.request, current.attempt, current.phase)
            });
            let created = Phase::Created(witness.spare.0);
            // The displaced-volume write precedes receipt validation, so a receipt mismatch can return
            // `ReconcileError::Conflict` after the write succeeds.
            if attempt != Some((witness.request, witness.attempt, created)) {
                return Err(ReconcileError::Conflict);
            }
            self.fence(held.as_ref(), read.value().active)?;
            return Ok(Flip::Flipped(self.client.flip(&read)?));
        }
        if active.value().state < VolumeState::Active || active.value().shard != shard {
            let mut displaced = active.value().clone();
            displaced.state = displaced.state.max(VolumeState::Active);
            displaced.shard = shard;
            self.client.replace(&active, displaced)?;
        }
        let receipt = self.unheld(after.shard, after.active)?;
        let recorded = receipt.as_ref().map(Read::value).filter(|held| {
            held.request.generation == after.generation
                && held.phase == Phase::Created(after.active)
        });
        if let Some(held) = recorded
            && !self.sealed(held, read.value())?
        {
            return Err(ReconcileError::Conflict);
        }
        self.fence(receipt.as_ref(), read.value().active)?;
        Ok(Flip::Flipped(self.client.flip(&read)?))
    }

    pub fn seal(
        &mut self,
        _gate: &StandbyGate,
        _release: &OperatorRelease,
        (shard, target): (Shard, Target),
        spare: (VolumeId, Host),
    ) -> Result<PageZero, ReconcileError> {
        let page = self.client.read::<CoveragePage>(Key::Page(shard, 0))?;
        let tenure = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        if Target::of(tenure.value()) != target {
            return Err(ReconcileError::Stale);
        }
        shared(tenure.value())?;
        let reading = PageZero::judge(page.value(), tenure.value());
        let after = flipped(tenure.value()).map_err(StoreError::Flip)?;
        if reading != PageZero::Unfenced {
            return Ok(reading);
        }
        if tenure.value().spare != Some(spare) || tenure.value().standby.is_some() {
            return Err(ReconcileError::Conflict);
        }
        let receipt = self.unheld(shard, after.active)?;
        let stated = receipt.as_ref().is_some_and(|receipt| {
            let held = receipt.value();
            held.request.generation == after.generation
                && held.phase == Phase::Created(after.active)
                && held.cause.names(tenure.value())
        });
        if !stated {
            return Err(ReconcileError::Conflict);
        }
        #[cfg(test)]
        if loss::tests::planted(loss::tests::Plant::SkipsSeal) {
            return Ok(PageZero::Sealed);
        }
        if !loss::causes_written() {
            return Err(StoreError::Successor(SuccessorRule::State).into());
        }
        self.fence(receipt.as_ref(), after.active)?;
        let sealed = CoveragePage {
            fence: after.generation.get() << 32,
            ..page.value().clone()
        };
        self.client.replace(&page, sealed)?;
        Ok(PageZero::Sealed)
    }

    pub(crate) fn bar_seal(
        &mut self,
        _gate: &StandbyGate,
        _release: &OperatorRelease,
        shard: Shard,
        target: Target,
    ) -> Result<PageZero, ReconcileError> {
        let tenure = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        if Target::of(tenure.value()) != target {
            return Err(ReconcileError::Stale);
        }
        self.page_zero(shard, tenure.value(), true)
    }

    /// The replacement receipt of `shard`, or `None` when the shard has none.
    fn receipt(&mut self, shard: Shard) -> Result<Option<Read<Receipt>>, ReconcileError> {
        match self.client.read::<Receipt>(Key::Replacement(shard)) {
            Err(StoreError::Absent) => Ok(None),
            receipt => Ok(Some(receipt?)),
        }
    }

    /// Whether `tenure` names a spare that the shard's replacement receipt records as created at the generation after
    /// `tenure`'s, the receipt `displacement` takes as its witness (SPARE-CLOSES-ATTACH). A receipt at any other
    /// generation names no flip of this tenure. The caller reads `tenure` before `spare_pending` reads the
    /// replacement receipt. The two reads can observe different shard states.
    pub(crate) fn spare_pending(&mut self, tenure: &ShardRecord) -> Result<bool, ReconcileError> {
        if tenure.spare.is_none() {
            return Ok(false);
        }
        let receipt = self.receipt(tenure.shard)?;
        Ok(receipt.is_some_and(|receipt| flip_pends(tenure, receipt.value())))
    }

    fn stands_down(
        &mut self,
        tenure: &ShardRecord,
        held: &VolumeRecord,
        witness: &Deposition,
    ) -> Result<(), ReconcileError> {
        let behind = witness.host != tenure.owner && held.deposed(tenure.owner).is_some();
        if behind || tenure.spare.is_none() {
            return Ok(());
        }
        let lapsed = witness.lapsed;
        let receipt = self.receipt(tenure.shard)?;
        let stands = receipt.is_some_and(|receipt| {
            let receipt = receipt.value();
            let own = lapsed == Some((receipt.request, receipt.attempt));
            flip_pends(tenure, receipt) && !(own && receipt.fence.is_none())
        });
        (!stands).then_some(()).ok_or(ReconcileError::Conflict)
    }

    /// Refuses [`ReconcileError::Held`] while the shard's replacement receipt holds `volume` as the volume its create
    /// returned (CORRELATED-HOLD), so neither the spare naming nor the flip advances a held replacement. A hold of
    /// `volume` that latches after this read does not stop the write that follows it. Returns the receipt it read.
    fn unheld(
        &mut self,
        shard: Shard,
        volume: VolumeId,
    ) -> Result<Option<Read<Receipt>>, ReconcileError> {
        let receipt = self.receipt(shard)?;
        if let Some(receipt) = &receipt {
            let current = receipt.value();
            if current.held && current.phase == Phase::Created(volume) {
                return Err(ReconcileError::Held);
            }
        }
        Ok(receipt)
    }

    /// SUPERSESSION-FENCE for a step whose next shard write names `volume` in no role while the volume's record is
    /// short of retired: writes `receipt`, read after the shard record that write conditions on, back unchanged by
    /// an exact-version write when it records `volume`. A later replacement's receipt write conditioned on an
    /// earlier read of the receipt then fails.
    fn fence(
        &mut self,
        receipt: Option<&Read<Receipt>>,
        volume: VolumeId,
    ) -> Result<(), ReconcileError> {
        if let Some(receipt) = receipt
            && receipt.value().phase == Phase::Created(volume)
        {
            self.client.replace(receipt, receipt.value().clone())?;
        }
        Ok(())
    }

    /// What `prior`, the receipt of an earlier replacement, holds for a step that starts a later one over `record`,
    /// its read of the shard record (IDEMPOTENT-PROVISIONING).
    fn prior(&mut self, record: &ShardRecord, prior: &Receipt) -> Result<Prior, ReconcileError> {
        let made = match prior.phase {
            Phase::Open => return Ok(Prior::Settled),
            Phase::Issued => return Ok(Prior::Unresolved),
            Phase::Created(made) => made,
        };
        if named(record, made) {
            return Ok(Prior::Named);
        }
        let volume = self.client.read::<VolumeRecord>(Key::Volume(made))?;
        Ok(if volume.value().state < VolumeState::Retired {
            Prior::Unresolved
        } else {
            Prior::Settled
        })
    }

    /// Writes the retired state of `volume`, which the shard record names neither active nor spare and whose own
    /// record names `shard` (RETIRE-UNDER-NAMED-SHARD), after the flip that displaced it, and returns the witness
    /// from the shard write of RETIRED-IS-FINAL. The volume record is read before the shard record, so a flip that
    /// activates the volume after that read raises the version the retired-state write conditions on. The settling
    /// shard write conditions on the version of that same shard read. When the retired-state write commits and a
    /// shard write lands between the shard read and the settling write, the settling write's version condition fails
    /// and the step returns that refusal with the retired state written. For a volume record at or past retired the
    /// step makes the settling write alone, which clears a spare slot that names the volume.
    ///
    /// A volume record that names no shard is refused as one that names another shard is: the step retires neither
    /// a shard's first volume that no flip displaced nor a replacement that no write named, whatever the shard's
    /// receipt records.
    ///
    /// For a volume record short of active that names `shard`, the step then reads the shard's replacement receipt
    /// and refuses while it reads issued: the volume may be the one that receipt's create stored and has not
    /// recorded (RETIRE-AFTER-ISSUED-CREATE). The caller repeats the step once the create's retry has recorded its
    /// volume. A record at or past active takes no receipt read.
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Named`] while the shard record names the volume active, or
    /// spare before the volume record shows it retired; then [`ReconcileError::ForeignVolume`], before any write,
    /// for a volume record that names another shard or none, at or past retired included; then
    /// [`ReconcileError::Conflict`], before any write, for a volume record short of active while the shard's
    /// receipt reads issued.
    pub fn retire(&mut self, shard: Shard, volume: VolumeId) -> Result<Retired, ReconcileError> {
        self.retire_noted(shard, volume, &mut Noted::default())
    }

    pub(crate) fn retire_noted(
        &mut self,
        shard: Shard,
        volume: VolumeId,
        noted: &mut Noted,
    ) -> Result<Retired, ReconcileError> {
        // Each read stays in the client's result and the step borrows it there. `?` on the result would move the
        // `Read` to a second place on the stack, which copies the record's inline bytes, and the step only reads
        // both records and hands them on by reference.
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume));
        let read = read.as_ref().map_err(|&error| error)?;
        noted.volume = Some(Touched::read(read.version()));
        let record = self.client.read::<ShardRecord>(Key::Shard(shard));
        let record = record.as_ref().map_err(|&error| error)?;
        noted.shard = Some(Touched::read(record.version()));
        if !record.value().storable() {
            return Err(ReconcileError::Conflict);
        }
        if record.value().reach != Reach::Shared {
            return self.retire_single(read, record, None, noted);
        }
        let retired = read.value().state >= VolumeState::Retired;
        if record.value().active == volume || (!retired && named(record.value(), volume)) {
            return Err(ReconcileError::Named);
        }
        belongs(read.value(), shard)?;
        self.unissued(shard, read.value())?;
        if !retired {
            self.write_retired(read, noted)?;
        }
        self.settle_on(record, volume, noted)
    }

    pub fn retire_created(
        &mut self,
        _gate: &StandbyGate,
        observed: &Receipt,
    ) -> Result<Retired, ReconcileError> {
        let shard = observed.request.shard;
        let volume = observed.phase.volume().ok_or(ReconcileError::Stale)?;
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        marks(observed, record.value())?;
        self.retire_single(&read, &record, Some(observed), &mut Noted::default())
    }

    fn retire_single(
        &mut self,
        read: &Read<VolumeRecord>,
        record: &Read<ShardRecord>,
        abandoned: Option<&Receipt>,
        noted: &mut Noted,
    ) -> Result<Retired, ReconcileError> {
        let (held, tenure) = (read.value(), record.value());
        let (shard, volume) = (tenure.shard, held.volume);
        if tenure.active == volume {
            return Err(ReconcileError::Named);
        }
        belongs(held, shard)?;
        let retired = Retired { shard, volume };
        if held.state >= VolumeState::Retired {
            return Ok(retired);
        }
        let receipt = self.receipt(shard)?;
        let pending = (receipt.as_ref().map(Read::value))
            .filter(|receipt| next_generation(tenure, receipt.request));
        match abandoned {
            Some(_) if pending != abandoned => return Err(ReconcileError::Stale),
            Some(observed) if observed.held => return Err(ReconcileError::Held),
            None if pending.is_some_and(|receipt| awaits(receipt, held)) => {
                return Err(ReconcileError::Conflict);
            }
            Some(_) | None => {}
        }
        let written = self.client.replace(record, *tenure);
        noted.shard = Some(Touched::wrote(record, &written));
        written?;
        self.write_retired(read, noted)?;
        Ok(retired)
    }

    /// Removes the spare `request` names and retires it. The step reads the volume record before the shard record, as
    /// [`Reconciler::retire`] does, and takes the first case that holds:
    ///
    /// 1. The volume record is at or past retired. The step goes straight to the shard write of RETIRED-IS-FINAL,
    ///    which clears the volume from the spare slot, under any `(g, owner, E)` the request carries. Where the
    ///    shard record does not name the volume spare, the step makes that write only for a volume whose record
    ///    names `shard` (RETIRE-UNDER-NAMED-SHARD).
    /// 2. The shard record names the volume spare. [`Retirement::admit`] checks the request against that shard read.
    ///    Before any write, the step returns [`ReconcileError::Stale`] if the request's `(g, owner, E)` differs
    ///    from the shard record's; otherwise, it returns [`ReconcileError::ForeignVolume`] unless the volume record
    ///    names `shard` (ACTIVE-NOT-RETIRED). After admission, if the receipt records the volume, `fence` writes the
    ///    receipt back unchanged (SUPERSESSION-FENCE). The step then removes the spare by an exact-version write over
    ///    the shard read, writes the retired state and settles.
    ///    Before any write, the step returns [`ReconcileError::Conflict`] when the volume record reads provisioning
    ///    and the shard's receipt reads issued (RETIRE-AFTER-ISSUED-CREATE).
    /// 3. The volume occupies no shard role. For a volume whose record names `shard` (RETIRE-UNDER-NAMED-SHARD) the
    ///    step writes the retired state and settles under any `(g, owner, E)` the request carries, so a retry can
    ///    finish a committed removal. For a record short of active it first reads the shard's replacement receipt
    ///    and refuses while it reads issued (RETIRE-AFTER-ISSUED-CREATE), as [`Reconciler::retire`] does.
    ///
    /// The settling shard write conditions on the version the
    /// removal committed, or on the shard read when the step made no removal. When the retired-state write commits
    /// and a pending [`Reconciler::add_spare`] names the volume again before the settling write, the settling write's
    /// version condition fails and the step returns that refusal with the retired state written.
    ///
    /// The step writes the retired state of a volume only where the volume record names `shard` (cases 2 and 3).
    /// A volume record with its shard unset can belong to a first volume that another shard serves
    /// (ACTIVE-NOT-RETIRED), so the step returns [`ReconcileError::ForeignVolume`] for it in cases 2 and 3,
    /// and in case 1 for a volume outside the spare slot. Case 1 clears a named spare from the slot once its
    /// volume record is at or past retired, regardless of its shard field.
    /// After that settling write commits, the volume is outside the spare slot, so a retry returns
    /// [`ReconcileError::ForeignVolume`] unless the volume record names `shard`.
    ///
    /// # Errors
    ///
    /// The store client's errors; [`ReconcileError::Conflict`] before any request for a request of the active
    /// role, whichever shard issued it; [`ReconcileError::Stale`] before any request, in each of the three cases,
    /// for a request of the spare role that another shard than `shard` issued (STALE-REQUEST-REFUSED in
    /// [`retire`](crate::failover::retire)), and in case 2, when the request's `(g, owner, E)` differs
    /// from the shard record's;
    /// [`ReconcileError::Named`] while the shard record names the volume active;
    /// [`ReconcileError::ForeignVolume`], before any write, in case 2 for a spare whose
    /// record names another shard or none, and in cases 1 and 3 for a
    /// volume that the shard record names in no role and whose record names another shard or none; then
    /// [`ReconcileError::Conflict`], before any write, in case 3 for a volume record short of active while the
    /// shard's receipt reads issued, and in case 2 for a provisioning volume record while that receipt reads issued.
    pub fn retire_spare(
        &mut self,
        shard: Shard,
        request: &Retirement,
    ) -> Result<Retired, ReconcileError> {
        let judged = self.judge_spare(shard, request)?;
        Ok(self.retire_judged(judged)?)
    }

    /// [`Reconciler::retire_spare`] completes `judge_spare` before issuing its first write.
    pub(crate) fn judge_spare<'r>(
        &mut self,
        shard: Shard,
        request: &'r Retirement,
    ) -> Result<SpareJudged<'r>, ReconcileError> {
        if request.role != Role::Spare {
            return Err(ReconcileError::Conflict);
        }
        // STALE-REQUEST-REFUSED: cases 1 and 3 write under any `(g, owner, E)` the request carries, so the issuing
        // shard is judged here, ahead of the reads that select a case.
        if request.shard != shard {
            return Err(ReconcileError::Stale);
        }
        let volume = request.volume;
        let read = self.client.read::<VolumeRecord>(Key::Volume(volume))?;
        let record = self.client.read::<ShardRecord>(Key::Shard(shard))?;
        shared(record.value())?;
        if record.value().active == volume {
            return Err(ReconcileError::Named);
        }
        let retired = read.value().state >= VolumeState::Retired;
        let plan = match (named(record.value(), volume), retired) {
            (true, true) => SparePlan::Settle,
            (true, false) => {
                request
                    .admit(record.value())
                    .map_err(|_| ReconcileError::Stale)?;
                belongs(read.value(), shard)?;
                let receipt = self.receipt(shard)?;
                let issued = (receipt.as_ref())
                    .is_some_and(|receipt| receipt.value().phase == Phase::Issued);
                if issued && read.value().state == VolumeState::Provisioning {
                    return Err(ReconcileError::Conflict);
                }
                SparePlan::Remove(receipt)
            }
            (false, _) => {
                belongs(read.value(), shard)?;
                self.unissued(shard, read.value())?;
                match retired {
                    true => SparePlan::Settle,
                    false => SparePlan::Retire,
                }
            }
        };
        let served = self.served(record.value())?;
        Ok(SpareJudged {
            request,
            read,
            record,
            served,
            plan,
        })
    }

    /// ATTEMPT-ENDS-WRITES: `served` reads the active volume's record. A spare's retirement advances that record's
    /// version before its first shard write.
    fn served(
        &mut self,
        record: &ShardRecord,
    ) -> Result<Option<Read<VolumeRecord>>, ReconcileError> {
        if record.reach != Reach::Shared {
            return Ok(None);
        }
        match self.client.read::<VolumeRecord>(Key::Volume(record.active)) {
            Ok(read) => Ok(Some(read).filter(|read| !foreign(read.value(), record.shard))),
            Err(StoreError::Absent) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// `retire_judged` issues the writes of [`Reconciler::retire_spare`] over the reads in `judged`.
    ///
    /// # Errors
    ///
    /// `retire_judged` returns [`Unsettled`] on the first write failure.
    pub(crate) fn retire_judged(&mut self, judged: SpareJudged<'_>) -> Result<Retired, Unsettled> {
        let SpareJudged {
            request,
            read,
            record,
            served,
            plan,
        } = judged;
        if let Some(served) = &served {
            self.pass_version(served).map_err(Unsettled::ahead)?;
        }
        let (record, writes) = match plan {
            SparePlan::Remove(receipt) => {
                let fenced = self.fence(receipt.as_ref(), request.volume);
                fenced.map_err(Unsettled::ahead)?;
                let removed = self.client.retire(&record, request);
                let removed = removed.map_err(|error| Unsettled::ahead(error.into()))?;
                (removed, true)
            }
            SparePlan::Retire => (record, true),
            SparePlan::Settle => (record, false),
        };
        let mut noted = Noted::default();
        if writes {
            (self.write_retired(&read, &mut noted)).map_err(Unsettled::at)?;
        }
        let settled = self.settle_on(&record, request.volume, &mut noted);
        settled.map_err(Unsettled::behind)
    }

    /// RETIRE-AFTER-ISSUED-CREATE for a retirement step over `held`, a volume record that names `shard` and that the
    /// shard record names in no role: for a record short of active, one read of the shard's replacement receipt, and
    /// [`ReconcileError::Conflict`] while it reads issued. A shard with no receipt has none issued. A record at or
    /// past active takes no read.
    fn unissued(&mut self, shard: Shard, held: &VolumeRecord) -> Result<(), ReconcileError> {
        if held.state >= VolumeState::Active {
            return Ok(());
        }
        match self.receipt(shard)? {
            Some(receipt) if receipt.value().phase == Phase::Issued => {
                Err(ReconcileError::Conflict)
            }
            Some(_) | None => Ok(()),
        }
    }

    fn write_retired(
        &mut self,
        read: &Read<VolumeRecord>,
        noted: &mut Noted,
    ) -> Result<(), ReconcileError> {
        let next = VolumeRecord {
            state: VolumeState::Retired,
            ..ended_live(read.value())
        };
        let written = self.client.replace(read, next);
        noted.volume = Some(Touched::wrote(read, &written));
        written?;
        Ok(())
    }

    /// `settle_on` establishes RETIRED-IS-FINAL through an exact-version shard write over `record`, which clears
    /// `volume` from the spare slot, after the caller observes `volume` at or beyond [`VolumeState::Retired`] and
    /// `record` naming another volume active.
    fn settle_on(
        &mut self,
        record: &Read<ShardRecord>,
        volume: VolumeId,
        noted: &mut Noted,
    ) -> Result<Retired, ReconcileError> {
        let next = ShardRecord {
            spare: record.value().spare.filter(|&(spare, _)| spare != volume),
            ..*record.value()
        };
        let written = self.client.replace(record, next);
        noted.shard = Some(Touched::wrote(record, &written));
        written?;
        Ok(Retired {
            shard: record.value().shard,
            volume,
        })
    }
}

/// [`Reconciler::judge_spare`] uses these reads to select the [`SparePlan`] that [`Reconciler::retire_judged`]
/// executes.
pub(crate) struct SpareJudged<'r> {
    request: &'r Retirement,
    read: Read<VolumeRecord>,
    record: Read<ShardRecord>,
    served: Option<Read<VolumeRecord>>,
    plan: SparePlan,
}

/// The writes of one case of [`Reconciler::retire_spare`], in the order [`Reconciler::retire_judged`] issues them.
#[expect(
    clippy::large_enum_variant,
    reason = "a retirement step builds one plan and moves it once"
)]
enum SparePlan {
    /// Case 1: When the volume record is at or past retired, the step issues the settling shard write. A named
    /// spare takes this plan for every value of the volume record's shard field. A volume outside the spare slot
    /// takes it when the volume record names the step's shard.
    Settle,
    /// Case 2: When the shard record names the volume spare, the volume record is short of retired and names the
    /// step's shard, the step writes the receipt back if it records the volume (SUPERSESSION-FENCE), removes the
    /// spare, writes the retired state and issues the settling shard write.
    Remove(Option<Read<Receipt>>),
    /// Case 3: When the volume is outside the shard record's active and spare slots and the volume record is short
    /// of retired and names the step's shard, the step writes the retired state and issues the settling shard write.
    Retire,
}

impl SpareJudged<'_> {
    pub(crate) fn volume(&self) -> &VolumeRecord {
        self.read.value()
    }
}

/// [`Unsettled`] records the write failure that ended a [`Reconciler::retire_judged`] call and what that failure
/// leaves of the volume's retirement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unsettled {
    /// The error of the write that ended the call.
    pub(crate) error: ReconcileError,
    /// True when the volume's record reads retired or the call's retired-state write can still commit. When
    /// false, the writes of this call leave the record short of retired. A retired state the record later holds
    /// then comes from another writer, or from an earlier call of the same caller whose retired-state write
    /// returned an unknown outcome and commits later.
    pub(crate) retires: bool,
}

impl Unsettled {
    /// The fence or the spare's removal failed, and the call ended ahead of its retired-state write.
    fn ahead(error: ReconcileError) -> Self {
        let retires = false;
        Self { error, retires }
    }

    /// The retired-state write failed. Its commit stays possible where [`ReconcileError::may_commit`] reads true.
    fn at(error: ReconcileError) -> Self {
        let retires = error.may_commit();
        Self { error, retires }
    }

    /// The settling shard write failed. It follows a volume record at or past retired.
    fn behind(error: ReconcileError) -> Self {
        let retires = true;
        Self { error, retires }
    }
}

/// What the receipt of an earlier replacement holds for a step that starts a later one.
enum Prior {
    /// A token outcome the shard needs: an issued attempt whose create may have made a volume, or a recorded volume
    /// that the shard record names in no role and whose record is short of retired.
    Unresolved,
    /// A recorded volume that the step's shard read names. The receipt is superseded only while the shard record
    /// still names the volume (SUPERSESSION-FENCE).
    Named,
    /// No token outcome the shard needs: the receipt's attempt is open, or its recorded volume, which the step's
    /// shard read names in no role, reads at or beyond [`VolumeState::Retired`].
    Settled,
}

/// `held` when it records the creation of `record`: the same shard, generation, active volume, owner, `B`,
/// `C_page`, namespace and reach.
fn created(
    held: Read<ShardRecord>,
    record: &ShardRecord,
) -> Result<Read<ShardRecord>, ReconcileError> {
    let creation = |r: &ShardRecord| {
        (
            r.shard,
            r.generation,
            r.active,
            r.owner,
            r.pages,
            r.page_cap,
            r.namespace,
            r.reach,
        )
    };
    (creation(held.value()) == creation(record))
        .then_some(held)
        .ok_or(ReconcileError::Conflict)
}

/// Whether `held` keeps the state the cache's provisioning path wrote, lineage and modification included, with its
/// whole attachment history, no recorded pair, a zero fence and a layout [`Layout::check_floor`] admits.
fn provisioned(held: &VolumeRecord) -> bool {
    held.pairs.is_empty() && held.uncompacted() && held.fence == 0 && origin_intact(held)
}

/// NAMED-AT-CREATE: a volume record created by `provisioning` names its shard from its first version.
fn provisioning(shard: Shard, volume: VolumeId, layout: Layout) -> VolumeRecord {
    VolumeRecord {
        volume,
        state: VolumeState::Provisioning,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout,
        next: 0,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: Vec::new(),
        shard: Some(shard),
    }
}

pub(crate) fn first_volume(
    (shard, volume): (Shard, VolumeId),
    layout: Layout,
    (host, era): (Host, u32),
    instance: Option<InstanceId>,
) -> VolumeRecord {
    VolumeRecord {
        state: VolumeState::Fresh,
        next: 1,
        events: Vec::from([first_attach(host, era, instance)]),
        ..provisioning(shard, volume, layout)
    }
}

fn first_attach(host: Host, era: u32, instance: Option<InstanceId>) -> AttachmentEvent {
    AttachmentEvent {
        seq: 0,
        kind: EventKind::Attach,
        host,
        era,
        instance,
    }
}

fn first_instance(reach: Reach, instance: Option<InstanceId>) -> Result<(), ReconcileError> {
    (reach == Reach::Shared || instance.is_some())
        .then_some(())
        .ok_or(ReconcileError::Conflict)
}

fn clean(record: &ShardRecord) -> Result<(), ReconcileError> {
    let unclean = record.spare.is_some()
        || record.standby.is_some()
        || record.checkpoint.is_some()
        || record.attempts != 0
        || record.cut != 0
        || !record.ancestry.as_slice().is_empty()
        || record.label.is_some()
        || record.binding.is_some();
    match unclean {
        true => Err(ReconcileError::Unclean),
        false => Ok(()),
    }
}

fn spread(record: &ShardRecord) -> Result<(), ReconcileError> {
    if record.pages.get() == 1 {
        let empty = Fencing::page_bytes(record).map(drop);
        return empty.map_err(|_| StoreError::Codec(CodecError::Field).into());
    }
    let entries = capacity(record) / u64::from(record.pages.get());
    let entries = u16::try_from(entries).unwrap_or(u16::MAX);
    if entries >= SPREAD_ENTRIES {
        return Ok(());
    }
    let small = SmallPages {
        pages: record.pages,
        entries,
        least: SPREAD_ENTRIES,
    };
    Err(StoreError::Codec(CodecError::SmallPages(small)).into())
}

fn creatable(layout: &Layout, era: u32) -> Result<(), ReconcileError> {
    layout.check_created().map_err(ReconcileError::Layout)?;
    (era >= MIN_ERA)
        .then_some(())
        .ok_or(ReconcileError::Conflict)
}

/// `held` is foreign only when it names a shard other than `shard`. [`belongs`] requires a named shard for a
/// retirement. `flip::volume_state` treats a holder's volume as foreign only when the volume names a different shard
/// (HOLD-UNDER-NAMED-SHARD in [`flip`](crate::failover::flip)).
pub(crate) fn foreign(held: &VolumeRecord, shard: Shard) -> bool {
    held.shard.is_some_and(|named| named != shard)
}

/// The volume record [`Reconciler::reserve`] reserves a census slot on: fresh or active, and with its origin intact.
pub(crate) fn reservable(held: &VolumeRecord) -> bool {
    origin_intact(held) && matches!(held.state, VolumeState::Fresh | VolumeState::Active)
}

/// A provisioned volume with no lineage, no modification record and a layout at the floor.
fn origin_intact(held: &VolumeRecord) -> bool {
    held.source == CreationSource::Provisioned
        && held.lineage == Lineage::None
        && held.modification.is_none()
        && held.layout.check_floor().is_ok()
}

/// Whether `request` names the generation after `record`'s, the one a replacement of its active volume activates at.
fn next_generation(record: &ShardRecord, request: Request) -> bool {
    record.generation.get().checked_add(1) == Some(request.generation.get())
}

pub(crate) fn flip_pends(tenure: &ShardRecord, receipt: &Receipt) -> bool {
    let named = |(spare, _)| receipt.phase == Phase::Created(spare);
    tenure.spare.is_some_and(named) && next_generation(tenure, receipt.request)
}

/// `awaits` returns true when `receipt` records the volume of `held` or can still adopt that volume. While the receipt
/// reads issued, every volume of its shard waits.
fn awaits(receipt: &Receipt, held: &VolumeRecord) -> bool {
    match receipt.phase {
        Phase::Issued => true,
        Phase::Created(volume) => volume == held.volume,
        Phase::Open => {
            held.state == VolumeState::Provisioning
                && held.events.is_empty()
                && held.layout == receipt.layout
        }
    }
}

/// The receipt at the attempt after `current`'s, held while `others` other volumes of the AZ are impaired or lost and
/// the receipt is unreleased, and open otherwise (CORRELATED-HOLD).
fn next_attempt(current: &Receipt, others: usize) -> Result<Receipt, ReconcileError> {
    Ok(Receipt {
        attempt: current
            .attempt
            .checked_add(1)
            .ok_or(ReconcileError::Conflict)?,
        phase: Phase::Open,
        held: others > 0 && !current.released,
        fence: None,
        ..current.clone()
    })
}

/// STANDBY-TENURE: the shard record's reach is [`Reach::Shared`] and it names `volume` active, under an owner other
/// than `host`, at `E > 0`.
fn standby_tenure(tenure: &ShardRecord, volume: VolumeId, host: Host) -> bool {
    tenure.reach == Reach::Shared
        && tenure.active == volume
        && tenure.owner != host
        && tenure.attempts > 0
        && tenure.storable()
}

pub(crate) fn reclaims(record: &ShardRecord, volume: VolumeId) -> Result<(), ReconcileError> {
    shared(record)?;
    if record.active != volume {
        return Err(ReconcileError::Conflict);
    }
    Ok(())
}

fn shared(record: &ShardRecord) -> Result<(), ReconcileError> {
    match record.reach {
        Reach::Shared if record.storable() => Ok(()),
        Reach::Shared => Err(ReconcileError::Conflict),
        Reach::Instance | Reach::Attached => Err(ReconcileError::SingleReach),
    }
}

/// Admits a shard record of single reach in a format this build writes.
fn single(record: &ShardRecord) -> Result<(), ReconcileError> {
    (record.reach != Reach::Shared && record.storable())
        .then_some(())
        .ok_or(ReconcileError::Conflict)
}

fn drives(receipt: &Receipt, tenure: &ShardRecord) -> Result<(), ReconcileError> {
    match tenure.reach {
        Reach::Instance | Reach::Attached if receipt.judged.is_some() => single(tenure),
        _ => shared(tenure),
    }
}

pub(crate) fn marks(receipt: &Receipt, tenure: &ShardRecord) -> Result<(), ReconcileError> {
    single(tenure)?;
    let judged = receipt.judged == Some(JudgedTenure::of(tenure));
    (judged && next_generation(tenure, receipt.request))
        .then_some(())
        .ok_or(ReconcileError::Stale)
}

fn past(judged: &JudgedTenure, mark: &JudgedTenure) -> bool {
    judged.attempts > mark.attempts
        || (judged.attempts == mark.attempts && judged.committed && !mark.committed)
}

/// `standby_successor` builds a candidate successor to `held` for a standby attach of `host` at `era`.
/// Each live attach of `held` that binds no instance takes the one instance `binding.unbound` names for its host.
/// The pushed attach entry binds `binding.instance`.
/// The successor omits the gone entries [`shed_of`] selects, and the second value returned is their count.
///
/// The result is [`ReconcileError::Conflict`] in each of these cases:
/// - `binding.listing` holds a row that fails [`InstanceId::new`] or equals `binding.instance`;
/// - [`bind_listed`] returns `Conflict`;
/// - `held.next` is `u32::MAX`;
/// - `held` has `MAX_EVENTS` entries and `binding.listing` is absent or leaves no gone entry to remove;
/// - `alone` is false and no removal leaves a row for each owed mark ([`Shed`]).
///
/// `standby_successor` propagates [`ReconcileError::RowUnlisted`] from [`bind_listed`].
///
/// The pushed entry may bind an instance that another attach or ended entry of the successor binds: the successor
/// rule refuses that write (`VolumeRecord::succeeds`), and [`Reconciler::record_standby`] reads the refusal as
/// its own ([`binding_refusal`]).
fn standby_successor(
    held: &VolumeRecord,
    (tenure, alone): (&ShardRecord, bool),
    host: Host,
    era: u32,
    binding: &Binding<'_>,
) -> Result<(VolumeRecord, usize), ReconcileError> {
    let shown = |rows: &[String]| !omits(rows, Some(binding.instance));
    if binding.listing.is_some_and(shown) {
        return Err(CONFLICT);
    }
    let filled = bind_stated(held, host, binding)?;
    let entry = (host, Some(binding.instance));
    let fence = (tenure, alone, binding.unbound);
    let shed = shed_of(&filled, entry, fence, binding.listing, binding.stated)?;
    if !alone && !shed.roomy {
        return Err(CONFLICT);
    }
    let next = successor(&filled, &shed.gone, entry, era).ok_or(CONFLICT)?;
    Ok((next, shed.gone.len()))
}

fn successor(
    filled: &VolumeRecord,
    gone: &[u32],
    (host, instance): (Host, Option<InstanceId>),
    era: u32,
) -> Option<VolumeRecord> {
    let mut next = filled.clone();
    next.events.retain(|event| !gone.contains(&event.seq));
    let seq = next.push(EventKind::Attach, host, era)?;
    let pushed = next.events.iter_mut().rfind(|event| event.seq == seq)?;
    pushed.instance = instance;
    Some(next)
}

/// `gone` holds the sequence numbers of the gone entries a standby's first record removes.
/// `roomy` is true when the successor holds a row for each mark that the takeover fence owes. [`mark_room`] exempts
/// the attaching host alone. [`attach_fits`] exempts the attaching host and each other enrolled live host in turn.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Shed {
    pub(crate) gone: Vec<u32>,
    pub(crate) roomy: bool,
}

fn sheddable<'a>(
    filled: &'a VolumeRecord,
    host: Host,
    listing: &'a [String],
) -> impl Iterator<Item = usize> + 'a {
    let live = move |gone: InstanceId| {
        let binds = |(seq, _): (u32, Host)| {
            (filled.event(seq)).is_some_and(|event| event.instance == Some(gone))
        };
        filled.live_attaches().any(binds)
    };
    let sheds = move |gone: InstanceId| omits(listing, Some(gone)) || live(gone);
    (filled.removable_gone(host)).filter(move |&at| filled.events[at].instance.is_some_and(sheds))
}

/// `sheds` returns true when `filled` holds fewer than [`MAX_EVENTS`] entries or [`sheddable`] yields an entry.
/// When `sheds` returns false, the row limit blocks the first record of `host`.
pub(crate) fn sheds(filled: &VolumeRecord, host: Host, listing: &[String]) -> bool {
    filled.events.len() < MAX_EVENTS || sheddable(filled, host, listing).next().is_some()
}

fn shed_rank(
    filled: &VolumeRecord,
    at: usize,
    (host, instance): (Host, Option<InstanceId>),
    (rows, stated): (&[Peer], &[Peer]),
) -> (bool, bool, usize) {
    let gone = &filled.events[at];
    let mut older = filled.events[..at].iter().rev();
    let older = older.find(|event| event.host == gone.host);
    let kept =
        older.is_some_and(|event| event.kind == EventKind::Gone && event.instance == gone.instance);
    let names = || {
        relist_ready(filled, gone.host, rows, stated, &[]).is_some_and(|(seq, _)| seq == gone.seq)
    };
    let witness = gone.host != host && gone.instance != instance && !kept && names();
    (filled.shed_closes(at, Some(host)), witness, at)
}

fn first_choice(items: &[u32], size: usize, holds: impl Fn(&[u32]) -> bool) -> Option<Vec<u32>> {
    let mut at: Vec<usize> = (0..size).collect();
    let mut chosen = Vec::with_capacity(size);
    while size <= items.len() {
        chosen.clear();
        chosen.extend(at.iter().map(|&position| items[position]));
        if holds(&chosen) {
            return Some(chosen);
        }
        let moves = (0..size).rfind(|&slot| at[slot] < items.len() - size + slot)?;
        at[moves] += 1;
        for slot in moves + 1..size {
            at[slot] = at[slot - 1] + 1;
        }
    }
    None
}

/// `rows_spare` counts events in place to test a sufficient condition for [`marks_fit`]. It returns true when
/// `held` has a free row and a free sequence number for `entries` new entries and for one mark of each attach
/// or ended entry.
pub(crate) fn rows_spare(held: &VolumeRecord, entries: usize) -> bool {
    let marked =
        |event: &&AttachmentEvent| matches!(event.kind, EventKind::Attach | EventKind::Ended);
    let pushes = entries + held.events.iter().filter(marked).count();
    let rows_free = MAX_EVENTS.saturating_sub(held.events.len());
    let numbered = u32::try_from(pushes).is_ok_and(|pushes| held.next < u32::MAX - pushes);
    pushes <= rows_free && numbered
}

pub(crate) fn shed_of(
    filled: &VolumeRecord,
    entry: (Host, Option<InstanceId>),
    (tenure, alone, rows): (&ShardRecord, bool, &[Peer]),
    listing: Option<&[String]>,
    stated: &[Peer],
) -> Result<Shed, ReconcileError> {
    let owner = tenure.owner;
    let least = usize::from(filled.events.len() >= MAX_EVENTS);
    if listing.is_some_and(|shown| !omits(shown, entry.1)) {
        return Err(CONFLICT);
    }
    if rows_spare(filled, 1) {
        let gone = Vec::new();
        return Ok(Shed { gone, roomy: true });
    }
    let own = filled
        .latest_entry(owner)
        .and_then(|(_, event)| event.instance);
    let own = own.or_else(|| row_of(rows, owner));
    let shown = listing.unwrap_or(UNREAD);
    let roomy = |gone: &[u32]| {
        let Some(next) = successor(filled, gone, entry, 0) else {
            return false;
        };
        let leaves = |gone| omits(shown, Some(gone)) && !admits(&next, rows, gone);
        match alone {
            true => mark_room(&next, (entry.0, owner), own, rows, shown),
            false => attach_fits(&next, tenure, entry.0, leaves),
        }
    };
    let Some(listing) = listing else {
        let gone = Vec::new();
        let roomy = least == 0 && roomy(&gone);
        return (least == 0).then_some(Shed { gone, roomy }).ok_or(CONFLICT);
    };
    let without = |gone: &[u32]| {
        let mut rest = filled.clone();
        rest.events.retain(|event| !gone.contains(&event.seq));
        rest
    };
    let ranked = |rest: &VolumeRecord| {
        let mut order: Vec<usize> = sheddable(rest, entry.0, listing).collect();
        order.sort_by_key(|&at| shed_rank(rest, at, entry, (rows, stated)));
        order
            .into_iter()
            .map(|at| rest.events[at].seq)
            .collect::<Vec<u32>>()
    };
    let mut chain: Vec<u32> = Vec::new();
    let mut found = roomy(&chain) && least == 0;
    while !found {
        let Some(&seq) = ranked(&without(&chain)).first() else {
            break;
        };
        chain.push(seq);
        found = roomy(&chain);
    }
    let candidates = ranked(filled);
    let removable = |gone: &[u32]| {
        let mut rest = filled.clone();
        gone.iter().all(|&seq| {
            let found = sheddable(&rest, entry.0, listing).find(|&at| rest.events[at].seq == seq);
            found.map(|at| rest.events.remove(at)).is_some()
        })
    };
    let fits = |gone: &[u32]| removable(gone) && roomy(gone);
    // Each removal changes `rest` for the next `sheddable` check, so a failed greedy chain leaves other choices
    // open.
    let most = match found {
        true => chain.len(),
        false => least + marks_owed(filled, |live| live == entry.0).len() + 1,
    };
    let fewer = (least..most).find_map(|size| first_choice(&candidates, size, fits));
    if let Some(gone) = fewer.or_else(|| found.then(|| chain.clone())) {
        return Ok(Shed { gone, roomy: true });
    }
    chain.truncate(least);
    let (enough, roomy) = (chain.len() == least, false);
    enough
        .then_some(Shed { gone: chain, roomy })
        .ok_or(CONFLICT)
}

/// `bind_listed` returns a copy of `held` whose unbound live attaches each bind the instance [`row_of`] gives.
/// The copy is sound when [`bindings_hold`] passes for it and [`of_another`] reads no given instance as another
/// host's.
///
/// `bind_listed` returns [`ReconcileError::RowUnlisted`] when:
/// - the copy is sound, `held` has an unbound live attach, and `listing`
///   contains either an invalid ID or a valid ID that neither the copy binds nor [`looked_up`] accepts;
/// - the copy is not sound and `listing` holds a row that no attach or ended entry of `held` binds.
///
/// `bind_listed` returns [`ReconcileError::Conflict`] when the copy is not sound under any other `listing`.
/// Two wrong rows pass when every ID in `listing` is one that those rows or the copy's other bindings name.
pub(crate) fn bind_listed(
    held: &VolumeRecord,
    rows: &[Peer],
    listing: Option<&[String]>,
    stated: &[Peer],
) -> Result<VolumeRecord, ReconcileError> {
    let listed = listing.unwrap_or_default();
    let mut filled = held.clone();
    let (mut binds, mut collides) = (false, false);
    for (seq, live) in held.live_attaches() {
        let entry = filled.events.iter_mut().find(|event| event.seq == seq);
        let entry = entry.ok_or(CONFLICT)?;
        if entry.instance.is_none() {
            let given = row_of(rows, live);
            let another = |given| of_another(held, rows, listed, stated, live, given);
            collides |= given.is_some_and(another);
            entry.instance = given;
            binds = true;
        }
    }
    let fills = bindings_hold(&filled) && !collides;
    let accounted = |row: InstanceId| match fills {
        true => bound(&filled, row) || looked_up(held, rows, row),
        false => bound(held, row),
    };
    let stranger = || {
        let unaccounted = |id: &String| InstanceId::new(id).is_none_or(|row| !accounted(row));
        listed.iter().any(unaccounted)
    };
    if (binds || !fills) && stranger() {
        return Err(ReconcileError::RowUnlisted);
    }
    fills.then_some(filled).ok_or(CONFLICT)
}

/// `end_refused` returns `true` when the end of `host`'s unbound live attach returns
/// [`ReconcileError::RowUnlisted`]:
/// - `listing` holds an invalid ID, or a valid ID that no attach or ended entry of `held` binds and that
///   [`looked_up`] rejects;
/// - [`row_of`] gives `host` an instance that [`of_another`] reads as another host's.
pub(crate) fn end_refused(
    held: &VolumeRecord,
    rows: &[Peer],
    listing: &[String],
    stated: &[Peer],
    host: Host,
) -> bool {
    let accounted = |row: InstanceId| bound(held, row) || looked_up(held, rows, row);
    let stray = |id: &String| InstanceId::new(id).is_none_or(|row| !accounted(row));
    let another = |own| of_another(held, rows, listing, stated, host, own);
    listing.iter().any(stray) || row_of(rows, host).is_some_and(another)
}

pub(crate) fn bind_stated(
    held: &VolumeRecord,
    host: Host,
    binding: &Binding<'_>,
) -> Result<VolumeRecord, ReconcileError> {
    let filled = bind_listed(held, binding.unbound, binding.listing, binding.stated)?;
    let own = misstated(binding.stated, host, binding.instance);
    if own || fills_misstated(held, binding.unbound, binding.listing, binding.stated) {
        return Err(ReconcileError::RowMismatch);
    }
    Ok(filled)
}

/// The predicate tests whether `binding.stated` contradicts either the candidate row (`host`,
/// `binding.instance`) or a row from `binding.unbound` that fills an unbound live entry of `held`.
pub(crate) fn bind_misstated(held: &VolumeRecord, host: Host, binding: &Binding<'_>) -> bool {
    let own = misstated(binding.stated, host, binding.instance);
    own || live_misstated(held, binding.unbound, binding.stated)
}

fn live_misstated(held: &VolumeRecord, rows: &[Peer], stated: &[Peer]) -> bool {
    let given = |(seq, live): (u32, Host)| {
        let unbound = held
            .event(seq)
            .is_some_and(|event| event.instance.is_none());
        let row = row_of(rows, live).filter(|_| unbound);
        row.is_some_and(|row| misstated(stated, live, row))
    };
    held.live_attaches().any(given)
}

/// `fills_misstated` returns `true` when `stated` contradicts ([`misstated`]) a row from `rows` that fills an
/// unbound live entry of `held`, or when `stated` contradicts at least one row in `rows` and [`bind_listed`]
/// returns an error for the remaining rows.
pub(crate) fn fills_misstated(
    held: &VolumeRecord,
    rows: &[Peer],
    listing: Option<&[String]>,
    stated: &[Peer],
) -> bool {
    let trusted = uncontradicted(rows, stated);
    let refused = || bind_listed(held, &trusted, listing, stated).is_err();
    live_misstated(held, rows, stated) || (trusted.len() < rows.len() && refused())
}

pub(crate) fn end_misstated(
    held: &VolumeRecord,
    rows: &[Peer],
    listing: &[String],
    stated: &[Peer],
    host: Host,
) -> bool {
    let own = row_of(rows, host).is_some_and(|row| misstated(stated, host, row));
    let trusted = uncontradicted(rows, stated);
    own || (trusted.len() < rows.len() && end_refused(held, &trusted, listing, stated, host))
}

fn uncontradicted(rows: &[Peer], stated: &[Peer]) -> Vec<Peer> {
    let stands = |peer: &&Peer| !misstated(stated, peer.host, peer.instance);
    rows.iter().filter(stands).copied().collect()
}

/// BIND-STATED at the takeover fence: `fence_misstated` returns `true` when `held` and `peers` account for all of
/// `listing` ([`unrecorded`]) but removing the rows that `stated` contradicts ([`misstated`]) leaves a listed
/// instance unaccounted for.
pub(crate) fn fence_misstated(
    held: &VolumeRecord,
    peers: &[Peer],
    listing: &[String],
    stated: &[Peer],
) -> bool {
    let trusted = uncontradicted(peers, stated);
    trusted.len() < peers.len()
        && !unrecorded(held, peers, listing.iter())
        && unrecorded(held, &trusted, listing.iter())
}

/// `misstated` returns `true` when `stated` pairs `host` with a different instance or `instance` with a different host.
pub(crate) fn misstated(stated: &[Peer], host: Host, instance: InstanceId) -> bool {
    let contradicts = |peer: &Peer| (peer.host == host) != (peer.instance == instance);
    stated.iter().any(contradicts)
}

pub(crate) type LookedUp = (
    Vec<(Host, u32, InstanceId)>,
    Vec<(InstanceId, bool, Option<InstanceId>)>,
);

pub(crate) fn contradicted_rows(held: &VolumeRecord, peers: &[Peer], stated: &[Peer]) -> LookedUp {
    let unbound = |event: &&AttachmentEvent| {
        event.instance.is_none() && matches!(event.kind, EventKind::Attach | EventKind::Ended)
    };
    let rows = (held.events.iter().filter(unbound))
        .filter_map(|event| Some((event.host, event.seq, row_of(peers, event.host)?)));
    let (refused, looked_up): (Vec<_>, Vec<_>) =
        rows.partition(|&(host, _, row)| misstated(stated, host, row));
    let marked = |&(host, seq, row): &(Host, u32, InstanceId)| {
        let own = states(stated, host).filter(|&own| own != row);
        (row, held.live(host) == Some(seq), own)
    };
    (looked_up, refused.iter().map(marked).collect())
}

/// BIND-LISTED: `instance` is another host's where `rows` also give it to a host other than `host` whose newest
/// entry is an attach or ended entry that binds none, or where a gone entry of a host other than `host` binds it
/// and `listing` shows it. A first standby record, the end of an unbound entry and the fenced end of a displaced
/// host's unbound entry refuse to bind such an instance to `host`.
pub(crate) fn of_another(
    held: &VolumeRecord,
    rows: &[Peer],
    listing: &[String],
    stated: &[Peer],
    host: Host,
    instance: InstanceId,
) -> bool {
    let gone = |event: &AttachmentEvent| {
        event.kind == EventKind::Gone && event.host != host && event.instance == Some(instance)
    };
    let relisted = || listing.iter().any(|id| id == instance.as_str());
    let own = || states(stated, host) == Some(instance);
    lookup_of_another(held, rows, host, instance)
        || (held.events.iter().any(gone) && relisted() && !own())
}

/// `states` returns `Some(instance)` when the reports for `host` in `stated` name exactly one distinct instance.
fn states(stated: &[Peer], host: Host) -> Option<InstanceId> {
    row_of(stated, host)
}

fn lookup_of_another(held: &VolumeRecord, rows: &[Peer], host: Host, instance: InstanceId) -> bool {
    let names = |peer: &Peer| {
        peer.host != host
            && held.bound_by_lookup(peer.host)
            && row_of(rows, peer.host) == Some(instance)
    };
    rows.iter().any(names)
}

/// Whether `rows` agree on `row` for a host [`VolumeRecord::bound_by_lookup`] admits.
fn looked_up(held: &VolumeRecord, rows: &[Peer], row: InstanceId) -> bool {
    let names =
        |peer: &Peer| held.bound_by_lookup(peer.host) && row_of(rows, peer.host) == Some(row);
    rows.iter().any(names)
}

/// `row_of` returns `Some(instance)` when at least one row names `host` and all such rows name the same instance.
fn row_of(rows: &[Peer], host: Host) -> Option<InstanceId> {
    let mut named = rows
        .iter()
        .filter(|peer| peer.host == host)
        .map(|peer| peer.instance);
    let instance = named.next()?;
    named.all(|other| other == instance).then_some(instance)
}

/// BIND-AT-ATTACH over the whole of `held`: every live attach binds an instance, and instance bindings are unique
/// across the attach and ended entries. Every successor [`Reconciler::record_standby`] writes passes: the step
/// asks it of the record it read with each live attach bound, ahead of the entry it pushes, and the successor rule
/// asks the instance of each entry the write binds. The retry of [`Reconciler::record_standby`] and the zone
/// loop's attach request each require it of the record they read.
pub(crate) fn bindings_hold(held: &VolumeRecord) -> bool {
    let live_bound = held.live_attaches().all(|(seq, _)| {
        held.event(seq)
            .is_some_and(|event| event.instance.is_some())
    });
    // A record holds at most `MAX_EVENTS` entries, so each binding is compared with the bindings behind it and the
    // check allocates nothing: the zone loop's survey asks it of a waiting entry's record on every tick.
    let bound = |at: usize| {
        let event = &held.events[at];
        let binds = matches!(event.kind, EventKind::Attach | EventKind::Ended);
        event.instance.filter(|_| binds)
    };
    let entries = held.events.len();
    let unique = (0..entries).all(|at| {
        bound(at)
            .is_none_or(|instance| (at + 1..entries).all(|later| bound(later) != Some(instance)))
    });
    live_bound && unique
}

/// The error of a write that gives an entry an instance, for the step that made it. The successor rule refuses
/// such a write where another attach or ended entry of the successor binds the instance, ahead of any request.
/// After a `SuccessorRule::Events` refusal, `twice_bound` checks whether two attach or ended entries of the
/// step's successor bind one instance. Where they do, the step returns [`ReconcileError::Conflict`]. Every other
/// refusal stays the store's error.
pub(crate) fn binding_refusal(
    refused: StoreError,
    twice_bound: impl FnOnce() -> bool,
) -> ReconcileError {
    match refused {
        StoreError::Successor(SuccessorRule::Events) if twice_bound() => ReconcileError::Conflict,
        refused => ReconcileError::Store(refused),
    }
}

/// What the shard record `tenure` and the volume record `held` decide of [`enroll_standby`]'s precondition for
/// `host` with no further read: STANDBY-TENURE, and a reservable volume record that names no other shard and holds
/// the owner's pair ([`owner_recorded`]). When this is false, `enroll_standby` over the same two records refuses
/// [`StandbyRefusal::Tenure`], or
/// [`StandbyRefusal::SingleReach`] for a record of `Instance` or `Attached` reach, after its volume read and its
/// shard read, before `persist`. When it is true, the fence of coverage page 0 decides.
pub(crate) fn records_admit_standby(tenure: &ShardRecord, held: &VolumeRecord, host: Host) -> bool {
    standby_tenure(tenure, held.volume, host) && owner_recorded(held, tenure)
}

/// `Readiness` distinguishes a refusal by the shard and volume records from a failed fence check after those
/// records admit the standby.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Readiness {
    /// The records admit the standby, and the coverage page 0 fence check succeeds.
    Ready,
    /// The records admit the standby, and coverage page 0 holds a zero fence or an activated session's fence of an
    /// earlier generation. The value is [`Target::of`] the shard record the call read.
    Unfenced(Target),
    /// The records admit the standby, and coverage page 0 holds any other fence value.
    Unjudged,
    /// The records refuse the standby, and the call returns ahead of the page read.
    Refused,
}

impl Readiness {
    fn of(fence: u64, tenure: &ShardRecord) -> Self {
        let earlier = Session::is_activated(fence) && fence >> 32 < tenure.generation.get();
        if tenure.bounds_session(fence) {
            Self::Ready
        } else if fence == 0 || earlier {
            Self::Unfenced(Target::of(tenure))
        } else {
            Self::Unjudged
        }
    }
}

type Starting = (Request, bool, Cause, Option<Option<Read<Receipt>>>);

/// [`PageZero::read`] classifies the coverage page 0 fence against a shard record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageZero {
    /// The coverage page 0 fence passes the shard record's fence check.
    Fenced,
    Unfenced,
    Sealed,
    Unjudged,
}

impl PageZero {
    pub(crate) fn judge(page: &CoveragePage, tenure: &ShardRecord) -> Self {
        let formed = Fencing::page_bytes(tenure).is_ok_and(|page_bytes| {
            let limits = Limits {
                intervals: usize::MAX,
                page_bytes,
            };
            well_formed(page, 0, tenure.pages, limits)
        });
        match Self::read(page.fence, tenure) {
            Self::Unfenced | Self::Sealed if !formed => Self::Unjudged,
            reading => reading,
        }
    }

    pub(crate) fn read(fence: u64, tenure: &ShardRecord) -> Self {
        let reading = Self::of(fence, tenure);
        #[cfg(test)]
        let reading = match loss::tests::planted(loss::tests::Plant::ExitIgnoresFence) {
            true if reading == Self::Fenced => Self::Unfenced,
            _ => reading,
        };
        match reading {
            Self::Unfenced | Self::Sealed if !loss::unserved(tenure) => Self::Unjudged,
            reading => reading,
        }
    }

    fn of(fence: u64, tenure: &ShardRecord) -> Self {
        let generation = tenure.generation.get();
        let earlier = Session::is_activated(fence) && fence >> 32 < generation;
        let seal = seals(fence, generation);
        if tenure.bounds_session(fence) {
            Self::Fenced
        } else if Some(fence) == seal_over(tenure) {
            Self::Sealed
        } else if earlier || seal {
            Self::Unfenced
        } else {
            Self::Unjudged
        }
    }
}

fn identifies(hold: &HoldId, receipt: &Receipt) -> bool {
    let attempt = hold
        .attempt
        .is_none_or(|attempt| attempt == receipt.attempt);
    (receipt.request, receipt.cause) == (hold.request, hold.cause) && attempt
}

/// `seals` returns `true` when `fence` has epoch 0 and a generation at or below `generation`. Every session has an
/// epoch of at least 2, so `seals` returns `false` for a tenure's fence.
pub(crate) fn seals(fence: u64, generation: u64) -> bool {
    fence.trailing_zeros() >= 32 && fence >> 32 <= generation
}

fn seal_over(tenure: &ShardRecord) -> Option<u64> {
    next_generation_of(tenure).map(|next| next.get() << 32)
}

pub(crate) fn replaced(
    record: &ShardRecord,
    active: &VolumeRecord,
    receipt: Option<&Receipt>,
) -> bool {
    #[cfg(test)]
    if loss::tests::planted(loss::tests::Plant::ExitIgnoresReplacement) {
        return true;
    }
    let named = active.volume == record.active && active.shard == Some(record.shard);
    let created = receipt.is_some_and(|receipt| {
        receipt.request.generation == record.generation
            && receipt.phase.volume() == Some(record.active)
    });
    named && created
}

/// `standing` returns [`Standing::SingleReach`] for `Instance` or `Attached` reach. For `Shared` reach, it checks
/// `serving` only if `tenure` passes STANDBY-TENURE for `held.volume` and `host`.
fn standing<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    tenure: &ShardRecord,
    held: &VolumeRecord,
    host: Host,
) -> Result<Standing, StoreError> {
    if tenure.reach != Reach::Shared {
        return Ok(Standing::SingleReach);
    }
    let serves = standby_tenure(tenure, held.volume, host) && serving(client, held, tenure)?;
    Ok(if serves {
        Standing::Serving
    } else {
        Standing::Unserved
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// The shard record passes STANDBY-TENURE and the volume record `serving`.
    Serving,
    /// The shard record fails STANDBY-TENURE or the volume record fails `serving`.
    Unserved,
    /// The shard record's reach is `Instance` or `Attached`.
    SingleReach,
}

impl Standing {
    fn standby(self) -> Result<(), StandbyRefusal> {
        match self {
            Self::Serving => Ok(()),
            Self::Unserved => Err(StandbyRefusal::Tenure),
            Self::SingleReach => Err(StandbyRefusal::SingleReach),
        }
    }

    fn reconciled(self) -> Result<(), ReconcileError> {
        match self {
            Self::Serving => Ok(()),
            Self::Unserved => Err(ReconcileError::Conflict),
            Self::SingleReach => Err(ReconcileError::SingleReach),
        }
    }
}

/// Whether `held` shows a volume that held no tenure: provisioned, fresh, with exactly `host`'s one attach event.
pub(crate) fn unused(held: &VolumeRecord, host: Host) -> bool {
    provisioned(held) && held.state == VolumeState::Fresh && held.attached_once(host)
}

/// The part of `serving` the two records decide: the volume is the tenure's active volume by [`volume_state`],
/// which refuses a record that names another shard (HOLD-UNDER-NAMED-SHARD in [`flip`](crate::failover::flip)),
/// and its record is reservable and holds a pair of the tenure's owner ([`VolumeRecord::records_pair_of`]).
fn owner_recorded(held: &VolumeRecord, tenure: &ShardRecord) -> bool {
    volume_state(tenure, held) == Ok(VolumeState::Active)
        && reservable(held)
        && held.records_pair_of(tenure.owner)
}

fn serving<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    held: &VolumeRecord,
    tenure: &ShardRecord,
) -> Result<bool, StoreError> {
    if !owner_recorded(held, tenure) {
        return Ok(false);
    }
    Ok(tenure.bounds_session(page_fence(client, tenure.shard)?))
}

fn page_fence<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    shard: Shard,
) -> Result<u64, StoreError> {
    let page = client.read::<CoveragePage>(Key::Page(shard, 0))?;
    Ok(page.value().fence)
}

/// `held` names `shard`: the judgment of a retirement step (RETIRE-UNDER-NAMED-SHARD), and of the spare naming and
/// of a flip for the spare it activates (NAME-UNDER-NAMED-SHARD).
///
/// # Errors
///
/// [`ReconcileError::ForeignVolume`] for a record that names another shard, and for one that names none.
pub(super) fn belongs(held: &VolumeRecord, shard: Shard) -> Result<(), ReconcileError> {
    match held.shard {
        Some(named) if named == shard => Ok(()),
        Some(_) | None => Err(ReconcileError::ForeignVolume),
    }
}

/// NAME-UNDER-NAMED-SHARD for the active volume that a flip of `shard` displaces: `held` names `shard` or no
/// shard, so the flip may name `shard` on it.
///
/// # Errors
///
/// [`ReconcileError::ForeignVolume`] for a record that names another shard.
pub(super) fn nameable(held: &VolumeRecord, shard: Shard) -> Result<(), ReconcileError> {
    match held.shard {
        Some(named) if named != shard => Err(ReconcileError::ForeignVolume),
        Some(_) | None => Ok(()),
    }
}

fn written_back(error: StoreError) -> ReconcileError {
    match error {
        StoreError::Refused(Refusal::Condition) => ReconcileError::Conflict,
        error => ReconcileError::Store(error),
    }
}

fn named(record: &ShardRecord, volume: VolumeId) -> bool {
    record.active == volume || record.spare.is_some_and(|(spare, _)| spare == volume)
}

fn names(record: &ShardRecord, host: Host) -> bool {
    record.owner == host || record.standby == Some(host)
}

/// The census test of the exit under HOLD-UNDER-NAMED-SHARD (`Reconciler::entry_exits`): `census` lists `shard`'s
/// slot on `host`, and lists the slot of `named`, the shard the volume's record names, on another host or not at
/// all.
pub(crate) fn exit_slot(census: &Census, shard: Shard, named: Shard, host: Host) -> bool {
    let slot = |of: Shard| census.slot(of).map(|slot| slot.host);
    slot(shard) == Some(host) && slot(named) != Some(host)
}

/// The HOLD-UNDER-NAMED-SHARD exit uses `host`'s latest entry in `held` when that entry binds an instance and
/// `host` is unpaired in `held`.
pub(crate) fn exit_entry(held: &VolumeRecord, host: Host) -> Option<&AttachmentEvent> {
    let paired = held.pairs.iter().any(|recorded| recorded.host == host);
    let (_, entry) = held.latest_entry(host).filter(|_| !paired)?;
    entry.instance.is_some().then_some(entry)
}

pub(crate) fn exit_awaits(held: &VolumeRecord, shard: Shard, host: Host) -> bool {
    let ahead =
        |entry: &AttachmentEvent| matches!(entry.kind, EventKind::Attach | EventKind::Ended);
    foreign(held, shard) && exit_entry(held, host).is_some_and(ahead)
}

/// The record test of that exit: `other`, the record of the shard the volume's record names, names `host` in no
/// role, neither owner, standby nor holder of its spare.
pub(crate) fn exit_unnamed(other: &ShardRecord, host: Host) -> bool {
    !names(other, host) && other.spare.is_none_or(|(_, holder)| holder != host)
}

fn deposes(record: &ShardRecord, witness: &Deposition) -> bool {
    Target::of(record) == witness.target
        && record.standby == Some(witness.standby)
        && record.active == witness.volume
        && record.reach == Reach::Shared
}

/// [`Reconciler::end_deposed`] checks both shard reads against `witness`, [`mark_room`] checks the end's
/// volume record with `peers` and `listing`, and [`misstated`] detects a contradiction between `stated` and the
/// owner's row when the end binds `lookup` to that entry. `settled` names the end that the caller's two listings
/// that show neither the standby's instance nor the owner's spoke of, by its entry's sequence number and the
/// instance it binds, and is `None` where `listing` is not the later of such a pair.
struct FencedEnd<'a> {
    witness: &'a Deposition,
    lookup: Option<InstanceId>,
    peers: &'a [Peer],
    listing: &'a [String],
    settled: Option<(u32, InstanceId)>,
    stated: &'a [Peer],
    last: &'a [Peer],
    stands: &'a mut dyn FnMut() -> bool,
}

/// [`Reconciler::end_attach_bound`] supplies `(zone, rows, listing, stated)`: the caller's zone, directory rows,
/// listing, and peer statements.
type Listed<'a> = (Zone, &'a [Peer], &'a [String], &'a [Peer]);

/// Whether the pair `held` pins to `host`'s entry `seq` carries a key other than [`attachment_key`] of `seq` that
/// is no spent key. An end keeps such an entry live ([`Reconciler::end_attach`]).
// The attribute asks the compiler for the check in each caller's body: `end_ready` runs for a slot host of every
// shard a plan reads.
#[inline(always)]
fn foreign_key(held: &VolumeRecord, host: Host, seq: u32) -> bool {
    held.pinned(host, seq)
        .is_some_and(|pair| Some(pair.key) != attachment_key(seq) && !held.spent_key(pair.key))
}

/// The number of `host`'s latest entry in `held` when [`Reconciler::end_attach`] ends it as it stands: a live
/// attach that binds an instance (END-BINDS) and that no foreign key pins.
pub(crate) fn end_ready(held: &VolumeRecord, host: Host) -> Option<u32> {
    let (seq, event) = held.latest(host)?;
    let foreign_key = foreign_key(held, host, seq);
    (event.kind == EventKind::Attach && event.instance.is_some() && !foreign_key).then_some(seq)
}

/// END-BINDS: the number of `host`'s latest entry in `held` when [`Reconciler::end_attach_bound`] ends it with
/// `lookup` bound to it: the entry [`end_unbound`] admits, a live attach that binds no instance and that no
/// foreign key pins, as [`end_ready`] asks of an entry but for its instance, while no attach or ended entry of
/// `held` binds `lookup`. The last clause keeps instance bindings unique across the attach and ended entries
/// ([`bindings_hold`]): the detach of the ended entry's instance would otherwise detach the attachment another
/// entry of the record admits. A gone entry's instance is free, since two settled listings showed it detached.
pub(crate) fn end_binds(held: &VolumeRecord, host: Host, lookup: InstanceId) -> Option<u32> {
    let seq = end_unbound(held, host)?;
    (!bound(held, lookup)).then_some(seq)
}

/// The clauses of [`end_binds`] that the entry alone decides, which `end_binds` takes from here: the number of
/// `host`'s latest entry in `held` when it is a live attach that binds no instance and that no foreign key pins.
/// The end step builds from it and leaves the clause on the instance to the successor rule ([`ended_bound`]).
// The attribute asks the compiler for the two clauses in each caller's body, so `end_binds` holds no call for
// them: a plan asks `end_binds` for each stuck host of the shards it reads.
#[inline(always)]
pub(crate) fn end_unbound(held: &VolumeRecord, host: Host) -> Option<u32> {
    let (seq, event) = held.latest(host)?;
    let unbound = event.kind == EventKind::Attach && event.instance.is_none();
    (unbound && !foreign_key(held, host, seq)).then_some(seq)
}

/// Whether an attach or ended entry of `held` binds `instance`. A gone entry binds none for this rule: two settled
/// listings showed its instance detached.
pub(crate) fn bound(held: &VolumeRecord, instance: InstanceId) -> bool {
    let binds = |other: &AttachmentEvent| {
        matches!(other.kind, EventKind::Attach | EventKind::Ended)
            && other.instance == Some(instance)
    };
    held.events.iter().any(binds)
}

fn unlisted(gone: InstanceId, own: Option<InstanceId>, listings: &[&[String]]) -> bool {
    Some(gone) == own || (listings.iter()).all(|listing| omits(listing, Some(gone)))
}

pub(crate) fn shows_marked<'a>(
    held: &VolumeRecord,
    mut rows: impl Iterator<Item = &'a String>,
) -> bool {
    let of = |id: InstanceId| {
        let mut hosts = held.events.iter().map(|event| event.host);
        hosts.any(|host| (held.marked(host)).is_some_and(|(_, bound)| bound == id))
    };
    rows.any(|row| InstanceId::new(row).is_some_and(of))
}

fn mark_drops(
    held: &VolumeRecord,
    host: Host,
    leaves: impl Fn(InstanceId) -> bool,
) -> Option<Range<usize>> {
    let run = held.leading_run(&leaves);
    if run > 0 {
        let behind = held.events[1..run].iter();
        let bare = behind.take_while(|event| event.instance.is_none()).count();
        return Some(0..1 + bare);
    }
    let gone = |&at: &usize| held.events[at].instance.is_some_and(&leaves);
    let shed = held.preferred_shed(None, held.removable_gone(host).filter(gone));
    shed.map(|at| at..at + 1)
}

fn with_mark(
    held: &VolumeRecord,
    (host, era): (Host, u32),
    owed: usize,
    leaves: impl Fn(InstanceId) -> bool,
) -> Option<VolumeRecord> {
    let free = MAX_EVENTS.saturating_sub(held.events.len());
    let gone = |&at: &usize| held.events[at].instance.is_some_and(&leaves);
    let alone = || held.removable_alone(host).find(gone);
    let own = (owed > 1 && free < owed).then(alone).flatten();
    let drops = match own {
        Some(at) => at..at + 1,
        None if free == 0 => mark_drops(held, host, &leaves)?,
        None => 0..0,
    };
    let mut next = held.clone();
    next.events.drain(drops);
    next.push(EventKind::Detach, host, era)?;
    Some(next)
}

pub(crate) fn mark_successor(
    held: &VolumeRecord,
    (standby, host): (Host, Host),
    own: InstanceId,
    peers: &[Peer],
    listings: &[&[String]],
) -> Option<VolumeRecord> {
    let (_, entry) = held.latest(host)?;
    let exempt = |live| live == standby;
    let owed = marks_owed(held, exempt).len();
    let leaves = |gone| unlisted(gone, Some(own), listings);
    let next = with_mark(held, (host, entry.era), owed, leaves)?;
    let omitted = |gone| unlisted(gone, None, listings) && !admits(&next, peers, gone);
    marks_fit(&next, exempt, omitted).then_some(next)
}

pub(crate) fn mark_room(
    held: &VolumeRecord,
    (standby, host): (Host, Host),
    own: Option<InstanceId>,
    peers: &[Peer],
    listing: &[String],
) -> bool {
    let bare = |live: Host| live == host && held.enrolled(host).is_none();
    let leaves = |gone: InstanceId| {
        Some(gone) == own || (omits(listing, Some(gone)) && !admits(held, peers, gone))
    };
    marks_fit(held, |live| live == standby || bare(live), leaves)
}

fn marks_owed(held: &VolumeRecord, exempt: impl Fn(Host) -> bool) -> Vec<(u32, Host, u32)> {
    let owes = |entry: &&AttachmentEvent| {
        let latest = held.latest(entry.host).map(|(seq, _)| seq) == Some(entry.seq);
        let marked = match entry.kind {
            EventKind::Attach => true,
            EventKind::Ended => {
                entry.instance.is_some() && held.pinned(entry.host, entry.seq).is_some()
            }
            EventKind::Detach | EventKind::Force | EventKind::Gone => false,
        };
        latest && marked && !exempt(entry.host)
    };
    let owed = held.events.iter().filter(owes);
    owed.map(|entry| (entry.seq, entry.host, entry.era))
        .collect()
}

pub(crate) fn marks_fit(
    held: &VolumeRecord,
    exempt: impl Fn(Host) -> bool,
    leaves: impl Fn(InstanceId) -> bool,
) -> bool {
    let owed = marks_owed(held, exempt);
    let mut next = held.clone();
    for entry in &mut next.events {
        if owed.iter().any(|&(seq, ..)| seq == entry.seq) {
            entry.kind = EventKind::Ended;
        }
    }
    let displaced = |entry: &&AttachmentEvent| {
        let marked = held.marked(entry.host).map(|(seq, _)| seq) == Some(entry.seq);
        marked || owed.iter().any(|&(seq, ..)| seq == entry.seq)
    };
    let displaced = held.events.iter().filter(displaced);
    let displaced: Vec<InstanceId> = displaced.filter_map(|entry| entry.instance).collect();
    let leaves = |gone: InstanceId| displaced.contains(&gone) || leaves(gone);
    owed.iter().enumerate().all(|(at, &(_, host, era))| {
        let marked = with_mark(&next, (host, era), owed.len() - at, leaves);
        marked.map(|marked| next = marked).is_some()
    })
}

pub(crate) fn designable(held: &VolumeRecord, tenure: &ShardRecord, host: Host) -> bool {
    let fits = || marks_fit(held, |live| live == host, |gone| !bound(held, gone));
    tenure.standby == Some(host) || held.live(tenure.owner).is_some() || fits()
}

fn attach_fits(
    next: &VolumeRecord,
    tenure: &ShardRecord,
    host: Host,
    leaves: impl Fn(InstanceId) -> bool,
) -> bool {
    let named = |&live: &Host| live != tenure.owner && next.enrolled(live).is_some();
    let mut successors = next.live_hosts().filter(named).chain([host]);
    let fits = |successor| marks_fit(next, |live| live == successor, &leaves);
    successors.all(fits)
}

/// Whether `listing` shows the instance of `standby`: the instance that its live entry binds or, for an entry
/// that binds none, the instance that its own statement in `stated` names, and with no such statement the
/// instance of its row in `peers`, where no statement contradicts that row and no other host holds the instance.
pub(crate) fn standby_shown(
    held: &VolumeRecord,
    standby: Host,
    peers: &[Peer],
    listing: &[String],
    stated: &[Peer],
) -> bool {
    let bound = held.live(standby).and_then(|seq| held.event(seq)?.instance);
    let trusted = |row: &InstanceId| !misstated(stated, standby, *row);
    let of_other = |instance: &InstanceId| {
        let mut entries = held.events.iter().filter(|event| event.host != standby);
        let binds = |event: &AttachmentEvent| {
            matches!(event.kind, EventKind::Attach | EventKind::Ended)
                && event.instance == Some(*instance)
        };
        let names = |peer: &Peer| peer.host != standby && peer.instance == *instance;
        entries.any(binds)
            || peers.iter().any(names)
            || of_another(held, peers, listing, stated, standby, *instance)
    };
    let row = || {
        let row = row_of(peers, standby).filter(trusted);
        row.filter(|instance| !of_other(instance))
    };
    let looked_up = || states(stated, standby).or_else(row);
    let instance = bound.or_else(looked_up);
    instance.is_some_and(|instance| listing.iter().any(|id| id == instance.as_str()))
}

pub(crate) fn standby_listed(
    held: &VolumeRecord,
    standby: Host,
    own: Option<InstanceId>,
    peers: &[Peer],
    listing: &[String],
    stated: &[Peer],
) -> bool {
    let shows_own = own.is_some_and(|own| listing.iter().any(|id| id == own.as_str()));
    let read = listing.iter().all(|id| InstanceId::new(id).is_some());
    read && (standby_shown(held, standby, peers, listing, stated) || !shows_own)
}

pub(crate) fn standby_awaited(held: &VolumeRecord, standby: Host, listing: &[String]) -> bool {
    let bound = held.live(standby).and_then(|seq| held.event(seq)?.instance);
    bound.is_some_and(|bound| omits(listing, Some(bound)))
}

pub(crate) fn bindable(
    held: &VolumeRecord,
    (host, lookup): (Host, Option<InstanceId>),
    peers: &[Peer],
    listing: &[String],
    stated: &[Peer],
) -> bool {
    let live = held.latest(host).and_then(|(_, event)| event.instance);
    let free = |row| !bound(held, row) && !of_another(held, peers, listing, stated, host, row);
    live.is_some() || lookup.is_some_and(free)
}

fn unmarkable(
    held: &VolumeRecord,
    owner: Host,
    (host, lookup): (Host, Option<InstanceId>),
    peers: &[Peer],
    listing: &[String],
    (stated, last): (&[Peer], &[Peer]),
) -> bool {
    let owns = host == owner;
    let Some((seq, event)) = held.latest(host) else {
        return owns;
    };
    let unpaired = owns && held.pinned(host, seq).is_none();
    let shared = || owner_shares_instance(held, host, peers, last);
    match event.kind {
        EventKind::Attach => {
            let given = lookup.filter(|_| event.instance.is_none());
            let disowned = given.is_some_and(|row| misstated(stated, host, row));
            unpaired
                || disowned
                || !bindable(held, (host, lookup), peers, listing, stated)
                || shared()
        }
        EventKind::Ended => unpaired || event.instance.is_none() || shared(),
        EventKind::Detach | EventKind::Force | EventKind::Gone => {
            !takeover_fenced(held, owner, host)
        }
    }
}

pub(crate) fn fence_waits(held: &VolumeRecord, owner: Host, host: Host) -> bool {
    held.live(owner).is_none() && !takeover_fenced(held, owner, host)
}

pub(crate) fn takeover_fenced(held: &VolumeRecord, owner: Host, host: Host) -> bool {
    match host == owner {
        true => held.deposed(host).is_some(),
        false => held.fenced(host),
    }
}

pub(crate) fn set_barred(
    held: &VolumeRecord,
    (owner, standby): (Host, Host),
    (host, lookup): (Host, Option<InstanceId>),
    peers: &[Peer],
    listing: &[String],
    said: (&[Peer], &[Peer]),
) -> bool {
    let proof = states(said.0, standby);
    let shown = |proof: InstanceId| listing.iter().filter(move |id| *id == proof.as_str());
    if proof.is_some_and(|proof| shows_marked(held, shown(proof))) {
        return true;
    }
    let recorded = held.events.iter().map(|event| event.host);
    let mut set = core::iter::once(owner).chain(recorded.filter(|&each| each != standby));
    set.any(|each| {
        let row = if each == host {
            lookup
        } else {
            row_of(peers, each)
        };
        unmarkable(held, owner, (each, row), peers, listing, said)
    })
}

/// `UNREAD` represents a failed listing read. Its single empty string makes [`omits`] return `false` for every
/// instance ID, so the listing shows every instance present.
pub(crate) const UNREAD: &[String] = &[String::new()];

/// The fenced End ([`Reconciler::end_deposed`]) ends the owner's entry even when [`foreign_key`] identifies its key
/// as foreign.
fn deposed_end(held: &VolumeRecord, seq: u32, lookup: Option<InstanceId>) -> Option<VolumeRecord> {
    let mut next = moved(held, seq, EventKind::Ended)?;
    let entry = next.events.iter_mut().find(|entry| entry.seq == seq)?;
    entry.instance = Some(entry.instance.or(lookup)?);
    Some(next)
}

/// FLIP-MARK: `marked` returns the record that the loss flip's displaced write stores in place of `held`. Outside
/// `owner` and `kept`, `marked` ends `Attach` and `Ended` entries with their bound instance or, for a live unbound
/// `Attach`, the instance from `witness`. If the ended entry is the host's latest event, `marked` appends one `Detach`
/// for that host. `owner` is the owner the flip's shard read names. `marked` keeps its live entry, which the
/// retirement after the committed flip ends (RETIRE-ENDS in [`Reconciler::retire`]), so a takeover after a refused
/// flip still reads the owner's entry as live. If `witness` identifies an instance for the owner's live unbound
/// entry, `marked` returns `None` if `held` already binds that instance or `given` contains it. Otherwise, `marked`
/// binds the entry to that instance for retirement. `marked` preserves live entries for hosts in `kept`.
/// `marked` returns `None` when a live, unbound attach looks up an instance that `held` already binds or that an
/// earlier entry of the scan took.
fn marked(
    held: &VolumeRecord,
    witness: &Displacement,
    owner: Host,
    kept: &[Option<Host>],
) -> Option<VolumeRecord> {
    let mut next = held.clone();
    let looked_up = |host: Host, seq: u32| {
        let entry = (witness.looked_up.iter()).find(|entry| (entry.0, entry.1) == (host, seq));
        entry.map(|entry| entry.2)
    };
    let (mut ended, mut given) = (Vec::new(), Vec::new());
    for entry in &mut next.events {
        if !matches!(entry.kind, EventKind::Attach | EventKind::Ended) {
            continue;
        }
        if entry.host == owner || kept.contains(&Some(entry.host)) {
            let live = held.live(entry.host) == Some(entry.seq);
            if let Some(found) = looked_up(entry.host, entry.seq).filter(|_| live)
                && entry.instance.is_none()
            {
                if bound(held, found) || given.contains(&found) {
                    return None;
                }
                given.push(found);
                entry.instance = Some(found);
            }
            continue;
        }
        let instance = match entry.instance {
            Some(instance) => instance,
            None => {
                // END-BINDS: the successor rule gives a first instance to its host's live attach alone, so an
                // unbound ended entry and an unbound attach behind a later event of its host stay as they are. A
                // live attach whose looked-up instance another attach or ended entry binds has no mark the rule
                // admits, and the flip refuses ahead of its first write.
                let Some(found) = looked_up(entry.host, entry.seq) else {
                    continue;
                };
                if held.live(entry.host) != Some(entry.seq) {
                    continue;
                }
                if bound(held, found) || given.contains(&found) {
                    return None;
                }
                given.push(found);
                found
            }
        };
        (entry.kind, entry.instance) = (EventKind::Ended, Some(instance));
        ended.push((entry.host, entry.seq, entry.era));
    }
    ended.retain(|&(host, seq, _)| next.latest(host).is_some_and(|(latest, _)| latest == seq));
    for (at, &(host, _, era)) in ended.iter().enumerate() {
        next = with_mark(&next, (host, era), ended.len() - at, |_| true)?;
    }
    Some(next)
}

fn named_ends(
    held: &VolumeRecord,
    witness: &Displacement,
    named: &[InstanceId],
) -> Option<VolumeRecord> {
    let mut next = held.clone();
    for (seq, host) in held.live_attaches() {
        if host == witness.target.owner {
            continue;
        }
        let entry = held.event(seq)?;
        let Some(instance) = (witness.instance_of(entry)).filter(|own| named.contains(own)) else {
            continue;
        };
        if entry.instance.is_none() && bound(&next, instance) {
            return None;
        }
        let ended = next.events.iter_mut().find(|entry| entry.seq == seq)?;
        (ended.kind, ended.instance) = (EventKind::Ended, Some(instance));
    }
    Some(next)
}

/// RETIRE-ENDS: `ended_live` returns a copy of `held` in which each host's live instance-bound `Attach` entry becomes
/// `Ended` and retains its instance.
fn ended_live(held: &VolumeRecord) -> VolumeRecord {
    let mut next = held.clone();
    for entry in &mut next.events {
        let live = held.live(entry.host) == Some(entry.seq);
        if entry.kind == EventKind::Attach && entry.instance.is_some() && live {
            entry.kind = EventKind::Ended;
        }
    }
    next
}

/// END-BINDS: `held` with the entry [`end_unbound`] admits for `host` ended and bound to `lookup`, `None` where
/// it admits none. Whether an attach or ended entry of `held` binds `lookup`, the last clause of [`end_binds`],
/// is the successor rule's to judge of the write (`VolumeRecord::succeeds`), and [`Reconciler::end_attach_bound`]
/// reads its refusal as its own ([`binding_refusal`]).
fn ended_bound(held: &VolumeRecord, host: Host, lookup: InstanceId) -> Option<VolumeRecord> {
    let seq = end_unbound(held, host)?;
    let mut next = held.clone();
    let entry = next.events.iter_mut().find(|entry| entry.seq == seq)?;
    (entry.kind, entry.instance) = (EventKind::Ended, Some(lookup));
    Some(next)
}

/// DETACH-AFTER-DROP: a detach requires `host`'s latest entry in `held` to be unpinned and ended, bound to an
/// instance exclusive to `host` ([`held_elsewhere`] over `peers`, the caller's directory lookup). END-BINDS: the
/// detach witness identifies the instance the ended entry names.
pub(crate) fn detach_ready(
    held: &VolumeRecord,
    host: Host,
    peers: &[Peer],
    last: &[Peer],
) -> Option<(u32, InstanceId)> {
    let (seq, event) = held.latest_entry(host)?;
    let instance = event.instance?;
    let unpinned = event.kind == EventKind::Ended && held.pinned(host, seq).is_none();
    let shared = || held_elsewhere(held, peers, last, (host, seq), instance);
    (unpinned && !shared()).then_some((seq, instance))
}

/// `held_elsewhere` checks whether a detach of `instance`, which `host`'s entry `seq` binds, would also remove an
/// attachment another host holds: another entry of `held` binds it ([`shares_instance`]), or a host other than
/// `host` holds it through `peers` ([`lookup_holds`]).
fn held_elsewhere(
    held: &VolumeRecord,
    peers: &[Peer],
    last: &[Peer],
    (host, seq): (Host, u32),
    instance: InstanceId,
) -> bool {
    shares_instance(held, seq, instance) || lookup_holds(held, peers.iter(), last, host, instance)
}

/// A detach of `instance` would also remove an attachment another entry of `held` holds.
fn shares_instance(held: &VolumeRecord, seq: u32, instance: InstanceId) -> bool {
    held.events.iter().any(|other| {
        other.seq != seq
            && other.instance == Some(instance)
            && (other.kind == EventKind::Attach || held.pinned(other.host, other.seq).is_some())
    })
}

/// `owner_shares_instance` checks whether detaching `owner`'s instance would also detach another host's
/// attachment ([`held_elsewhere`]).
pub(crate) fn owner_shares_instance(
    held: &VolumeRecord,
    owner: Host,
    peers: &[Peer],
    last: &[Peer],
) -> bool {
    let Some((seq, entry)) = held.latest_entry(owner) else {
        return false;
    };
    let Some(instance) = entry.instance.or_else(|| row_of(peers, owner)) else {
        return false;
    };
    // `held_elsewhere` consults `last` only when the owner's entry already binds the instance.
    let last = entry.instance.map_or(&[][..], |_| last);
    held_elsewhere(held, peers, last, (owner, seq), instance)
}

/// Whether a host other than `except` holds `instance` through `peers`, the caller's directory lookup. For a host
/// that satisfies `VolumeRecord::bound_by_lookup` and is live or satisfies `VolumeRecord::records_pair_of`, a
/// detach guard treats every instance that host's rows name as held, so it reads an ambiguous lookup as a
/// binding.
fn lookup_holds<'a>(
    held: &VolumeRecord,
    mut peers: impl Iterator<Item = &'a Peer>,
    last: &[Peer],
    except: Host,
    instance: InstanceId,
) -> bool {
    let protected = |host: Host| held.live(host).is_some() || held.records_pair_of(host);
    let names =
        |peer: &Peer| peer.host != except && peer.instance == instance && protected(peer.host);
    last.iter().any(names) || peers.any(|peer| names(peer) && held.bound_by_lookup(peer.host))
}

/// DETACH-RELISTED: a relisted detach requires `host`'s latest entry in `held` to be gone. An attach or ended
/// entry of `held` that binds its instance ([`bound`]), or a host other than `host` that holds the instance through
/// `peers`, the caller's directory lookup ([`lookup_holds`]), blocks the detach. The lookup excludes each row of
/// `peers` for which `states(stated, peer.host)` returns an instance other than the entry's instance.
pub(crate) fn relist_ready(
    held: &VolumeRecord,
    host: Host,
    peers: &[Peer],
    stated: &[Peer],
    last: &[Peer],
) -> Option<(u32, InstanceId)> {
    let (seq, event) = held.latest_entry(host)?;
    let instance = event.instance?;
    let disowned = |peer: &Peer| states(stated, peer.host).is_some_and(|own| own != instance);
    let rows = (peers.iter()).filter(|peer| peer.instance == instance && !disowned(peer));
    let held_by_other = || bound(held, instance) || lookup_holds(held, rows, last, host, instance);
    (event.kind == EventKind::Gone && !held_by_other()).then_some((seq, instance))
}

fn moved(held: &VolumeRecord, seq: u32, kind: EventKind) -> Option<VolumeRecord> {
    let mut next = held.clone();
    next.events.iter_mut().find(|entry| entry.seq == seq)?.kind = kind;
    Some(next)
}

fn bound_entries(held: &VolumeRecord) -> Vec<BoundEntry> {
    let entry = |event: &AttachmentEvent| (event.host, event.seq, event.instance);
    held.events.iter().map(entry).collect()
}

fn attached_hosts(held: &VolumeRecord) -> Vec<Host> {
    let attachment = |event: &&AttachmentEvent| {
        matches!(
            event.kind,
            EventKind::Attach | EventKind::Ended | EventKind::Gone
        )
    };
    let entries = held.events.iter().filter(attachment);
    entries.map(|event| event.host).collect()
}

fn settled(timing: Settle, first: u64, second: u64) -> bool {
    let earlier = first.min(second).checked_sub(timing.requested);
    timing.settle > 0
        && first.abs_diff(second) >= timing.settle
        && earlier.is_some_and(|after| after >= timing.settle)
}

fn fenced(fence: &Fence<'_>) -> bool {
    let witness = fence.witness;
    let [first, second] = fence.listings else {
        return false;
    };
    let own = |listed: &DisplacedListing<'_>| {
        let attempt = (listed.request, listed.attempt);
        listed.volume == witness.volume && attempt == (witness.request, witness.attempt)
    };
    let empty = |listed: &DisplacedListing<'_>| listed.listing.instances.is_empty();
    let (at, later) = (first.listing.at, second.listing.at);
    [first, second]
        .into_iter()
        .all(|listed| own(listed) && empty(listed))
        && settled(fence.timing, at, later)
}

#[cfg(test)]
#[path = "reconcile_supersession_tests.rs"]
mod supersession_tests;
