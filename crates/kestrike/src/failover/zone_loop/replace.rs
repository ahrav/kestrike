//! The loop replaces a shard's lost active volume through the gated `Reconciler` replacement steps. Each
//! `Step::Replace` makes at most one replacement effect: the receipt's start or latch, one create, the replacement's
//! attach record, its attach request, the spare naming, the flip with the retirement of the volume it displaced, the
//! retirement of a rejected replacement, the retirement of a lost replacement with the receipt's next attempt, or
//! that receipt write alone (ABANDON-OWED).
//!
//! - LOSS-NEEDS-EVIDENCE: an isolated receipt start, a create, the replacement's attach record and request, the spare
//!   naming and the flip each require `plan::complete_loss` to admit the survey's `VolumeJudgement`; the hold's start
//!   needs the loss `confirmed`. The check runs on every tick, so a receipt that opened on earlier evidence advances
//!   only while the loss still reads. A lost replacement is retired only on a complete view that ends a run of
//!   `loss_run` complete views, so each listing of the run that reads it lost is a complete one. The settling
//!   read of an issued receipt (SETTLE-AFTER-REFUSAL) sends read requests alone, so its step needs no such
//!   admission; on a survey `plan::complete_loss` does not admit, `Sent::create` answers
//!   `CreateError::Unknown` with no provider call, so that step sends no create.
//! - CORRELATED-HOLD: with `others > 0`, the active volume's confirmed loss and an unreleased receipt, the step's one
//!   write is the hold, made by `Reconciler::replacement` for a new receipt or `Reconciler::latch` over a pending
//!   receipt of any phase that is neither held nor released. The operator's `Reconciler::release_hold` clears a hold,
//!   and a released receipt keeps its release. Each effect on a created replacement follows a receipt read in the
//!   same step that equals the survey's, so a hold latched between the survey and that read stops the attach record,
//!   the attach request, the naming, the flip, the rejection and the abandon.
//!   The hold's write proceeds on a tick whose write budget is spent (ONE-ATTEMPT in `zone_loop::actuate`). Writing
//!   the hold on the same tick preserves it even if the other volume's impairment clears before the next tick.
//! - CREATE-AFTER-ISSUE: the provider call happens inside `Reconciler::create_attempt`, after its issue write, for the
//!   request and attempt this step admitted at or below `create_attempts_max`; a higher attempt raises
//!   `Reason::Attempts`, and a stored receipt of another request or attempt sends nothing. A
//!   retry of the same request and attempt waits `create_settle_us` after the loop's previous call for that pair; a
//!   create of a later attempt waits `backoff_us(create_backoff_us, create_backoff_max_us, failures - 1)` over the
//!   request's failed creates. `failures` counts an attempt once where a call of it got a `Failed` create or a
//!   confirming empty settling read, also where the raise write behind that answer commits with its reply lost.
//!   A later call of a counted attempt that returns a volume leaves the count as it stands.
//!   A create spends one write and one call of the tick's budget. The create step spends neither and raises
//!   `Reason::Step` with `ReconcileError::Layout` for a layout `plan::unissuable` refuses. Its refusals include
//!   the one `Provider::admits` gives an open receipt's layout, which the loop keeps in `Unissued` ahead of the
//!   actuation's first step (`ZoneLoop::keep_refusals`) and asks again on each actuation. A refusal the provider
//!   withdraws remains in effect through that actuation's steps. On the next survey, `zone_loop::plan` applies
//!   its ordinary unit rule to the receipt (REPLACE).
//!   A step whose `Reconciler::create_attempt` returns ahead of the provider returns its call to that budget.
//!   When `create_attempt` returns before calling the provider and before attempting a store write, the step
//!   leaves a unit of write budget available to later steps.
//!   `Reconciler::create_attempt` returns `Stale` before the provider call once the shard record holds the receipt's
//!   generation. The receipt keeps the issued token for the operator to settle.
//! - LOST-VOLUME-LAYOUT: a replacement takes the layout that the lost active volume's record holds. While the
//!   directory states another layout for the shard, the step raises `Reason::Step` with
//!   `ReconcileError::Layout` on each tick, ahead of the write credit and of the receipt's start, and its
//!   `LayoutRefusal::Tag` holds the record's layout as `listed`.
//! - ADMIT-BEFORE-RECEIPT: `ZoneLoop::decide` asks `Provider::admits` of that layout ahead of the write credit and
//!   of the receipt's start. A refusal raises `Reason::Step` with `ReconcileError::Layout`.
//! - SETTLE-AFTER-REFUSAL (`failover::loss`): for an issued receipt whose layout `Provider::admits` refuses,
//!   `Reconciler::create_attempt` calls `Provider::settle`. The read takes the create's place in the step's
//!   budget and in the `create_settle_us` wait before the next call for the same request and attempt. A read
//!   that returns a volume advances the step as a create does. The first read of an attempt that returns
//!   `Ok(None)` waits `Reason::Settling` with the receipt issued (`SettleError::Unconfirmed`); a second empty
//!   read of the same attempt, from the same loop process, raises the attempt and waits `Reason::Settling`. The
//!   second read runs on a survey `create_settle_us` or more after the first survey that followed the first read
//!   (`Create::stamp`). `SettleError::Unread`, `SettleError::Ambiguous` and an `Unconfirmed` that the provider
//!   itself returns raise the alarm `Reason::Step` with `ReconcileError::Settle` on each tick that reads, and the
//!   receipt stays issued. The read needs no admission by `plan::complete_loss`: a volume with no record beside
//!   another shard's issued receipt leaves each such shard's view incomplete (`Lookup::unknown` in
//!   `zone_loop::observe`), and the read that records the volume ends that state, so each issued token of a
//!   refused layout settles whatever other issued receipts and unrecorded volumes stand. Such a step passes the
//!   create step the count of other impaired volumes only while the shard's own loss reads confirmed, so it
//!   latches no hold over a volume that reads recovered (CORRELATED-HOLD), and the `Replace` steps of issued
//!   receipts take the tick's calls in turn (CALL-ROTATION in `zone_loop::actuate`).
//! - LAYOUT-LISTED (`failover::records`): the attach record, the attach request, the spare naming and the flip of
//!   a created replacement each follow, in the same step, `Layout::check_listed` of the receipt's layout on the
//!   volume's row of the survey's zone listing: the row's capacity holds the layout, and its layout tag states
//!   it. The check reads the listed volume alone and asks no `Provider::admits`, so a replacement created under
//!   an earlier provider configuration advances while its own row holds its layout. A refusal raises
//!   `Reason::Step` with `ReconcileError::Layout` on each tick, ahead of those four effects; a survey whose
//!   listing holds no row of the volume waits `Reason::Unhealthy`. When the replacement holds an attach event, a
//!   retiring attachment mismatch takes precedence over the layout alarm (VERIFY-BEFORE-NAMING). A receipt the
//!   check refuses holds no unit of `replacements_inflight_max`, and its step names no host, so it takes no
//!   host's attachment headroom and reads as no designation to the deploy phase (REPLACE in `zone_loop::plan`);
//!   this step reads the attaching host from the replacement's attach event. The step runs on a tick whose
//!   budgets are spent.
//! - VERIFY-BEFORE-NAMING: `add_spare` and `flip_to` follow, in the same step, the survey's listing of the replacement
//!   as available, its record's check as unused for its attaching host, that host's check as live and admitted by the
//!   directory, and a fresh attachment listing that `attachments::check` admits for the host's instance alone
//!   (LISTED-SPARE). The step applies the same check first to the
//!   replacement's row of the survey's zone listing, as listed: a record whose instance ID the listing could not
//!   read is an empty entry and counts as foreign. When
//!   `Mismatch::retires` is true for either listing, the loop retires the replacement in the records
//!   through `Reconciler::retire_spare`, whose own shard read decides the spare removal, and raises
//!   `Reason::Foreign`. A retiring mismatch in the survey's listing rejects the replacement before the fresh
//!   attachment read; every other survey result leads to that read. The attach request follows a survey row and
//!   a fresh listing that both read the host's instance missing; where the row passes the check and the fresh
//!   listing omits the instance, the step waits `Reason::Moved` and the next survey decides (CALL-ROTATION in
//!   `zone_loop::actuate`).
//!   The loop keeps the rejected volume in memory until that retirement settles and repeats it on
//!   later ticks whatever the listing then shows. A replacement whose record reads retired raises `Reason::Foreign`
//!   with no listing read, after the settling shard write while the shard record still names it spare. A loop
//!   that keeps the entry of its own abandon of that receipt attempt goes to the abandon ahead of that read and
//!   raises no `Reason::Foreign` (ABANDON-OWED). `Reconciler::retire_spare` retires a replacement that the shard record
//!   does not name spare only where the replacement's record names the shard (RETIRE-UNDER-NAMED-SHARD in
//!   `failover::reconcile`), as the create under the receipt leaves it. A replacement whose record names no shard,
//!   which a create leaves when its receipt read `Created` before any write named the volume, refuses
//!   `ForeignVolume` there on every repeat with no write, an alarm of `Reason::Step`, and its record stays short
//!   of retired. `add_spare` names a replacement only where its record names the shard too
//!   (NAME-UNDER-NAMED-SHARD), so the loop's naming of such a replacement refuses `ForeignVolume` the same way on
//!   every repeat, and the loop neither names it nor flips to it. `flip_to` activates a spare only where its record
//!   names the shard as well, so a spare that the shard record already names and whose record names no shard is
//!   neither flipped to nor retired: the flip, the rejection and the abandon of a spare record short of retired
//!   each raise `Reason::Step` with `ForeignVolume` on every repeat and leave the store unchanged. A named spare
//!   whose record already reads retired or deleted can still take the settling shard write of its rejection,
//!   which removes it from the spare slot, and its step raises `Reason::Foreign`.
//!   For a replacement short of active that the shard
//!   record does not name spare, `Reconciler::retire_spare` also reads the shard's receipt and refuses `Conflict`
//!   with no write while it reads issued (RETIRE-AFTER-ISSUED-CREATE in `failover::reconcile`). The rejection and
//!   the abandon follow a receipt read of the same step that records the replacement as created, so they meet that
//!   refusal only where another reconciler retired the replacement, raised the attempt and issued its create after
//!   this step's volume read; the step then waits `Reason::Moved`.
//! - ATTACH-ENTRY: the replacement's attach record and its attach request each follow two reads of the shard
//!   record. The survey's read names no spare other than the replacement under its attaching host: a step whose
//!   survey names another spare makes neither effect, and raises `Reason::Spare` once the checks of the
//!   replacement's record and of its attaching host pass, also where that spare has left the record since. A
//!   shard read of the same step (`Self::shard_unmoved`) holds the survey's `(g, owner, E)`, active volume and
//!   spare slot at reach `Shared`; a read that differs waits `Reason::Moved`. A flip, or a spare another
//!   reconciler named, between the survey and that read leaves the receipt as it stood: the step's receipt read
//!   shows neither and its shard read shows both, so a replacement the shard record superseded by that read takes
//!   no attach record and no attach request. Neither effect carries a condition on the shard record's version: a
//!   flip or a naming that commits behind the step's shard read meets one attach record or one attach request of
//!   the replacement, and the next survey reads it. The attach request also follows a second read of the
//!   replacement's record, behind the step's attachment listing, that finds the record at the version of the read
//!   that admitted the request (`Self::replacement_unmoved`, RECORD-AFTER-LISTING in `zone_loop::reclaim`); a
//!   read that differs waits `Reason::Moved`.
//! - PLANNED-HOST: the attach request, the spare naming and the flip act on the host the plan gave the step. The
//!   step reads the replacement's attach event in its own read of the volume record. Where that event names a
//!   host other than the plan's, or the plan named none, the step waits `Reason::Moved` ahead of those three
//!   effects, and the next survey reads the event. The attach record follows a read that holds no event and
//!   takes the plan's host. The deploy phase counts the tick's designations by the plan's hosts (DESIGNATING in
//!   `zone_loop::deploy`), so each of the four effects lands on a host the gate counted. The layout alarm, the
//!   checks of the attaching host, `Reason::Spare` and the rejection read the event's host under any plan.
//! - FLIP-ENTRY: `flip_to` follows the step's receipt read, which equals the survey's receipt: the spare is the
//!   receipt's created volume, unheld, at the generation after the shard record's. `flip_to` conditions its write
//!   on a shard read that names the verified spare and refuses a hold it reads over that spare. It refuses
//!   `ForeignVolume`, before any write, a spare whose record names another shard or none and a displaced volume
//!   whose record names another shard (NAME-UNDER-NAMED-SHARD in `failover::reconcile`); the step then raises
//!   `Reason::Step` and returns its write to the tick's budget, as the step does for a `Past` and for every other
//!   refusal of `flip_to` ahead of its first write, a `Stale` or a `Conflict` of its first reads among them. A
//!   shard record that names another spare raises
//!   `Reason::Spare`. A receipt at any other later generation raises a step conflict. The flip's precondition is its
//!   fence (FLIP-FENCE in `failover::reconcile`): two clean listings of the displaced volume that `ZoneLoop::fence`
//!   kept for the receipt's attempt. Once a standing fence is past its bound (`ZoneBounds::fence_us` after its
//!   start) while the displaced volume shows an attachment or reads unknown, each wait of the step ahead of the
//!   fence for the spare's state or its host's (`Unhealthy`, `Unlisted`, `Attacher`, `Unreported`) raises
//!   `Alarm(Fence)` in its place (`ZoneLoop::fence_lingers`); the alarm sends no detach and writes no flip.
//!   The `Unconfirmed` wait raises `Alarm(Fence)` at once behind a detach this loop sent for the receipt's fence or
//!   over the receipt's fence mark (`ZoneLoop::fence_detached`), and otherwise once the standing fence is past its
//!   bound (`ZoneLoop::fence_overdue`).
//! - FENCE-STAGE: `ZoneLoop::ahead_of_fence` and `ZoneLoop::stage_bound` turn a wait of the step into
//!   `Alarm(Fence)` once the loss stage has stood `ZoneBounds::fence_us`. The loss stage stands while the survey
//!   reads a pending, unheld receipt that records its attempt's spare as created. The loss-stage bound counts from
//!   when the loop creates the spare or first observes the stage, at the earliest from the loop's start floor, and
//!   `ZoneLoop::keep_stages` tracks the loss-stage bound separately from the loop's fences. The loss-stage bound
//!   applies to waits ahead of the fence and to waits the step returns after spare creation and before a barrier
//!   write: PLANNED-HOST's `Moved`, the spare's listing short of its host's instance, the missing attaching host,
//!   and the waits of the attach record, the attach request and the naming. The loss-stage bound applies over a
//!   clean listing of the displaced volume regardless of fence ownership. The alarm keeps the attachment and flip
//!   state, and the step's other alarms stand. The `Unconfirmed` wait keeps the fence's bound. Creating the next
//!   attempt's spare starts a new loss-stage interval. After a restart, the loop's first survey of the loss stage
//!   starts a fresh `ZoneBounds::fence_us` interval.
//! - FENCE-MARK: `Reconciler::bar_marked` writes the fence's mark into an unmarked receipt and preserves an existing
//!   mark.
//! - ABANDON-ENTRY: `abandon` follows this tick's listing of the created volume as lost under an unheld receipt, a
//!   receipt read in the same step equal to the survey's, and the retirement of that volume by
//!   `Reconciler::retire_spare`, which removes it as spare when its own shard read names it and otherwise retires
//!   it only where its record names the shard (RETIRE-UNDER-NAMED-SHARD in `failover::reconcile`). The next attempt
//!   opens held only beside another impaired volume while the active volume's loss still reads confirmed
//!   (CORRELATED-HOLD); over an active volume that no longer reads lost it opens unheld. An abandon the loop owes
//!   follows the entry it keeps in place of this tick's listing, under the same unheld receipt and behind the
//!   same receipt read (ABANDON-OWED).
//! - SPARE-HOST-LOST: `spare_host_lost` requires a non-retired `held` record and a lost survey verdict for the host
//!   named in its attach event.
//! - ABANDON-OWED: the abandon retires the lost volume and then writes the receipt. From its write spend the loop
//!   keeps an entry under the shard for the receipt's request, attempt and created volume, and the entry takes the
//!   retirement's witness once a retirement step returns it. An entry stands on a survey when it fits the survey's
//!   receipt and either holds the witness or the survey reads the volume's record retired under the entry's
//!   shard: the shard record names the volume spare, or the volume's record names the shard (`Owing::stands`).
//!   A retired record under neither pairing refuses each retirement step `ForeignVolume`
//!   (RETIRE-UNDER-NAMED-SHARD in `failover::reconcile`), so a witnessless entry over it ends at the next
//!   actuation and frees its slot of `OWED_MAX`. A named spare whose record names another shard or none
//!   reaches that state when its settling write commits with its reply lost.
//!   While the entry stands, the shard's `Replace` step goes to the abandon ahead of its reads of the volume's
//!   health, the kept rejections and the volume's listing row, and behind the receipt's hold and a due latch
//!   (CORRELATED-HOLD). With the witness kept, the step reads the receipt and sends the receipt's write alone.
//!   With the record retired and no witness, the retirement steps make the settling shard write alone and return
//!   the witness. An entry that fails `Owing::stands` on a survey's records of its shard ends at that survey's
//!   actuation, ahead of every step. A witnessless entry over a record short of retired therefore ends under a
//!   hold, a due latch or a spent budget, and the step judges the volume by its listing. The
//!   entry also ends when the receipt's write returns `Ok` and when the loop actuates a survey whose
//!   directory omits the shard; a listed shard whose records the survey left unread keeps it, and a survey
//!   the loop discards keeps every entry. A retirement that returns an error keeps its
//!   entry where `Unsettled::retires` reads true (`failover::reconcile`): the judged record read retired, the
//!   retired-state write returned `StoreError::Unknown`, `Log` or `Regression`, or the settling write failed.
//!   Any other error ends the entry with the call, which retired nothing. If the loop keeps the entry after a
//!   retired-state write returns `StoreError::Unknown`, the entry resumes on a retired record from either
//!   writer: when that write committed nothing and another reconciler's rejection retires the volume ahead of
//!   the next survey the loop actuates that reads the shard's records, the loop moves the receipt as for its
//!   own abandon. A retired-state write that returned
//!   `StoreError::Unknown` can commit after a survey reads the record short of retired. The loop's actuation
//!   of that survey, where TICK-ORDER admits it (`zone_loop::actuate`), ends the entry.
//!   The loop keeps at most `OWED_MAX` entries.
//!   `OWED_MAX` kept and none of them the shard's, an abandon raises `Reason::Owed` after
//!   `Reconciler::judge_spare` and ahead of its spend and its writes, and every entry stays. An attempt at
//!   `u32::MAX` has no successor, so its abandon raises `Reason::Attempts` ahead of the retirement.
//! - RETIRE-DISPLACED: `retire` of the displaced volume follows a flip this step committed, which named the shard
//!   on that volume's record and left the record at or past active, so the retirement's check of that name holds
//!   and it reads no receipt. It writes the volume's
//!   retired state and the settling shard write.
//! - SUPERSEDED-RECEIPT: a receipt of an earlier request that still reads `Issued`, or records a created volume the
//!   shard names in no role and whose record is short of retired, refuses the start of a later replacement with a
//!   step conflict alarm on every tick. The operator settles it: `Reconciler::create_replacement` repeats the stored
//!   token and records the volume it made, and `Reconciler::retire` retires that volume.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted, check};
#[cfg(test)]
use crate::failover::loss::tests::{Plant, planted};
use crate::failover::loss::{
    Cause, CreateError, Decision, FenceMark, Health, ListedLayout, Phase, Provider, Receipt,
    Request, SettleError, decide, settles_by_read,
};
use crate::failover::reconcile::{
    DisplacedListing, Displacement, Fence, Flip, Listing, OperatorRelease, PageZero,
    ReconcileError, Retired, StandbyGate, Unflipped, Unwitnessed, marks, misstated, nameable,
    unused,
};
use crate::failover::records::{
    EventKind, Host, Layout, LayoutRefusal, MIN_ERA, Reach, ShardRecord, VolumeId, VolumeRecord,
    VolumeState,
};
use crate::failover::report::status::AttachOutcome;
use crate::failover::retire::{Retirement, Role, Target, Trigger};
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::actuate::{
    Budget, Outcome, Reason, Tick, Verdict, backoff_us, lost, records, retiring, row_check,
};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::{HostEvidence, loss_run};
use crate::failover::zone_loop::observe::{Exit, ShardRecords, ZoneView, debtor};
use crate::failover::zone_loop::plan::{
    Step, closed_by_takeover, complete_loss, created, end_hold_due, evidenced, flip_awaits, flips,
    listed_layout, lost_alone, names_other_spare, next_generation, pending, resumes, stated,
    unfenced_exit, unissuable, unstarted,
};
use crate::failover::zone_loop::reclaim::{Fenced, sighted, sights};
use crate::failover::zone_loop::sources::{AttachReply, Attacher, DetachReply, Witness};
use crate::net::ownership::Shard;
use crate::storage::store::{Key, Read, Refusal, Store, StoreError, Version, WatermarkLog};

