//! The same-volume takeover: the one path by which the shard record's standby acquires a new tenure on the retained
//! active volume, by its own acknowledged compare-and-swap on the shard record. The sequence runs these steps in order
//! and refuses at the first failed check:
//!
//! 1. Read the shard record, then the volume record, and refuse unless the shard record names this host as its standby,
//!    holds the nomination's `(g, owner, E)` with `E > 0` and this active volume, admits one more session, names a
//!    checkpoint whenever it names suffixes, and the volume is active under it, unmodified, with a layout
//!    `Layout::check_floor` admits, events that pass the poll's OWNER-EVENTS rule for this host over `peers`, a live
//!    own entry (an ended or gone one refuses `Local(Ended)`), a pair recorded for the predecessor, and the zone
//!    loop's fence mark behind that pair's entry (`VolumeRecord::deposed`): the predecessor host's latest event is a
//!    detach with no instance, behind its ended entry, which binds an instance and keeps the pair (TAKEOVER-FENCE).
//! 2. Read the host-local record, and require it present, readable, valid, bound to this instance and this volume,
//!    and carrying the pair the volume record enrolls for this host's live attach, whose entry binds this instance or
//!    none (INSTANCE-BOUND in `failover::restart`); the volume rereads after Reports #1 and #2 repeat the check.
//! 3. `Client::take_over` uses an exact-version CAS against the version read in step 1 to set `owner` to this host,
//!    advance `E` from `n` to `n + 1`, and clear the standby. The host proceeds only after the CAS acknowledges
//!    success. The session is `g·2^32 + 2n + 2`.
//! 4. Detect the driver, wait for the controller to report ready and set the local record's host ID.
//! 5. Report #1, judged against a volume record read after it that repeats the volume and own-enrollment checks:
//!    `LineagePreempt::resolve` admits a type-2 reservation held by a pair the volume record records for another
//!    host, on a live attach or an ended entry (`VolumeRecord::recorded_beside`), the owner the nomination names or a
//!    host whose tenure that owner's line of takeovers succeeded, with at most one record carrying the own host ID,
//!    under the own key, and every other registrant the own pair or a pair of `VolumeRecord::admitted`: a recorded
//!    pair, or a non-holding registrant under the key of an ended or gone entry (ENDED-NEVER-RETIRES).
//! 6. Register the own pair when Report #1 listed no record of it, whatever count that Report shows: at `N_reg`
//!    registrants the table holds `N_reg + 1` until step 7's preempt removes the holder's registration. A sequence
//!    that stops between the two leaves the own registration, holding nothing, as the row above the bound. The
//!    Report buffer holds that row, and this host's restart reads its Report #1 as the table at `N_reg` beside the
//!    own Register (`restart::parse_first`) and takes its lineage arm over it with no second Register. The
//!    takeover's Report #1 keeps the `N_reg` rule. The restart's lineage arm alone holds before such a Register
//!    (REGISTER-ROOM in `failover::restart`).
//! 7. Read the shard record and refuse `Superseded` unless it still names this tenure and active volume, then
//!    Preempt-and-Abort naming the own key as CRKEY and the key of the holder Report #1 showed as PRKEY.
//! 8. Report #2, judged against a volume record read after it that repeats the volume and own-enrollment checks: the
//!    own pair as the one holder, with one own record and every other registrant a pair of
//!    `VolumeRecord::admitted`, so the tenure starts with the recorded pairs and those ended-key registrants.
//! 9. Fence every coverage page under the new session (`Fencing::fenced`),
//!    so the acknowledged invalidations precede the tenure's service; the final shard read names the checkpoint, cut
//!    and ancestry the tenure's warm bootstrap reads ([`WarmSource`](crate::storage::WarmSource)). The successor
//!    rule holds that read's record to the record the CAS committed (LAST-READ-JUDGED).
//!
//! `Takeover::nominated` builds the takeover sequence from a witness that this standby's detector minted by
//! revalidating a published nomination. The witness must name this shard, and `now` must precede its expiry.
//! [`Takeover::next`] names the one step after a refusal: this host's same-host restart, a hold at the own tenure
//! with no restart, or nothing.
//! `Takeover::at_mark` builds the sequence for a target whose owner the takeover fence has marked.
//!
//! Invariants:
//!
//! - TAKEOVER-FENCE: step 1 refuses `Check::Unfenced`, with no write and no device command, unless the
//!   predecessor's mark stands and every host of the record's events other than this one has a latest entry that is
//!   gone or marked, or holds detaches and gone entries alone (a mark whose entry was shed), and the volume rereads after Reports #1 and #2 refuse it unless they show the same, with the
//!   mark of the entry step 1 read. The zone loop writes the mark only after it ended the predecessor's attach, detached
//!   its instance and read two listings `detach_settle_us` apart that omit it (`Reconciler::mark_deposed`), so no
//!   CAS or preempt of this takeover precedes the control-plane detach of the predecessor. A same-host restart
//!   detaches nothing of its own, and a predecessor and a successor on one instance stay unparted.
//! - NAMED-STANDBY: only the host the shard record names as standby passes step 1 or the CAS, and the CAS clears the
//!   name, so one nomination of `(g, owner, E)` yields at most one takeover. An attached host the record does not
//!   name, a replacement standby included, refuses `Stale` with no write and no device command.
//! - CAS-BEFORE-DEVICE: the sequence makes no device call before the acknowledged CAS. A refused, failed or unknown
//!   CAS ends the attempt with no device call. After an unknown outcome the caller runs only the same-host restart
//!   that [`Takeover::next`] returns (`failover::restart`): it refuses `Deposed` while the record names the
//!   predecessor. While the record names this host, the predecessor's recorded registration holding sends it through
//!   its lineage arm: its own acknowledged bump, then the preempt of that holder. It refuses at Report #1 with no
//!   flip as `Unheld` when `unheld_among_recorded` accepts the Report: nobody holds on a conclusive count, at most one
//!   record carries its host ID, under its key, and every other registrant is recorded. A Report refusal that
//!   `restart::disposition` classifies as `Flip` keeps the restart's refusal and its flip. A failed device step of
//!   that restart, an unreadable Report, or a failed bump holds the attempt with the flip disabled
//!   (DEVICE-FAILURE-HOLD). Rereads leave the attempt and session unauthorized (`NoEpochReuse`).
//! - CAS-AT-READ: the CAS conditions on the step-1 version, so a same-host restart's bump of the same record, or a
//!   record whose standby changed, commits at most one write over that version; the loser mints nothing.
//! - SUPERSEDED-TENURE-PREEMPT (`NoPreemptOfForeignKey`): the preempt names another host's key only as a successor,
//!   directly or through committed takeover writes, of that host's tenure on this volume, after the own takeover
//!   write committed. The same-host restart's lineage arm preempts under the same rule after its own acknowledged
//!   bump, as that tenure's successor: the record names its host owner, so the holder's tenure lies below it. The key is the holder's that Report #1 showed, of a
//!   pair the volume record read after it records for another host, and the step-7 read still
//!   names this tenure. A registration acquires the reservation only under a tenure of its own host on this volume:
//!   the fresh Acquire, the restart's self preempt and this preempt each follow their host's own acknowledged write
//!   of the shard record, a volume is active in one generation, and `E` rises with every tenure of it. So while the
//!   record names this tenure, every other host's holding belongs to a tenure below it: the predecessor's, or one
//!   that the predecessor's line of takeovers succeeded when a successor in that line stopped before its preempt.
//!   A holder whose key falls outside the recorded pairs, a dropped ended pair's key included, refuses before the
//!   preempt. At most [`MAX_ATTACHED`] hosts hold a live attach of the volume at one time, and `E` ([`ATTEMPTS_MAX`])
//!   bounds the depth of a chain. The argument rests on every acquisition path
//!   following its own host's acknowledged shard-record write.
//!   KEY-REUSE-EXPOSURE: a process paused between its last tenure check and the preempt can preempt a later tenure
//!   of the attachment whose key it captured, because an attachment keeps its key across its tenures. A later attach
//!   of the same host takes its own key (KEY-PER-ATTACH), so such a preempt spares it. Under the takeover fence the
//!   later tenure is one of another attachment: the fenced predecessor's attach stays ended behind its mark, so the
//!   predecessor takes no later tenure of the captured key. The deposed
//!   owner withdraws with no request on the deposing status (STATUS-IS-DEPOSITION) or under the recorded holder, and
//!   its next restart preempts that holder through its lineage arm; the paused process refuses at Report #2 or as
//!   `Superseded`, a paused lineage restart as `Lineage::Superseded` at its tenure read before the fence, and the
//!   volume stays retained. Each tenure read shows the record at that read only.
//! - HOST-LOSS-KEEPS-VOLUME: no refusal requests a retirement, and step 1 refuses before the CAS unless its volume
//!   record read records a pair for the predecessor behind its mark; a write between that read and a Report's reread
//!   that moves the mark refuses that reread `Unfenced`, and the mark keeps the pair recorded, so Report #1 admits
//!   its holding. Step 1 reads the shard record before the volume
//!   record, so a CAS that commits conditions on a shard version its volume read follows: when a designation of this
//!   host commits after the end of this host's entry and the drop of its pair, the volume read shows the entry ended
//!   and step 1 refuses `Local(Ended)` before the CAS and before any device command, so no takeover leaves the shard
//!   an owner with no recorded pair. The order closes that race only together with the owner's View, which reads the
//!   volume record before the shard record (FP-HOST-07), and the pair drop's rule NAMED-PAIR-KEPT, which keeps the
//!   pair of a host the View's shard read names standby: a drop of this host's pair then follows the end and
//!   precedes the designation. After the CAS the record names this host at `E + 1` with no
//!   standby; while the predecessor's recorded pair holds, a successor that stops before its preempt leaves it
//!   holding, the predecessor's restart refuses `Deposed` with no flip, and the successor's own restart preempts the
//!   holder through its lineage arm. A failed step of that arm holds with no flip, and when the successor's host is
//!   lost the volume and its evidence stay for the fresh-host attach: the reconciler designates an attached and
//!   enrolled fresh host over the stopped successor's tenure, and that host's takeover preempts the holder under
//!   SUPERSEDED-TENURE-PREEMPT while every other registrant is a pair of `VolumeRecord::admitted`: a recorded pair,
//!   or a non-holding registrant under the key of an ended or gone entry. One case differs: a successor that
//!   registered into a table already at `N_reg` registrants (step 6) and stopped before its preempt leaves
//!   `N_reg + 1`, with its own registration as the row above the bound. Its own restart reads that as the own
//!   Register beside the full table and preempts the holder through its lineage arm. A takeover whose Report #1
//!   counts more than `N_reg` refuses after its CAS and before any Register or preempt: the driver withholds a
//!   Report above the bound, which refuses `FirstReport`, and the takeover's parse refuses `Unparsed(Excess)` for
//!   such bytes that reach it. The successor nominated again over its own registration beside the full table
//!   refuses so and completes on its restart. A fresh host designated over that tenure reads the count with no row
//!   of its own: its takeover refuses the same way, and its restart, whose checks admit every row, refuses
//!   `Lineage::Full` before its bump with no flip request and holds at its tenure (FULL-ABOVE-HOLDS in
//!   `failover::restart`). The volume stays retained and the shard unavailable until a registration leaves the
//!   table: with the stopped successor's registration removed, the next designated standby's takeover registers
//!   into the table at `N_reg` and preempts the holder. The predecessor designated over that tenure while its own
//!   pair still holds refuses the same way at its takeover, and its restart refuses `Unobserved` before its bump
//!   with no flip request; its rerun takes the self preempt once the table counts `N_reg`. A
//!   Report #1 with nobody holding refuses `Holder(Unresolved)`. When `unheld_among_recorded` accepts the successor's
//!   restart Report, that restart refuses `Unheld` with no flip under NO-HOLDER-HOLD, so a registration that ended
//!   without a preempt leaves the volume retained as well; an unrecorded registrant keeps the refusal and its flip. A
//!   successor restart whose device step fails holds with no flip (DEVICE-FAILURE-HOLD), so a transient fault on it
//!   keeps the volume.
//! - ACTIVATION-INERT: the sequence reads and writes no activation unit; its authority is the acknowledged CAS on the
//!   record naming this host as standby, so a predecessor's activation record changes nothing it decides.
//! - LAST-READ-JUDGED: step 9 fences the pages and reads the warm source of the record the final shard read
//!   returned, so the two checks step 1 makes of the named checkpoint and of the page cap (`completable`) judge that
//!   record again ahead of step 9. A record replaced at this tenure behind the CAS that names a checkpoint the
//!   volume record's layout cannot hold refuses `Named`, and one whose page cap lies below the encoded empty page
//!   refuses `Coverage`, each with the own tenure as the recovery hint, no page fenced and no warm source; a record
//!   with both defects refuses by the checkpoint's check, which stands first. The same-host restart that follows,
//!   where it passes its step 1 and the local record's step, refuses such a record at its step 2, ahead of its
//!   device and its bump. Neither the refusal nor that restart issues a further device command, so neither
//!   releases the reservation Report #2 showed this host's pair holding, and the refusal recurs on each such
//!   restart as `restart::Check::Named` and `restart::Check::Coverage` state for its step 2. The sequence drops the
//!   record that the shard read ahead of the preempt returns and checks that read's tenure and active volume alone.
//!   Behind those two checks the takeover holds the final read's record to the record its own CAS committed
//!   (`restart::succeeds_own`): it fences the pages and reads the warm source only of a record that
//!   [`Record::succeeds`](crate::failover::records::Record::succeeds) admits as a successor of the committed one,
//!   with the committed standby in the place of a standby that the read names. A named standby is set aside
//!   because the reconciler's
//!   designation names one under an unchanged `(g, owner, E)` (STANDBY-WRITERS), the one write of the product at
//!   this tenure that the rule alone refuses; the record the CAS committed names no standby, so no read of this
//!   sequence clears one. A spare named or dropped and a write-back of an equal value pass the
//!   rule as they are, since it reads no spare and compares values. A record that breaks a rule there refuses
//!   `Records` of `StoreError::Successor`: the tenure's rule for a reach, a label or a binding that is not the
//!   committed one, and every other rule by its name, a lowered page count among them. `Superseded` is left to
//!   a record that names another `(g, owner, E)` or another active volume. The refusal names the own tenure as
//!   the recovery hint, with no page fenced and no warm source. No writer of the product writes such a record
//!   over the committed one, so the refusal shows a write from outside it. Its next step is the same-host
//!   restart, as for every refusal that names a recovery tenure ([`Next::Restart`]): the takeover sends no further
//!   store request and no device command, its incarnation ends as a rerun, and the restart of the next one is
//!   held by the kept record ahead of its device and its bump, which tells the store's owner by the store class
//!   `successor` under the restart's own status. The comparison stands ahead of the two checks of
//!   `completable`. The record it compares with is kept for this host's next starts ahead of the CAS: step 1
//!   keeps the record that the CAS would commit (`flip::taken_over` of its read) in the store client's
//!   watermark, durably (`Client::turn_down`, tried at most `restart::FENCE_ROUNDS` times; TURN-DOWN-KEPT in
//!   `storage::store::watermark`), and sends the CAS behind it. No write of this sequence therefore stands in
//!   the store without its kept record, whatever becomes of the reply, of the process or of a later step. The
//!   keep costs every takeover one whole record of its host's log, and a keep that no try made durable sends
//!   no CAS: the client is withdrawn, and the takeover refuses [`Check::TakeOver`] of `StoreError::Withdrawn`
//!   with no recovery tenure. The kept record leaves in two ways. A last read that passes the comparison
//!   releases it in the client, with no write, and the log drops it at its next write. A definite no of the
//!   store to the CAS drops it durably and ahead of the return (`Client::release_durably`): the CAS is one
//!   attempt, outside `Client::again` and `Client::asking`, so `StoreError::Refused` says that no attempt of
//!   this write landed. Two refusals leave it kept. Where a record stood kept for the shard ahead of this
//!   sequence's keep, an earlier attempt of this host may still land and the lost condition may be its doing,
//!   so nothing is dropped. Where no try records the drop, the client is withdrawn with the alarm `Log`. In
//!   both the kept record holds this standby out while another owner stands at that `(g, E)` (the cases named
//!   `not_kept` in `takeover::starts_tests`). Every other end leaves the record kept as well: an outcome that
//!   is unknown, a failed step behind the CAS, and a last read that fails the comparison, whichever check
//!   names the refusal. A read that holds a suffix and names no checkpoint always fails the
//!   comparison, since step 1 refuses such a record and the committed record is therefore none: over a
//!   committed record that names a checkpoint the read cleared it, which the checkpoint's rule refuses, and
//!   over one that names none the read's ancestry is neither empty nor the committed one, which the ancestry's
//!   rule refuses. The incarnation that the supervisor starts behind the refusal reads this
//!   host as the record's owner and runs a restart, whose client opens over the same log: ahead of its first
//!   device command and its bump that restart judges its first read against the kept record
//!   (`restart::turned_down`). The kept record is the record of an intended write and binds a read at its own
//!   tenure: the restart holds while the read stands at the kept `(g, E)` and is no successor of the kept
//!   record. It completes once the store's record passes the comparison again at the kept `(g, E)`, or
//!   stands at a tenure above the kept one's, which another sequence's write gave it. A read of a tenure
//!   below the kept one shows a write that never landed: the sequence goes on over it and leaves the kept
//!   record in place, and its own keep takes that place. A takeover of this host
//!   judges step 1's read against the kept record the same way, ahead of its keep and its CAS: a record at
//!   the kept `(g, E)` that names another owner refuses [`Check::Records`] of
//!   `StoreError::Successor` with no recovery tenure, so [`Takeover::next`] names [`Next::Stop`] and the wait
//!   goes on. A record put back below the tenure of a write whose reply this host saw is refused ahead of
//!   that judgment by the mark of the host's log, as a regression. Where the write landed with no reply and the
//!   host ended ahead of its next read, the log holds no such mark: a store that then went back below the
//!   write is taken for a write that never landed, and the sequence goes on over it. What the kept record
//!   does not reach: a start of another host, a build that does not read the turn-down file, and a file that
//!   was removed beside a log that stands. Such a start meets
//!   no kept record, and its first read is judged alone: no first read of it compares a suffix, a cut, a page
//!   count or a page cap with an earlier record; the client's read under it holds a checkpoint to the mark that
//!   its host's log kept, as for the takeover's own last read. No step of such a start refuses a page count: no
//!   stored item names the count that a shard's pages were written under, so a start that kept nothing fences the
//!   pages that a lowered count names and completes over it (the cases named `not_kept` in `takeover::tests` and
//!   `restart::lineage_tests`), and a page above that count then stands in no coverage the tenure asks.
//! - STANDBY-WRITERS: the reconciler's shard creation refuses a record naming a standby, and
//!   [`Record::succeeds`](crate::failover::records::Record::succeeds) refuses a standby change in a replacement; the
//!   reconciler's designation ([`Reconciler::designate`]) names the standby, and the flip, the takeover CAS and the
//!   planned transfer (`Client::transfer`) clear it.
//!
//! [`Reconciler::designate`]: crate::failover::reconcile::Reconciler::designate
//! [`MAX_ATTACHED`]: crate::failover::records::MAX_ATTACHED
//! [`ATTEMPTS_MAX`]: crate::failover::records::ATTEMPTS_MAX

