//! The same-host restart sequence: the one path by which a restarted process reaches the fencing boundary (FB) on
//! the volume it owns. The sequence runs these steps in order and refuses at the first failed check:
//!
//! 1. Read the volume record, then the shard record, and refuse unless the shard record names this host as owner of
//!    this volume with `E > 0`, the volume is active under it, its record's events pass the poll's OWNER-EVENTS rule
//!    over `peers`, the volume is unmodified with a layout that `Layout::check_floor` admits, and
//!    the shard record names a checkpoint whenever it names suffixes and admits one more session, with
//!    `g < 2^32 - 1` and `E < ATTEMPTS_MAX`. At `E = 0` the volume belongs to the fresh first acquisition.
//! 2. Read the host-local record, and require it present, readable, valid, bound to this instance and this volume,
//!    and carrying the pair the volume record enrolls for this host's live attach, whose entry binds this instance
//!    or none (INSTANCE-BOUND). The live attach event stands in for the attachment ID, which only the signed
//!    assignment carries. The step ends with the two checks of a record the sequence could not complete on: the
//!    volume's layout holds the checkpoint the shard record names (`layout_holds`), and the record's page cap holds
//!    an empty coverage page (`Fencing::page_bytes`, the judgment step 9's fencing makes). Both stand behind the
//!    local record's read, so a retained refusal keeps its flip over such a record, and ahead of the first device
//!    command and the bump. Behind them, as the step's one read of the store, the coverage page at the index of
//!    the record's page count is absent or unwritten (`Fencing::count_stands`), so the count was not lowered below
//!    a page a tenure fenced (COUNT-STANDS in `storage::page_coverage`).
//! 3. Detect the driver: a held device address or device lock, which a live earlier incarnation or a bind holds, or a binding
//!    other than the userspace driver refuses. Then wait for the controller to report ready.
//! 4. Set the local record's host ID.
//! 5. Report #1: the own pair registered and the one holder of a type-2 reservation, with one record carrying the own
//!    host ID and every other registrant a recorded pair of the volume record or a registrant under the key of an
//!    attach the record ended ([`VolumeRecord::registrant`], ENDED-NEVER-RETIRES). A registrant under another key survives
//!    the self Preempt-and-Abort, so an unrecorded one refuses here, before any further command; an enrolled
//!    standby's registration survives it while the own pair stays the one holder. When Report #1 shows instead a
//!    pair the volume record read after it records for another host as the one holder, with every other registrant
//!    recorded or under an ended attach's key (`LineagePreempt::resolve_counted` over the census above), the
//!    restart takes the lineage arm of steps 6 to 9.
//! 6. Bump `E: n -> n + 1` by an exact-version compare-and-swap on the shard record read in step 1, and proceed only
//!    on its acknowledged success; the session is `g·2^32 + 2n + 2`.
//! 7. Preempt-and-Abort naming the own key, which requires Success. The lineage arm instead registers the own pair
//!    when Report #1 listed no record of it, rereads the shard record, which must still name the bumped tenure and
//!    this active volume, and issues the Preempt-and-Abort naming the own key as CRKEY and the holder's key as PRKEY.
//!    A Report #1 that lists no record of the own pair and counts `N_reg` registrants refuses the arm before step 6
//!    ([`Lineage::Full`], REGISTER-ROOM), so the arm's own Register leaves at most `N_reg` registrants. Report #1
//!    is parsed by `parse_first`: a count of `N_reg + 1` whose one row above the bound is the own pair's
//!    registration, holding nothing, reads as the table at `N_reg` with the own pair registered, the state a
//!    takeover's Register into a full table leaves until its preempt, so the arm takes it with no Register. A count
//!    of `N_reg + 1` with no row of the own host ID, or whose one own-host row is the own pair holding, the table a
//!    stopped takeover's Register leaves another host, is judged under `N_reg + 1` and refuses (FULL-ABOVE-HOLDS,
//!    `Restart::above`): `Lineage::Full` with no flip where the arm would take it, [`Check::Unobserved`] with no
//!    flip where the own pair holds beside admitted rows, and the judgment's own refusal otherwise.
//!    A handoff target, a successor whose takeover write committed with an unknown reply, and a tenure that
//!    withdrew under another host's recorded holder while the record still names it owner take this arm. A holder
//!    whose entry the takeover fence ended and marked keeps its recorded pair, so the arm takes it as any recorded
//!    holder (`VolumeRecord::recorded_beside`).
//! 8. Report #2: the own pair as the one holder, with one own record and every other registrant a recorded pair of
//!    the volume record or under an ended attach's key. `Fenced::restarted` reads Report #2 as the fencing
//!    boundary over those admitted pairs, which the tenure's serving authority starts from. The lineage arm then
//!    reads the shard record again, and that read must still name the bumped tenure and this active volume: its
//!    preempt named another host's key, and a takeover can commit over the bumped tenure while that preempt runs.
//!    That read's record is held to the one the bump committed (LAST-READ-JUDGED).
//! 9. `Fencing::fenced` fences every coverage page under the new session, so the acknowledged invalidations precede the tenure's service. In the lineage arm, [`WarmSource`] takes the checkpoint, cut and ancestry from the shard record reread after Report #2. Otherwise, it takes them from the record committed by step 6, whose bump changes only `E` from step 1.
//!
//! Invariants:
//!
//! - RecordsBeforeDevice: the sequence issues no device command before steps 1 and 2 pass, so a host that no longer
//!   owns the volume, or a volume the records retire, receives nothing from it. The one device work a caller may
//!   do ahead of the two steps is the withheld attach of its own stage (the WITHHELD invariant of
//!   `storage::device::spdk::withheld`), which resets and connects this host's own controller, with no host
//!   identifier, no reservation command and no read or write: where a caller made one, this host's own
//!   controller may have been reset and connected ahead of a refusal.
//! - INSTANCE-BOUND: step 2 and the volume record read after each Report refuse `Local::Binding` with no flip when the
//!   entry of this host's live attach binds an instance other than the holder's, so a process on an instance other
//!   than the one the reconciler recorded for the attach takes no tenure from it. An entry that binds none, an
//!   owner's first attach that no standby attach write bound, passes; `enroll_standby` applies the same rule before
//!   it persists a standby's local record.
//! - NoEpochReuse: the session comes only from the acknowledged success of this attempt's own bump. A failed bump,
//!   a timeout and a lost acknowledgment refuse, and no later read of the shard record licenses proceeding.
//! - BumpAtOwnGeneration: the bump conditions on the version of the step-1 read, so it commits only at the
//!   generation, owner and `E` that read showed.
//! - OwnBumpBeforePreempt, `NoPreemptOfForeignKey`: the lineage arm issues its Register and its preempt only after
//!   the acknowledged bump, and the preempt only after a shard read that still names the bumped tenure. The record
//!   names this host owner at that tenure, and every registration acquires the reservation only under a tenure of
//!   its own host on this volume after its own acknowledged shard-record write, so the holder's tenure lies below
//!   the bumped one: the preempted key is a predecessor's on this volume. A refused or unknown bump, a moved record
//!   and a failed reread issue no preempt; a takeover that commits between the reread and the preempt is the
//!   KEY-REUSE-EXPOSURE of `failover::takeover`. The read after Report #2 shows the tenure at that read only, and no
//!   preempt of the arm follows it: a takeover that commits after it supersedes this tenure as it supersedes any
//!   serving tenure, through its own preempt of this host's registration.
//! - NoPredecessorEffectAfterFB: the ready wait returns only after every request of the earlier incarnation ended at
//!   the card, the self Preempt-and-Abort aborts what remains under the own registration, and Report #2 confirms
//!   the own pair still holds. A write of an earlier incarnation that lands, before FB or after it as a stale
//!   attempt, carries that incarnation's session. A cold rerun's index starts empty and names only its own writes, so
//!   the read check turns such a landing into a miss; a warm rerun restores the checkpoint's entries of earlier
//!   sessions, and a read of a restored entry checks its header identity (allocation, session, version, key) and its
//!   chunk checksums before any byte is exposed, so a landing that changed the bytes misses; one that passes both
//!   carries that entry's own identity and checksummed bytes.
//! - HOST-LOSS-KEEPS-VOLUME: a step-2 refusal other than a retained refusal, and the `Local::Unenrolled` or
//!   `Local::Altered` refusal of the volume record reread at step 5 or 8, leave `flip` `None`, so a retained volume
//!   stays active through host-local faults.
//! - ACTIVATION-INERT: the sequence reads and writes no activation unit; its authority is its own acknowledged bump,
//!   so an activation record, of any tenure, changes nothing it decides.
//! - LAST-READ-JUDGED: in the lineage arm step 9 fences the pages and reads the warm source of the record the shard
//!   read behind Report #2 returned, so the arm completes only over the record its own bump committed or a lawful
//!   successor of it: a record that the successor rule of a replacement admits behind the committed one, compared
//!   under the committed record's standby, with the committed record's checkpoint and cut and no suffix of the
//!   arm's own session. [`judge_last_read`] states the rule that read's record is held to and the order of its
//!   checks; a record with several defects refuses by the first of them. The arm gives each ground its own form: a
//!   cut or a suffix end past the journal's bound, a suffix-only record and a checkpoint the volume record's layout
//!   cannot hold refuse as the arm's confirmation ([`Lineage::Confirm`] of [`Check::PastLimit`],
//!   [`Check::SuffixOnly`] and [`Check::Named`]), since none of the three carries a recovery hint alone; a page cap
//!   below the encoded empty page refuses [`Check::Coverage`] as step 9's fencing would; and a record that breaks
//!   the successor rule against the committed one, or names another checkpoint or cut than the committed one's or a
//!   suffix of the arm's own session, refuses as the arm's failed reread ([`Lineage::Reread`] of
//!   `StoreError::Successor`). Each refusal holds with the bumped target (DEVICE-FAILURE-HOLD), no page fenced and
//!   no warm source, and issues no further device command, so it does not release the reservation Report #2 showed
//!   the own pair holding. A rerun over the record as that read returned it refuses a single-reach record, a record
//!   past the bound and a suffix-only record in its step 1 and, where it passes step 1 and the local record's step,
//!   a checkpoint the layout cannot hold and a page cap below the empty page at step 2, each ahead of its device
//!   and its bump and on each such rerun, as [`Check::Reach`], [`Check::PastLimit`], [`Check::SuffixOnly`],
//!   [`Check::Named`] and [`Check::Coverage`] state. A page count lowered on that read refuses there by the
//!   successor rule, and the rerun, which reads the lowered count as its first, refuses it at step 2 where a
//!   written page stands past the count (COUNT-STANDS), so no later shared-reach restart and no later takeover
//!   adopts a count lowered below a page a tenure fenced; the fresh first acquisition and the two single-reach
//!   sequences make no such check and take the page count of their first read. The refusal of a later checkpoint,
//!   of a higher cut and of a suffix of the arm's own session holds for the run that makes it: a rerun reads the
//!   record it finds as its first, where a later checkpoint and a suffix of an earlier session are ordinary forms
//!   and no check holds them to an earlier record, so the rerun passes its two record steps and runs on, and
//!   completes over that record where its device steps and its fencing pass. The sequence drops the record that the
//!   arm's shard read ahead of its preempt returns and checks that read's tenure and active volume alone. The self
//!   preempt completes on the record its own bump committed, which differs in `E` alone from the step-1 record that
//!   step 2 judged.
//! - Every refusal issues no later device command. A refusal requests the flip only on observed evidence or
//!   exhausted counters: a volume-record trigger ([`Check::Volume`]), exhausted session counters
//!   ([`Check::Exhausted`]), a retained refusal ([`Local::Retained`]), and a Report refusal that rests on an observed
//!   registrant set ([`NotSole::observed`]): an unrecorded holder or registrant, a second own record, a reservation
//!   of another type, or a count the recorded pairs cannot account for. The flip names the step-1 read's
//!   `(g, owner, E)`, or `(g, owner, n + 1)` once the own bump committed and the client reported the commit; a
//!   bump error requests no flip. The reconciler admits the request while the record holds that value, and refuses
//!   it as stale after a racing bump. A step-1 refusal whose records show another owner or another active volume, `E = 0`, or whose reads
//!   returned no value, requests nothing, so a stale restart never retires a successor or a fresh volume. A record
//!   read that failed outside the lineage arm ([`Check::Records`]), a deposition ([`Check::Deposed`]), a suffix-only
//!   record ([`Check::SuffixOnly`]), a named checkpoint the volume's layout cannot hold at step 2 ([`Check::Named`])
//!   and every [`Check::Local`] refusal but a retained one request no flip and carry no recovery hint.
//! - DEVICE-FAILURE-HOLD: a driver refusal ([`Check::Driver`]), a device step that ends without success, whatever
//!   its status, a Report that is no observation ([`NotSole::Unreadable`], [`Check::Unobserved`]) and a bump without
//!   an acknowledged success ([`Check::Bump`]) request no flip and carry a target in [`Refused::recovery`], as a
//!   recorded holder the lineage arm cannot preempt ([`Check::RecordedHolder`]), a failed step of the lineage arm
//!   ([`Check::Lineage`]), a Report with nobody holding beside recorded registrants ([`Check::Unheld`]) and a
//!   coverage fencing refusal ([`Check::Coverage`]) do. Every refusal after the lineage arm's bump but a deposition
//!   holds this way, an observed Report #2 refusal, a failed record read and another shard's name on the volume
//!   record at the arm's volume reread included ([`Lineage::Confirm`],
//!   [`Lineage::Reread`]): the rerun's step 1 and Report #1 judge that evidence again. None of them shows
//!   volume loss, so host-local faults, store outages and unreadable Reports keep the retained volume active: host
//!   loss keeps the volume, and only observed volume loss replaces it. A hold returns no session: a hold after the
//!   acknowledged bump drops the session that bump activated, and no rerun reuses it. The sequence issues no record
//!   write after a hold; a bump of unknown outcome issued before the hold may still commit (SERIAL-ISSUE). A hold
//!   ends by one of these events:
//!   - a rerun of the sequence, the caller's, after the fault cleared: a refusal before the bump consumed no `E`, so
//!     its rerun bumps from the same `E`; a refusal after the acknowledged bump consumed one, so its rerun takes the
//!     next `E` through its own acknowledged bump (NoEpochReuse);
//!   - the named standby's takeover, whose exact-version CAS conditions on the record the hold left; a rerun that
//!     bumps, or a bump of unknown outcome that commits late, moves `E`, so a nomination of an earlier `E` refuses
//!     `Stale` and a nomination at the record's current `E` commits;
//!   - the fresh-host attach to the retained volume, while a recorded registration of another host holds, or a
//!     replacement on control-plane evidence of actual volume loss.
//!
//!   A [`Check::Unheld`] refusal recurs on every rerun while its Report does, and a takeover's Report #1 with nobody
//!   holding refuses `Holder(Unresolved)`, a designated fresh host's included, so no automatic step ends it: the
//!   volume and its evidence stay retained and the shard unavailable until an operator acts or the volume is lost. A
//!   [`Check::Coverage`] refusal of a page cap below the encoded empty page, or of a page count lowered below a
//!   written page, recurs the same way: every rerun that
//!   passes step 1 and the local record's step refuses it again ahead of its device, and every takeover of the
//!   record refuses it ahead of its compare-and-swap with no write, until an operator rewrites the record. A
//!   [`Check::RecordedHolder`] refusal at Report #1 recurs while its holder, a recorded pair of this host's own
//!   earlier attach, holds. It ends by the fresh-host attach, or by a designated standby's takeover, whose Report #1
//!   admits the holder under SUPERSEDED-TENURE-PREEMPT (`failover::takeover`). A takeover's resolution admits the
//!   recorded pairs and the non-holding registrants under an ended attach's key, as the lineage arm's does
//!   (`VolumeRecord::admitted`), so such a registrant listed beside that holder leaves the takeover its preempt.
//!   A Report #2
//!   refusal of the self preempt ends at the rerun, whose Report #1 takes the lineage arm while the record names this
//!   host owner. A [`Check::Lineage`] refusal after the arm's bump consumed one `E`, and its rerun takes the arm
//!   again at the next `E` while the recorded holder still holds. A refusal of the arm's last shard read
//!   (LAST-READ-JUDGED) follows its preempt and a Report #2 that showed the own pair holding: where it recurs, it
//!   does so at the rerun's step 1 or step 2, ahead of its bump, and takes no further `E`, and a rerun that passes
//!   both steps bumps to the next `E` and takes the self preempt while the own pair holds. A
//!   [`Lineage::Full`] refusal consumed none and recurs on every rerun while
//!   the table stays full: the ended-attach pair drop and reclaim need a serving owner past its fencing boundary, so
//!   no automatic step of this tree ends it; it ends when an operator removes a registration or another host takes
//!   over. At `N_reg + 1` another host's takeover refuses at its Report #1 as well, so that hold ends when a
//!   registration leaves the table: at `N_reg` a designated standby's takeover completes, and at `N_reg - 1` the
//!   rerun takes the arm. The heartbeat producer's caller sends `healthy = false`
//!   (`detect::beat::Header::healthy`) while this host's restart holds, so its standby's detector reads a declared
//!   failure and nominates it on the ordinary quorum while its counted votes read silent or declared and its
//!   brake on correlated declarations does not hold (DECLARED-BRAKE in `detect::host`); recovery of a held live
//!   host depends on that caller obligation.
//!   Reruns that keep failing after the bump consume `E` until step 1 refuses [`Check::Exhausted`],
//!   which requests the flip.
//! - No timing carries safety: a device step that ends without success refuses and holds, whatever deadline ended
//!   it.
//!
//! A [`ControllerEvent`] during a tenure ends the incarnation: the owner stops submitting, tears down the queues,
//! discards the index and runs the sequence again from step 1. The SPDK driver records the first such event and
//! refuses every later submit; the owner's rerun is the caller's.
//!
//! [`ControllerEvent`]: crate::storage::ControllerEvent