/// This loop's last provider call for one shard's replacement request: the attempt, the call's time, the
/// count of the request's attempts that a call failed, by a `Failed` create or a confirming settling read of
/// zero volumes, whether the call was a settling read that listed zero volumes, and the time of the first survey
/// after the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Create {
    request: Request,
    attempt: u32,
    last_us: u64,
    failures: u32,
    /// Whether `failures` already counts `attempt`, so a later call of the same attempt adds no failure.
    counted: bool,
    empty: bool,
    returned_us: Option<u64>,
}

impl Create {
    /// The first survey after the call sets `returned_us` to the later of its survey time and `last_us`.
    pub(super) fn stamp(&mut self, now_us: u64) {
        self.returned_us.get_or_insert(now_us.max(self.last_us));
    }

    #[cfg(test)]
    pub(super) fn failures(&self) -> u32 {
        self.failures
    }
}

/// Per shard, this loop's last provider call for its replacement request.
pub(crate) type Creates = BTreeMap<Shard, Create>;

/// Per shard, the `now_us` of the last actuation in which the shard's `Replace` step spent a call.
pub(crate) type Called = BTreeMap<Shard, u64>;

/// Per shard, the request and attempt of an open receipt whose layout `Provider::admits` refused, with the refusal.
/// An [`UNSTARTED`] entry pairs the request with the layout refusal that stopped it before receipt creation.
pub(crate) type Unissued = BTreeMap<Shard, (Request, u32, LayoutRefusal)>;

/// `UNSTARTED` marks a pre-receipt refusal in [`Unissued`]. Receipt attempts start at 1.
pub(crate) const UNSTARTED: u32 = 0;

pub(crate) type HoldBarred = BTreeMap<Shard, (Request, u32)>;

pub(crate) type LastBars = BTreeMap<Shard, (Version, Vec<String>, u64, u64, (u64, u64))>;

/// Each shard with a volume one of its flips displaced, until that volume's retirement settles. A later flip of the
/// shard adds its own pair and keeps the earlier ones.
pub(crate) type Displaced = BTreeMap<(Shard, VolumeId), Option<u64>>;

/// The replacement volumes whose attachment listing showed a mismatch that retires, each with the trigger of its
/// retirement, until that retirement settles.
pub(crate) type Rejected = BTreeMap<VolumeId, Trigger>;

/// The most abandons this loop keeps owed at once (ABANDON-OWED).
pub const OWED_MAX: usize = 64;

/// An abandon this loop decided for one receipt attempt (ABANDON-OWED): the receipt's request and attempt, the
/// volume that attempt records as created, and the witness of the volume's retirement. `retired` is `None` from
/// the abandon's write spend until a retirement step returns the witness.
#[derive(Debug)]
pub(crate) struct Owing {
    pub(super) request: Request,
    pub(super) attempt: u32,
    pub(super) volume: VolumeId,
    pub(super) retired: Option<Retired>,
}

impl Owing {
    /// Whether `receipt` is the attempt this entry stands for: the entry's request and attempt, with its volume
    /// recorded as created. The receipt's hold and release are outside the comparison.
    pub(super) fn fits(&self, receipt: &Receipt) -> bool {
        let kept = (self.request, self.attempt, Phase::Created(self.volume));
        (receipt.request, receipt.attempt, receipt.phase) == kept
    }

    /// An ABANDON-OWED entry stands when it fits the pending receipt of `held` and either holds the retirement
    /// witness or [`settles`] recognizes the volume's retirement in `held`.
    pub(super) fn stands(&self, held: &ShardRecords) -> bool {
        let fits = pending(held).is_some_and(|receipt| self.fits(receipt));
        fits && (self.retired.is_some() || settles(held, self.volume))
    }
}

fn settles(held: &ShardRecords, volume: VolumeId) -> bool {
    let spare = (held.record.spare).is_some_and(|(spare, _)| spare == volume);
    let record = created(held, volume).filter(|record| record.state >= VolumeState::Retired);
    record.is_some_and(|record| spare || record.shard == Some(held.record.shard))
}

/// Per shard, the abandon this loop owes (ABANDON-OWED), at most [`OWED_MAX`] entries.
pub(crate) type Owed = BTreeMap<Shard, Owing>;

/// FENCE-STAGE: a pending, unheld receipt in `Phase::Created` identifies the loss stage by `request` and `attempt`.
/// The loss-stage bound counts from the survey time `from_us`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stage {
    request: Request,
    attempt: u32,
    from_us: u64,
    healthy: Healthy,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Healthy {
    tick: Option<u64>,
    run: u32,
}

impl Healthy {
    fn read(self, tick: u64, healthy: bool) -> Self {
        let run = match healthy {
            false => 0,
            true if self.tick == Some(tick) => self.run,
            true if self.tick.and_then(|last| last.checked_add(1)) == Some(tick) => {
                self.run.saturating_add(1)
            }
            true => 1,
        };
        Self {
            tick: Some(tick),
            run,
        }
    }
}

pub(crate) type Stages = BTreeMap<Shard, Stage>;

/// `staged` identifies the loss stage by the request and attempt of a pending, unheld receipt that records its
/// attempt's spare as created.
fn staged(records: &ShardRecords) -> Option<(Request, u32)> {
    let receipt = flips(records).filter(|receipt| !receipt.held)?;
    let staged = matches!(receipt.phase, Phase::Created(_)) || receipt.cause != Cause::Loss;
    staged.then_some((receipt.request, receipt.attempt))
}

/// The effect one [`Step::Replace`](crate::failover::zone_loop::plan::Step::Replace) made or observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replaced {
    /// `Reconciler::replacement` started or returned the receipt of this decision.
    Decided(Decision),
    /// The provider's reply to a create under the receipt's token.
    Created(Result<(), CreateError>),
    /// The answer of `Provider::settle` for the receipt's issued token (SETTLE-AFTER-REFUSAL).
    Settled(Result<Option<VolumeId>, SettleError>),
    /// `Reconciler::latch` wrote the correlated hold over the pending receipt.
    Latched,
    /// The replacement's attach event, before its attach request.
    Recorded,
    /// The replacement's attach request for its attaching host, with the control plane's reply.
    Requested(AttachReply),
    /// `Reconciler::add_spare` named the replacement spare.
    Named,
    Sealed,
    Fenced(DetachReply),
    /// `Reconciler::flip_to` activated the replacement in this call. The step then calls `Reconciler::retire` for
    /// the displaced volume, and this loop repeats a failed retirement on later ticks.
    Flipped,
    /// Abandoning an attempt retires the volume it created and advances the receipt to the next attempt
    /// (ABANDON-ENTRY, SPARE-HOST-LOST).
    Abandoned,
    /// The replacement is retired in the records after its attachment listing showed another attachment.
    Rejected,
}

