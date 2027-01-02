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
//!    command and the bump.
//! 3. Detect the driver: a held device address or device lock, which a live earlier incarnation or a bind holds, a binding
//!    other than the userspace driver, a mappings record that the attach cannot hold to the running host, or a
//!    recorded size or sector size that the attach refuses or that differs from the live one refuses. Then wait for
//!    the controller to report ready.
//! 4. Set the local record's host ID.
//! 5. Report #1: the own pair registered and the one holder of a type-2 reservation, with one record carrying the own
//!    host ID and every other registrant a recorded pair of the volume record or a registrant under the key of an
//!    attach the record ended ([`VolumeRecord::registrant`], ENDED-NEVER-RETIRES). A registrant under another key survives
//!    the self Preempt-and-Abort, so an unrecorded one refuses here, before any further command; an enrolled
//!    standby's registration survives it while the own pair stays the one holder. When Report #1 shows instead a
//!    pair the volume record read after it records for another host as the one holder, with every other registrant
//!    recorded or under an ended attach's key (`LineagePreempt::resolve_counted` over the census above), the
//!    restart takes the lineage arm of steps 6 to 9 when that record pins the pair to its host's live attach or to
//!    the `Ended` entry the takeover fence marked (`VolumeRecord::preemptable`). The restart raises
//!    [`Check::Unfenced`] when the record pins the pair to its host's latest entry and that entry is unmarked and
//!    `Ended`. The restart raises [`Check::RecordedHolder`] when the record pins the pair to any other entry. Both
//!    refusals leave the volume active and retained (DEVICE-FAILURE-HOLD).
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
//!    Step 2's two last checks judge that read's record again, and the successor rule holds it to the record the
//!    bump committed (LAST-READ-JUDGED).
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
//!   the card, and Report #2 confirms
//!   the own pair still holds. A write of an earlier incarnation that lands, before FB or after it as a stale
//!   attempt, carries that incarnation's session in the payload record, root or suffix block it writes. A cold
//!   rerun's index starts empty and names only its own writes, so
//!   the read check turns such a landing into a miss; a warm rerun restores the checkpoint's entries of earlier
//!   sessions, and a read of a restored entry checks its header identity (allocation, session, version, key) and its
//!   chunk checksums before any byte is exposed, so a landing that changed the bytes misses; one that passes both
//!   carries that entry's own identity and checksummed bytes. A suffix block of an earlier incarnation that lands
//!   behind the warm load that took its unit for the tail stands at or above the end that load's tenure certifies.
//!   Once that tenure has recorded its own suffix behind it, no later warm load reads the block (CLOSED-TAIL in
//!   `storage::recovery::delta_replay`). Until then that tenure publishes no fill and acknowledges no removal of a
//!   resident entry, so a later load that reads the block, as a block of the record's last suffix, applies it over
//!   no such change. The tenure can acknowledge an INVALIDATE of a key it does not hold, which consults no suffix;
//!   a later load that reads the block omits each `(key, version)` that INVALIDATE covers, from the coverage it
//!   fenced (RETAINED-OR-REFUSED in `storage::volume::warm`). An earlier incarnation's bootstrap clear writes only
//!   zeros. The end of that incarnation's commands keeps such a clear off a unit that a later tenure's suffix
//!   wrote.
//! - HOST-LOSS-KEEPS-VOLUME: a step-2 refusal other than a retained refusal, and the `Local::Unenrolled` or
//!   `Local::Altered` refusal of the volume record reread at step 5 or 8, leave `flip` `None`, so a retained volume
//!   stays active through host-local faults.
//! - LAYOUT-ADMITTED: a sequence completes only under the layout that its first read of the volume record admitted.
//!   The restart reads the volume record again behind each Report (`admit`) and, in the lineage arm, ahead of its
//!   preempt (`attached`), the takeover reads it again behind each of its Reports, and a resumed first
//!   acquisition behind its fresh Report. Each of those reads is held
//!   to the layout of the first one by one comparison
//!   ([`keeps_layout`]), which stands directly behind the read, ahead of every other judgment of the record, of
//!   every further store request and of every device command, and costs no store request of its own. A volume
//!   record keeps its layout under every write of the product (`SuccessorRule::Layout`), so a reread of another
//!   layout shows a write from outside it, and the tenure's checkpoint units and suffix blocks would take their
//!   addresses from a layout that no check of this sequence judged the shard record's checkpoint against. The
//!   restart turns such a reread down by the store's rule, `StoreError::Successor` of `SuccessorRule::Layout`, and
//!   requests the flip with no recovery hint: as [`Check::Records`] behind Report #1, ahead of the bump, with the
//!   tenure step 1 read and no write sent, and behind the self preempt's Report #2 with the
//!   bumped tenure; in the lineage arm as [`Lineage::Reread`] ahead of the preempt and as [`Lineage::Confirm`] of
//!   `Check::Records` behind Report #2, each with the bumped tenure. No page is fenced and no warm source is read.
//!   The host parks the incarnation as a retirement (`restart_exit` in `host::recover`). A flip carries the shard
//!   record's page count and page cap to the spare's generation as the record reads (`flip::flipped`), so the
//!   request is one to serve only over a shard record and a volume record that are shown to be the committed
//!   ones or are repaired: `Reconciler::flip_for` serves it under an operator's release alone, and the
//!   retirement runbook holds it at no exit until then.
//!   A turn-down leaves the caller the layout it admitted and the record its own write committed: `admit`
//!   replaces the caller's volume record only with a reread that kept the layout, and [`Restart::run_kept`]
//!   returns both beside the refusal ([`Kept`]), so that the caller can keep them for the starts that follow.
//!   The comparison reaches one run,
//!   as the comparison of LAST-READ-JUDGED does. The park holds the request while its process lives, and the
//!   sequence writes no marker: a park ends with its process, and a host that starts anew has the replaced record
//!   as its first read of the volume record, admits its layout by the floor alone and completes under that
//!   layout where the layout holds the checkpoint the shard record names.
//! - ACTIVATION-INERT: the sequence reads and writes no activation unit; its authority is its own acknowledged bump,
//!   so an activation record, of any tenure, changes nothing it decides.
//! - LAST-READ-JUDGED: in the lineage arm step 9 fences the pages and reads the warm source of the record the shard
//!   read behind Report #2 returned, so step 2's two last checks (`completable`) judge that record ahead of step 9.
//!   A record replaced at the bumped tenure behind the bump that names a checkpoint the volume record's layout
//!   cannot hold refuses as the arm's confirmation ([`Lineage::Confirm`] of [`Check::Named`]), since `Named` alone
//!   carries no recovery hint, and one whose page cap lies below the encoded empty page refuses [`Check::Coverage`]
//!   as step 9's fencing would; a record with both defects refuses by the checkpoint's check, which stands first.
//!   Both hold with the bumped target (DEVICE-FAILURE-HOLD), no page fenced and no warm source. A rerun that passes
//!   step 1 and the local record's step over the record as that read returned it refuses at step 2, ahead of its
//!   device and its bump, `Named` with no hint or `Coverage` with the record's tenure. Neither the refusal nor
//!   that rerun issues a further device command, so neither releases the reservation Report #2 showed the own pair
//!   holding, and the refusal recurs on each such rerun as [`Check::Named`] and [`Check::Coverage`] state for
//!   step 2. The sequence drops the record that the arm's shard read ahead of its preempt returns and checks that
//!   read's tenure and active volume alone. The self preempt completes on the record its own bump committed, which
//!   differs in `E` alone from the step-1 record that step 2 judged.
//!   Behind those two checks the arm holds the read's record to the record its own bump committed
//!   (`succeeds_own`): the arm fences the pages and reads the warm source only of a record that
//!   [`Record::succeeds`] admits as a successor of the committed one, with the committed standby in the place of
//!   a standby that the read names. A named standby is set aside because the reconciler's designation names one
//!   under an unchanged `(g, owner, E)` (`flip::designated`), the one write of the product at the bumped tenure
//!   that the rule alone refuses; the exception is naming alone, and a read that names no standby where the
//!   committed record names one is judged with its own, since no writer of the product clears a standby at an
//!   unchanged tenure. A spare named or dropped and a write-back of an equal value pass the rule as they are,
//!   since it reads no spare and compares values. A record that breaks the tenure rule there, by its reach, its
//!   label, its binding or a cleared standby, refuses [`Lineage::Superseded`], and one that breaks any other rule,
//!   a lowered page count among
//!   them, refuses [`Lineage::Reread`] of `StoreError::Successor`, each held with no flip and the bumped target,
//!   no page fenced and no warm source. No writer of the product writes such a record over the committed one, so
//!   the refusal shows a write from outside it. The comparison reaches one run: the rerun reads the replaced
//!   record as its first and has no other, and passes step 1 where the record's reach is shared. That first read
//!   judges a record by itself alone: it compares no suffix, no checkpoint, no cut and no page cap with an
//!   earlier record. So the hold tells the store's owner and ends the incarnation, and the rerun that the
//!   supervisor starts behind it finds its own pair holding, bumps and completes on the record that was turned
//!   down, over a cut ancestry with a warm source that replays no suffix; nothing keeps the failed comparison
//!   for that rerun, and the same stands behind the takeover's hold (LAST-READ-JUDGED in
//!   [`takeover`](crate::failover::takeover)). What a rerun does meet by the record alone: a page count
//!   below a page that holds an acknowledged invalidation is then refused where the tenure sizes its coverage
//!   (PAGE-COUNT in `storage::cache::coverage`): the rerun's fence refuses [`Check::Coverage`] behind its bump
//!   and its self preempt, and the host parks it. A record of another reach refuses [`Check::Reach`] at the
//!   rerun's step 1. That result is the sequence's: a host's incarnation compares the record's reach with the
//!   reach it serves and turns such a record down ahead of the sequence (`begin` in `host::incarnation`).
//! - Every refusal issues no later device command. A refusal requests the flip only on observed evidence or
//!   exhausted counters: a volume-record trigger ([`Check::Volume`]), exhausted session counters
//!   ([`Check::Exhausted`]), a retained refusal ([`Local::Retained`]), a volume record read again under another
//!   layout than step 1 admitted (LAYOUT-ADMITTED), and a Report refusal that rests on an observed
//!   registrant set ([`NotSole::observed`]): an unrecorded holder or registrant, a second own record, a reservation
//!   of another type, or a count the recorded pairs cannot account for. The flip names the step-1 read's
//!   `(g, owner, E)`, or `(g, owner, n + 1)` once the own bump committed and the client reported the commit; a
//!   bump error requests no flip. The reconciler admits the request while the record holds that value, and refuses
//!   it as stale after a racing bump. A step-1 refusal whose records show another owner or another active volume, `E = 0`, or whose reads
//!   returned no value, requests nothing, so a stale restart never retires a successor or a fresh volume. A record
//!   read that failed outside the lineage arm ([`Check::Records`]), a deposition ([`Check::Deposed`]), a suffix-only
//!   record ([`Check::SuffixOnly`]), a named checkpoint the volume's layout cannot hold at step 2 ([`Check::Named`])
//!   and every [`Check::Local`] refusal but a retained one request no flip and carry no recovery hint. A retained
//!   refusal that this attachment's local record carries is read ahead of step 1's answer to a suffix-only
//!   record and keeps its flip there: the Confirm of a first acquisition turns such a record down and retains
//!   the turn-down (CONFIRM-JUDGED in [`fresh`](crate::failover::fresh)), and the restart behind it requests the
//!   same flip at its local record.
//! - DEVICE-FAILURE-HOLD: a driver refusal ([`Check::Driver`]), a device step that ends without success, whatever
//!   its status, a Report that is no observation ([`NotSole::Unreadable`], [`Check::Unobserved`]) and a bump without
//!   an acknowledged success ([`Check::Bump`]) request no flip and carry a target in [`Refused::recovery`], as a
//!   recorded holder the lineage arm cannot preempt ([`Check::RecordedHolder`]), a failed step of the lineage arm
//!   ([`Check::Lineage`]), a Report with nobody holding beside recorded registrants ([`Check::Unheld`]) and a
//!   coverage fencing refusal ([`Check::Coverage`]) do. Every refusal after the lineage arm's bump but a deposition
//!   and the turn-down of a volume record read again under another layout (LAYOUT-ADMITTED)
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
//!   A
//!   [`Check::Coverage`] refusal of a page cap below the encoded empty page recurs the same way: every rerun that
//!   passes step 1 and the local record's step refuses it again ahead of its device, and every takeover of the
//!   record refuses it at its step 1 with no write, until an operator rewrites the record. A
//!   [`Check::RecordedHolder`] refusal at Report #1 recurs while its holder, a recorded pair of this host's own
//!   earlier attach, holds. It ends by the fresh-host attach, or by a designated standby's takeover, whose Report #1
//!   admits the holder under SUPERSEDED-TENURE-PREEMPT (`failover::takeover`). A takeover's resolution admits the
//!   recorded pairs and the non-holding registrants under an ended attach's key, as the lineage arm's does
//!   (`VolumeRecord::admitted`), so such a registrant listed beside that holder leaves the takeover its preempt.
//!   A Report #2
//!   refusal of the self preempt ends at the rerun, whose Report #1 takes the lineage arm while the record names this
//!   host owner. A [`Check::Lineage`] refusal after the arm's bump consumed one `E`, and its rerun takes the arm
//!   again at the next `E` while the recorded holder still holds; the arm's confirmation of `Named`
//!   (LAST-READ-JUDGED) recurs at the rerun's step 2 instead, ahead of its bump, and takes no further `E`. A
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
use crate::failover::fresh::close;
use crate::failover::identity::Exhid;
use crate::failover::poll::{Contradiction, Holder, contradiction, own_ended};
use crate::failover::record::{LocalRecord, RecordError};
use crate::failover::records::{
    ATTEMPTS_MAX, Layout, NamedCheckpoint, PastLimit, Reach, Record, ShardRecord, SuccessorRule,
    VolumeRecord,
};
use crate::failover::retire::{Role, Target, Trigger};
use crate::net::ownership::Shard;
use crate::storage::checkpoint::READ_LEN;
use crate::storage::page_coverage::{FENCE_PACE_US, FENCE_WAIT_US, FenceRefused, Fencing};
use crate::storage::store::{Client, Key, Read, Store, StoreError, WatermarkLog};
use crate::storage::{AboveBound, parse_above_bound};
use crate::storage::{
    DeviceStatus, Fenced, LineagePreempt, ReservationLimits, SelfPreempt, Session, SessionRefusal,
    SpdkAttachError, WarmSource, parse_extended_report,
};