use crate::failover::attachments::Peer;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::{Holding, NotSole, Pair, Registrant, Report};
use crate::failover::identity::Exhid;
use crate::failover::poll::{Contradiction, Holder, contradiction, own_ended};
use crate::failover::reconcile::foreign;
use crate::failover::record::{LocalRecord, RecordError};
use crate::failover::records::{
    ATTEMPTS_MAX, Layout, NamedCheckpoint, PastLimit, Reach, Record, ShardRecord, SuccessorRule,
    VolumeRecord,
};
use crate::failover::retire::{Role, Target, Trigger};
use crate::net::ownership::Shard;
use crate::storage::checkpoint::READ_LEN;
use crate::storage::page_coverage::{FenceRefused, Fencing};
use crate::storage::store::{Client, Key, Read, Store, StoreError, WatermarkLog};
use crate::storage::{AboveBound, parse_above_bound};
use crate::storage::{
    DeviceStatus, Fenced, LineagePreempt, ReservationLimits, SelfPreempt, Session, SessionRefusal,
    SpdkAttachError, WarmSource, parse_extended_report,
};

/// Rounds of `Fencing::fence_all` a fresh activation, a restart or a takeover runs before it refuses an unresolved
/// page.
pub const FENCE_ROUNDS: usize = 4;

/// The device half of the sequence. Each method issues its step's commands. An `Ok` return follows every command's
/// terminal; an `Err` return may come while a command is outstanding, and the implementation keeps its custody.
pub trait Device {
    /// Inspects the driver before any device command.
    ///
    /// # Errors
    ///
    /// The [`Driver`] condition that forbids the start.
    fn start(&mut self) -> Result<(), Driver>;

    /// Returns once the controller reports ready. The driver reports ready only after every request of the earlier
    /// incarnation completed at the card.
    ///
    /// # Errors
    ///
    /// [`Failed`] when the controller did not become ready.
    fn ready(&mut self) -> Result<(), Failed>;

    /// Sets the controller's host identifier to `exhid` and confirms it.
    ///
    /// # Errors
    ///
    /// [`Failed`] when the identifier was not set or not confirmed.
    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed>;