/// `Sent` preserves the provider's result so `ZoneLoop` can report the call separately from the reconciler's
/// verdict.
struct Sent<'a, 'b, P> {
    provider: &'a mut P,
    budget: &'a mut Budget<'b>,
    reply: Option<Result<(), CreateError>>,
    settled: Option<Result<Option<VolumeId>, SettleError>>,
    confirms: bool,
    /// Whether `complete_loss` admitted the step's survey (LOSS-NEEDS-EVIDENCE).
    evidenced: bool,
    ended: bool,
    overran: bool,
}

impl<P: Provider> Sent<'_, '_, P> {
    fn ahead(&mut self) -> bool {
        self.overran = self.budget.in_tick().is_err();
        !self.overran
    }
}

impl<P: Provider> Provider for Sent<'_, '_, P> {
    /// Passes the create on for a step whose survey `complete_loss` admitted. For any other step it returns
    /// `CreateError::Unknown` with no provider call and no reply kept, so a step admitted for its settling read
    /// alone sends no create (LOSS-NEEDS-EVIDENCE).
    fn create(&mut self, token: &str, layout: Layout) -> Result<VolumeId, CreateError> {
        if self.ended {
            return match self.settle(token, layout) {
                Ok(Some(volume)) => Ok(volume),
                Ok(None) => Err(CreateError::Failed),
                Err(_) => Err(CreateError::Unknown),
            };
        }
        if !self.evidenced {
            return Err(CreateError::Unknown);
        }
        if !self.ahead() {
            return Err(CreateError::Unknown);
        }
        let created = self.provider.create(token, layout);
        self.reply = Some(created.map(|_| ()));
        created
    }

    fn admits(&self, layout: &Layout) -> Result<(), LayoutRefusal> {
        self.provider.admits(layout)
    }

    fn settle(&mut self, token: &str, layout: Layout) -> Result<Option<VolumeId>, SettleError> {
        if !self.ahead() {
            return Err(SettleError::Unread);
        }
        let settled = self.provider.settle(token, layout);
        self.settled = Some(settled);
        match settled {
            Ok(None) if !self.confirms => Err(SettleError::Unconfirmed),
            answer => answer,
        }
    }

    fn read_volume(&mut self, volume: VolumeId) -> Result<ListedLayout, Unlisted> {
        self.provider.read_volume(volume)
    }
}

/// The outcome of a hold at `target` whose write-back lost to a committed write.
fn hold_lost(shard: Shard, target: Target, verdict: Verdict) -> Outcome {
    Outcome {
        step: Step::Replace {
            shard,
            target,
            host: None,
        },
        verdict,
        reply: None,
        reclaim: None,
        replaced: None,
    }
}

fn stopped(overdue: bool, verdict: Verdict) -> Verdict {
    match overdue {
        true => Verdict::Alarm(Reason::Fence),
        false => verdict,
    }
}

/// `may_hold` treats `Ok` as a recorded attach and `StoreError::Unknown`, `Log` and `Regression` as a write that
/// may have committed. Each of those answers starts the volume's debt on the write's host.
fn may_hold<T>(written: &Result<T, ReconcileError>) -> bool {
    match written {
        Ok(_) => true,
        Err(error) => error.may_commit(),
    }
}

/// `changed` identifies errors that show a mismatch with the attach write's expected volume record: `Conflict`
/// and the store's refusal of the exact-version condition.
fn changed(error: &ReconcileError) -> bool {
    matches!(
        error,
        ReconcileError::Conflict | ReconcileError::Store(StoreError::Refused(Refusal::Condition))
    )
}

fn creatable(provider: &impl Provider, layout: &Layout) -> Result<(), LayoutRefusal> {
    layout.check_created()?;
    provider.admits(layout)
}