use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::{NotSole, Pair, Registrant};
use crate::failover::flip::taken_over;
use crate::failover::identity::Exhid;
use crate::failover::poll::{Contradiction, contradiction};
use crate::failover::records::{Layout, PastLimit, ShardRecord, VolumeId, VolumeRecord};
use crate::failover::restart::{
    Driver, FENCE_ROUNDS, Failed, Local, LocalSource, Restart, Restarted, bound, enrolled,
    exhausted, layout_holds, parse, succeeds_own, turned_down,
};
use crate::failover::retire::{Role, Target, Trigger};
use crate::storage::page_coverage::{FenceRefused, Fencing};
use crate::storage::store::{Client, Key, Read, Store, StoreError, WatermarkLog};
use crate::storage::{Fenced, HolderRefusal, LineagePreempt, Session, SessionRefusal};

type StepOne = (
    Read<ShardRecord>,
    Read<VolumeRecord>,
    Option<(u32, InstanceId)>,
);

pub const LISTING_BOUND_US: u64 = 1_000_000;

pub(crate) const FENCE: u32 = 2;

/// On the listing path, the takeover lists the active volume once, immediately before the compare-and-swap. If the
/// call returns [`Unlisted`], the fence's marks determine whether the takeover proceeds.
#[derive(Clone, Copy)]
pub struct Attachments<'a>(pub &'a dyn Fn(&VolumeId) -> Result<Vec<String>, Unlisted>);