    /// Takes an extended Report and returns its bytes whenever the command completed with success. The sequence's own
    /// parse and registrant checks judge the bytes, so an own-host-ID alias, a second own record and a count above
    /// the reservation limits reach [`NotSole::observed`] and keep their flip.
    ///
    /// # Errors
    ///
    /// [`Failed`] when the Report did not complete with success.
    fn report(&mut self) -> Result<Vec<u8>, Failed>;

    /// Issues the self Preempt-and-Abort.
    ///
    /// # Errors
    ///
    /// [`Failed`] when the command did not complete with success.
    fn preempt(&mut self, preempt: SelfPreempt) -> Result<(), Failed>;

    /// Registers the own pair's key: the lineage arm's Register.
    ///
    /// # Errors
    ///
    /// [`Failed`] when the Register did not complete with success.
    fn register(&mut self, own: Pair) -> Result<(), Failed>;

    /// Issues the Preempt-and-Abort naming the own key as CRKEY and the recorded holder's key as PRKEY.
    ///
    /// # Errors
    ///
    /// [`Failed`] when the command did not complete with success.
    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed>;
}

/// The host-local record the sequence reads at step 2.
pub trait LocalSource {
    fn local(&self) -> Result<LocalRecord, Local>;

    /// The record of [`local`](Self::local), with `live` judged over the decoded record. A source that reads a
    /// refusal marker judges `live` ahead of that read: it returns [`Local::Retained`] only for a record `live`
    /// passes, and the error of `live` for every other record, whatever marker stands beside it. The provided body
    /// judges `live` behind `local`, for a source whose `local` reads no marker.
    ///
    /// # Errors
    ///
    /// The errors of `local`: those that rest on no refusal marker come ahead of the error of `live`, and those of
    /// a marker's read, [`Local::Retained`] among them, behind it.
    fn local_where(
        &self,
        live: &dyn Fn(&LocalRecord) -> Result<(), Local>,
    ) -> Result<LocalRecord, Local> {
        let record = self.local()?;
        live(&record)?;
        Ok(record)
    }
}

/// A device step that ended without success: the device's status, or `None` when the device gave no status for the
/// step: no completion by the step's deadline, a refused submit or local step, or a Report whose bytes the driver
/// withheld.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failed(pub Option<DeviceStatus>);

/// A driver condition that refuses the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// This process already attached the controller's address, or another holder has its device lock.
    LiveQueues,
    /// The attach found the function bound to a driver other than `vfio-pci`.
    KernelBinding,
}

impl Driver {
    pub fn of_attach(error: &SpdkAttachError) -> Option<Self> {
        match error {
            SpdkAttachError::KernelBinding => Some(Self::KernelBinding),
            SpdkAttachError::AlreadyAttached
            | SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock) => Some(Self::LiveQueues),
            _ => None,
        }
    }
}

/// The local record's refusal at step 2; `Binding`, `Unenrolled` and `Altered` also refuse the volume record reread at
/// step 5 or 8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Local {
    Absent,
    Unreadable,
    Invalid(RecordError),
    /// INSTANCE-BOUND: the local record is bound to another instance or another volume, or the volume record's entry
    /// for this host's live attach binds an instance other than the holder's.
    Binding,
    Retained,
    /// The volume record enrolls no pair for this host's live attach.
    Unenrolled,
    /// The volume record enrolls another pair for this host's live attach.
    Altered,
    /// ENDED-GRANTS-NOTHING: `VolumeRecord::ended` returns `true` for the holder's host, so the restart refuses
    /// admission.
    Ended,
}

/// The check that refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// A volume or shard read in `records`, step 2's read of the coverage page at the record's page count, or the
    /// volume reread in `admit` outside the lineage arm's Report #2, failed.
    Records(StoreError),
    /// The step-1 shard record names another owner or another active volume, or in `admit` a `ForeignHolder`
    /// refusal's `superseded`, checked against the reread volume record before the reread's step-1 and enrollment
    /// checks, finds a later tenure whose owner's enrolled pair is the holder.
    Deposed,
    /// RECORDED-HOLDER-HOLD: a Report shows a recorded pair of another attachment holding, a live attach's or an ended
    /// one's, with every other registrant recorded or under an ended attach's key, under the shard record step 1 read
    /// naming this host, and the lineage arm does not apply: the Report is Report #2 of the self preempt, or the holder
    /// is a pair recorded for this host. The restart refuses with no flip and carries the record's target in
    /// [`Refused::recovery`]. A registrant the volume record ties to no attach keeps `NotHolding(ForeignHolder)` and
    /// its flip.
    RecordedHolder,
    /// A step of the lineage arm failed: a full registrant table before its bump, which holds with the step-1 target
    /// in [`Refused::recovery`], or a step after its acknowledged bump, which holds with the bumped target there. No
    /// later device command follows (RECORDED-HOLDER-HOLD).
    Lineage(Lineage),
    /// NO-HOLDER-HOLD: `unheld_among_recorded` accepts the Report over the pairs of the volume record reread after
    /// it: nobody holds on a conclusive count, at most one record carries the own host ID, under the own key, and every other
    /// registrant is recorded, under the shard record step 1 read naming this host. A predecessor's
    /// registration that ended after a committed takeover, a fresh path that stopped after its bump and before its
    /// Acquire, and a self preempt that unregistered its caller leave this state; none shows volume loss. The restart
    /// refuses with no flip and carries the target in [`Refused::recovery`]. It issues no Register or Acquire, so a
    /// rerun over the same reservation refuses again, and a designated host's takeover refuses `Holder(Unresolved)`
    /// with nobody holding, so the volume stays active and retained and the shard stays unavailable until an operator
    /// acts or the volume is lost. A rerun whose device step fails holds as well (DEVICE-FAILURE-HOLD).
    Unheld,
    /// Report #1 identifies another host's recorded pair as the holder. The pair pins an `Ended` entry, and
    /// `VolumeRecord::preemptable` returns false for that pair. The restart retains the volume and carries the
    /// record's target in [`Refused::recovery`].
    Unfenced,
    /// Step 1: the shard record holds `E = 0`, so the volume awaits its fresh first acquisition.
    Fresh,
    /// Step 1: the shard record names this reach, which the single-reach restart serves; the refusal comes before any
    /// bump or flip request.
    Reach(Reach),
    /// Step 1: the shard record's cut or a suffix end lies past `LSN_LIMIT + 1`, one past the last LSN this build's
    /// journal issues (`ShardRecord::within_limit`). The restart refuses before the bump or any device command. The
    /// lineage arm's shard read behind Report #2 that returns such a record refuses it under [`Lineage::Confirm`]
    /// (LAST-READ-JUDGED).
    PastLimit(PastLimit),
    /// Step 1, or at step 5 or 8 the volume record reread in `admit`: the volume record retires the volume: a state other than active under the shard record
    /// ([`Trigger::VolumeState`]), attachment events outside the owner rule of step 1 ([`Trigger::Events`]), a
    /// modification ([`Trigger::Modification`]), or a layout below the floor ([`Trigger::Layout`]).
    Volume(Trigger),
    /// Step 1: the shard record's session counters are exhausted, at `g = 2^32 - 1` or `E = ATTEMPTS_MAX`.
    Exhausted(SessionRefusal),
    /// Step 1: the shard record names suffixes and no checkpoint. The warm read replays suffixes only over a named
    /// checkpoint, so the restart refuses before any write with no flip, no recovery hint and the record unchanged;
    /// every restart and takeover of the record refuses the same way, and the shard stays unavailable until an
    /// operator rewrites the record or its volume is replaced. The lineage arm's shard read behind Report #2 that
    /// returns such a record refuses it under [`Lineage::Confirm`] (LAST-READ-JUDGED).
    SuffixOnly,
    /// Step 2, behind the local record's read: the shard record names a checkpoint the volume's layout cannot hold
    /// (`layout_holds`): a slot at or past the layout's slots, a unit count outside one slot's units, or a byte range
    /// the layout cannot address.
    /// The warm load would refuse the slot behind the bump and the fence, so the restart refuses before any write
    /// with no flip, no recovery hint and the record unchanged; a volume record keeps its layout, so every restart
    /// of the record that passes step 1 and the local record's step, and every takeover of it, refuses the same
    /// way until an operator rewrites the record or its volume is replaced. The lineage arm's shard read behind
    /// Report #2 that returns such a record refuses it under [`Lineage::Confirm`] (LAST-READ-JUDGED).
    Named,
    /// Step 1, or a volume record reread in `admit` or in the lineage arm's `attached`, that ends this host's own
    /// entry (`Local::Ended`); step 2, or at step 5 or 8 the volume record reread in `admit`: the record's entry for
    /// this host's live attach binds an instance other than the holder's (`Local::Binding`), or the record enrolls no
    /// pair or another pair for that attach (`Local::Unenrolled`, `Local::Altered`). Step 2 also refuses the local
    /// record ([`Local`]).
    Local(Local),
    /// Step 3: a host-local driver condition; holds (DEVICE-FAILURE-HOLD).
    Driver(Driver),
    /// Step 3: the controller did not report ready; holds (DEVICE-FAILURE-HOLD).
    Ready(Failed),
    /// Step 4; holds (DEVICE-FAILURE-HOLD).
    HostId(Failed),
    /// Step 5: Report #1 failed; holds (DEVICE-FAILURE-HOLD).
    FirstReport(Failed),
    /// Step 5: Report #1 refuses the own pair as the holder of a type-2 reservation among recorded registrants. An
    /// observed refusal requests the flip; [`NotSole::Unreadable`] holds (DEVICE-FAILURE-HOLD).
    NotHolding(NotSole),
    /// A Report that is no observation; holds (DEVICE-FAILURE-HOLD). Two judgments reach it.
    ///
    /// Step 5 or 8, under reservation limits wider than `N_reg` and a bound below `MAX_REGISTRANTS`: the Report
    /// counts more registrants than `N_reg`, and the pairs admitted under the volume record it was judged against,
    /// the step-1 record or the record `admit` reread after the Report, with the own pair account for every listed
    /// pair and the count (the over-bound rule of `Report::verdict`).
    ///
    /// Step 5, under limits equal to `N_reg`, as attach requires, at any `N_reg` (FULL-ABOVE-HOLDS): Report #1
    /// counts `N_reg + 1`, the own pair holds, and every other row is a recorded pair or a registration under an
    /// ended attach's key. `Restart::above` judges that Report under `Bounds::one_above`, where its count stands
    /// within the bound and each row is judged by its pair alone: a recorded pair listed on two controllers beside
    /// the own holder refuses here as well. Under those limits the parser refuses a count of `N_reg + 2` or more at
    /// Report #1, and every count above `N_reg` at Report #2, before it reads a row, as `NotHolding(Excess)` and
    /// `NotSole(Excess)`.
    Unobserved,
    /// Step 6: the bump returned no acknowledged success; holds (DEVICE-FAILURE-HOLD).
    Bump(StoreError),
    /// Step 7; holds (DEVICE-FAILURE-HOLD).
    Preempt(Failed),
    /// Step 8: Report #2 failed; holds (DEVICE-FAILURE-HOLD).
    SecondReport(Failed),
    /// Step 8: Report #2 refuses the own pair as the holder among recorded registrants. An observed refusal requests
    /// the flip; [`NotSole::Unreadable`] holds (DEVICE-FAILURE-HOLD).
    NotSole(NotSole),
    /// Step 2, behind the local record's read: the shard record's `C_page` lies below the encoded empty page
    /// (`Fencing::page_bytes`), which step 9's fencing would refuse behind the bump and every device step, or a
    /// tenure wrote the coverage page at the index of the record's page count, so the count was lowered
    /// (`Fencing::count_stands`); the restart
    /// refuses before any write and any device command, and [`Refused::recovery`] names the step-1 target. Step 9:
    /// `Fencing::fenced` refused to fence
    /// the coverage pages under the new session, and [`Refused::recovery`] names the bumped target; the lineage
    /// arm's shard read behind Report #2 that returns a record with such a `C_page` refuses the same way ahead of
    /// step 9 (LAST-READ-JUDGED). Every coverage
    /// refusal leaves `flip` `None`. A newer fence belongs to a later tenure and an unresolved page to contention. A
    /// malformed page, a `C_page` below the encoded empty page, or a page count lowered below a written page, is
    /// state of the shard's records that every replacement volume
    /// reads unchanged; the shard stays unavailable until an operator rewrites the page or the record.
    Coverage(FenceRefused),
}