fn listed_on(tick: &Tick<'_>, volume: VolumeId) -> Vec<String> {
    let mut ids: Vec<String> = sighted(tick, volume).map(str::to_owned).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    pub(super) fn replace(
        &mut self,
        gate: &StandbyGate,
        tick: &mut Tick<'_>,
        (shard, target, host): (Shard, Target, Option<Host>),
        budget: &mut Budget<'_>,
        effects: &mut (impl Attacher + ControlPlane + Provider),
    ) -> (Verdict, Option<Replaced>) {
        let Some(records) = records(tick.view, shard) else {
            return (Verdict::Wait(Reason::Unreported), None);
        };
        let record = records.record;
        if Target::of(&record) != target {
            return (Verdict::Wait(Reason::Moved), None);
        }
        // NAME-UNDER-NAMED-SHARD
        if let Err(refused) = nameable(&records.active, shard) {
            return (self.failed(refused), None);
        }
        if record.reach != Reach::Shared {
            return self.succeed(gate, tick, records, budget);
        }
        let judged = records.judgement;
        let others = judged.others;
        let lost = judged.health == Some(Health::Lost) && judged.confirmed;
        let needed = loss_run(self.bounds.config().loss_ticks);
        let admitted = complete_loss(&judged, needed);
        let Some(receipt) = pending(records).cloned() else {
            let unit = !unstarted(records, self.unissued.get(&shard));
            self.unissued.remove(&shard);
            let shards = tick.view.directory.shards();
            let listed = shards.iter().find(|entry| entry.shard == shard);
            let listed = listed.map(|listed| listed.layout);
            // LOST-VOLUME-LAYOUT
            let held = records.active.layout;
            let creatable = held.check_created().is_ok();
            let layout = listed.map(|listed| if creatable { held } else { listed });
            let startable = layout.is_some_and(|chosen| chosen.check_created().is_ok());
            let differs = creatable && listed.is_some_and(|listed| listed != held);
            let tag = LayoutRefusal::Tag { listed: Some(held) };
            if !lost || (others == 0 && !admitted) {
                let decision = unfenced_exit(&self.bounds, tick.view, records);
                let at = (shard, target);
                let stop = (startable, differs.then_some(tag), unit);
                return self.exit(gate, at, (decision, layout, stop), (budget, &*effects));
            }
            let Some(layout) = layout else {
                return (Verdict::Wait(Reason::Unreported), None);
            };
            // CORRELATED-HOLD: beside an impaired peer the step writes the held receipt under the record's layout
            // ahead of both layout stops. A held receipt sends no create.
            let stops = !(startable && others > 0);
            let layout = (layout, stops, differs.then_some(tag), unit);
            return self.decide(gate, (shard, &record), others, layout, (budget, &*effects));
        };
        if !next_generation(&record, &receipt) {
            return (self.conflicted(), None);
        }
        if receipt.held {
            return (Verdict::Wait(Reason::Held), None);
        }
        let exit = records.exit();
        let alone = lost_alone(&self.bounds, records);
        if exit == Exit::Ended || alone {
            let kept = self.loss_kept(shard, records);
            let hold = end_hold_due(&self.bounds, records, kept);
            if !hold && self.hold_due(tick.view, records) {
                return self.latch(gate, (&receipt, lost || kept), budget);
            }
            let whole = judged.health == Some(Health::Available);
            if receipt.released && receipt.phase != Phase::Issued && !hold && !whole {
                return (Verdict::Wait(Reason::Unconfirmed), None);
            }
            let ended = (&receipt, alone, hold);
            return self.conclude(gate, tick, (shard, target), ended, budget, effects);
        }
        if exit == Exit::Unread {
            let verdict = match receipt.phase {
                Phase::Created(_) => self.unconfirmed(gate, tick, (shard, target), records, budget),
                Phase::Open | Phase::Issued => Verdict::Wait(Reason::Unconfirmed),
            };
            return (verdict, None);
        }
        if self.hold_due(tick.view, records) {
            let lost = lost || self.loss_kept(shard, records);
            return self.latch(gate, (&receipt, lost), budget);
        }
        let admitted = evidenced(&self.bounds, tick.view, records);
        let others = match exit {
            Exit::Sealed => 0,
            _ => others,
        };
        let volume = match receipt.phase {
            Phase::Created(volume) => volume,
            Phase::Open | Phase::Issued => {
                let issued = receipt.phase == Phase::Issued;
                if !issued && receipt.attempt > self.bounds.config().create_attempts_max {
                    return (Verdict::Alarm(Reason::Attempts), None);
                }
                if !admitted && !(issued && settles_by_read(&*effects, &receipt.layout)) {
                    return (Verdict::Wait(Reason::Unconfirmed), None);
                }
                // CORRELATED-HOLD: the create step latches on the peers it is passed, so a step whose survey reads
                // no loss of this shard's own volume passes none.
                let beside = if admitted || lost { others } else { 0 };
                let created = self.create(
                    gate,
                    (tick.now_us, tick.surveyed_us),
                    (shard, &receipt, beside, lost),
                    (budget, admitted, false),
                    effects,
                );
                // FENCE-STAGE: the survey that records the spare starts the attempt's loss-stage interval.
                if created.0 == Verdict::Advance {
                    let times = (tick.started_us, tick.surveyed_us);
                    self.stage(times, shard, (receipt.request, receipt.attempt));
                }
                return created;
            }
        };
        let kept = self.loss_kept(shard, records);
        let beside = (if lost { others } else { 0 }, lost || kept);
        // ABANDON-OWED
        if (self.owed.get(&shard)).is_some_and(|owing| owing.stands(records)) {
            return self.abandon(gate, (shard, target), (&receipt, volume, beside), budget);
        }
        let flips = kept
            && self.volumes.health(volume, self.ticks) == Some(Health::Available)
            && !spare_host_lost(tick.view, records)
            && !closed_by_takeover(records);
        let withdraws = exit == Exit::Outside && self.withdraws(tick, shard, records);
        if withdraws && !flips {
            return self.withdraw(gate, (shard, target), (&receipt, volume, beside), budget);
        }
        let step = (shard, target, host);
        let stepped = self.created(
            gate,
            tick,
            step,
            (&receipt, volume, beside),
            budget,
            effects,
        );
        match withdraws && stepped.1.is_none() && !tick.fenced.contains(&shard) {
            true => self.withdraw(gate, (shard, target), (&receipt, volume, beside), budget),
            false => stepped,
        }
    }

    fn created(
        &mut self,
        gate: &StandbyGate,
        tick: &mut Tick<'_>,
        (shard, target, host): (Shard, Target, Option<Host>),
        (receipt, volume, beside): (&Receipt, VolumeId, (usize, bool)),
        budget: &mut Budget<'_>,
        effects: &mut (impl Attacher + ControlPlane + Provider),
    ) -> (Verdict, Option<Replaced>) {
        let Some(records) = records(tick.view, shard) else {
            return (Verdict::Wait(Reason::Unreported), None);
        };
        let record = records.record;
        let judged = records.judgement;
        let needed = loss_run(self.bounds.config().loss_ticks);
        let reading = records.exit();
        let caused = reading != Exit::Outside;
        #[cfg(test)]
        let caused = caused || planted(Plant::SealsEveryFlip);
        let exit = (caused.then(|| self.bounds.unfenced_exit().cloned())).flatten();
        let at = (shard, target);
        if reading == Exit::Unfenced && exit.is_none() {
            return (self.unconfirmed(gate, tick, at, records, budget), None);
        }
        let bar = (exit.as_ref()).filter(|_| reading == Exit::Unfenced);
        let loss_read = evidenced(&self.bounds, tick.view, records);
        let admitted = loss_read || (self.loss_kept(shard, records) && judged.complete);
        let stored = created(records, volume);
        if reading == Exit::Sealed && stored.is_some_and(|made| made.state >= VolumeState::Retired)
        {
            if let Err(verdict) = self.unmoved(shard, receipt) {
                return (verdict, None);
            }
            if record.spare.is_some_and(|(spare, _)| spare == volume) {
                return self.reject((gate, bar), at, volume, Trigger::VolumeState, budget);
            }
            return self.withdraw(gate, at, (receipt, volume, beside), budget);
        }
        let health = self.volumes.health(volume, self.ticks);
        if health == Some(Health::Lost) {
            let behind = self.fence_detached(shard, records);
            if !judged.complete || judged.streak < needed || (behind && !loss_read) {
                return (
                    self.unconfirmed(gate, tick, (shard, target), records, budget),
                    None,
                );
            }
            return self.withdraw_barred((gate, bar), at, (receipt, volume, beside), budget);
        }
        if let Some(trigger) = self.rejected.get(&volume).cloned() {
            if let Err(verdict) = self.unmoved(shard, receipt) {
                return (verdict, None);
            }
            return self.reject((gate, bar), at, volume, trigger, budget);
        }
        if loss_read && spare_host_lost(tick.view, records) {
            return self.withdraw_barred((gate, bar), at, (receipt, volume, beside), budget);
        }
        if loss_read && abandon_cut(tick.view, records) {
            return self.withdraw(gate, (shard, target), (receipt, volume, beside), budget);
        }
        let listed = listed_layout(receipt, tick.view);
        let refused = listed.and_then(Result::err).map(ReconcileError::Layout);
        if !admitted || health != Some(Health::Available) {
            if refused.is_some()
                && let Err(verdict) = self.unmoved(shard, receipt)
            {
                return (verdict, None);
            }
            let reason = match admitted {
                true => Reason::Unhealthy,
                false => Reason::Unconfirmed,
            };
            if refused.is_none() && !admitted {
                return (
                    self.unconfirmed(gate, tick, (shard, target), records, budget),
                    None,
                );
            }
            let verdict = self.idle(refused, reason);
            return (
                self.ahead_of_fence(gate, tick, (shard, records), verdict, budget),
                None,
            );
        }
        if let Err(verdict) = self.unmoved(shard, receipt) {
            return (verdict, None);
        }
        let (held, admitted_at) = match self.reconciler.read::<VolumeRecord>(Key::Volume(volume)) {
            Ok(read) => (read.value().clone(), read.version()),
            Err(error) => return (self.failed(error.into()), None),
        };
        if held.state >= VolumeState::Retired {
            if record.spare.is_some_and(|(spare, _)| spare == volume) {
                return self.reject((gate, bar), at, volume, Trigger::VolumeState, budget);
            }
            if reading == Exit::Sealed {
                return self.withdraw(gate, at, (receipt, volume, beside), budget);
            }
            return (Verdict::Alarm(Reason::Foreign), None);
        }
        if listed.is_none() {
            let verdict = Verdict::Wait(Reason::Unhealthy);
            return (
                self.ahead_of_fence(gate, tick, (shard, records), verdict, budget),
                None,
            );
        }
        let event = (held.events.first()).filter(|event| event.kind == EventKind::Attach);
        if let (Some(refusal), None) = (refused, event) {
            return (self.failed(refusal), None);
        }
        let Some(attacher) = event.map(|event| event.host).or(host) else {
            let verdict = Verdict::Wait(Reason::NoCandidate);
            return (verdict, None);
        };
        if held.state == VolumeState::Provisioning && held.events.is_empty() {
            let (verdict, replaced) =
                self.record_replacement(tick, (&record, volume, attacher), budget);
            return (verdict, replaced);
        }
        let Some(era) = event
            .map(|event| event.era)
            .filter(|_| unused(&held, attacher))
        else {
            return (self.conflicted(), None);
        };
        if let Some(verdict) = admits(tick.view, &record, attacher) {
            let verdict = match verdict {
                Verdict::Wait(reason) => self.idle(refused, reason),
                alarm => alarm,
            };
            return (
                self.ahead_of_fence(gate, tick, (shard, records), verdict, budget),
                None,
            );
        }
        let Some(entry) = tick.view.directory.host(attacher) else {
            let verdict = self.idle(refused, Reason::Unreported);
            return (
                self.ahead_of_fence(gate, tick, (shard, records), verdict, budget),
                None,
            );
        };
        let instance = entry.instance;
        if names_other_spare(&record, volume, attacher) {
            return (Verdict::Alarm(Reason::Spare), None);
        }
        let named = record.spare == Some((volume, attacher));
        let disowned = misstated(&stated(&tick.view.hosts), attacher, instance);
        if disowned && !named {
            let alarm = self.mismatched();
            return (
                self.ahead_of_fence(gate, tick, (shard, records), alarm, budget),
                None,
            );
        }
        let rows = tick.view.volumes.as_ref().ok();
        let row = rows.and_then(|rows| rows.iter().find(|row| row.volume == volume));
        let surveyed = row.map(|row| check(&row.attachments, &instance, []));
        let landed = matches!(surveyed, Some(Ok(())));
        let checked = match surveyed {
            _ if disowned => Ok(()),
            Some(Err(mismatch)) if mismatch.retires() => Err(mismatch),
            _ => match effects.attachments(&volume) {
                Ok(listed) => {
                    self.survey.debts.shown(tick.view, volume, &listed);
                    self.saw(&mut tick.fresh, volume, &listed);
                    check(&listed, &instance, [])
                }
                Err(Unlisted) => {
                    let verdict = match refused {
                        Some(refusal) => self.failed(refusal),
                        None => Verdict::Wait(Reason::Unlisted),
                    };
                    return (
                        self.ahead_of_fence(gate, tick, (shard, records), verdict, budget),
                        None,
                    );
                }
            },
        };
        if let Err(mismatch) = &checked
            && mismatch.retires()
        {
            let trigger = Trigger::Attachment(mismatch.clone());
            self.rejected.insert(volume, trigger.clone());
            return self.reject((gate, bar), at, volume, trigger, budget);
        }
        if let Some(refusal) = refused {
            return (self.failed(refusal), None);
        }
        // PLANNED-HOST
        if host != Some(attacher) {
            let verdict = Verdict::Wait(Reason::Moved);
            return (verdict, None);
        }
        match checked {
            Ok(()) => {}
            Err(_) if named => return (Verdict::Alarm(Reason::Foreign), None),
            Err(_) if landed => {
                let verdict = Verdict::Wait(Reason::Moved);
                return (verdict, None);
            }
            Err(_) => {
                let (verdict, replaced) = self.attach_replacement(
                    tick.now_us,
                    (&record, (volume, admitted_at), instance),
                    budget,
                    effects,
                );
                return (verdict, replaced);
            }
        }
        if !named {
            tick.named.insert(shard);
            let (verdict, replaced) = self.name((shard, target), (volume, attacher, era), budget);
            return (verdict, replaced);
        }
        if caused && reading != Exit::Sealed {
            let Some(release) = exit else {
                return (
                    self.unconfirmed(gate, tick, (shard, target), records, budget),
                    None,
                );
            };
            if disowned {
                let alarm = self.mismatched();
                return (
                    self.ahead_of_fence(gate, tick, (shard, records), alarm, budget),
                    None,
                );
            }
            if self.moving().holds(attacher) {
                let verdict = Verdict::Wait(Reason::Attacher);
                return (
                    self.ahead_of_fence(gate, tick, (shard, records), verdict, budget),
                    None,
                );
            }
            let spare = (volume, attacher);
            let (verdict, sealed) = self.seal(gate, &release, (shard, target), spare, budget);
            let refused = matches!(verdict, Verdict::Alarm(Reason::Step(_)));
            if refused && self.stage_past(tick, shard, records) {
                return (Verdict::Alarm(Reason::Fence), None);
            }
            return (verdict, sealed);
        }
        self.promote(
            gate,
            tick,
            (shard, target),
            (record.active, (volume, attacher)),
            budget,
            effects,
        )
    }

    /// A layout listing refusal takes precedence over a wait verdict.
    fn idle(&mut self, refused: Option<ReconcileError>, reason: Reason) -> Verdict {
        match refused {
            Some(refusal) => self.failed(refusal),
            None => Verdict::Wait(reason),
        }
    }

    /// Directory omission or a successful read showing no loss stage clears the shard's interval; a failed read
    /// preserves it.
    pub(super) fn keep_stages(&mut self, view: &ZoneView, times: (u64, u64)) {
        let listed = |shard: &Shard| view.shards.iter().any(|held| held.shard == *shard);
        self.stages.retain(|shard, _| listed(shard));
        for held in &view.shards {
            let Ok(records) = &held.records else {
                let tick = self.ticks;
                if let Some(kept) = self.stages.get_mut(&held.shard) {
                    kept.healthy = kept.healthy.read(tick, false);
                }
                continue;
            };
            let Some((records, stage)) =
                (records.as_ref()).and_then(|held| Some((held, staged(held)?)))
            else {
                self.stages.remove(&held.shard);
                continue;
            };
            self.stage(times, held.shard, stage);
            let judged = &records.judgement;
            let healthy = judged.complete && judged.health == Some(Health::Available);
            let tick = self.ticks;
            if let Some(kept) = self.stages.get_mut(&held.shard) {
                kept.healthy = kept.healthy.read(tick, healthy);
            }
        }
    }

    pub(super) fn stages_unread(&mut self) {
        let tick = self.ticks;
        for kept in self.stages.values_mut() {
            kept.healthy = kept.healthy.read(tick, false);
        }
    }

    /// A shard retains its interval start across loss-stage observations with the same `request` and `attempt`.
    fn stage(
        &mut self,
        (started_us, surveyed_us): (u64, u64),
        shard: Shard,
        (request, attempt): (Request, u32),
    ) {
        let floor = started_us.saturating_add(self.bounds.config().tick_us);
        let stage = Stage {
            request,
            attempt,
            from_us: surveyed_us.max(floor),
            healthy: Healthy::default(),
        };
        let kept = self.stages.entry(shard).or_insert(stage);
        if (kept.request, kept.attempt) != (request, attempt) {
            *kept = stage;
        }
    }

    pub(super) fn stage_past(&self, tick: &Tick<'_>, shard: Shard, records: &ShardRecords) -> bool {
        self.stage_past_at((tick.started_us, tick.surveyed_us), shard, records)
    }

    pub(super) fn stalled(
        &self,
        view: Option<&ZoneView>,
        started_us: u64,
        now_us: u64,
    ) -> BTreeSet<Shard> {
        let stalled = |shard: &Shard| {
            let held = view.and_then(|view| records(view, *shard));
            held.is_some_and(|held| self.stage_past_at((started_us, now_us), *shard, held))
        };
        self.stages.keys().copied().filter(stalled).collect()
    }

    fn withdraws(&self, tick: &Tick<'_>, shard: Shard, held: &ShardRecords) -> bool {
        let needed = loss_run(self.bounds.config().loss_ticks);
        let stage = self.stages.get(&shard);
        let healthy = stage.is_some_and(|stage| stage.healthy.run >= needed);
        (flip_awaits(held) || unnamed(held)) && healthy && self.stage_past(tick, shard, held)
    }

    fn stage_past_at(
        &self,
        (started_us, surveyed_us): (u64, u64),
        shard: Shard,
        records: &ShardRecords,
    ) -> bool {
        let Some(read) = staged(records) else {
            return false;
        };
        let floor = started_us.saturating_add(self.bounds.config().tick_us);
        let stage =
            (self.stages.get(&shard)).filter(|stage| (stage.request, stage.attempt) == read);
        stage.is_some_and(|stage| {
            let from = stage.from_us.max(floor);
            surveyed_us.saturating_sub(from) >= self.bounds.fence_us()
        })
    }

    pub(super) fn stage_bound(
        &mut self,
        tick: &Tick<'_>,
        shard: Shard,
        verdict: Verdict,
    ) -> Verdict {
        let Verdict::Wait(reason) = verdict else {
            return verdict;
        };
        let due = records(tick.view, shard).filter(|held| {
            let request = pending(held).filter(|_| !resumes(held));
            let abandoned = request.is_some_and(|held| self.detach_abandoned(held.request));
            let unfenced = self.fence_witness(shard, Some(held)).is_none();
            let ahead = reason != Reason::Budget && !tick.fenced.contains(&shard);
            let detached = ahead && self.fence_detached(shard, held);
            self.stage_past(tick, shard, held) || (abandoned && unfenced) || detached
        });
        match (due, reason) {
            (None, _) | (_, Reason::Held) => verdict,
            (_, Reason::Settling) if tick.settling.contains(&shard) => verdict,
            (Some(held), Reason::Moved) if self.stage_ended(shard, held) => verdict,
            _ => Verdict::Alarm(Reason::Fence),
        }
    }

    fn stage_ended(&mut self, shard: Shard, held: &ShardRecords) -> bool {
        let Some((request, attempt)) = pending(held).map(|held| (held.request, held.attempt))
        else {
            return true;
        };
        let receipt = self.reconciler.read::<Receipt>(Key::Replacement(shard));
        let record = self.reconciler.read::<ShardRecord>(Key::Shard(shard));
        let moved = match receipt {
            Ok(read) => {
                let read = read.value();
                read.held || (read.request, read.attempt) != (request, attempt)
            }
            Err(error) => {
                self.failed(error.into());
                false
            }
        };
        let flipped = match record {
            Ok(read) => read.value().generation > held.record.generation,
            Err(error) => {
                self.failed(error.into());
                false
            }
        };
        moved || flipped
    }

    /// A wait of the step ahead of its fence, for the spare's own state or its host's: the standing fence past its
    /// bound over a displaced volume that shows an attachment or reads unknown (`ZoneLoop::fence_lingers`) raises
    /// `Alarm(Fence)` in its place. The alarm preserves the attachment and flip state. Before the wait,
    /// `Self::barred` writes the barrier when the survey shows an instance that the fence's witness binds.
    fn ahead_of_fence(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (shard, records): (Shard, &ShardRecords),
        verdict: Verdict,
        budget: &mut Budget<'_>,
    ) -> Verdict {
        let verdict = self.barred(gate, tick, (shard, records), verdict, budget);
        let pages = self.pages(shard, records);
        match verdict {
            Verdict::Wait(_) if pages || self.fence_lingers(tick, shard, records) => {
                Verdict::Alarm(Reason::Fence)
            }
            verdict => verdict,
        }
    }

    /// An overdue shard fence (`ZoneLoop::fence_overdue`) raises `Alarm(Fence)` while loss confirmation is
    /// pending. Before the wait, `Self::barred` writes the barrier when the survey shows an instance that the fence's
    /// witness binds.
    fn unconfirmed(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (shard, target): (Shard, Target),
        records: &ShardRecords,
        budget: &mut Budget<'_>,
    ) -> Verdict {
        self.fence_restaged(gate, tick, (shard, target), records);
        let pages = self.pages(shard, records);
        let verdict = match pages || self.fence_overdue(tick, shard, records) {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Unconfirmed),
        };
        self.barred(gate, tick, (shard, records), verdict, budget)
    }

    fn pages(&self, shard: Shard, records: &ShardRecords) -> bool {
        self.fence_detached(shard, records)
            || self.abandoned.contains_key(&shard)
            || closed_by_takeover(records)
    }

    /// SHARD-BARRIER ahead of the fence: when the tick's survey row or fresh sightings of the fence's displaced volume
    /// show an instance that its witness binds, `barred` writes the shard record and the
    /// receipt back through `Self::sighting_bar` before the step returns `verdict`. A flip commit parked at the witness's
    /// versions then fails its condition. The write-backs spend zero budget and preserve the attachment and flip
    /// state. A write-back that refuses or reads unknown replaces `verdict` with its own, which is `Alarm(Fence)` past
    /// the fence's bound.
    fn barred(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (shard, records): (Shard, &ShardRecords),
        verdict: Verdict,
        budget: &mut Budget<'_>,
    ) -> Verdict {
        match self.sighting_bar(gate, tick, (shard, records), budget) {
            Some(Err(stopped)) => stopped,
            Some(Ok(_)) | None => verdict,
        }
    }

    /// SHARD-BARRIER gives an eligible standing fence's witness priority over a witness from `sighting`. Where a hold
    /// or a moved record refuses both witnesses, `Self::rebar` attempts a shard write-back. A store failure of that
    /// attempt overrides the caller's verdict.
    fn sighting_bar(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (shard, records): (Shard, &ShardRecords),
        budget: &mut Budget<'_>,
    ) -> Option<Result<Displacement, Verdict>> {
        let overdue = self.fence_past(tick, shard);
        let kept = self.fence_witness(shard, Some(records));
        let owed = kept.is_some() && self.fence_bar_due(tick, shard).is_some();
        let mut refused = false;
        if let Some(witness) = kept.filter(|witness| owed || self.fence_sights(tick, witness)) {
            if !owed && self.kept_stands(tick, &witness, budget) {
                return None;
            }
            match self.kept_bar(gate, tick, &witness, overdue, budget) {
                Ok(Some(barred)) => return Some(Ok(barred)),
                Ok(None) => refused = true,
                Err(stopped) => return Some(Err(stopped)),
            }
        }
        match self.sighting(gate, tick, (shard, records), owed) {
            Ok(Some(witness)) if !owed && self.bar_stands(tick, &witness, budget) => None,
            Ok(Some(witness)) => {
                self.fence_read(tick, &witness);
                Some(self.bar(gate, tick, &witness, overdue, None, budget))
            }
            Err(error @ ReconcileError::Store(_)) => {
                let verdict = self.failed(error);
                Some(Err(stopped(overdue, verdict)))
            }
            Ok(None) if !refused => None,
            Ok(None) | Err(_) => {
                let failed = self.rebar(gate, tick, (shard, records.record.active), budget)?;
                Some(Err(stopped(overdue, failed)))
            }
        }
    }

    fn sighting(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (shard, records): (Shard, &ShardRecords),
        owed: bool,
    ) -> Result<Option<Displacement>, ReconcileError> {
        let record = &records.record;
        let Some(spare) = record.spare else {
            return Ok(None);
        };
        let created =
            pending(records).is_some_and(|receipt| receipt.phase == Phase::Created(spare.0));
        let volume = record.active;
        if !created || (!owed && sighted(tick, volume).next().is_none()) {
            return Ok(None);
        }
        let peers = tick.view.directory.peers();
        let stated = stated(&tick.view.hosts);
        let witness = match (self.reconciler).witness(
            gate,
            shard,
            Target::of(record),
            spare,
            &peers,
            &stated,
        ) {
            Ok(witness) if witness.volume() == volume => witness,
            Ok(_) => return Ok(None),
            Err(Unwitnessed::Stale { active }) if active != volume => return Ok(None),
            Err(Unwitnessed::Refused(
                ReconcileError::ForeignVolume | ReconcileError::SingleReach,
            )) => return Ok(None),
            Err(refused) => return Err(refused.error()),
        };
        Ok((owed || self.fence_sights(tick, &witness)).then_some(witness))
    }

    fn decide(
        &mut self,
        gate: &StandbyGate,
        (shard, record): (Shard, &ShardRecord),
        others: usize,
        (layout, stops, differs, unit): (Layout, bool, Option<LayoutRefusal>, bool),
        (budget, provider): (&mut Budget<'_>, &impl Provider),
    ) -> (Verdict, Option<Replaced>) {
        let evidence = (record.active, Health::Lost);
        let decision = decide(record, evidence, others);
        // LOST-VOLUME-LAYOUT, ADMIT-BEFORE-RECEIPT
        if stops {
            let refused = differs.map_or_else(|| creatable(provider, &layout), Err);
            if let Err(refusal) = refused {
                return self.stop(decision, refusal);
            }
        }
        if !unit && others == 0 {
            return (Verdict::Wait(Reason::Moved), None);
        }
        if !budget.spend_write() && others == 0 {
            return (Verdict::Wait(Reason::Budget), None);
        }
        let started = (self.reconciler).replacement(gate, shard, evidence, others, layout);
        self.started(shard, started, decision, provider)
    }

    /// `stop` returns a layout-refusal alarm for every decision. It also records the refusal under [`UNSTARTED`]
    /// when `decision` names a request.
    fn stop(&mut self, decision: Decision, refusal: LayoutRefusal) -> (Verdict, Option<Replaced>) {
        if let Decision::Provision(request) | Decision::Hold(Some(request)) = decision {
            (self.unissued).insert(request.shard, (request, UNSTARTED, refusal));
        }
        (self.failed(ReconcileError::Layout(refusal)), None)
    }

    fn exit(
        &mut self,
        gate: &StandbyGate,
        at: (Shard, Target),
        (decision, layout, (startable, differs, unit)): (
            Decision,
            Option<Layout>,
            (bool, Option<LayoutRefusal>, bool),
        ),
        (budget, provider): (&mut Budget<'_>, &impl Provider),
    ) -> (Verdict, Option<Replaced>) {
        let hold = matches!(decision, Decision::Hold(_));
        let release = self.bounds.unfenced_exit().cloned();
        let Some(release) = release.filter(|_| decision != Decision::Retain) else {
            return (Verdict::Wait(Reason::Unconfirmed), None);
        };
        let Some(layout) = layout else {
            return (Verdict::Wait(Reason::Unreported), None);
        };
        // LOST-VOLUME-LAYOUT, ADMIT-BEFORE-RECEIPT
        if !(startable && hold) {
            let refused = differs.map_or_else(|| creatable(provider, &layout), Err);
            if let Err(refusal) = refused {
                return self.stop(decision, refusal);
            }
        }
        if !(unit || hold) {
            return (Verdict::Wait(Reason::Moved), None);
        }
        if !budget.spend_write() && !hold {
            return (Verdict::Wait(Reason::Budget), None);
        }
        let started = (self.reconciler).unfenced_exit(gate, &release, at, hold, layout);
        let decision = match &started {
            Ok(Some(read)) if read.value().held => Decision::Hold(Some(read.value().request)),
            _ => decision,
        };
        self.started(at.0, started, decision, provider)
    }

    fn seal(
        &mut self,
        gate: &StandbyGate,
        release: &OperatorRelease,
        at: (Shard, Target),
        spare: (VolumeId, Host),
        budget: &mut Budget<'_>,
    ) -> (Verdict, Option<Replaced>) {
        if !budget.spend_write() {
            return (Verdict::Wait(Reason::Budget), None);
        }
        match self.reconciler.seal(gate, release, at, spare) {
            Ok(PageZero::Sealed) => (Verdict::Advance, Some(Replaced::Sealed)),
            Ok(_) => {
                budget.return_write();
                (Verdict::Wait(Reason::Moved), None)
            }
            Err(error) => (self.failed(error), None),
        }
    }

    fn bar_seal(
        &mut self,
        gate: &StandbyGate,
        bar: Option<&OperatorRelease>,
        (shard, target): (Shard, Target),
    ) -> Result<(), Verdict> {
        let Some(release) = bar else {
            return Ok(());
        };
        match self.reconciler.bar_seal(gate, release, shard, target) {
            Ok(_) => Ok(()),
            Err(error) => Err(self.failed(error)),
        }
    }

    fn withdraw_barred(
        &mut self,
        (gate, bar): (&StandbyGate, Option<&OperatorRelease>),
        at: (Shard, Target),
        observed: (&Receipt, VolumeId, (usize, bool)),
        budget: &mut Budget<'_>,
    ) -> (Verdict, Option<Replaced>) {
        if let Err(verdict) = self.bar_seal(gate, bar, at) {
            return (verdict, None);
        }
        self.abandon(gate, at, observed, budget)
    }

    fn conclude(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (shard, target): (Shard, Target),
        (receipt, lost, hold): (&Receipt, bool, bool),
        budget: &mut Budget<'_>,
        effects: &mut impl Provider,
    ) -> (Verdict, Option<Replaced>) {
        match receipt.phase {
            Phase::Open if !hold && !budget.spend_write() => (Verdict::Wait(Reason::Budget), None),
            Phase::Open => {
                if hold {
                    budget.spend_write();
                }
                match self.reconciler.end_exit(gate, shard, receipt, lost, hold) {
                    Ok(read) if read.value().held => {
                        let request = read.value().request;
                        self.telemetry.events.decided(Decision::Hold(Some(request)));
                        (Verdict::Wait(Reason::Held), Some(Replaced::Latched))
                    }
                    Ok(_) => (Verdict::Advance, Some(Replaced::Abandoned)),
                    Err(error) => (self.failed(error), None),
                }
            }
            Phase::Issued => {
                let times = (tick.now_us, tick.surveyed_us);
                self.create(
                    gate,
                    times,
                    (shard, receipt, 0, false),
                    (budget, false, true),
                    effects,
                )
            }
            Phase::Created(volume) => {
                let observed = (receipt, volume, (0, hold));
                self.abandon_over(gate, (shard, target), observed, true, budget)
            }
        }
    }

    fn started(
        &mut self,
        shard: Shard,
        started: Result<Option<Read<Receipt>>, ReconcileError>,
        decision: Decision,
        provider: &impl Provider,
    ) -> (Verdict, Option<Replaced>) {
        if let Ok(Some(read)) = &started {
            self.keep_refusal(shard, read.value(), provider);
        }
        let verdict = match started {
            Ok(Some(read)) if read.value().held => Verdict::Wait(Reason::Held),
            Ok(Some(_)) => Verdict::Advance,
            Ok(None) => return (Verdict::Wait(Reason::Moved), None),
            Err(ReconcileError::Conflict) => return (self.conflicted(), None),
            Err(error) => return (self.failed(error), None),
        };
        self.telemetry.events.decided(decision);
        (verdict, Some(Replaced::Decided(decision)))
    }

    fn latch(
        &mut self,
        gate: &StandbyGate,
        (receipt, lost): (&Receipt, bool),
        budget: &mut Budget<'_>,
    ) -> (Verdict, Option<Replaced>) {
        let request = receipt.request;
        budget.spend_write();
        match self.reconciler.latch_over(gate, receipt, lost) {
            Ok(read) if read.value().held => {
                self.telemetry.events.decided(Decision::Hold(Some(request)));
                let held = read.value();
                self.hold_barred
                    .insert(request.shard, (request, held.attempt));
                let detached = held.fence.is_some()
                    || self.fence_own(request, held.attempt)
                    || self.detach_abandoned(request);
                let verdict = match detached {
                    true => Verdict::Alarm(Reason::Fence),
                    false => Verdict::Wait(Reason::Held),
                };
                (verdict, Some(Replaced::Latched))
            }
            Ok(_) => (Verdict::Wait(Reason::Moved), None),
            Err(error) => (self.failed(error), None),
        }
    }

    fn create(
        &mut self,
        gate: &StandbyGate,
        (now_us, surveyed_us): (u64, u64),
        (shard, receipt, others, lost): (Shard, &Receipt, usize, bool),
        (budget, evidenced, ended): (&mut Budget<'_>, bool, bool),
        effects: &mut impl Provider,
    ) -> (Verdict, Option<Replaced>) {
        let config = self.bounds.config();
        let settle_us = config.create_settle_us;
        let (backoff, backoff_max) = (config.create_backoff_us, config.create_backoff_max_us);
        if receipt.attempt > config.create_attempts_max {
            return (Verdict::Alarm(Reason::Attempts), None);
        }
        if let Some(refusal) = unissuable(receipt, self.unissued.get(&shard)) {
            return (self.failed(ReconcileError::Layout(refusal)), None);
        }
        let last =
            (self.creates.get(&shard).copied()).filter(|last| last.request == receipt.request);
        if let Some(last) = last {
            let same = last.attempt == receipt.attempt;
            let wait = match same {
                true => settle_us,
                false => backoff_us(backoff, backoff_max, last.failures.saturating_sub(1)),
            };
            let elapsed = match (same && last.empty, last.returned_us) {
                (false, _) => now_us.saturating_sub(last.last_us),
                (true, Some(returned_us)) => surveyed_us.saturating_sub(returned_us),
                (true, None) => 0,
            };
            if elapsed < wait {
                return (Verdict::Wait(Reason::Settling), None);
            }
        }
        if let Err(reason) = budget.spend_write_and_call() {
            return (Verdict::Wait(reason), None);
        }
        let confirms = last.is_some_and(|last| last.attempt == receipt.attempt && last.empty);
        let mut sent = Sent {
            provider: effects,
            budget: &mut *budget,
            reply: None,
            settled: None,
            confirms,
            evidenced,
            ended,
            overran: false,
        };
        let beside = (others, lost);
        let (created, wrote) = (self.reconciler).create_planned(gate, receipt, beside, &mut sent);
        let (reply, settled) = (sent.reply, sent.settled);
        let overran = sent.overran;
        if reply.is_none() && settled.is_none() {
            budget.return_call();
            if !wrote {
                budget.return_write();
            }
        }
        if overran {
            return (Verdict::Wait(Reason::Overrun), None);
        }
        match created {
            Err(ReconcileError::Layout(refusal))
                if reply.is_none() && receipt.phase == Phase::Open =>
            {
                (self.unissued).insert(shard, (receipt.request, receipt.attempt, refusal));
            }
            _ => {
                self.unissued.remove(&shard);
            }
        }
        if reply.is_some() || settled.is_some() {
            let raised =
                reply == Some(Err(CreateError::Failed)) || (confirms && settled == Some(Ok(None)));
            let prior = last.is_some_and(|last| last.attempt == receipt.attempt && last.counted);
            let failures = last
                .map_or(0, |last| last.failures)
                .saturating_add(u32::from(raised && !prior));
            let create = Create {
                request: receipt.request,
                attempt: receipt.attempt,
                last_us: now_us,
                failures,
                counted: raised || prior,
                empty: settled == Some(Ok(None)),
                returned_us: None,
            };
            self.creates.insert(shard, create);
        }
        if let Some(reply) = reply {
            self.telemetry.events.created(&reply);
        }
        let verdict = match created {
            Ok(_) => Verdict::Advance,
            Err(ReconcileError::Create(CreateError::Unknown)) => Verdict::Wait(Reason::Unknown),
            Err(ReconcileError::Create(CreateError::Failed)) => Verdict::Wait(Reason::Settling),
            Err(ReconcileError::Settle(SettleError::Unconfirmed)) if settled == Some(Ok(None)) => {
                Verdict::Wait(Reason::Settling)
            }
            Err(error) => self.failed(error),
        };
        let replaced = reply
            .map(Replaced::Created)
            .or(settled.map(Replaced::Settled));
        (verdict, replaced)
    }

    pub(super) fn keep_refusals(
        &mut self,
        view: &ZoneView,
        provider: &impl Provider,
    ) -> Vec<Shard> {
        let mut admitted = Vec::new();
        for held in &view.shards {
            let records = held.records.as_ref().ok().and_then(Option::as_ref);
            let Some(receipt) = records.and_then(flips) else {
                continue;
            };
            if self.keep_refusal(held.shard, receipt, provider) {
                admitted.push(held.shard);
            }
        }
        admitted
    }

    fn keep_refusal(&mut self, shard: Shard, receipt: &Receipt, provider: &impl Provider) -> bool {
        let created = receipt.layout.check_created();
        if receipt.phase != Phase::Open || created.is_err() {
            return false;
        }
        match provider.admits(&receipt.layout) {
            Err(refusal) => {
                (self.unissued).insert(shard, (receipt.request, receipt.attempt, refusal));
                false
            }
            Ok(()) => unissuable(receipt, self.unissued.get(&shard)).is_some(),
        }
    }

    /// The loop retains the rejection in memory until retirement settles.
    pub(super) fn keep_rejections(&mut self, view: &ZoneView) {
        for held in &view.shards {
            let records = held.records.as_ref().ok().and_then(Option::as_ref);
            if let Some((volume, mismatch)) = records.and_then(|held| retiring(view, held)) {
                let trigger = Trigger::Attachment(mismatch);
                self.rejected.entry(volume).or_insert(trigger);
            }
        }
    }

    /// Writes the replacement's attach event for `host` after a read of the shard record, in this call, that holds
    /// `observed`'s tenure and spare slot (`Self::shard_unmoved`), for a host `admits` admits on the tick's view. An
    /// `observed` that names another spare raises `Spare` with no write (ATTACH-ENTRY). A write that returns `Ok`
    /// starts the host's debt (ATTACH-DEBT in `zone_loop::plan`).
    /// A write error also starts the host's debt if `may_hold` indicates the attach may have committed.
    /// A write error that `may_hold` or `changed` admits keeps the volume due (`Memory::unread`): the volume
    /// record may contain a committed attach event.
    fn record_replacement(
        &mut self,
        tick: &Tick<'_>,
        (observed, volume, host): (&ShardRecord, VolumeId, Host),
        budget: &mut Budget<'_>,
    ) -> (Verdict, Option<Replaced>) {
        if let Some(verdict) = admits(tick.view, observed, host) {
            return (verdict, None);
        }
        if names_other_spare(observed, volume, host) {
            return (Verdict::Alarm(Reason::Spare), None);
        }
        let found = tick.view.hosts.iter().find(|view| view.entry.host == host);
        let Some(report) = found.and_then(|view| view.report.as_deref()) else {
            return (Verdict::Wait(Reason::Unreported), None);
        };
        let era = report.host.build.era;
        if era < MIN_ERA {
            return (Verdict::Alarm(Reason::Era), None);
        }
        if let Err(verdict) = self.shard_unmoved(observed) {
            return (verdict, None);
        }
        if !budget.spend_write() {
            return (Verdict::Wait(Reason::Budget), None);
        }
        let written = self.reconciler.record_attach(volume, host, era);
        let held = may_hold(&written);
        if held {
            let (owed, max_us) = ((observed.shard, host), self.bounds.config().debt_max_us);
            let times = (tick.surveyed_us, tick.now_us);
            self.survey.debts.wrote(volume, owed, times, max_us);
        }
        match written {
            Ok(_) => {
                self.telemetry.events.attached(AttachOutcome::Recorded);
                (Verdict::Advance, Some(Replaced::Recorded))
            }
            Err(error) => {
                if held || changed(&error) {
                    self.survey.unread.insert(volume);
                }
                (self.failed(error), None)
            }
        }
    }

    /// Sends the replacement's attach request after a read of the shard record, in this call, that holds
    /// `observed`'s tenure and spare slot (`Self::shard_unmoved`), and after a read of the replacement's record,
    /// in this call and behind the step's listing, that finds it at `admitted_at`, the version of the read that
    /// admitted the request ahead of that listing (`Self::replacement_unmoved`). The caller passes an `observed`
    /// that names no spare.
    fn attach_replacement(
        &mut self,
        now_us: u64,
        (observed, (volume, admitted_at), instance): (
            &ShardRecord,
            (VolumeId, Version),
            InstanceId,
        ),
        budget: &mut Budget<'_>,
        effects: &mut impl Attacher,
    ) -> (Verdict, Option<Replaced>) {
        let shard = observed.shard;
        let config = self.bounds.config();
        let (settle_us, stuck_us) = (config.attach_settle_us, config.attach_stuck_us);
        if let Some(requested) = self.requests.get(&(volume, 0)) {
            let waited = now_us.saturating_sub(requested.last_us);
            if waited < requested.wait_us(settle_us, stuck_us) {
                return (Verdict::Wait(Reason::Settling), None);
            }
        }
        if let Err(verdict) = self.shard_unmoved(observed) {
            return (verdict, None);
        }
        if let Err(verdict) = self.replacement_unmoved(volume, admitted_at) {
            return (verdict, None);
        }
        let ahead_us = match budget.spend_call() {
            Ok(ahead_us) => ahead_us,
            Err(reason) => return (Verdict::Wait(reason), None),
        };
        let reply = effects.attach(volume, instance);
        let sent = budget.behind(ahead_us);
        if let AttachReply::Accepted | AttachReply::AlreadyListed | AttachReply::Unknown = reply {
            self.survey.debts.sighted(volume);
        }
        let requested = self.request(volume, 0, shard, (now_us, sent));
        let verdict = match reply {
            AttachReply::Accepted | AttachReply::AlreadyListed => {
                requested.refusals = 0;
                Verdict::Advance
            }
            AttachReply::Unknown => Verdict::Wait(Reason::Unknown),
            AttachReply::Refused(refusal) => {
                requested.refusals = requested.refusals.saturating_add(1);
                Verdict::Wait(Reason::AttachRefused(refusal))
            }
        };
        (verdict, Some(Replaced::Requested(reply)))
    }

    fn name(
        &mut self,
        (shard, target): (Shard, Target),
        (volume, host, era): (VolumeId, Host, u32),
        budget: &mut Budget<'_>,
    ) -> (Verdict, Option<Replaced>) {
        if !budget.spend_write() {
            return (Verdict::Wait(Reason::Budget), None);
        }
        let named = (self.reconciler.record_attach(volume, host, era))
            .and_then(|attached| self.reconciler.add_spare(shard, target, &attached));
        match named {
            Ok(_) => (Verdict::Advance, Some(Replaced::Named)),
            Err(error) => (self.failed(error), None),
        }
    }

    /// The step's read of the shard record: `Ok` while it holds the `(g, owner, E)`, active volume and spare slot of
    /// `observed`, the survey's read, at reach `Shared`, and `Moved` otherwise. A flip to another spare, and a spare
    /// another reconciler named, since the survey each leave the receipt as it stood, so the receipt read alone
    /// shows neither (ATTACH-ENTRY). The effect that follows acts on the shard record as this read held it; a flip
    /// or a naming that commits after it is the next step's to read.
    fn shard_unmoved(&mut self, observed: &ShardRecord) -> Result<(), Verdict> {
        let held = |record: &ShardRecord| (Target::of(record), record.active, record.spare);
        match self
            .reconciler
            .read::<ShardRecord>(Key::Shard(observed.shard))
        {
            Ok(read)
                if held(read.value()) == held(observed)
                    && read.value().reach == Reach::Shared
                    && read.value().storable() =>
            {
                Ok(())
            }
            Ok(_) => Err(Verdict::Wait(Reason::Moved)),
            Err(error) => Err(self.failed(error.into())),
        }
    }

    /// The step's read of the replacement's record behind its attachment listing: `Ok` while the record stands
    /// at `admitted_at`, the version of the read ahead of the listing that admitted the attach request, and
    /// `Moved` otherwise. The record that admits the request is so one that was read behind the listing: a
    /// replacement that another reconciler retired, or whose first entry it changed, while the provider answered
    /// takes no request. A write that commits after this read is the next step's to read.
    fn replacement_unmoved(
        &mut self,
        volume: VolumeId,
        admitted_at: Version,
    ) -> Result<(), Verdict> {
        match self.reconciler.read::<VolumeRecord>(Key::Volume(volume)) {
            Ok(read) if read.version() == admitted_at => Ok(()),
            Ok(_) => Err(Verdict::Wait(Reason::Moved)),
            Err(error) => Err(self.failed(error.into())),
        }
    }

    /// The step's read of `shard`'s receipt: `Ok` while it equals `observed`, the survey's read, and otherwise the
    /// wait for a hold that latched since the survey (`Held`) or for any other change (`Moved`). The effects that
    /// follow act on a receipt no hold had latched at this read; a hold that commits after it is the next step's to
    /// read.
    fn unmoved(&mut self, shard: Shard, observed: &Receipt) -> Result<(), Verdict> {
        let current = match self.reconciler.read::<Receipt>(Key::Replacement(shard)) {
            Ok(read) => read.into_value(),
            Err(error) => return Err(self.failed(error.into())),
        };
        match current == *observed {
            true => Ok(()),
            false if current.held => Err(Verdict::Wait(Reason::Held)),
            false => Err(Verdict::Wait(Reason::Moved)),
        }
    }

    /// Retires the replacement `volume` in the records on `trigger`, the mismatch its attachment listing showed or
    /// the retired state its record already holds: `Reconciler::retire_spare` removes it as the shard's spare under
    /// `target` when its own shard read names it, writes its retired state and settles. The receipt keeps the volume
    /// as created, and the shard waits for the operator. The volume stays in this loop's memory until the retirement
    /// settles, so a later tick repeats a retirement that failed whatever its listing then shows.
    fn reject(
        &mut self,
        (gate, bar): (&StandbyGate, Option<&OperatorRelease>),
        (shard, target): (Shard, Target),
        volume: VolumeId,
        trigger: Trigger,
        budget: &mut Budget<'_>,
    ) -> (Verdict, Option<Replaced>) {
        let Some(request) = Retirement::new(shard, volume, Role::Spare, target, trigger) else {
            return (self.conflicted(), None);
        };
        if let Err(verdict) = self.bar_seal(gate, bar, (shard, target)) {
            return (verdict, None);
        }
        let judged = match self.reconciler.judge_spare(shard, &request) {
            Ok(judged) => judged,
            Err(error) => return (self.failed(error), None),
        };
        let held = judged.volume();
        if held.state < VolumeState::Retired && debtor(held).is_none() {
            return (self.conflicted(), None);
        }
        if !budget.spend_write() {
            return (Verdict::Wait(Reason::Budget), None);
        }
        match self.reconciler.retire_judged(judged) {
            Ok(_) => {
                self.rejected.remove(&volume);
                (Verdict::Alarm(Reason::Foreign), Some(Replaced::Rejected))
            }
            Err(unsettled) => (self.failed(unsettled.error), None),
        }
    }

    /// Flips `shard` to its verified `spare` behind the loss flip's fence and retires the `displaced` volume.
    /// Because the flip makes the spare's host the shard's owner, the flip defers the ownership write and waits for
    /// `Attacher` while `ZoneLoop::moving` holds that host (SERVED in `zone_loop::deploy`).
    /// A rebuilt gate holds each host under a move outside the deploy gate until the move's `HostMoved`
    /// ([`Gate::host_moves`](crate::failover::rollout::Gate::host_moves)), and `Moves::Unknown` holds every host.
    /// The check gates only this loop's shard-record write, using the loop's reading of host moves.
    /// FLIP-FENCE: Each graceful detach requires one call of the budget, and the flip's write follows
    /// `Fenced::Settled` alone, through `Reconciler::flip_to` with both kept listings.
    /// SHARD-BARRIER: ahead of a listed step's detaches, on a listing that shows a bound instance beside a foreign
    /// one, and on the first step after a detach's return, the step writes the shard record and the receipt back
    /// through `Reconciler::bar` and continues with the witness that call returns. Those write-backs spend no unit
    /// of the write budget, and a step whose write-back fails sends no detach.
    /// The witness's own shard read decides a displacement by another flip: where it holds another tenure and names
    /// another active volume, the step queues the retirement of `displaced` from that read. The step queues the
    /// retirement ahead of the flip's write, and takes it back where `Reconciler::flip_to` refuses ahead of every
    /// write (`Unflipped::unwritten`), which leaves `displaced` active. Such a refusal and a `Past`, which writes
    /// nothing either, return the write the step spent to the tick's budget, `ForeignVolume` (FLIP-ENTRY) among them.
    /// A retirement this loop queued earlier, a `Past`, a refusal that can follow a write, an unknown reply and an
    /// unwind keep the queued retirement.
    fn promote(
        &mut self,
        gate: &StandbyGate,
        tick: &mut Tick<'_>,
        (shard, target): (Shard, Target),
        (displaced, spare): (VolumeId, (VolumeId, Host)),
        budget: &mut Budget<'_>,
        effects: &mut (impl Attacher + ControlPlane),
    ) -> (Verdict, Option<Replaced>) {
        if self.moving().holds(spare.1) {
            let Some(held) = records(tick.view, shard) else {
                return (Verdict::Wait(Reason::Attacher), None);
            };
            let verdict = Verdict::Wait(Reason::Attacher);
            return (
                self.ahead_of_fence(gate, tick, (shard, held), verdict, budget),
                None,
            );
        }
        tick.fenced.insert(shard);
        let peers = tick.view.directory.peers();
        let stated = stated(&tick.view.hosts);
        let row = tick
            .view
            .directory
            .host(spare.1)
            .map(|entry| entry.instance);
        let disowned = row.is_some_and(|row| misstated(&stated, spare.1, row));
        let witnessed = (self.reconciler).witness(gate, shard, target, spare, &peers, &stated);
        let mut witness = match witnessed {
            Ok(witness) if witness.volume() == displaced => witness,
            Ok(_) => return (Verdict::Wait(Reason::Moved), None),
            Err(Unwitnessed::Stale { active }) => {
                // The witness's own shard read names another active volume: a flip displaced this one.
                if active != displaced {
                    self.displaced.entry((shard, displaced)).or_insert(None);
                }
                return (self.failed(ReconcileError::Stale), None);
            }
            Err(Unwitnessed::Refused(error)) => return (self.failed(error), None),
        };
        if witness.deposed() {
            return (Verdict::Alarm(Reason::Fence), None);
        }
        if let Some(overdue) = self.fence_bar_due(tick, shard) {
            self.fence_read(tick, &witness);
            witness = match self.bar(gate, tick, &witness, overdue, None, budget) {
                Ok(barred) => barred,
                Err(verdict) => return (verdict, None),
            };
        }
        let (first, second, timing) = match self.fence(tick, &witness, disowned, effects) {
            Fenced::Stop(verdict) => return (verdict, None),
            Fenced::Mixed => {
                // SHARD-BARRIER: the listing shows a bound instance, so a flip parked over the earlier shard version
                // must lose its condition. The foreign instance stops every detach of this listing.
                let overdue = self.fence_past(tick, shard);
                if !self.bar_stands(tick, &witness, budget)
                    && let Err(verdict) = self.bar(gate, tick, &witness, overdue, None, budget)
                {
                    return (verdict, None);
                }
                return (Verdict::Alarm(Reason::Foreign), None);
            }
            Fenced::Contradicted { sighted } => {
                let overdue = self.fence_past(tick, shard);
                if sighted
                    && !self.bar_stands(tick, &witness, budget)
                    && let Err(verdict) = self.bar(gate, tick, &witness, overdue, None, budget)
                {
                    return (verdict, None);
                }
                return (self.mismatched(), None);
            }
            Fenced::Settled {
                first,
                second,
                timing,
            } => (first, second, timing),
            Fenced::Listed { due, overdue, idle } => {
                let bound = |id: &InstanceId| witness.bound(id.as_str()).is_some();
                let mut batch: Vec<InstanceId> = due.into_iter().filter(bound).collect();
                let uncalled = batch.len() > budget.calls_left();
                batch.truncate(budget.calls_left());
                let mut unspent = uncalled.then_some(Reason::Budget);
                if !batch.is_empty() {
                    let ahead = budget.in_tick().err();
                    let refused =
                        ahead.or_else(|| (!budget.spend_write()).then_some(Reason::Budget));
                    if refused.is_some() {
                        (unspent, batch) = (refused, Vec::new());
                    }
                }
                let mark = (!batch.is_empty() && crate::failover::loss::marks_written())
                    .then(|| self.fence_mark(tick, shard))
                    .flatten();
                witness = match self.bar(gate, tick, &witness, overdue, mark, budget) {
                    Ok(barred) => barred,
                    Err(verdict) => {
                        if !batch.is_empty() {
                            budget.return_write();
                        }
                        self.fence_waited(tick, shard);
                        return (verdict, None);
                    }
                };
                let ended = (!batch.is_empty())
                    .then(|| self.reconciler.end_named(gate, &witness, &batch))
                    .transpose();
                let ended = match ended {
                    Ok(ended) => ended,
                    Err(error) => {
                        self.fence_waited(tick, shard);
                        let verdict = self.failed(error);
                        return (stopped(overdue, verdict), None);
                    }
                };
                if let Some(ended) = &ended {
                    self.fence_barred(ended.witness());
                }
                let (mut replied, mut moved) = (None, None);
                for (instance, ended) in batch.into_iter().zip(ended.iter().cycle()) {
                    let witness = ended.witness();
                    let Some(bound) = witness.bound(instance.as_str()) else {
                        continue;
                    };
                    if let Err(error) = self.reconciler.barred_stands(gate, ended) {
                        moved = Some(error);
                        break;
                    }
                    let ahead_us = match budget.spend_call() {
                        Ok(ahead_us) => ahead_us,
                        Err(reason) => {
                            unspent = Some(reason);
                            break;
                        }
                    };
                    let reply = effects.detach(Witness::Displaced(bound));
                    self.fence_sent(witness, instance, budget.behind(ahead_us));
                    if replied != Some(DetachReply::Unknown) {
                        replied = Some(reply);
                    }
                }
                if replied.is_none() {
                    self.fence_waited(tick, shard);
                }
                let refused = moved.map(|error| self.failed(error));
                let verdict = match (overdue, replied, unspent) {
                    (true, ..) => Verdict::Alarm(Reason::Fence),
                    (_, Some(DetachReply::Unknown), _) => Verdict::Wait(Reason::Unknown),
                    _ if let Some(refused) = refused => refused,
                    (_, _, Some(reason)) => Verdict::Wait(reason),
                    _ => Verdict::Wait(idle),
                };
                return (verdict, replied.map(Replaced::Fenced));
            }
        };
        if !budget.spend_write() {
            let verdict = match self.fence_past(tick, shard) {
                true => Verdict::Alarm(Reason::Fence),
                false => Verdict::Wait(Reason::Budget),
            };
            return (verdict, None);
        }
        // The retirement debt precedes the flip's write and persists when that write returns unknown.
        // `retire_displaced` retires the displaced volume once the shard record shows the flip.
        let queued = !self.displaced.contains_key(&(shard, displaced));
        self.displaced.entry((shard, displaced)).or_insert(None);
        let listings = [&first, &second].map(|(at, ids)| DisplacedListing {
            volume: displaced,
            request: witness.request(),
            attempt: witness.attempt(),
            listing: Listing {
                at: *at,
                instances: ids,
            },
        });
        let fence = Fence {
            witness: &witness,
            listings: &listings,
            timing,
        };
        match self.reconciler.fenced_flip(gate, fence) {
            Ok(Flip::Flipped(_)) => {
                self.fences.remove(&shard);
            }
            Ok(Flip::Past) => {
                // A later generation's flip stands: this flip wrote nothing, and the displaced volume stays owed.
                budget.return_write();
                self.fences.remove(&shard);
                return (Verdict::Wait(Reason::Moved), None);
            }
            Err(Unflipped { error, unwritten }) => {
                // A refusal ahead of every write leaves the displaced volume active and this flip unwritten.
                if unwritten {
                    budget.return_write();
                    if queued {
                        self.displaced.remove(&(shard, displaced));
                    }
                }
                let verdict = self.failed(error);
                return match self.fence_past(tick, shard) {
                    true => (Verdict::Alarm(Reason::Fence), None),
                    false => (verdict, None),
                };
            }
        }
        match self.reconciler.retire(shard, displaced) {
            Ok(_) => {
                self.displaced.remove(&(shard, displaced));
                (Verdict::Advance, Some(Replaced::Flipped))
            }
            Err(error) => (self.failed(error), Some(Replaced::Flipped)),
        }
    }

    /// HOLD-BARRIER: The tick can observe a held `Phase::Created` receipt before its shard barrier lands.
    pub(super) fn held_barriers(&mut self, gate: &StandbyGate, tick: &Tick<'_>) -> Vec<Outcome> {
        let mut lost = Vec::new();
        for view in &tick.ordered {
            let Some(held) = records(tick.view, view.shard) else {
                continue;
            };
            let marked = |receipt: &&Receipt| marks(receipt, &held.record).is_ok();
            let Some(receipt) = flips(held).or_else(|| pending(held).filter(marked)) else {
                continue;
            };
            let kept = (receipt.request, receipt.attempt);
            let created = matches!(receipt.phase, Phase::Created(_));
            if !receipt.held || !created || self.hold_barred.get(&view.shard) == Some(&kept) {
                continue;
            }
            match self.reconciler.latch(gate, receipt) {
                Ok(_) => {
                    self.hold_barred.insert(view.shard, kept);
                }
                Err(error) => {
                    let verdict = self.failed(error);
                    if error == ReconcileError::HoldLost {
                        lost.push(hold_lost(view.shard, Target::of(&held.record), verdict));
                    }
                }
            }
        }
        lost
    }

    /// SHARD-BARRIER treats a shard's sightings as covered when `self.barriers` records the tick's sighting count for
    /// that shard. It returns the outcome of each hold that a barrier write found lost.
    pub(super) fn unplanned_barriers(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        budget: &mut Budget<'_>,
    ) -> Vec<Outcome> {
        let mut lost = Vec::new();
        let (ticks, settle_us) = (self.ticks, self.bounds.config().detach_settle_us);
        let unbroken = |at: u64, at_us: u64| {
            at.saturating_add(1) >= ticks && tick.surveyed_us.saturating_sub(at_us) < settle_us
        };
        (self.last_bars).retain(|_, &mut (_, _, at, at_us, _)| unbroken(at, at_us));
        let shards: Vec<Shard> = (tick.ordered.iter()).map(|view| view.shard).collect();
        for shard in shards {
            match records(tick.view, shard) {
                Some(held) => {
                    let seen = sighted(tick, held.record.active).count();
                    if self.barriers.get(&shard) != Some(&seen) {
                        drop(self.sighting_bar(gate, tick, (shard, held), budget));
                    }
                }
                None => lost.extend(self.unread_bar(gate, tick, shard, budget)),
            }
        }
        lost
    }

    /// When `records` returns `None`, `unread_bar` uses the shard's stored fence witness to check barrier coverage and
    /// eligibility.
    fn unread_bar(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        shard: Shard,
        budget: &mut Budget<'_>,
    ) -> Option<Outcome> {
        let Some(witness) = self.fence_witness(shard, None) else {
            return self.unkept_bar(gate, tick, shard, budget);
        };
        let seen = sighted(tick, witness.volume()).count();
        let owed = self.fence_bar_due(tick, shard).is_some();
        let sighted = owed || self.fence_sights(tick, &witness);
        if self.barriers.get(&shard) == Some(&seen) || !sighted {
            return None;
        }
        if !owed && self.kept_stands(tick, &witness, budget) {
            return None;
        }
        let overdue = self.fence_past(tick, shard);
        if let Ok(None) = self.kept_bar(gate, tick, &witness, overdue, budget) {
            self.rebar(gate, tick, (shard, witness.volume()), budget);
        }
        None
    }

    fn unkept_bar(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        shard: Shard,
        budget: &mut Budget<'_>,
    ) -> Option<Outcome> {
        let mut shards = tick.view.shards.iter();
        let unread = shards.any(|held| held.shard == shard && held.records.is_err());
        if tick.view.census.is_err() || !unread {
            return None;
        }
        let peers = tick.view.directory.peers();
        let stated = stated(&tick.view.hosts);
        let listed = |volume: VolumeId| sighted(tick, volume).next().is_some();
        let read = (self.reconciler).pending_witness(gate, shard, (&peers, &stated), listed);
        let Ok(Some((witness, hold))) = read else {
            return None;
        };
        let kept = (witness.request(), witness.attempt());
        match hold {
            Some(hold) if self.hold_barred.get(&shard) != Some(&kept) => {
                match self.reconciler.latch(gate, hold) {
                    Ok(_) => drop(self.hold_barred.insert(shard, kept)),
                    Err(error) => {
                        let verdict = self.failed(error);
                        let lost = error == ReconcileError::HoldLost;
                        return lost.then(|| hold_lost(shard, witness.target(), verdict));
                    }
                }
            }
            None if sights(tick, &witness) && !self.bar_stands(tick, &witness, budget) => {
                self.rebar(gate, tick, (shard, witness.volume()), budget);
            }
            _ => {}
        }
        None
    }

    /// `kept_bar` signals fallback to `sighting` with `Ok(None)`.
    fn kept_bar(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        witness: &Displacement,
        overdue: bool,
        budget: &mut Budget<'_>,
    ) -> Result<Option<Displacement>, Verdict> {
        let read_us = budget.reading();
        match self.reconciler.bar(gate, witness) {
            Ok(barred) => {
                self.covered(tick, &barred, read_us);
                Ok(Some(barred))
            }
            Err(ReconcileError::Conflict) => Ok(None),
            Err(error) => {
                let verdict = self.failed(error);
                Err(stopped(overdue, verdict))
            }
        }
    }

    fn bar(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        witness: &Displacement,
        overdue: bool,
        mark: Option<FenceMark>,
        budget: &mut Budget<'_>,
    ) -> Result<Displacement, Verdict> {
        let read_us = budget.reading();
        match self.reconciler.bar_marked(gate, witness, mark) {
            Ok(barred) => {
                self.covered(tick, &barred, read_us);
                Ok(barred)
            }
            Err(error) => {
                let refused = self.failed(error);
                let rebarred = match error {
                    ReconcileError::Conflict => {
                        self.rebar(gate, tick, (witness.shard(), witness.volume()), budget)
                    }
                    _ => None,
                };
                Err(stopped(overdue, rebarred.unwrap_or(refused)))
            }
        }
    }

    /// `rebar` runs `Reconciler::hold_barrier` once behind a refused barrier. A committed write-back covers the tick's
    /// sightings of `volume`. `rebar` returns the verdict of a store failure.
    fn rebar(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (shard, volume): (Shard, VolumeId),
        budget: &mut Budget<'_>,
    ) -> Option<Verdict> {
        let read_us = budget.reading();
        let left = self.bar_left(tick, (shard, volume), read_us);
        let mut barred = self.reconciler.hold_barrier(gate, shard, volume, left);
        let mut read_us = read_us;
        if left.is_some() && barred == Ok(left) {
            read_us = budget.reading();
            if self.bar_left(tick, (shard, volume), read_us) != left {
                barred = self.reconciler.hold_barrier(gate, shard, volume, None);
            }
        }
        match barred {
            Ok(Some(version)) => self.bar_kept(tick, (shard, volume), version, read_us),
            Ok(None) => {}
            Err(error) => return Some(self.failed(error)),
        }
        None
    }

    fn covered(&mut self, tick: &Tick<'_>, barred: &Displacement, read_us: Option<u64>) {
        self.fence_barred(barred);
        let at = (barred.shard(), barred.volume());
        self.bar_kept(tick, at, barred.shard_version(), read_us);
    }

    /// `bar_left` reuses the shard version left by the last SHARD-BARRIER write when the displaced volume's listing
    /// matches the recorded entries, the recorded tick is the current or previous tick, and its survey lies less
    /// than `detach_settle_us` before this one.
    fn bar_left(
        &self,
        tick: &Tick<'_>,
        (shard, volume): (Shard, VolumeId),
        read_us: Option<u64>,
    ) -> Option<Version> {
        let (version, ids, at, at_us, (wrote_us, written_us)) = self.last_bars.get(&shard)?;
        let config = self.bounds.config();
        let settle_us = config.detach_settle_us;
        let recent = tick.surveyed_us.saturating_sub(*at_us) < settle_us;
        let unbroken = recent && at.saturating_add(1) >= self.ticks;
        let span_us = settle_us.saturating_sub(config.tick_us.saturating_mul(3));
        let standing = tick.surveyed_us.saturating_sub(*wrote_us) < span_us
            && read_us?.saturating_sub(*written_us) < span_us;
        (unbroken && standing && *ids == listed_on(tick, volume)).then_some(*version)
    }

    fn bar_kept(
        &mut self,
        tick: &Tick<'_>,
        (shard, volume): (Shard, VolumeId),
        version: Version,
        read_us: Option<u64>,
    ) {
        self.listing_barred(tick, shard, volume);
        let written = (self.last_bars.get(&shard))
            .filter(|kept| kept.0 == version)
            .map_or(
                (tick.surveyed_us, read_us.unwrap_or(tick.surveyed_us)),
                |kept| kept.4,
            );
        let kept = (
            version,
            listed_on(tick, volume),
            self.ticks,
            tick.surveyed_us,
            written,
        );
        self.last_bars.insert(shard, kept);
    }

    fn bar_stands(
        &mut self,
        tick: &Tick<'_>,
        witness: &Displacement,
        budget: &mut Budget<'_>,
    ) -> bool {
        let at = (witness.shard(), witness.volume());
        let read_us = match self.last_bars.contains_key(&at.0) {
            true => budget.reading(),
            false => None,
        };
        let stands = self.bar_left(tick, at, read_us) == Some(witness.shard_version());
        if stands {
            self.bar_kept(tick, at, witness.shard_version(), read_us);
        }
        stands
    }

    fn kept_stands(
        &mut self,
        tick: &Tick<'_>,
        witness: &Displacement,
        budget: &mut Budget<'_>,
    ) -> bool {
        let kept = witness.shard_version();
        let left = self.last_bars.get(&witness.shard());
        if left.is_none_or(|left| left.0 != kept) {
            return false;
        }
        let stored = (self.reconciler).read::<ShardRecord>(Key::Shard(witness.shard()));
        stored.is_ok_and(|read| read.version() == kept) && self.bar_stands(tick, witness, budget)
    }

    fn listing_barred(&mut self, tick: &Tick<'_>, shard: Shard, volume: VolumeId) {
        let seen = sighted(tick, volume).count();
        self.barriers.insert(shard, seen);
    }

    /// `retire_displaced` spends one write from `budget` per retirement attempt and requires a known active volume
    /// distinct from `volume`.
    pub(super) fn retire_displaced(
        &mut self,
        view: &ZoneView,
        (shard, volume): (Shard, VolumeId),
        budget: &mut Budget<'_>,
    ) {
        if !budget.writes_left() {
            return;
        }
        let listed = view.shards.iter().any(|held| held.shard == shard);
        let active = match records(view, shard) {
            Some(records) => records.record.storable().then_some(records.record.active),
            None if listed => None,
            None => self.stored_active(shard),
        };
        if active.is_none_or(|active| active == volume) || !budget.spend_write() {
            return;
        }
        match self.reconciler.retire(shard, volume) {
            Ok(_) => {
                self.displaced.remove(&(shard, volume));
            }
            Err(error) => {
                match error {
                    ReconcileError::ForeignVolume => self.displaced.remove(&(shard, volume)),
                    _ => (self.displaced).insert((shard, volume), Some(self.actuated)),
                };
                self.failed(error);
            }
        }
    }

    /// Each call reads the active volume of `shard` from the store, which `retire_displaced` uses when the tick's
    /// directory omits the shard. `None` when the store holds no record of the shard or the read fails; a failed
    /// read reaches the status events.
    fn stored_active(&mut self, shard: Shard) -> Option<VolumeId> {
        match self.reconciler.read::<ShardRecord>(Key::Shard(shard)) {
            Ok(read) => read.value().storable().then_some(read.value().active),
            Err(StoreError::Absent) => None,
            Err(error) => {
                self.failed(error.into());
                None
            }
        }
    }

    /// Moves `observed`, the survey's receipt that records `volume` as created, to its next attempt
    /// (ABANDON-ENTRY, ABANDON-OWED). The step raises `Reason::Attempts` for an attempt at `u32::MAX`, which has
    /// no successor, and reads the receipt (`Self::unmoved`), both ahead of every spend and write. A witness this
    /// loop keeps for `observed` then takes one write of the budget and goes to the receipt's write; any other
    /// call retires `volume` first (`Self::retire_lost`). The entry leaves the loop's memory when the receipt's
    /// write returns `Ok`, and keeps the witness when that write returns an error.
    fn abandon(
        &mut self,
        gate: &StandbyGate,
        at: (Shard, Target),
        observed: (&Receipt, VolumeId, (usize, bool)),
        budget: &mut Budget<'_>,
    ) -> (Verdict, Option<Replaced>) {
        self.abandon_over(gate, at, observed, false, budget)
    }

    fn abandon_over(
        &mut self,
        gate: &StandbyGate,
        (shard, target): (Shard, Target),
        (observed, volume, (others, lost)): (&Receipt, VolumeId, (usize, bool)),
        finishes: bool,
        budget: &mut Budget<'_>,
    ) -> (Verdict, Option<Replaced>) {
        if observed.attempt == u32::MAX {
            return (Verdict::Alarm(Reason::Attempts), None);
        }
        if let Err(verdict) = self.unmoved(shard, observed) {
            return (verdict, None);
        }
        let owed = (self.owed.get(&shard)).filter(|owing| owing.fits(observed));
        let witnessed = owed.is_some_and(|owing| owing.retired.is_some());
        if witnessed && !budget.writes_left() {
            return (Verdict::Wait(Reason::Budget), None);
        }
        let entry = self.owed.get_mut(&shard).filter(|_| witnessed);
        let retired = match entry.and_then(|owing| owing.retired.take()) {
            Some(retired) => {
                budget.spend_write();
                retired
            }
            None => match self.retire_lost((shard, target), (observed, volume), finishes, budget) {
                Ok(retired) => retired,
                Err(verdict) => return (verdict, None),
            },
        };
        match (self.reconciler).abandon(gate, shard, observed, &retired, others, lost) {
            Ok(_) => {
                self.owed.remove(&shard);
                (Verdict::Advance, Some(Replaced::Abandoned))
            }
            Err(error) => {
                let owing = Owing {
                    request: observed.request,
                    attempt: observed.attempt,
                    volume,
                    retired: Some(retired),
                };
                self.owed.insert(shard, owing);
                (self.failed(error), None)
            }
        }
    }

    fn withdraw(
        &mut self,
        gate: &StandbyGate,
        at: (Shard, Target),
        observed: (&Receipt, VolumeId, (usize, bool)),
        budget: &mut Budget<'_>,
    ) -> (Verdict, Option<Replaced>) {
        self.abandon_over(gate, at, observed, true, budget)
    }

    /// The retirement of an abandon, behind the caller's receipt read: the judgment of
    /// `Reconciler::judge_spare`, the bound of ABANDON-OWED, the step's write spend, the entry for `observed`
    /// with no witness, and the writes of `Reconciler::retire_judged`, in that order. With [`OWED_MAX`] entries
    /// kept and none of them `shard`'s, it returns `Alarm(Reason::Owed)` ahead of the spend and of every write.
    /// On error, `retire_lost` retains the unwitnessed entry when `unsettled.retires` is true. When
    /// `unsettled.retires` is false, `retire_lost` removes the shard's entry.
    fn retire_lost(
        &mut self,
        (shard, target): (Shard, Target),
        (observed, volume): (&Receipt, VolumeId),
        finishes: bool,
        budget: &mut Budget<'_>,
    ) -> Result<Retired, Verdict> {
        let request = Retirement::new(shard, volume, Role::Spare, target, Trigger::VolumeState);
        let Some(request) = request else {
            return Err(self.conflicted());
        };
        let judged = match self.reconciler.judge_spare(shard, &request) {
            Ok(judged) => judged,
            Err(error) => return Err(self.failed(error)),
        };
        let owed = (self.owed.get(&shard)).is_some_and(|owing| owing.fits(observed));
        let lost = self.volumes.health(volume, self.ticks) == Some(Health::Lost);
        let waits = !(owed || lost || finishes);
        if waits && judged.volume().state >= VolumeState::Retired {
            return Err(Verdict::Wait(Reason::Moved));
        }
        if self.owed.len() >= OWED_MAX && !self.owed.contains_key(&shard) {
            return Err(Verdict::Alarm(Reason::Owed));
        }
        if !budget.spend_write() {
            return Err(Verdict::Wait(Reason::Budget));
        }
        let owing = Owing {
            request: observed.request,
            attempt: observed.attempt,
            volume,
            retired: None,
        };
        self.owed.insert(shard, owing);
        match self.reconciler.retire_judged(judged) {
            Ok(retired) => {
                self.rejected.remove(&volume);
                Ok(retired)
            }
            Err(unsettled) => {
                if !unsettled.retires {
                    self.owed.remove(&shard);
                }
                Err(self.failed(unsettled.error))
            }
        }
    }
}

fn spare_host_lost(view: &ZoneView, held: &ShardRecords) -> bool {
    let made = pending(held).and_then(|receipt| created(held, receipt.phase.volume()?));
    made.and_then(debtor).is_some_and(|host| lost(view, host))
}

fn unnamed(held: &ShardRecords) -> bool {
    let made = pending(held).and_then(|receipt| created(held, receipt.phase.volume()?));
    held.record.spare.is_none() && made.is_some_and(|made| made.shard == Some(held.record.shard))
}

fn rejected(view: &ZoneView, held: &ShardRecords, made: VolumeId) -> bool {
    let host = created(held, made).and_then(|made| Some(made.events.first()?.host));
    let row = host.and_then(|host| view.directory.host(host));
    let contradicted =
        row.is_some_and(|row| misstated(&stated(&view.hosts), row.host, row.instance));
    let checked = row_check(view, held, made);
    contradicted || checked.is_some_and(|checked| checked.is_err_and(|mismatch| mismatch.retires()))
}

fn abandon_cut(view: &ZoneView, held: &ShardRecords) -> bool {
    let made = pending(held).and_then(|receipt| created(held, receipt.phase.volume()?));
    let host = (made.filter(|made| made.state >= VolumeState::Retired))
        .and_then(|made| Some(made.events.first()?.host));
    unnamed(held)
        && host.is_some_and(|host| lost(view, host))
        && !made.is_some_and(|made| rejected(view, held, made.volume))
}

/// The verdict that stops a replacement attached by `host`, or `None` when `view` reads `host` live and the directory
/// lists it active, or draining while it owns `record`'s shard. An unknown or conflicting verdict waits; a lost or
/// retired host, or a draining host that does not own the shard, raises an alarm and leaves the replacement volume
/// as it is.
pub(super) fn admits(view: &ZoneView, record: &ShardRecord, host: Host) -> Option<Verdict> {
    let Some(found) = view.hosts.iter().find(|view| view.entry.host == host) else {
        return Some(Verdict::Wait(Reason::Unreported));
    };
    match (found.entry.state, found.verdict) {
        (DirectoryState::Retired, _) | (_, HostEvidence::Lost) => {
            Some(Verdict::Alarm(Reason::Attacher))
        }
        (DirectoryState::Draining, _) if host != record.owner => {
            Some(Verdict::Alarm(Reason::Attacher))
        }
        (_, HostEvidence::Live) => None,
        (_, HostEvidence::Unknown | HostEvidence::Conflict) => {
            Some(Verdict::Wait(Reason::Attacher))
        }
    }
}

#[cfg(test)]
impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    pub(crate) fn stage_from(&self, shard: Shard) -> Option<u64> {
        Some(self.stages.get(&shard)?.from_us)
    }
}