impl std::fmt::Debug for Attachments<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Attachments")
    }
}

/// The caller waits for `plane.attachments` to return before `listed_within` checks [`LISTING_BOUND_US`]. A
/// successful listing that exceeds the bound yields `Err(Unlisted)`.
pub(crate) fn listed_within(
    plane: &mut impl ControlPlane,
    volume: &VolumeId,
    mut now: impl FnMut() -> u64,
) -> Result<Vec<String>, Unlisted> {
    let asked = now();
    let listed = plane.attachments(volume)?;
    let elapsed_us = now().saturating_sub(asked);
    (elapsed_us <= LISTING_BOUND_US)
        .then_some(listed)
        .ok_or(Unlisted)
}

/// The device half of the sequence. Each method issues its step's commands. An `Ok` return follows every command's
/// terminal; an `Err` return may come while a command is outstanding, and the implementation keeps its custody.
pub trait Device {
    /// Inspects the driver before any device command.
    ///
    /// # Errors
    ///
    /// The [`Driver`] condition that forbids the start.
    fn start(&mut self) -> Result<(), Driver>;

    /// Returns once the controller reports ready.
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

    /// Takes an extended Report and returns its bytes after the driver's Report checks passed.
    ///
    /// # Errors
    ///
    /// [`Failed`] when the Report did not complete with success or the driver withheld its bytes.
    fn report(&mut self) -> Result<Vec<u8>, Failed>;