/// The step of the lineage arm that refused. Each one holds with `flip` `None`. `Full` refuses before the arm's bump
/// and [`Refused::recovery`] names the step-1 target; every other one follows the arm's acknowledged bump and names
/// the bumped target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lineage {
    /// REGISTER-ROOM: Report #1 lists no record of the own pair and counts `N_reg` registrants, or `N_reg + 1` whose
    /// every row the arm's checks admit (FULL-ABOVE-HOLDS), so the arm's Register would raise the table above the
    /// bound. The arm refuses before its bump: no
    /// bump, no Register, no preempt and no session. The check reads the Report #1 sample and reserves no slot, so a
    /// registration that lands after Report #1 is outside it.
    Full,
    /// The Register of the own pair, which Report #1 did not list, did not complete with success.
    Register(Failed),
    /// A shard reread of the arm, before the preempt or after Report #2, names another tenure or another active
    /// volume than the bump's: the arm stops there, before its preempt or before its fencing boundary.
    Superseded,
    /// A shard reread of the arm, before the preempt or after Report #2, failed. The reread after Report #2 also
    /// refuses so, with `StoreError::Successor`, a record that, compared under the standby of the record the arm's
    /// bump committed, breaks a rule of [`Record::succeeds`] against that record, or that names another
    /// checkpoint or cut than that record's or a suffix of the arm's own session (LAST-READ-JUDGED): that read
    /// returned the record.
    Reread(StoreError),
    /// The Preempt-and-Abort of the holder's key did not complete with success.
    Preempt(Failed),
    /// The lineage arm propagates [`Check::Deposed`] directly and wraps the remaining Report #2, parse, and admission
    /// checks in `Confirm`, and with them the refusal of its volume reread ahead of the preempt behind another
    /// shard's name on the record (HOLD-UNDER-NAMED-SHARD in [`flip`](crate::failover::flip)) and
    /// [`Check::PastLimit`], [`Check::SuffixOnly`] and [`Check::Named`] of the record its shard read behind
    /// Report #2 returned (LAST-READ-JUDGED).
    Confirm(Box<Check>),
}

/// A refused restart: the check that refused, and the flip it requests, naming the `(g, owner, E)` the shard record holds.
/// `recovery` names the record's target for each refusal that holds (DEVICE-FAILURE-HOLD), whose holder a rerun's
/// Report #1 judges: the step-1 target before the bump, a full table's [`Lineage::Full`] included, the target
/// `bump_target` names for a bump error, and the bumped target after the bump. The shard record may have moved since, so the hint is an observation for the
/// fresh-host recovery that licenses no write or session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub check: Check,
    pub flip: Option<Target>,
    pub recovery: Option<Target>,
}

/// What [`Restarted::into_parts`] moves into the serving authority: the session, the fencing-boundary value, the
/// admitted pairs with the count of trailing ended-key pairs among them, the fencing, the volume record's layout with
/// the warm source built under it, and the volume record's pairs for ended attaches.
pub(crate) struct Parts {
    pub(crate) session: Session,
    pub(crate) fenced: Fenced,
    pub(crate) recorded: Vec<Pair>,
    pub(crate) late: usize,
    pub(crate) fencing: Fencing,
    pub(crate) layout: Layout,
    pub(crate) warm: Option<WarmSource>,
    pub(crate) ended: Vec<Pair>,
}

/// A restart that reached FB, or a takeover that reached its admission capability: the session of its acknowledged
/// bump or CAS, the fencing-boundary value, the recorded pairs of the volume record the sequence judged, the fencing
/// of the shard's coverage pages under the session, that volume record's layout, and the warm source the shard
/// record names under it, which move together into the serving authority. A shared-reach restart and a takeover
/// mint the value from their Report #2, which they judge against that volume record, and a single-reach restart
/// mints it from the attached driver's single-reach statement, behind its acknowledged bump.
#[derive(Debug)]
pub struct Restarted {
    pub(super) session: Session,
    pub(super) fenced: Fenced,
    pub(super) recorded: Vec<Pair>,
    /// The count of trailing pairs of `recorded` that Report #2 listed under an ended attach's key; the pairs before
    /// them are the volume record's.
    pub(super) late: usize,
    /// The pairs of the volume record that `recorded` starts with and that the record associates with an ended
    /// attach ([`VolumeRecord::ended_pairs`]).
    pub(super) ended: Vec<Pair>,
    pub(super) fencing: Fencing,
    /// The layout of the volume record `recorded` was read from. The sequence's record checks refuse a record
    /// whose layout `Layout::check_floor` refuses. The tenure's attach binds this layout, warm or cold: a
    /// checkpoint unit and a suffix block take their address from it alone.
    pub(super) layout: Layout,
    pub(super) warm: Option<WarmSource>,
    /// The restart reached FB through its lineage arm.
    pub(super) lineage: bool,
    /// The number of the attach entry for which the admission's volume reads enroll the own pair.
    pub(super) attach: Option<u32>,
    /// `fencing` and `warm` derive from the record in `read`, and `warm` reads under `layout`.
    pub(super) read: Read<ShardRecord>,
}

impl Restarted {
    /// Whether the restart reached FB through its lineage arm: its preempt named another host's recorded holder.
    pub fn lineage(&self) -> bool {
        self.lineage
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    #[cfg(test)]
    pub fn fencing(&self) -> &Fencing {
        &self.fencing
    }

    pub fn read(&self) -> &Read<ShardRecord> {
        &self.read
    }

    /// The warm source the shard record names, present when it names a checkpoint.
    #[cfg(test)]
    pub fn warm(&self) -> Option<&WarmSource> {
        self.warm.as_ref()
    }

    /// The number of the attach entry for which the admission's volume reads enroll the own pair, the entry the
    /// serving poll judges the own pair's provenance by.
    pub(crate) fn attach(&self) -> Option<u32> {
        self.attach
    }

    pub(crate) fn into_parts(self) -> Parts {
        Parts {
            session: self.session,
            fenced: self.fenced,
            recorded: self.recorded,
            late: self.late,
            fencing: self.fencing,
            layout: self.layout,
            warm: self.warm,
            ended: self.ended,
        }
    }

    /// The layout of the volume record the sequence judged, which the tenure's attach binds.
    #[cfg(test)]
    pub(crate) fn layout(&self) -> Layout {
        self.layout
    }

    /// The restart's or takeover's step 9: fences `record`'s pages under `session`, builds the warm source
    /// `record` names under `volume`'s layout, and carries that layout for an attach with no warm source. It judges
    /// the page cap through its fencing and the checkpoint against the layout nowhere: its caller judges the
    /// checkpoint `record` names against a layout ahead of the call (`layout_holds`), the takeover and the lineage
    /// arm against `volume`'s own on the read that returned `record` (LAST-READ-JUDGED).
    pub(super) fn complete<S: Store, L: WatermarkLog>(
        client: &mut Client<S, L>,
        (read, volume): (&Read<ShardRecord>, &VolumeRecord),
        (session, fenced, recorded, attach): (Session, Fenced, Vec<Pair>, Option<u32>),
        intervals: usize,
    ) -> Result<Self, FenceRefused> {
        let record = read.value();
        let fencing = Fencing::fenced(client, record, &session, intervals, FENCE_ROUNDS)?;
        let coverage = fencing
            .coverage()
            .expect("a complete fencing of a tenure not withdrawn holds its coverage");
        let warm = WarmSource::new(record, volume.layout, &session, coverage);
        let late = recorded.len().saturating_sub(volume.pairs.len());
        Ok(Self {
            session,
            fenced,
            recorded,
            late,
            ended: volume.ended_attach_pairs().copied().collect(),
            fencing,
            layout: volume.layout,
            warm,
            lineage: false,
            attach,
            read: read.clone(),
        })
    }

    #[cfg(test)]
    pub(crate) fn fenced(&self) -> &Fenced {
        &self.fenced
    }
}

/// One restart of this host's volume of `shard`.
#[derive(Debug, Clone, Copy)]
pub struct Restart<'a> {
    pub shard: Shard,
    pub holder: Holder,
    pub bounds: Bounds,
    pub limits: ReservationLimits,
    /// The verified instance of each standby host the caller expects, a host whose attach failed with no enrolled
    /// pair included, as in `Reads::peers`: step 1 admits a bound standby's live attach before its enrollment. The
    /// caller fixes it from a volume record read before the run, so an attach recorded during the run whose entry
    /// binds no instance refuses the next volume check as `Check::Volume(Events)`, which requests the flip; an entry
    /// that binds its instance admits its live attach with no peer.
    pub peers: &'a [Peer],
    /// The intervals of one key the coverage keeps on a page.
    pub intervals: usize,
}