pub const FENCE_ROUNDS: usize = 4;

pub(crate) const THROTTLE_HOLDS: (u64, u64) = (FENCE_PACE_US, FENCE_WAIT_US);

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
    /// The attach refused the mappings record as stale (`SpdkAttachError::Stale`): the record names another
    /// instance or another boot, or the host showed no instance and boot to hold it to. The condition is that
    /// error whole, so this value does not tell the three states apart.
    StaleRecord,
    /// The attach refused for the recorded size (`SpdkAttachError::Geometry`): it read a live size or sector size
    /// other than the one the bind recorded, or it refused the record's own size lines ahead of its connect.
    GeometryMismatch,
}

impl Driver {
    pub fn of_attach(error: &SpdkAttachError) -> Option<Self> {
        match error {
            SpdkAttachError::KernelBinding => Some(Self::KernelBinding),
            SpdkAttachError::Stale => Some(Self::StaleRecord),
            SpdkAttachError::Geometry => Some(Self::GeometryMismatch),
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
    /// A volume or shard read in `records`, or the volume reread in `admit` outside the lineage arm's Report #2,
    /// failed. The same reread also refuses so, with `StoreError::Successor` of `SuccessorRule::Layout`, a volume
    /// record whose layout is not the one step 1 admitted (LAYOUT-ADMITTED). That one refusal requests the flip of
    /// the tenure the Report was taken under; every other one requests nothing and carries no recovery hint.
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
    /// When Report #1 shows another host's recorded pair as the one holder among admitted registrants and
    /// `VolumeRecord::preemptable` rejects that pair's entry, the restart raises [`Check::Unfenced`] when the record
    /// pins the pair to its host's latest entry and that entry is `Ended`, and [`Check::RecordedHolder`] otherwise.
    RecordedHolder,
    /// A step of the lineage arm failed: a full registrant table before its bump, which holds with the step-1 target
    /// in [`Refused::recovery`], or a step after its acknowledged bump, which holds with the bumped target there. No
    /// later device command follows (RECORDED-HOLDER-HOLD). The arm's two turn-downs of a volume record read again
    /// under another layout request the flip of the bumped tenure instead (LAYOUT-ADMITTED).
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
    /// Step 1: the shard record's cut or a suffix end lies past the last LSN this build's journal issues
    /// (`ShardRecord::within_limit`).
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
    /// operator rewrites the record or its volume is replaced. One refusal stands ahead of it: where the local
    /// record of this attachment carries a retained refusal, the restart refuses [`Local::Retained`] and keeps
    /// that refusal's flip.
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
    /// Step 3: a [`Driver`] condition, which the attach found; holds (DEVICE-FAILURE-HOLD).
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
    /// (`Fencing::page_bytes`), which step 9's fencing would refuse behind the bump and every device step; the restart
    /// refuses before any write and any device command, and [`Refused::recovery`] names the step-1 target. Step 9:
    /// `Fencing::fenced` refused to fence
    /// the coverage pages under the new session, and [`Refused::recovery`] names the bumped target; the lineage
    /// arm's shard read behind Report #2 that returns a record with such a `C_page` refuses the same way ahead of
    /// step 9 (LAST-READ-JUDGED). Every coverage
    /// refusal leaves `flip` `None`. A newer fence belongs to a later tenure and an unresolved page to contention. A
    /// malformed page, or a `C_page` below the encoded empty page, is shard-record state every replacement volume
    /// reads unchanged; the shard stays unavailable until an operator rewrites the page or the record. A page of
    /// format 1 that the table of the page formats refuses (`Withdraw::Placement`) is such state as well, and its
    /// remedy is another: a new shard, with no page rewritten.
    Coverage(FenceRefused),
    Confirm(StoreError),
}

/// The step of the lineage arm that refused. Each one holds with `flip` `None`, but the two turn-downs of a volume
/// record read again under another layout (LAYOUT-ADMITTED), which request the flip. `Full` refuses before the
/// arm's bump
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
    /// volume than the bump's: the arm stops there, before its preempt or before its fencing boundary. The reread
    /// after Report #2 also refuses so a record at the bumped tenure whose reach, label or binding is not the one
    /// the bump committed, or that names no standby where the bump's record names one (LAST-READ-JUDGED).
    Superseded,
    /// A shard reread of the arm, before the preempt or after Report #2, failed; or the reread after Report #2
    /// returned a record that breaks a successor rule other than the tenure's against the record the bump
    /// committed, which `StoreError::Successor` names (LAST-READ-JUDGED). The arm's volume reread ahead of the
    /// preempt refuses so as well, a failed read and, with `StoreError::Successor` of `SuccessorRule::Layout`, a
    /// record whose layout is not the one step 1 admitted (LAYOUT-ADMITTED).
    Reread(StoreError),
    /// The Preempt-and-Abort of the holder's key did not complete with success.
    Preempt(Failed),
    /// The lineage arm propagates [`Check::Deposed`] directly and wraps the remaining Report #2, parse, and admission
    /// checks in `Confirm`, and with them the refusal of its volume reread ahead of the preempt behind another
    /// shard's name on the record (HOLD-UNDER-NAMED-SHARD in [`flip`](crate::failover::flip)) and [`Check::Named`]
    /// of the record its shard read behind Report #2 returned (LAST-READ-JUDGED).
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
            .shared()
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
    pub(crate) fn run<S: Store, L: WatermarkLog, D: Device>(
        &self,
        client: &mut Client<S, L>,
        local: &impl LocalSource,
        device: &mut D,
    ) -> Result<Restarted, Refused> {
        self.run_kept(client, local, device).0
    }

    /// [`Restart::run`], with what a turn-down for the layout hands its caller for a keep.
    ///
    /// The second member is `Some` beside the turn-down of a volume record read again under another layout than
    /// step 1 admitted (LAYOUT-ADMITTED): the [`Kept`] of that layout and of the record the bump committed, or
    /// ahead of the bump of the record step 1 read. It is `None` beside every other refusal and beside a restart
    /// that reached its fencing boundary.
    pub(crate) fn run_kept<S: Store, L: WatermarkLog, D: Device>(
        &self,
        client: &mut Client<S, L>,
        local: &impl LocalSource,
        device: &mut D,
    ) -> (Result<Restarted, Refused>, Option<Kept>) {
        let mut kept = None;
        let ran = self.sequence(client, local, device, &mut kept);
        let handed = match &ran {
            Err(refused) if relaid(&refused.check) => kept,
            _ => None,
        };
        (ran, handed)
    }

    /// The sequence of [`Restart::run`]. It leaves in `kept` the layout step 1 admitted with the record step 1
    /// read, from Report #1 on, and with the record the bump committed once that write is acknowledged.
    fn sequence<S: Store, L: WatermarkLog, D: Device>(
        &self,
        client: &mut Client<S, L>,
        local: &impl LocalSource,
        device: &mut D,
        kept: &mut Option<Kept>,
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

        self.judge(shard.value(), &volume, None)
            .map_err(|check| match check {
                // RetainedRefusal in `failover::fresh`: a refusal that this attachment retained keeps its flip
                // over a record with a suffix and no checkpoint, which the Confirm that retained it turned down.
                Check::SuffixOnly
                    if matches!(bound(&self.holder, local, &volume), Err(Local::Retained)) =>
                {
                    Check::Local(Local::Retained)
                }
                check => check,
            })
            .map_err(refuse)?;
        let own = bound(&self.holder, local, &volume);
        #[cfg(test)]
        let own = tests::step_two(own, &self.holder, local, &volume);
        let own = own.map_err(|local| refuse(Check::Local(local)))?;
        completable(shard.value(), &volume.layout).map_err(refuse)?;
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
        *kept = Some(Kept {
            record: *shard.value(),
            layout: volume.layout,
        });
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
            .again(THROTTLE_HOLDS, |client| client.bump(&shard))
            .map_err(|error| Refused::at(Check::Bump(error), bump_target(&error, read)))?;
        let refuse = |check: Check| Refused::at(check, bumped_target);
        let committed = bumped.committed().clone();
        *kept = Some(Kept {
            record: *committed.value(),
            layout: volume.layout,
        });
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
                self.attached(client, pin, &volume.layout).map_err(refuse)?;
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
            // refuses as the completion's fencing would; any other refusal holds as the arm's confirmation, since
            // `Named` alone carries no hint.
            completable(read.value(), &volume.layout).map_err(|check| match check {
                Check::Coverage(_) => refuse(check),
                check => refuse(confirm(check)),
            })?;
            succeeds_own(read.value(), committed.value()).map_err(|rule| {
                refuse(Check::Lineage(match rule {
                    SuccessorRule::Tenure => Lineage::Superseded,
                    rule => Lineage::Reread(StoreError::Successor(rule)),
                }))
            })?;
            read
        } else {
            committed.clone()
        };
        let restarted = Restarted::complete(
            client,
            (&read, &volume),
            (session, fenced, recorded, pin.1),
            self.intervals,
        )
        .map_err(|refused| refuse(Check::Coverage(refused)))?;
        let read = match shard.value().checkpoint {
            None => client
                .again(THROTTLE_HOLDS, |client| close(client, &committed))
                .map_err(|error| refuse(Check::Confirm(error)))?,
            Some(_) => read,
        };
        Ok(Restarted {
            lineage: arm,
            read,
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
    /// hint. A name that lands behind this read is read at Report #2's reread, behind the preempt. Ahead of both
    /// judgments the read is held to `admitted`, the layout step 1 admitted (LAYOUT-ADMITTED): a record of another
    /// layout refuses [`Lineage::Reread`] of `StoreError::Successor`, ahead of the preempt.
    fn attached<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        own: (Pair, Option<u32>),
        admitted: &Layout,
    ) -> Result<(), Check> {
        let volume = client
            .read::<VolumeRecord>(Key::Volume(self.holder.volume))
            .map_err(|error| Check::Lineage(Lineage::Reread(error)))?;
        keeps_layout(volume.value(), admitted)
            .map_err(|rule| Check::Lineage(Lineage::Reread(StoreError::Successor(rule))))?;
        if volume.value().shard != Some(self.shard) {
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
            Some(Contradiction::Unnamed) => return Err(Check::Deposed),
            Some(Contradiction::Ended) => return Err(Check::Local(Local::Ended)),
        }
        // Suffixes with no checkpoint form a history the warm read replays only over a checkpoint.
        if shard.checkpoint.is_none() && !shard.ancestry.as_slice().is_empty() {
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
    /// LAYOUT-ADMITTED: ahead of each of those judgments the reread is held to the layout of `volume` as the caller
    /// gave it, which is the layout step 1 admitted. A reread of another layout refuses `Check::Records` of
    /// `StoreError::Successor` and leaves `volume` as it was given, so the caller keeps the admitted layout
    /// behind the turn-down; `admit` replaces `volume` only with a reread that kept the layout.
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
        let reread = client
            .read::<VolumeRecord>(Key::Volume(self.holder.volume))
            .map_err(Check::Records)?;
        keeps_layout(reread.value(), &volume.layout)
            .map_err(|rule| Check::Records(StoreError::Successor(rule)))?;
        *volume = reread.into_value();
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
    /// When the Report shows another host's recorded pair as the one holder among admitted registrants and
    /// `VolumeRecord::preemptable` rejects that pair's entry, `above` returns [`Check::Unfenced`] when the record pins
    /// the pair to its host's latest entry and that entry is `Ended`, and [`Check::RecordedHolder`] otherwise.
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

/// LAST-READ-JUDGED: whether `read`, the record a sequence's last shard read returned, is a successor of
/// `committed`, the record the sequence's own acknowledged write committed, by [`Record::succeeds`]. Where `read`
/// names a standby, the committed standby stands in the place of the read's: the reconciler's designation names
/// one under an unchanged `(g, owner, E)`, over a record that names none or another. The exception is naming
/// alone. A `read` that names no standby is judged with its own, so one that names none where `committed` names
/// one breaks the tenure rule: no writer of the product clears a standby at an unchanged tenure. The takeover and
/// the restart's lineage arm call it behind the tenure compare of [`named_tenure`], so the generation, the active
/// volume, the owner and `E` are equal here.
///
/// # Errors
///
/// The first successor rule `read` breaks against `committed`.
pub(crate) fn succeeds_own(
    read: &ShardRecord,
    committed: &ShardRecord,
) -> Result<(), SuccessorRule> {
    // A named standby is the designation's to write, so the committed one stands in for it; none named is judged.
    let standby = match read.standby {
        Some(_) => committed.standby,
        None => None,
    };
    let read = ShardRecord { standby, ..*read };
    read.succeeds(committed)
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

/// LAYOUT-ADMITTED: whether `read`, a volume record that a sequence read again behind its first read of it, carries
/// `admitted`, the layout that first read admitted. The restart, the takeover and the resumed first acquisition
/// each call it directly behind such a read and turn the sequence down with their own reason. It reads the two
/// layouts alone and makes no store request.
///
/// # Errors
///
/// [`SuccessorRule::Layout`], the rule a write of the volume record is held to, for a `read` of another layout.
pub(crate) fn keeps_layout(read: &VolumeRecord, admitted: &Layout) -> Result<(), SuccessorRule> {
    match read.layout == *admitted {
        true => Ok(()),
        false => Err(SuccessorRule::Layout),
    }
}

/// What a sequence hands its caller beside the turn-down of a volume record it read again under another layout
/// (LAYOUT-ADMITTED), so that the caller can keep it for the starts that follow: the layout the sequence's first
/// read of the volume record admitted, and the shard record the sequence's own acknowledged write committed, or
/// ahead of that write the record step 1 read, which the store then still holds. A first acquisition hands it
/// over as well where its Confirm turned a shard record down as no successor of the bumped one (CONFIRM-JUDGED
/// in `failover::fresh`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) record: ShardRecord,
    pub(crate) layout: Layout,
}

/// Whether `check` is the restart's turn-down of a volume record read again under another layout than step 1
/// admitted: `Records` of the layout's rule behind a Report, the lineage arm's `Reread` of it ahead of the
/// preempt, and the arm's `Confirm` of that `Records` behind Report #2.
fn relaid(check: &Check) -> bool {
    let layout = StoreError::Successor(SuccessorRule::Layout);
    match check {
        Check::Records(error) | Check::Lineage(Lineage::Reread(error)) => *error == layout,
        Check::Lineage(Lineage::Confirm(inner)) => **inner == Check::Records(layout),
        _ => false,
    }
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

/// Step 2's last two checks, of a record the restart could not complete on: `layout` must hold the checkpoint
/// `shard` names ([`layout_holds`]), which the warm load would otherwise refuse behind the bump and the fence, and
/// the record's page cap must hold an empty coverage page (`Fencing::page_bytes`), which step 9's fencing would
/// otherwise refuse behind the bump and every device step. Both stand behind the read of the host-local record, so
/// a retained refusal ([`Local::Retained`]) refuses ahead of them and keeps its flip, and ahead of the first device
/// command and the bump. Both judge the step-1 shard record against the layout step 1 admitted, and each later
/// read of the volume record is held to that layout (LAYOUT-ADMITTED), so no later volume read repeats them. The
/// lineage arm repeats them on the record its shard read behind Report #2 returns,
/// which its completion fences and reads the warm source from (LAST-READ-JUDGED); the sequence drops the record
/// that its shard read ahead of the preempt returns and checks that read's tenure and active volume alone. The
/// host's park behind a restart that ended refused `Check::Named` or the page cap's `Check::Coverage` judges each
/// of its reads of the restart role by this function, and ends once one passes it (`host::incarnation`'s ONE-EXIT).
pub(crate) fn completable(shard: &ShardRecord, layout: &Layout) -> Result<(), Check> {
    shard.within_limit().map_err(Check::PastLimit)?;
    #[cfg(test)]
    if tests::planted(tests::Plant::NoPreflight) {
        return Ok(());
    }
    record_fits(shard, layout)
}

/// `layout` holds the checkpoint `shard` names ([`layout_holds`]) and the record's page cap holds an empty coverage
/// page (`Fencing::page_bytes`). Both checks read the record and the layout alone.
///
/// # Errors
///
/// `record_fits` returns [`Check::Named`] if `layout` lacks the checkpoint named by `shard`. Otherwise, it returns
/// [`Check::Coverage`] if the page cap cannot hold an empty coverage page.
pub(crate) fn record_fits(shard: &ShardRecord, layout: &Layout) -> Result<(), Check> {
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
    /// The refusal rests on observed evidence or exhausted counters, so it requests the flip. A volume record
    /// read again under another layout than step 1 admitted requests it as well, in each of its three forms
    /// (LAYOUT-ADMITTED).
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
        check if relaid(check) => Disposition::Flip,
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
        | Check::SecondReport(_)
        | Check::Confirm(_) => Disposition::Hold,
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
#[cfg(test)]
#[path = "restart_throttle_tests.rs"]
mod throttle_tests;