    /// Registers the own pair's key.
    ///
    /// # Errors
    ///
    /// [`Failed`] when the Register did not complete with success.
    fn register(&mut self, own: Pair) -> Result<(), Failed>;

    /// Issues the Preempt-and-Abort of the superseded holder's key.
    ///
    /// # Errors
    ///
    /// [`Failed`] when the command did not complete with success.
    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed>;
}

/// The check that refused. No variant requests a retirement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// A record read failed: step 1, a volume reread after a Report, or a shard read of a tenure check. The final
    /// shard read also refuses so, with `StoreError::Successor`, a record at the own tenure that breaks a
    /// successor rule against the record the CAS committed (LAST-READ-JUDGED); that refusal names the own tenure
    /// as its recovery tenure, and the restart behind it is held by the kept record. Step 1 refuses so, with the
    /// same error and no recovery tenure, a read at the tenure of a record this host keeps that is no successor
    /// of it (`restart::turned_down`).
    Records(StoreError),
    /// Step 1: the record names another standby, `(g, owner, E)` or active volume than this takeover's, or holds
    /// `E = 0`, a generation whose fresh first acquisition has not run.
    Stale,
    /// Step 1: the record names this host owner; the caller runs the same-host restart.
    Restart,
    /// Step 1: the shard record's cut or a suffix end lies past the last LSN this build's journal issues
    /// (`ShardRecord::within_limit`).
    PastLimit(PastLimit),
    /// Step 1: the record admits no further session.
    Exhausted(SessionRefusal),
    /// Step 1, or a volume reread after a Report: the volume record retires the volume ([`Trigger`]).
    Volume(Trigger),
    /// Step 1: the volume record records no pair for the predecessor (`VolumeRecord::records_pair_of`), so no
    /// Report can resolve its holder.
    Predecessor,
    /// At step 1 or on a volume reread, the volume record marks fewer than all displaced hosts (TAKEOVER-FENCE), or
    /// the takeover's listing identifies an instance other than this host's (LISTED-AT-TAKEOVER).
    Unfenced,
    /// Step 1 or a volume reread after a Report that ends this host's own entry (`Local::Ended`); step 2, or a volume
    /// reread whose entry for this host's live attach binds an instance other than the holder's (`Local::Binding`) or
    /// that enrolls no pair or another pair for that attach (`Local::Unenrolled`, `Local::Altered`). Step 2 also
    /// refuses the local record ([`Local`]).
    Local(Local),
    /// Step 3: the takeover CAS did not acknowledge success. A keep that no try made durable refuses so with
    /// `StoreError::Withdrawn` and no recovery tenure: the CAS was not sent.
    TakeOver(StoreError),
    Driver(Driver),
    Ready(Failed),
    HostId(Failed),
    FirstReport(Failed),
    /// Report #1 did not parse under the reservation limits.
    Unparsed(NotSole),
    /// Report #1 fails the holder or registrant checks of the superseded-tenure preempt ([`HolderRefusal`]).
    Holder(HolderRefusal),
    Register(Failed),
    Preempt(Failed),
    SecondReport(Failed),
    /// Report #2 refuses the own pair as the holder among recorded registrants.
    NotSole(NotSole),
    /// Report #2 failed structural decoding.
    SecondUnparsed(NotSole),
    /// The record has moved past the acknowledged CAS: a shard read of a tenure check returned a record that
    /// names another `(g, owner, E)` or another active volume.
    Superseded,
    /// Step 1: the shard record's `C_page` lies below the encoded empty page (`Fencing::page_bytes`); the takeover
    /// refuses before its compare-and-swap with no recovery tenure and the record unchanged, so the standby goes
    /// on waiting and each nomination of the record refuses the same way. The final shard read: its record holds
    /// such a `C_page` (LAST-READ-JUDGED). Step 9: the coverage pages could not be fenced under the new session.
    Coverage(FenceRefused),
    /// Step 1: the shard record names suffixes and no checkpoint, which the warm read cannot replay; the takeover
    /// refuses before its compare-and-swap with the record unchanged.
    SuffixOnly,
    /// Step 1: the shard record names a checkpoint the volume's layout cannot hold (`restart::layout_holds`), which
    /// the warm load would refuse behind a takeover that deposed its predecessor; the takeover refuses before its
    /// compare-and-swap with no recovery tenure and the record unchanged. The final shard read: its record names
    /// such a checkpoint, and the takeover refuses ahead of step 9 with the own tenure (LAST-READ-JUDGED).
    Named,
    /// `Unvetted` carries the reason `vet` returned for rejecting the step-1 record pair.
    Unvetted(String),
}