impl Restart<'_> {
    /// Runs the sequence through `client`, the local record of `local` and `device`.
    ///
    /// # Errors
    ///
    /// [`Refused`] at the first failed check, after which the sequence issued no further device command.
    pub fn run<S: Store, L: WatermarkLog, D: Device>(
        &self,
        client: &mut Client<S, L>,
        local: &impl LocalSource,
        device: &mut D,
    ) -> Result<Restarted, Refused> {
        #[cfg(test)]
        if tests::planted(tests::Plant::StartBeforeRecords) {
            let _ = device.start();
        }
        let (shard, mut volume) = self.records(client).map_err(|check| Refused {
            check,
            flip: None,
            recovery: None,
        })?;
        let read = Target::of(shard.value());
        let refuse = |check: Check| Refused::at(check, read);

        self.judge(shard.value(), &volume, None).map_err(refuse)?;
        let own = bound(&self.holder, local, &volume);
        #[cfg(test)]
        let own = tests::step_two(own, &self.holder, local, &volume);
        let own = own.map_err(|local| refuse(Check::Local(local)))?;
        completable(shard.value(), &volume.layout).map_err(refuse)?;
        // COUNT-STANDS: step 2's last check, ahead of the first device command and the bump.
        Fencing::count_stands(client, shard.value())
            .map_err(|error| refuse(Check::Records(error)))?
            .map_err(|refusal| refuse(Check::Coverage(FenceRefused::Fencing(refusal))))?;
        // The attach entry step 1's record enrolls the own pair for, which every later volume read judges.
        let pin = (own, volume.pinned_attach(self.holder.host, own));
        // RecordsBeforeDevice: the sequence's first call on its device, made only after steps 1 and 2 passed.
        let started = device.start();
        started.map_err(|driver| refuse(Check::Driver(driver)))?;
        device
            .ready()
            .map_err(|failed| refuse(Check::Ready(failed)))?;
        device
            .set_host_id(own.exhid)
            .map_err(|failed| refuse(Check::HostId(failed)))?;
        let mut entries = vec![
            Registrant {
                cntlid: 0,
                holder: false,
                pair: own,
            };
            self.limits.registrants() as usize + 1
        ];
        let first = device
            .report()
            .map_err(|failed| refuse(Check::FirstReport(failed)))?;
        let Parsed { report, room } =
            parse_first(own, &first, self.limits, &self.bounds, &mut entries)
                .map_err(|refusal| refuse(Check::NotHolding(refusal)))?;
        if room == Room::Above {
            return Err(refuse(self.above(
                client,
                &report,
                pin,
                &mut volume,
                (shard.value(), read),
            )));
        }
        let lineage = self
            .admit(
                client,
                &report,
                pin,
                &mut volume,
                (shard.value(), read),
                Check::NotHolding,
            )
            .map_err(refuse)?;
        let fence =
            match lineage {
                None => Fence::Own(SelfPreempt::from_report(&report, &self.bounds, own).expect(
                    "a Report whose admitted holder is the own pair admits the self preempt",
                )),
                Some(preempt) => {
                    let registered = room == Room::Beside
                        || report.entries.iter().any(|entry| entry.pair == own);
                    // REGISTER-ROOM: the arm registers only into a table Report #1 shows below `N_reg`, so its own
                    // Register leaves at most `N_reg` registrants.
                    let full = !registered && report.regctl >= self.bounds.registrant_max();
                    #[cfg(test)]
                    let full = full && !tests::planted(tests::Plant::NoRoom);
                    if full {
                        return Err(refuse(Check::Lineage(Lineage::Full)));
                    }
                    Fence::Lineage {
                        preempt,
                        registered,
                    }
                }
            };
        let bumped_target = Target {
            attempts: read.attempts + 1,
            ..read
        };
        #[cfg(test)]
        if let Fence::Lineage {
            preempt,
            registered,
        } = &fence
        {
            use tests::{Plant, planted};
            if planted(Plant::NoBump) || planted(Plant::PreemptBeforeBump) {
                if !registered {
                    let _ = device.register(own);
                }
                let _ = client.read::<ShardRecord>(Key::Shard(self.shard));
                let _ = device.preempt_lineage(*preempt);
            }
            if planted(Plant::NoBump) {
                return Err(Refused::at(Check::Bump(StoreError::Unknown), read));
            }
        }
        let bumped = client
            .bump(&shard)
            .map_err(|error| Refused::at(Check::Bump(error), bump_target(&error, read)))?;
        let refuse = |check: Check| Refused::at(check, bumped_target);
        let committed = bumped.committed().clone();
        let session = Session::activate(bumped)
            .expect("step 1 refused an exhausted generation or attempt counter");
        debug_assert_eq!(session.target(), bumped_target);
        let arm = matches!(fence, Fence::Lineage { .. });
        let confirm = |check: Check| match check {
            Check::Deposed => check,
            check if arm => Check::Lineage(Lineage::Confirm(Box::new(check))),
            check => check,
        };
        match fence {
            Fence::Own(preempt) => device
                .preempt(preempt)
                .map_err(|failed| refuse(Check::Preempt(failed)))?,
            Fence::Lineage {
                preempt,
                registered,
            } => {
                if !registered {
                    device
                        .register(own)
                        .map_err(|failed| refuse(Check::Lineage(Lineage::Register(failed))))?;
                }
                #[cfg(test)]
                if tests::planted(tests::Plant::ShardRereadBeforeVolume) {
                    self.current(client, &session).map_err(refuse)?;
                }
                self.attached(client, pin).map_err(refuse)?;
                self.current(client, &session).map_err(refuse)?;
                device
                    .preempt_lineage(preempt)
                    .map_err(|failed| refuse(Check::Lineage(Lineage::Preempt(failed))))?;
            }
        }
        let second = device
            .report()
            .map_err(|failed| refuse(confirm(Check::SecondReport(failed))))?;
        let report = parse(self.limits, &second, &mut entries)
            .map_err(|refusal| refuse(confirm(Check::NotSole(refusal))))?;
        let holder = self
            .admit(
                client,
                &report,
                pin,
                &mut volume,
                (shard.value(), bumped_target),
                Check::NotSole,
            )
            .map_err(|check| match check {
                Check::Unfenced => refuse(confirm(Check::RecordedHolder)),
                check => refuse(confirm(check)),
            })?;
        // Report #2 takes no lineage arm: a resolvable holder there refuses, and the rerun's Report #1 judges it.
        if holder.is_some() {
            return Err(refuse(confirm(Check::RecordedHolder)));
        }
        let recorded: Vec<Pair> = volume.admitted(report.entries).copied().collect();
        let fenced = Fenced::restarted(&report, own, &recorded, &self.bounds)
            .expect("admit accepted Report #2 under these admitted pairs");
        // The self preempt names only the own key, and the bump changed `E` alone, so the record the bump committed
        // names the step-1 read's shard, generation, pages and manifest. The arm's preempt named another host's key,
        // and a takeover can move the record between the earlier reread and the arm's preempt, so the arm rereads the
        // record and fences from that read.
        let reread = arm;
        #[cfg(test)]
        let reread = reread && !tests::planted(tests::Plant::NoFinalReread);
        let read = if reread {
            let read = self.current(client, &session).map_err(refuse)?;
            // LAST-READ-JUDGED: the completion fences this record's pages and reads its warm source. The page cap
            // refuses as the completion's fencing would. A broken successor rule refuses as the arm's failed
            // reread, and so do the two records that pass the rule: one with another checkpoint or cut than the
            // committed record's, and one with a suffix of the arm's own session. Every other refusal holds as
            // the arm's confirmation, since none of them carries a hint alone.
            judge_last_read(read.value(), committed.value(), |record| {
                completable(record, &volume.layout)
            })
            .map_err(|ground| {
                refuse(match ground {
                    LastRead::PastLimit(past) => confirm(Check::PastLimit(past)),
                    LastRead::SuffixOnly => confirm(Check::SuffixOnly),
                    LastRead::Completion(check @ Check::Coverage(_)) => check,
                    LastRead::Completion(check) => confirm(check),
                    LastRead::Successor(rule) => {
                        Check::Lineage(Lineage::Reread(StoreError::Successor(rule)))
                    }
                })
            })?;
            read
        } else {
            committed
        };
        let restarted = Restarted::complete(
            client,
            (&read, &volume),
            (session, fenced, recorded, pin.1),
            self.intervals,
        )
        .map_err(|refused| refuse(Check::Coverage(refused)))?;
        Ok(Restarted {
            lineage: arm,
            ..restarted
        })
    }

    /// The lineage arm's shard reread: the record it returns names `session`'s target and `self.holder.volume` as
    /// active.
    /// The lineage arm rereads the volume before the shard to detect a local attachment that ended after Report #1's
    /// volume reread. If the attachment ended, `attached` returns `Check::Local(Local::Ended)` before the preempt
    /// (ENDED-GRANTS-NOTHING). The read judges the own entry alone ([`own_ended`]) and not the record's state, which
    /// step 1 and each Report's reread judge, so a record that reads retired or deleted refuses here as an active
    /// one does. It does judge the shard the record names (HOLD-UNDER-NAMED-SHARD in
    /// [`flip`](crate::failover::flip)): a record that names another shard refuses ahead of the own entry, so a
    /// name that landed behind Report #1's reread and that this read returns reaches no preempt. The read stands
    /// behind the arm's bump, so that refusal holds as every refusal there but a deposition does
    /// (DEVICE-FAILURE-HOLD): it is [`Lineage::Confirm`] of `Check::Volume(Trigger::VolumeState)`, the form a
    /// volume trigger of Report #2's reread takes in the arm, with no flip and the bumped target as the recovery
    /// hint. A name that lands behind this read is read at Report #2's reread, behind the preempt.
    fn attached<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        own: (Pair, Option<u32>),
    ) -> Result<(), Check> {
        let volume = client
            .read::<VolumeRecord>(Key::Volume(self.holder.volume))
            .map_err(|error| Check::Lineage(Lineage::Reread(error)))?;
        if foreign(volume.value(), self.shard) {
            let named = Check::Volume(Trigger::VolumeState);
            return Err(Check::Lineage(Lineage::Confirm(Box::new(named))));
        }
        match own_ended(&self.holder, volume.value(), &Some(own)) {
            true => Err(Check::Local(Local::Ended)),
            false => Ok(()),
        }
    }

    fn current<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        session: &Session,
    ) -> Result<Read<ShardRecord>, Check> {
        named_tenure(client, self.shard, self.holder.volume, session)
            .map_err(|error| Check::Lineage(Lineage::Reread(error)))?
            .ok_or(Check::Lineage(Lineage::Superseded))
    }

    /// Step 1: the volume record, then the shard record, which the bump conditions on. The restart keeps this order,
    /// which the takeover reverses: step 1 passes only for a host the shard record already names owner,
    /// `Reconciler::end_attach` refuses the owner's entry, and the bump preserves the owner.
    fn records<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
    ) -> Result<(Read<ShardRecord>, VolumeRecord), Check> {
        let volume = client
            .read::<VolumeRecord>(Key::Volume(self.holder.volume))
            .map_err(Check::Records)?;
        let shard = client
            .read::<ShardRecord>(Key::Shard(self.shard))
            .map_err(Check::Records)?;
        let record = shard.value();
        if record.reach != Reach::Shared {
            return Err(Check::Reach(record.reach));
        }
        let deposed = record.active != self.holder.volume || record.owner != self.holder.host;
        #[cfg(test)]
        let deposed = deposed && !tests::planted(tests::Plant::NoDeposition);
        if deposed {
            return Err(Check::Deposed);
        }
        if record.attempts == 0 {
            return Err(Check::Fresh);
        }
        record.within_limit().map_err(Check::PastLimit)?;
        Ok((shard, volume.value().clone()))
    }

    /// Step 1's checks of the volume record under the shard record that names this host and volume.
    /// PENDING-ENROLLMENT: the poll's OWNER-EVENTS rule over `self.peers`, so a bound standby's live attach passes
    /// before its enrollment and every other live host must be enrolled.
    fn judge(
        &self,
        shard: &ShardRecord,
        volume: &VolumeRecord,
        own: Option<(Pair, Option<u32>)>,
    ) -> Result<(), Check> {
        match contradiction(
            Role::Active,
            Some(self.peers),
            own,
            &self.holder,
            shard,
            volume,
        ) {
            None => {}
            Some(Contradiction::Retire(trigger)) => return Err(Check::Volume(trigger)),
            Some(Contradiction::Ended) => return Err(Check::Local(Local::Ended)),
        }
        if shard.suffix_only() {
            return Err(Check::SuffixOnly);
        }
        exhausted(shard).map_err(Check::Exhausted)
    }

    /// READ-ORDER-ADMISSION: a refusal that a recorded pair could explain stands only under a volume record read after
    /// the Report, so `Excess`, `ForeignHolder`, `ForeignRegistrant`, `ReservationType` and `NotHolder` reread the
    /// volume record. ENDED-GRANTS-NOTHING: when the step-1 record accepts the Report, `admit` reads the volume record
    /// again as well, refuses `Local::Ended` with no flip when that read ends the own attach, requires the own pair
    /// enrolled there and judges the Report under it. The read narrows the window in which an end races the restart;
    /// the owner poll withdraws an ended owner after the restart. A `ForeignHolder`
    /// first asks `superseded` whether the holder is a successor's pair enrolled after step 1, and maps to
    /// `Check::Deposed` when it is. The reread record must then pass step 1's checks under the step-1 shard record and
    /// still enroll the own pair under an entry that binds the holder's instance or none (`Local::Binding`,
    /// `Local::Unenrolled` or `Local::Altered`, no flip), and the Report is judged again. A
    /// Report over `N_reg` that the judging record's pairs with the own pair account for maps to `Check::Unobserved`.
    /// A failed reread is `Check::Records`; a failed shard read in `superseded` shows no successor and keeps the
    /// Report's refusal with its flip, which stale-request admission bounds. The pair argument holds the shard record
    /// step 1 read and the `(g, owner, E)` the Report was taken under: the step-1 target for Report #1 and the bumped
    /// target for Report #2. After the volume and enrollment checks, a recorded foreign holder that the holder resolver
    /// validates returns the lineage arm's preempt when [`LineagePreempt::resolve_counted`], over the same census,
    /// admits it among the pairs the reread record records for other hosts, and refuses as `RecordedHolder` for a pair
    /// recorded for this host: recovery retains this volume for the fresh-host attach. After those checks, a Report
    /// that `unheld_among_recorded` accepts over the reread record's pairs refuses as `Unheld` (NO-HOLDER-HOLD).
    /// After a clean or refused Report, the reread record must pass step 1's checks. `Ok(None)` admits the own pair as
    /// the holder.
    fn admit<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        report: &Report<'_>,
        (own, attach): (Pair, Option<u32>),
        volume: &mut VolumeRecord,
        (shard, tenure): (&ShardRecord, Target),
        refused: fn(NotSole) -> Check,
    ) -> Result<Option<LineagePreempt>, Check> {
        let census = |volume: &VolumeRecord| {
            report.census(own, |pair| {
                volume.recorded().any(|recorded| recorded == pair)
                    || volume.ended_registrant(report.entries, pair)
            })
        };
        let unparsed = |refusal: NotSole| {
            if refusal == NotSole::Unreadable && report.regctl > self.bounds.registrant_max() {
                Check::Unobserved
            } else {
                refused(refusal)
            }
        };
        let refusal = match report.verdict(
            &census(volume),
            own,
            Some(volume.admitted(report.entries)),
            &self.bounds,
        ) {
            Ok(()) => None,
            Err(
                refusal @ (NotSole::Excess
                | NotSole::ForeignHolder
                | NotSole::ForeignRegistrant
                | NotSole::ReservationType
                | NotSole::NotHolder),
            ) => Some(refusal),
            Err(refusal) => return Err(unparsed(refusal)),
        };
        *volume = client
            .read::<VolumeRecord>(Key::Volume(self.holder.volume))
            .map_err(Check::Records)?
            .value()
            .clone();
        match refusal {
            None if volume.ended(self.holder.host) => return Err(Check::Local(Local::Ended)),
            Some(NotSole::ForeignHolder) if self.superseded(client, report, volume, tenure) => {
                return Err(Check::Deposed);
            }
            _ => {}
        }
        self.judge(shard, volume, Some((own, attach)))?;
        enrolled(&self.holder, volume, own).map_err(Check::Local)?;
        let census = census(volume);
        if refusal == Some(NotSole::ForeignHolder)
            && crate::storage::held_by_recorded(
                report,
                &census,
                volume.recorded(),
                own,
                &self.bounds,
            )
        {
            #[cfg(test)]
            if tests::planted(tests::Plant::NoLineage) {
                return Err(Check::RecordedHolder);
            }
            let preempt = LineagePreempt::resolve_counted(
                report,
                &census,
                volume.recorded_beside(self.holder.host),
                own,
                &self.bounds,
            )
            .map_err(|_| Check::RecordedHolder)?;
            let named = preempt.preempted();
            let holder = volume.pairs.iter().find(|held| held.pair.key == named);
            let latest = |host| volume.latest_entry(host).map(|(seq, _)| seq);
            return match holder {
                Some(held) if volume.preemptable(held) => Ok(Some(preempt)),
                Some(held) if volume.pins_ended(held) && latest(held.host) == Some(held.attach) => {
                    Err(Check::Unfenced)
                }
                _ => Err(Check::RecordedHolder),
            };
        }
        if crate::storage::unheld_among_recorded(report, &census, own, &self.bounds) {
            return Err(Check::Unheld);
        }
        report
            .verdict(
                &census,
                own,
                Some(volume.admitted(report.entries)),
                &self.bounds,
            )
            .map(|()| None)
            .map_err(unparsed)
    }

    /// FULL-ABOVE-HOLDS: the refusal of a Report #1 that counts `N_reg + 1` rows with no own Register beside them
    /// ([`Room::Above`]). [`Restart::admit`] judges it under the bounds with `N_reg` one higher
    /// ([`Bounds::one_above`]), with its volume reread and every check it makes of a Report #1. An unknown registrant
    /// refuses by the first check of `Report::verdict` that applies: `ReservationType` under no type-2 reservation,
    /// `ForeignHolder` beside a holder other than the own pair, and `ForeignRegistrant` beside the own pair holding or
    /// beside nobody holding. An unrecorded holder refuses `ForeignHolder`. Each of those requests the flip. Nobody
    /// holding among admitted registrants refuses `Unheld`. A Report the lineage arm would take, a recorded holder of
    /// another host with every other row admitted, refuses [`Lineage::Full`], which holds with no flip: the own
    /// Register has no room. A Report the judgment would admit for the self preempt, the own pair holding with every
    /// other row admitted, refuses [`Check::Unobserved`], which holds with no flip: the rerun takes the self preempt
    /// once the table counts `N_reg`.
    fn above<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        report: &Report<'_>,
        own: (Pair, Option<u32>),
        volume: &mut VolumeRecord,
        tenure: (&ShardRecord, Target),
    ) -> Check {
        let excess = Check::NotHolding(NotSole::Excess);
        let Some(bounds) = self.bounds.one_above() else {
            return excess;
        };
        let widened = Restart { bounds, ..*self };
        match widened.admit(client, report, own, volume, tenure, Check::NotHolding) {
            Ok(Some(_)) => Check::Lineage(Lineage::Full),
            Ok(None) => Check::Unobserved,
            Err(check) => check,
        }
    }

    /// DEPOSE-ONLY-BY-SUCCESSOR: the shard record establishes ownership and the volume record's enrollment identifies
    /// the owner's pair. A shard reread at a later `(g, E)` than `tenure`, the tenure the Report was taken under, whose
    /// owner's enrolled pair in `volume`, the record `admit` reread after the Report, is the Report's one holder shows
    /// a successor; a failed shard read shows none.
    fn superseded<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        report: &Report<'_>,
        volume: &VolumeRecord,
        tenure: Target,
    ) -> bool {
        let Holding::One(holder) = report.holding(&self.bounds) else {
            return false;
        };
        client
            .read::<ShardRecord>(Key::Shard(self.shard))
            .is_ok_and(|read| {
                let later = read.value();
                (later.generation, later.attempts) > (tenure.generation, tenure.attempts)
                    && volume.enrolled(later.owner) == Some(holder)
            })
    }
}

/// Reads the shard record of `shard` and returns it when it names `session`'s `(g, owner, E)` and `volume` as its
/// active volume; `Ok(None)` for a record that names another tenure or another active volume. The result shows the
/// record at this read only.
///
/// # Errors
///
/// The read's [`StoreError`].
pub(crate) fn named_tenure<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    shard: Shard,
    volume: crate::failover::records::VolumeId,
    session: &Session,
) -> Result<Option<Read<ShardRecord>>, StoreError> {
    let read = client.read::<ShardRecord>(Key::Shard(shard))?;
    let record = read.value();
    let named = Target::of(record) == session.target() && record.active == volume;
    Ok(named.then_some(read))
}

/// A ground on which [`judge_last_read`] refuses a record. `C` is the check of the calling sequence's own
/// `completable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LastRead<C> {
    /// The record's cut or a suffix end lies past `LSN_LIMIT + 1`, one past the last LSN this build's journal
    /// issues (`ShardRecord::within_limit`).
    PastLimit(PastLimit),
    /// The record names suffixes and no checkpoint, which the warm read cannot replay.
    SuffixOnly,
    /// The sequence's own `completable` refuses the record, with this check.
    Completion(C),
    /// The record, compared under the standby of the record the sequence's own write committed, breaks this rule
    /// of [`Record::succeeds`] against that record, or passes the rule and names, as `Checkpoint`, another
    /// checkpoint or cut than that record's or, as `Ancestry`, a suffix of the session that write activated.
    Successor(SuccessorRule),
}