/// A refused takeover. `recovery` names this host's tenure `(g, self, E + 1)` after an unknown, `Log` or `Regression`
/// CAS outcome and after every refusal that follows the acknowledged CAS, and is `None` otherwise; the record may hold
/// that tenure, and the hint licenses nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub check: Check,
    pub recovery: Option<Target>,
}

impl Refused {
    /// Whether the refusal leaves this standby only the same-host restart: it is [`Check::Restart`] or names a
    /// recovery tenure. [`Takeover::next`] returns [`Next::Restart`] exactly then.
    pub(crate) fn restarts(&self) -> bool {
        self.recovery.is_some() || self.check == Check::Restart
    }

    pub(crate) fn local_check(&self) -> Option<bool> {
        match self.check {
            _ if self.recovery.is_some() => Some(true),
            Check::Unfenced | Check::Unvetted(_) => Some(true),
            Check::Local(Local::Ended) => None,
            Check::Local(_) => Some(false),
            _ => None,
        }
    }
}

/// One takeover of the shard's active volume by this host, the record's standby, for the arbiter's nomination of
/// `target`.
#[derive(Debug, Clone, Copy)]
pub struct Takeover<'a> {
    /// This standby's inputs: the shard, its holder of the active volume, the bounds, the reservation limits, the
    /// verified instance of each standby host the caller expects, a host whose attach failed with no enrolled pair
    /// included, as in `Reads::peers`, and the intervals of one key
    /// the coverage keeps on a page.
    restart: Restart<'a>,
    /// The `(g, owner, E)` the nomination names.
    target: Target,
    attachments: Attachments<'a>,
}