/// LAST-READ-JUDGED: judges `read`, the record a takeover's or a lineage arm's last shard read returned at the
/// tenure its own write made, against `committed`, the record that write committed. The completion fences
/// `read`'s pages and reads its warm source: it takes the record as that read returned it, and takes nothing
/// from `committed`. So `read` passes again the checks of a record that the sequence made ahead of its write, in
/// their order: step 1's two, the bound of `ShardRecord::within_limit` and a checkpoint wherever it names
/// suffixes, and then `completable`, the calling sequence's two checks of the named checkpoint and of the page
/// cap, which the takeover makes in its step 1 and the restart in its step 2. Behind them a copy of `read` that
/// carries `committed`'s standby is held to the successor rule against `committed` ([`Record::succeeds`]), the
/// rule the store client holds each replacement of its own to: the shard, the page count, the page cap, the
/// namespace and the reach are `committed`'s, the checkpoint and the cut are `committed`'s or later ones, and the
/// suffixes extend `committed`'s. So the sequence completes only over the record its own write committed or a
/// lawful successor of it: a record that rule admits behind `committed`, its standby set aside, and that the
/// two checks behind the rule pass. The standby is set aside because the reconciler's designation names a
/// standby at this tenure behind the sequence's write (STANDBY-WRITERS in `failover::takeover`), and the
/// completion reads none. The rule reads no spare. A standby and a spare of any value therefore pass, whoever
/// wrote them.
///
/// Behind the rule the checkpoint and the cut of `read` are `committed`'s. The rule admits a later checkpoint, of
/// any activated session of the record's generation at or below the current one where `committed` names a
/// checkpoint and of the current session alone where it names none, with any cut from `committed`'s to the
/// journal's bound, and it drops each suffix that ends at or below that cut. No publisher runs for the sequence's
/// tenure ahead of this read, and no Publish of an earlier tenure commits behind the sequence's write
/// (`storage::checkpoint::publish`), so no writer of the tree changes either field there. A checkpoint's units hold
/// no cut, so a load takes the cut from the record alone: over a record that named a later capture with a cut above
/// the one that capture was taken at, it would replay nothing of the span between the two, an insert or a removal,
/// and refuse nothing.
///
/// Behind that check `read` names no suffix of the sequence's own session, the one `committed`'s tenure activated.
/// The rule admits one such suffix behind `committed`'s, as the first suffix a serving tenure records. The
/// sequence returns its capability, and its tenure's journal opens, only behind this read, so no writer of the
/// tree records one ahead of it, and the warm load of a record that named one would replay the predecessor's
/// last suffix only below its certified end (CLOSED-TAIL in `storage::recovery::delta_replay`) and leave out a
/// record the predecessor landed at or past that end.
///
/// One form that no writer of the tree leaves at this read still passes it. No journal writer and no checkpoint
/// publisher of the sequence's tenure runs ahead of this read, so the standby and the spare are the only fields
/// a writer of the tree changes there: the designation names a standby, the reconciler names a spare
/// (`Reconciler::add_spare`) and a retirement drops one. The rule is the one for a serving tenure's later writes
/// and admits more: the certified end of a suffix that `committed` holds may stand higher, as a serving
/// tenure's certification raises it (`storage::checkpoint::certify`), and a load then counts a hole below that
/// end as damage.
///
/// A suffix recorded longer than the volume's delta region is no second form. The rule admits an appended
/// suffix, and a longer end on a suffix `committed` holds, only for the current session, which is the
/// sequence's own and which the check behind the rule refuses. So such a suffix passes only where `committed`
/// holds it with that start and that end, as the sequence's first read admitted it, and the warm load fails
/// closed on it (`storage::recovery::delta_replay::region_end`).
///
/// The hold is on the sequence's last read. A first read has no committed record to hold it to, so a later
/// checkpoint with a higher cut that stands at a restart's or a takeover's step 1 passes there, as a publisher's
/// does: the restart that follows a refusal of this read reads that record first and, where its own steps pass,
/// completes over it. The loss of the span between a capture's own cut and the cut a record names then moves by one
/// run and is not closed, and no check reads that span.
///
/// # Errors
///
/// The first that applies: [`LastRead::PastLimit`], [`LastRead::SuffixOnly`], [`LastRead::Completion`] with the
/// error of `completable`, [`LastRead::Successor`] with the first rule `read` breaks, [`LastRead::Successor`]
/// with `SuccessorRule::Checkpoint` for a checkpoint or a cut other than `committed`'s, and
/// [`LastRead::Successor`] with `SuccessorRule::Ancestry` for a suffix of the sequence's own session.
pub(crate) fn judge_last_read<C>(
    read: &ShardRecord,
    committed: &ShardRecord,
    completable: impl FnOnce(&ShardRecord) -> Result<(), C>,
) -> Result<(), LastRead<C>> {
    read.within_limit().map_err(LastRead::PastLimit)?;
    if read.suffix_only() {
        return Err(LastRead::SuffixOnly);
    }
    completable(read).map_err(LastRead::Completion)?;
    let compared = ShardRecord {
        standby: committed.standby,
        ..*read
    };
    compared.succeeds(committed).map_err(LastRead::Successor)?;
    if (read.checkpoint, read.cut) != (committed.checkpoint, committed.cut) {
        return Err(LastRead::Successor(SuccessorRule::Checkpoint));
    }
    let own = committed.current_session();
    let suffixes = read.ancestry.as_slice();
    if suffixes.iter().any(|suffix| suffix.session == own) {
        return Err(LastRead::Successor(SuccessorRule::Ancestry));
    }
    Ok(())
}

pub(crate) fn exhausted(shard: &ShardRecord) -> Result<(), SessionRefusal> {
    if shard.generation.get() == u64::from(u32::MAX) {
        return Err(SessionRefusal::GenerationExhausted);
    }
    if shard.attempts >= ATTEMPTS_MAX {
        return Err(SessionRefusal::AttemptsExhausted);
    }
    Ok(())
}

/// Whether `layout` can hold the checkpoint `shard` names: the slot lies below the layout's slots, the unit count
/// lies between one and the units of one slot, and the layout addresses the checkpoint's bytes ([`addressable`]). A
/// record that names no checkpoint passes. The takeover refuses a record that fails it in its step 1 and the
/// shared-reach restart behind its step 2's read of the local record, and both judge by it again the record of
/// their last shard read behind their first write, the restart in its lineage arm (LAST-READ-JUDGED). The
/// single-reach restart's rule on a named checkpoint adds its grounds on the capture and the session to these three.
pub(crate) fn layout_holds(shard: &ShardRecord, layout: &Layout) -> bool {
    shard.checkpoint.is_none_or(|named| {
        named.slot < layout.slots
            && (1..=layout.slot_units).contains(&named.units)
            && addressable(&named, layout)
    })
}

/// `addressable` returns true exactly when `layout.check_floor()` succeeds and both the named checkpoint's end byte
/// offset and the layout's end byte offset are at most `u64::MAX - READ_LEN`.
fn addressable(named: &NamedCheckpoint, layout: &Layout) -> bool {
    let unit = crate::storage::IO_UNIT as u64;
    let fits = |units: u64| {
        units
            .checked_mul(unit)
            .is_some_and(|end| end.checked_add(READ_LEN).is_some())
    };
    let end = layout
        .prefix_unit(named.slot, 0)
        .and_then(|first| first.checked_add(u64::from(named.units)));
    layout.check_floor().is_ok() && end.is_some_and(fits) && fits(layout.units)
}