/// The standby's one step after a refused takeover. No variant flips or retires, so host loss keeps the volume
/// (HOST-LOSS-KEEPS-VOLUME).
#[derive(Debug, Clone, Copy)]
pub enum Next<'a> {
    /// Run only this same-host restart, whose step 1 issues no device command unless the shard record names this host
    /// owner: the refusal is [`Check::Restart`], or names a recovery tenure because the CAS may have committed or did.
    /// It carries the peers the takeover was built with; the caller rebinds [`Restart::peers`] to the hosts its
    /// current read of the volume record shows attached with no enrolled pair before running it, since an attach the
    /// reconciler recorded after those peers were fixed, with an entry that binds no instance, refuses step 1 as
    /// `Check::Volume(Events)` with the flip. A final shard read that broke a successor rule against the record the
    /// CAS committed is such a refusal, with the own tenure as its recovery tenure: the sequence kept the committed
    /// record, and the restart that a later incarnation of this host starts is held by it ahead of its device and
    /// its bump (`restart::turned_down`), until the store's record passes the comparison again or stands at a
    /// tenure above the kept one's (LAST-READ-JUDGED).
    Restart(Restart<'a>),
    /// End the attempt: the CAS committed nothing and the sequence issued no device command.
    Stop,
}

impl<'a> Takeover<'a> {
    /// The takeover a revalidated nomination starts: the `(g, owner, E)` of `witness`, with `restart`'s holder,
    /// bounds, limits, peers and intervals, which name this standby. `None` unless `witness` names `restart`'s shard
    /// and `now < witness.until_us`, so a witness of another shard and an expired one start nothing. The standby's
    /// detector mints the witness only while it revalidates the nomination ([`Watch::revalidate`]), so a
    /// self-suspecting standby, a lapsed probe cycle and a target the last sync dropped mint none. The expiry is
    /// checked here only, so the caller runs the takeover in the turn that built it. Detection carries no safety:
    /// the CAS of [`Takeover::run`] decides.
    ///
    /// [`Watch::revalidate`]: crate::failover::detect::host::Watch::revalidate
    pub(crate) fn nominated(
        restart: Restart<'a>,
        witness: &Revalidated,
        now: u64,
        attachments: Attachments<'a>,
    ) -> Option<Self> {
        (witness.shard == restart.shard && now < witness.until_us).then_some(Self {
            restart,
            target: witness.target,
            attachments,
        })
    }

    /// `at_mark` accepts a matching-shard `witness` even at or after `witness.until_us`.
    pub(crate) fn at_mark(
        restart: Restart<'a>,
        witness: &Revalidated,
        attachments: Attachments<'a>,
    ) -> Option<Self> {
        (witness.shard == restart.shard).then_some(Self {
            restart,
            target: witness.target,
            attachments,
        })
    }

    /// The step after `refused`: [`Next::Restart`] of this standby's volume when the refusal is [`Check::Restart`] or
    /// names a recovery tenure, and [`Next::Stop`] otherwise. A reread licenses no session: the restart mints one
    /// only from its own acknowledged bump.
    pub fn next(&self, refused: &Refused) -> Next<'a> {
        if !refused.restarts() {
            return Next::Stop;
        }
        Next::Restart(self.restart)
    }

    /// # Errors
    ///
    /// `run` propagates failures from the built-in checks in [`Takeover::run_vetted`].
    #[cfg(test)]
    pub(crate) fn run<S: Store, L: WatermarkLog, D: Device>(
        &self,
        client: &mut Client<S, L>,
        local: &impl LocalSource,
        device: &mut D,
    ) -> Result<Restarted, Refused> {
        self.run_vetted(client, local, device, |_, _, _| Ok(()))
    }

    /// Runs the sequence through `client`, the local record of `local` and `device`.
    ///
    /// # Errors
    ///
    /// [`Refused`] at the first failed check, after which the sequence issued no further device command.
    /// After step 2, `run_vetted` calls `vet` with the step-1 volume record and shard record. If `vet` returns
    /// `Err(reason)`, `run_vetted` returns a `Refused` carrying `Check::Unvetted(reason)` before attempting the
    /// compare-and-swap.
    pub(crate) fn run_vetted<S: Store, L: WatermarkLog, D: Device>(
        &self,
        client: &mut Client<S, L>,
        local: &impl LocalSource,
        device: &mut D,
        vet: impl FnOnce(&mut Client<S, L>, &VolumeRecord, &ShardRecord) -> Result<(), String>,
    ) -> Result<Restarted, Refused> {
        let before = |check| Refused {
            check,
            recovery: None,
        };
        let (shard, volume, mark) = self.records(client).map_err(before)?;
        // Step 1 matched the read to `self.target` and bounded `E` below `ATTEMPTS_MAX`.
        let own_target = Target {
            owner: self.restart.holder.host,
            attempts: self.target.attempts + 1,
            ..self.target
        };
        let own = bound(&self.restart.holder, local, volume.value());
        #[cfg(test)]
        let own = crate::failover::restart::tests::step_two(
            own,
            &self.restart.holder,
            local,
            volume.value(),
        );
        let own = own.map_err(|local| before(Check::Local(local)))?;
        let mark = mark.ok_or_else(|| before(Check::Unfenced))?;
        // The attach entry step 2's record enrolls the own pair for, which every later volume read judges.
        let pin = (
            own,
            volume.value().pinned_attach(self.restart.holder.host, own),
        );
        // `vet` judges the shard read the compare-and-swap conditions on.
        vet(client, volume.value(), shard.value())
            .map_err(|reason| before(Check::Unvetted(reason)))?;
        if self.listing_refuses() {
            return Err(before(Check::Unfenced));
        }
        // TURN-DOWN-KEPT: the record this host keeps for the shard judges step 1's read ahead of the CAS. A
        // read at the kept tenure that is no successor of it takes no CAS and names no recovery tenure.
        turned_down(client, shard.value())
            .map_err(|rule| before(Check::Records(StoreError::Successor(rule))))?;
        // The keep stands ahead of the write: the record that the CAS would commit is kept for this host's next
        // start before the CAS is sent, so no write of this sequence stands in the store without its kept
        // record, whatever becomes of the reply, of the process or of the steps behind it. A keep that no try
        // made durable withdraws the client, and the CAS below then refuses `Withdrawn` ahead of any request.
        // Where `taken_over` refuses the read, the CAS refuses it the same way and sends nothing.
        //
        // A record that the client still keeps here stands above the read, which the judgment above passed as
        // the sign of a write that never landed. It is an earlier attempt of this host whose fate is unknown,
        // and this keep takes its place.
        let earlier = client.turned_down(self.restart.shard).is_some();
        let intended = taken_over(shard.value(), self.target, self.restart.holder.host).ok();
        if let Some(intended) = &intended {
            let kept = client.turn_down(intended, FENCE_ROUNDS).is_ok();
            debug_assert!(kept || client.withdrawn());
        }
        let taken = client
            .take_over(&shard, self.target, self.restart.holder.host)
            .map_err(|error| {
                // A definite no of the store drops the kept record, durably and ahead of the return: no
                // attempt of this write can have landed. That holds where the one attempt of this call was
                // answered as not committed, which is the error `Refused` (the client returns a refusal of a
                // later attempt of one write as `Unknown`), and where no earlier attempt of this host stood
                // kept: such an attempt may still land, and the lost condition may be its doing, so the kept
                // record then stays for the next start's read. Where no try records the drop, the client is
                // withdrawn with the alarm `Log` and the kept record stays, which holds this host at that
                // tenure.
                if let (Some(intended), false, StoreError::Refused(_)) =
                    (&intended, earlier, &error)
                {
                    let _ = client.release_durably(intended, FENCE_ROUNDS);
                }
                Refused {
                    recovery: error.may_commit().then_some(own_target),
                    check: Check::TakeOver(error),
                }
            })?;
        let committed = *taken.committed().value();
        let session = Session::activate(taken)
            .expect("step 1 refused an exhausted generation or attempt counter");
        let refuse = |check| Refused {
            check,
            recovery: Some(own_target),
        };
        device
            .start()
            .map_err(|driver| refuse(Check::Driver(driver)))?;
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
            self.restart.limits.registrants() as usize
        ];
        let first = device
            .report()
            .map_err(|failed| refuse(Check::FirstReport(failed)))?;
        let report = parse(self.restart.limits, &first, &mut entries)
            .map_err(|refusal| refuse(Check::Unparsed(refusal)))?;
        let volume = (self.reread(client, pin, shard.value(), mark)).map_err(refuse)?;
        let admitted: Vec<Pair> = volume.value().admitted(report.entries).copied().collect();
        let preempt = LineagePreempt::resolve(
            &report,
            &admitted,
            volume.value().recorded_beside(self.restart.holder.host),
            own,
            &self.restart.bounds,
        )
        .map_err(|refusal| refuse(Check::Holder(refusal)))?;
        if !report.entries.iter().any(|entry| entry.pair == own) {
            device
                .register(own)
                .map_err(|failed| refuse(Check::Register(failed)))?;
        }
        self.current(client, &session).map_err(refuse)?;
        device
            .preempt(preempt)
            .map_err(|failed| refuse(Check::Preempt(failed)))?;
        let second = device
            .report()
            .map_err(|failed| refuse(Check::SecondReport(failed)))?;
        let report = parse(self.restart.limits, &second, &mut entries)
            .map_err(|refusal| refuse(Check::SecondUnparsed(refusal)))?;
        let volume = (self.reread(client, pin, shard.value(), mark)).map_err(refuse)?;
        let recorded: Vec<Pair> = volume.value().admitted(report.entries).copied().collect();
        let fenced = Fenced::restarted(&report, own, &recorded, &self.restart.bounds)
            .map_err(|refusal| refuse(Check::NotSole(refusal)))?;
        let current = self.current(client, &session).map_err(refuse)?;
        // LAST-READ-JUDGED: the completion fences this record's pages and reads its warm source. The comparison
        // with the record the CAS committed stands ahead of every other check of the read. The committed record
        // is kept since before the CAS: where the comparison fails it stays kept for this host's next start,
        // whichever check names the refusal, and where it passes the client drops it, with no write of its own.
        let broken = succeeds_own(current.value(), &committed).err();
        if broken.is_none() {
            client.release(self.restart.shard);
        }
        completable(current.value(), &volume.value().layout).map_err(refuse)?;
        if let Some(rule) = broken {
            return Err(refuse(Check::Records(StoreError::Successor(rule))));
        }
        Restarted::complete(
            client,
            (&current, volume.value()),
            (session, fenced, recorded, pin.1),
            self.restart.intervals,
        )
        .map_err(|refused| refuse(Check::Coverage(refused)))
    }

    /// The tenure check before the preempt and before the capability returns, which yields the record it read; a
    /// pause after its read is KEY-REUSE-EXPOSURE.
    fn current<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        session: &Session,
    ) -> Result<Read<ShardRecord>, Check> {
        crate::failover::restart::named_tenure(
            client,
            self.restart.shard,
            self.restart.holder.volume,
            session,
        )
        .map_err(Check::Records)?
        .ok_or(Check::Superseded)
    }

    /// Step 1: the shard record, which the CAS conditions on, then the volume record (HOST-LOSS-KEEPS-VOLUME). Both
    /// reads precede the checks of [`Takeover::step_one`], so a failed read refuses `Records` whatever the roles.
    fn records<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
    ) -> Result<StepOne, Check> {
        #[cfg(test)]
        if tests::volume_first() {
            let volume = client
                .read::<VolumeRecord>(Key::Volume(self.restart.holder.volume))
                .map_err(Check::Records)?;
            let shard = client
                .read::<ShardRecord>(Key::Shard(self.restart.shard))
                .map_err(Check::Records)?;
            return self.step_one(shard, volume);
        }
        let shard = client
            .read::<ShardRecord>(Key::Shard(self.restart.shard))
            .map_err(Check::Records)?;
        let volume = client
            .read::<VolumeRecord>(Key::Volume(self.restart.holder.volume))
            .map_err(Check::Records)?;
        self.step_one(shard, volume)
    }

    /// Step 1's checks of the shard record `shard` and the volume record `volume`.
    fn step_one(
        &self,
        shard: Read<ShardRecord>,
        volume: Read<VolumeRecord>,
    ) -> Result<StepOne, Check> {
        let record = shard.value();
        if record.active == self.restart.holder.volume && record.owner == self.restart.holder.host {
            return Err(Check::Restart);
        }
        if record.standby != Some(self.restart.holder.host)
            || Target::of(record) != self.target
            || record.active != self.restart.holder.volume
            || record.attempts == 0
        {
            return Err(Check::Stale);
        }
        record.within_limit().map_err(Check::PastLimit)?;
        exhausted(record).map_err(Check::Exhausted)?;
        if record.checkpoint.is_none() && !record.ancestry.as_slice().is_empty() {
            return Err(Check::SuffixOnly);
        }
        self.judge(record, volume.value(), None)?;
        if !volume.value().records_pair_of(self.target.owner) {
            return Err(Check::Predecessor);
        }
        completable(record, &volume.value().layout)?;
        let mark = self.fenced(volume.value());
        #[cfg(test)]
        let mark = mark.or_else(tests::unfenced);
        Ok((shard, volume, mark))
    }

    /// TAKEOVER-FENCE: the takeover accepts the predecessor's mark only when every host other than
    /// `self.restart.holder.host` has a latest entry that is gone or marked.
    fn fenced(&self, volume: &VolumeRecord) -> Option<(u32, InstanceId)> {
        let set = volume.fenced_beside(self.restart.holder.host);
        (volume.deposed(self.target.owner)).filter(|_| set.is_ok())
    }

    fn listing_refuses(&self) -> bool {
        let holder = &self.restart.holder;
        let Ok(listed) = (self.attachments.0)(&holder.volume) else {
            return false;
        };
        let mut whole = true;
        let mut own = false;
        for id in &listed {
            match InstanceId::new(id) {
                Some(id) if id == holder.instance => own = true,
                Some(_) => return true,
                None => whole = false,
            }
        }
        whole && !own
    }

    /// The poll's OWNER-EVENTS rule for this host over `self.restart.peers`, so the predecessor and each other live
    /// host is enrolled or bound.
    fn judge(
        &self,
        shard: &ShardRecord,
        volume: &VolumeRecord,
        own: Option<(Pair, Option<u32>)>,
    ) -> Result<(), Check> {
        match contradiction(
            Role::Active,
            Some(self.restart.peers),
            own,
            &self.restart.holder,
            shard,
            volume,
        ) {
            None => Ok(()),
            Some(Contradiction::Retire(trigger)) => Err(Check::Volume(trigger)),
            Some(Contradiction::Unnamed) => Err(Check::Volume(Trigger::VolumeState)),
            Some(Contradiction::Ended) => Err(Check::Local(Local::Ended)),
        }
    }

    /// READ-ORDER-ADMISSION: a Report is judged against a volume record read after it, which must pass the volume
    /// checks and still enroll the own pair under an entry that binds the holder's instance or none.
    fn reread<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        (own, attach): (Pair, Option<u32>),
        shard: &ShardRecord,
        mark: (u32, InstanceId),
    ) -> Result<Read<VolumeRecord>, Check> {
        let volume = client
            .read::<VolumeRecord>(Key::Volume(self.restart.holder.volume))
            .map_err(Check::Records)?;
        self.judge(shard, volume.value(), Some((own, attach)))?;
        let reread = self.fenced(volume.value());
        #[cfg(test)]
        let reread = reread.or_else(tests::unfenced);
        if reread != Some(mark) {
            return Err(Check::Unfenced);
        }
        enrolled(&self.restart.holder, volume.value(), own).map_err(Check::Local)?;
        Ok(volume)
    }
}

fn completable(record: &ShardRecord, layout: &Layout) -> Result<(), Check> {
    record.within_limit().map_err(Check::PastLimit)?;
    if !layout_holds(record, layout) {
        return Err(Check::Named);
    }
    Fencing::page_bytes(record)
        .map(drop)
        .map_err(|refusal| Check::Coverage(FenceRefused::Fencing(refusal)))
}

#[cfg(test)]
#[path = "takeover_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "takeover_listing_tests.rs"]
mod listing_tests;

#[cfg(test)]
#[path = "takeover_starts_tests.rs"]
mod starts_tests;