/// Step 2's two checks of a record the restart could not complete on, which need no request: `layout` must hold
/// the checkpoint
/// `shard` names ([`layout_holds`]), which the warm load would otherwise refuse behind the bump and the fence, and
/// the record's page cap must hold an empty coverage page (`Fencing::page_bytes`), which step 9's fencing would
/// otherwise refuse behind the bump and every device step. Both stand behind the read of the host-local record, so
/// a retained refusal ([`Local::Retained`]) refuses ahead of them and keeps its flip, and ahead of the first device
/// command and the bump. Both judge the step-1 shard record, and a volume record keeps its layout, so no later
/// volume read repeats them. The lineage arm repeats them on the record its shard read behind Report #2 returns,
/// which its completion fences and reads the warm source from (LAST-READ-JUDGED); the sequence drops the record
/// that its shard read ahead of the preempt returns and checks that read's tenure and active volume alone.
fn completable(shard: &ShardRecord, layout: &Layout) -> Result<(), Check> {
    #[cfg(test)]
    if tests::planted(tests::Plant::NoPreflight) {
        return Ok(());
    }
    if !layout_holds(shard, layout) {
        return Err(Check::Named);
    }
    Fencing::page_bytes(shard)
        .map(drop)
        .map_err(|refusal| Check::Coverage(FenceRefused::Fencing(refusal)))
}

/// The preempt a restart issues after its acknowledged bump: the self preempt, or the lineage arm's preempt of a
/// recorded holder, after a Register when Report #1 listed no record of the own pair.
enum Fence {
    Own(SelfPreempt),
    Lineage {
        preempt: LineagePreempt,
        registered: bool,
    },
}

/// The `(g, owner, E)` a bump error leaves this host knowing. The client returns [`StoreError::Log`] and
/// [`StoreError::Regression`] only after the store committed the bump, so they name the bumped `E`; every other error
/// names the read's `E`. After [`StoreError::Unknown`] the record holds that `E` or `E + 1`, and the issued bump may
/// still commit after the refusal returns (SERIAL-ISSUE).
pub(crate) fn bump_target(error: &StoreError, read: Target) -> Target {
    let committed = matches!(error, StoreError::Log | StoreError::Regression(_));
    Target {
        attempts: read.attempts + u32::from(committed),
        ..read
    }
}

pub(crate) fn parse<'e>(
    limits: ReservationLimits,
    bytes: &[u8],
    entries: &'e mut [Registrant],
) -> Result<Report<'e>, NotSole> {
    parse_extended_report(bytes, limits, 0, entries).map_err(|error| error.refusal())
}

/// A Report #1 the restart parsed.
struct Parsed<'e> {
    report: Report<'e>,
    room: Room,
}

/// Where a parsed Report #1 stands against the registrant bound `N_reg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Room {
    /// The header counts at most `N_reg` rows, and the Report lists them.
    Within,
    /// The own Register stands beside the Report's full table ([`AboveBound::Beside`]), so the own pair is
    /// registered though no row of the Report lists it.
    Beside,
    /// The header counts `N_reg + 1` rows with no own Register beside them ([`AboveBound::Full`]), and the Report
    /// lists them all. Its judgment ends in a refusal: [`Lineage::Full`] where the lineage arm would take it and
    /// [`Check::Unobserved`] where the own pair holds.
    Above,
}

/// The restart's parse of Report #1 under `limits` for `own`: [`parse`], except that a header count of `N_reg + 1`
/// reads through [`parse_above_bound`]. A takeover's Register into a full table leaves the own Register beside it
/// until its preempt removes the holder's registration, and a stopped takeover's Register leaves another host a
/// table above the bound. `entries` holds `limits.registrants() + 1` rows.
///
/// The row above the bound is read only where `limits.registrants()` is at most `N_reg`, the registrant bound of
/// `bounds`. [`Report::verdict`] compares a count above `N_reg` with the admitted pairs, the own pair among them
/// (ADMITTED-REGISTRANTS), and an [`AboveBound::Beside`] Report counts `limits.registrants()` rows with the own
/// row removed: under limits above `N_reg` its count would stand one below the rows those pairs must account for.
/// There a count of `limits.registrants() + 1` reads through [`parse`], which refuses it [`NotSole::Excess`] as it
/// refuses every count above the limits.
///
/// The library exports this function for the instances of [`Restart::run`], which call it once a restart. With
/// `own` ahead of the Report and `bounds` ahead of the rows, `bytes`, `limits` and `entries` arrive on aarch64 in
/// the argument registers in which the rows' parse takes the Report, the bound and the rows.
fn parse_first<'e>(
    own: Pair,
    bytes: &[u8],
    limits: ReservationLimits,
    bounds: &Bounds,
    entries: &'e mut [Registrant],
) -> Result<Parsed<'e>, NotSole> {
    let above = limits.registrants() <= bounds.registrant_max()
        && bytes.get(..64).is_some_and(|header| {
            u32::from(u16::from_le_bytes([header[5], header[6]])) == limits.registrants() + 1
        });
    #[cfg(test)]
    let above = above && !tests::planted(tests::Plant::NoBeside);
    if !above {
        let report = parse(limits, bytes, entries)?;
        return Ok(Parsed {
            report,
            room: Room::Within,
        });
    }
    Ok(
        match parse_above_bound(bytes, limits, own, entries).map_err(|error| error.refusal())? {
            AboveBound::Beside(report) => Parsed {
                report,
                room: Room::Beside,
            },
            AboveBound::Full(report) => Parsed {
                report,
                room: Room::Above,
            },
        },
    )
}

/// What a restart refusal asks of the records. One classifier keeps the flip request and the recovery hint disjoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Disposition {
    /// The refusal rests on observed evidence or exhausted counters, so it requests the flip.
    Flip,
    /// DEVICE-FAILURE-HOLD: none of these refusals shows volume loss, so each keeps the retained volume with a
    /// recovery hint and no flip, a deposing status included (STATUS-IS-DEPOSITION). The rerun's Report #1 judges the
    /// holder.
    Hold,
    /// HOST-LOSS-KEEPS-VOLUME: host-local state, a failed read, a deposition, or a step-1 record this host starts no
    /// tenure from (`E = 0`, a suffix-only history, a checkpoint the layout cannot hold) requests nothing and
    /// carries no hint.
    Neither,
}

pub(crate) fn disposition(check: &Check) -> Disposition {
    match check {
        Check::Volume(_) | Check::Exhausted(_) | Check::Local(Local::Retained) => Disposition::Flip,
        Check::NotHolding(refusal) | Check::NotSole(refusal) if refusal.observed() => {
            Disposition::Flip
        }
        Check::NotHolding(_)
        | Check::NotSole(_)
        | Check::RecordedHolder
        | Check::Lineage(_)
        | Check::Unheld
        | Check::Unfenced
        | Check::Unobserved
        | Check::Driver(_)
        | Check::Coverage(_)
        | Check::Ready(_)
        | Check::HostId(_)
        | Check::FirstReport(_)
        | Check::Bump(_)
        | Check::Preempt(_)
        | Check::SecondReport(_) => Disposition::Hold,
        Check::Records(_)
        | Check::Deposed
        | Check::Fresh
        | Check::Reach(_)
        | Check::PastLimit(_)
        | Check::SuffixOnly
        | Check::Named
        | Check::Local(_) => Disposition::Neither,
    }
}

impl Refused {
    /// `target` is the `(g, owner, E)` this host knows the shard record to hold.
    fn at(check: Check, target: Target) -> Self {
        let (flip, recovery) = match disposition(&check) {
            Disposition::Flip => (Some(target), None),
            Disposition::Hold => (None, Some(target)),
            Disposition::Neither => (None, None),
        };
        Self {
            check,
            flip,
            recovery,
        }
    }
}

/// Step 2: the local record of `source`, bound to `holder` and enrolled in `volume`.
pub(crate) fn bound(
    holder: &Holder,
    source: &impl LocalSource,
    volume: &VolumeRecord,
) -> Result<Pair, Local> {
    bound_record(holder, source, volume).map(|record| record.pair())
}

/// `bound_record` reads `source` once and returns the same record that passed both the binding check and the
/// enrollment check of [`enrolled`]. The source judges both over the decoded record ahead of its read of a refusal
/// marker ([`LocalSource::local_where`]), so it returns [`Local::Retained`] only for a record that `holder` binds
/// and whose pair `volume` enrolls for the holder's live attach: a restart requests the flip of the tenure it read
/// only on a marker that the attachment it runs for retained, and a record that either check refuses is refused
/// as it is with no marker beside it.
///
/// # Errors
///
/// `bound_record` returns the error of `source` for a record it cannot return, [`Local::Binding`] when `holder`
/// does not bind the record, the error of [`enrolled`] for the record's pair, and behind those the error of
/// `source` for the record's refusal marker, [`Local::Retained`] for a retained refusal.
pub(crate) fn bound_record(
    holder: &Holder,
    source: &impl LocalSource,
    volume: &VolumeRecord,
) -> Result<LocalRecord, Local> {
    source.local_where(&|record| {
        if !holder.binds(record.binding()) {
            return Err(Local::Binding);
        }
        enrolled(holder, volume, record.pair())
    })
}

/// `enrolled` checks the instance bound by the live attach entry for `holder.host` before checking the enrolled
/// pair. INSTANCE-BOUND: `volume`'s live attach entry for `holder.host` passes the instance check when the entry
/// binds `holder.instance` or no instance.
///
/// # Errors
///
/// `enrolled` returns [`Local::Binding`] when the live attach entry binds an instance other than `holder.instance`,
/// [`Local::Unenrolled`] when `volume` enrolls no pair for `holder.host`, and [`Local::Altered`] when the enrolled
/// pair differs from `pair`.
pub(crate) fn enrolled(holder: &Holder, volume: &VolumeRecord, pair: Pair) -> Result<(), Local> {
    if volume
        .live(holder.host)
        .and_then(|live| volume.event(live))
        .and_then(|entry| entry.instance)
        .is_some_and(|bound| bound != holder.instance)
    {
        return Err(Local::Binding);
    }
    match volume.enrolled(holder.host) {
        None => Err(Local::Unenrolled),
        Some(enrolled) if enrolled != pair => Err(Local::Altered),
        Some(_) => Ok(()),
    }
}

#[cfg(test)]
#[path = "restart_lineage_tests.rs"]
mod lineage_tests;
#[cfg(test)]
#[path = "restart_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "restart_request_tests.rs"]
mod request_tests;
