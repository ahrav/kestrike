//! [`ZoneLoop::actuate`] carries out one survey's plan through the gated `Reconciler` steps and the [`Attacher`].
//!
//! - TICK-ORDER: `actuate` acts only on the survey this loop issued last, as the loop issued it, once, at an
//!   elapsed time no earlier than that survey's and less than `tick_us` after it. Each survey carries the identity
//!   its loop issued it under and the reading of the moves outside the gate its plan was made under (SERVED in
//!   `zone_loop::deploy`). The loop holds the identity of its latest survey until one of these withdraws it: its
//!   next survey; an accepted reopen of its deploy phase (`ZoneLoop::open_deploy` over an open phase); a
//!   `ZoneLoop::rebuild_deploy` that succeeds; and `ZoneLoop::observe`, which revokes the latest survey identity
//!   on entry.
//!   `ZoneLoop::admits` requires that identity, the loop's tick number and a reading of the moves equal to the
//!   loop's own at the call; the reading alone refuses a survey taken ahead of an open the loop refused
//!   `Unserved` or of a failed rebuild of a rebuilt gate. A survey's observation, plan and status are private to
//!   `zone_loop::plan`, whose `ZoneLoop::survey` is their one writer outside test builds (ISSUED-WHOLE), so the
//!   plan `actuate` runs is the plan the loop made over that survey's observation. Any other call returns a
//!   [`Discard`] before its first effect. `actuate` reads its clock once on entry, for `now_us`, and again
//!   before each provider call (CALL-IN-TICK).
//! - LATE-RUN: [`LateRun`] counts late ticks since the last reset. `actuate` counts the survey's tick on
//!   `Discard::Overrun` and resets `run` on admission. Both counting paths skip a tick equal to the stored `tick`,
//!   which survives a reset. `LateRun::surveyed` keeps `run` through a survey under `tick_us` when the `actuate`
//!   before it returned `Discard::Overrun`, and resets `run` at every other such survey.
//! - CALL-IN-TICK: the loop spends a call only if the clock reads less than `tick_us` past the survey's `now_us`.
//!   Each spend of a call reads the clock first: the spend before an attach request, a detach request, a
//!   fence's detach request, and a create or settling read. On a reading `tick_us` or more past the survey's
//!   time, or a failed read, the spend takes nothing, the step waits `Reason::Overrun`, and the next survey
//!   plans it again. After a pause, the loop can spend a call only if the clock still reads less than `tick_us`
//!   past the survey's `now_us`. `ZoneConfig::validate` requires `detach_settle_us` to exceed `tick_us`, the
//!   window in which a loop can spend a call for a survey.
//!   The caller owns the clock and passes it as [`Elapsed`]: the clock behind each survey's `now_us`, which in
//!   `kestrike-reconciler` is the `CLOCK_BOOTTIME` reader `run::serve` takes. Time spent suspended counts
//!   toward `tick_us`. The provider adapter dates its signatures by a wall clock that may step in either
//!   direction; CALL-IN-TICK reads the loop's clock alone.
//!   Two delays stay unbounded: a stop between a spend and the request's first byte, and a request the
//!   provider executes late.
//! - ONE-ATTEMPT: each planned step runs at most once per tick. A tick makes at most `writes_per_tick`
//!   store-writing steps and at most `calls_per_tick` attach requests, detach requests and replacement creates
//!   together; an attach or detach step spends a call only when it sends a request, and a replacement's create
//!   spends one write and one call before its provider call. A create step whose layout or attempt alarm comes
//!   ahead of that spend spends neither (CREATE-AFTER-ISSUE in `zone_loop::replace`). An attachment listing read
//!   (`ControlPlane::attachments`) spends no call. A step past a budget waits for the next tick.
//!   The DIRECTORY-SCOPE release in `zone_loop::plan` runs after RETIRE-DISPLACED in `zone_loop::replace`. If the
//!   view's shards and displaced retirements exhaust the write budget, the release waits for the next tick.
//!   The write of a correlated hold (`plan::hold_due`) is the write budget's exception: it consumes one write if
//!   available and proceeds even at zero. The loss fence's barrier (SHARD-BARRIER in `failover::reconcile`) is the
//!   second: its write-backs of the shard record and the receipt change no field and spend no unit, two on a fence
//!   step whose listing or survey row shows a bound instance and two more on the first step after a detach's
//!   return, so at most four on one `Replace` step, also on a tick whose write budget is spent. A `Replace` step that `ZoneLoop::free` admits runs on a tick whose write
//!   and call budgets are spent: one whose effect is the correlated hold, one that raises a layout or attempt
//!   alarm ahead of its create's spend, one whose created volume's row refuses its layout (LAYOUT-LISTED in
//!   `zone_loop::replace`), and one whose created volume's row shows a mismatch that retires, which keeps the
//!   rejection in memory and waits `Budget` for the retirement's write (VERIFY-BEFORE-NAMING in
//!   `zone_loop::replace`). A `Replace` step whose shard's fence `ZoneLoop::fence_overdue` reads past its deadline
//!   also runs on such a tick, to raise its `Fence` alarm. Each write and call of such a step checks its budget, the
//!   barrier's write-backs excepted.
//!   When the attempt still awaits its fence and `ZoneLoop::stage_past` (FENCE-STAGE in `zone_loop::replace`)
//!   returns true, the shard's `Replace` step can run even when the tick's write and call budgets are both zero.
//! - WRITE-YIELD: a write step that was charged a write and did not advance is tried; a create step that raises its
//!   alarm ahead of its spend is charged none. In a call whose plan holds
//!   more write steps than `writes_per_tick`, a shard that holds a tried write step yields from its first such
//!   step on: that step and the shard's later write steps run, in plan order, after every other step of the call,
//!   and the yielding shards run in the order of the last charged call of their first tried step, the least recent
//!   first. A shard's `Replace` step yields on its own mark alone, in the order of that mark's call. A tried step
//!   of its shard ahead of it leaves the `Replace` step its CALL-ROTATION place, so in a call in which a write of
//!   the shard that fails on every tick yields, it holds back no call of the shard's replacement. A step of the
//!   shard that runs ahead of the `Replace` step and returns a stopping verdict still holds it for that call
//!   (ACKNOWLEDGED-ONLY). The `Replace` step is its shard's last step in the plan and reads no effect of the
//!   others, so it acts on the survey as it does in a call without them, and its own verdict stops none of
//!   them. A write that fails on every tick therefore takes a write only from the budget that the other shards'
//!   write steps leave. The write steps of one shard other than its
//!   `Replace` step keep plan order in every call, the attach and detach steps keep their CALL-ROTATION
//!   positions, and every gone mark still follows every attach and detach. A step leaves the tried steps when it
//!   advances, leaves the plan, or runs with a write left and takes none. A `Replace` step's mark also ends once a
//!   survey reads another stage of the shard's replacement than the marked call's survey read: the receipt's
//!   request, attempt and phase, its hold and its release, the spare naming, and the created volume's state and
//!   event count. A write that committed with its reply lost so holds the step's next effect back no longer, and
//!   neither does the write of a correlated hold, which the next survey reads latched or, where the operator
//!   released it meanwhile, released. A step that ran with no write left,
//!   waited on the budget or behind its shard's stop stays, whatever wait the step itself returned: a `Replace`
//!   step runs while a call is left, and its wait for a write there keeps its mark. The bound: a yielding step
//!   runs behind every write step that does not yield and behind every yielding step whose mark is older. So `f`
//!   steps whose writes fail on every tick take at most `f` writes ahead of another shard's step that does not
//!   yield: a delay of at most `f` ticks in all, and of `⌈f / writes_per_tick⌉` where no other step takes a write
//!   ahead of them. The yielding steps take the writes that the other steps leave in turn. The tried steps are
//!   process memory, so the first call of a process runs in plan order.
//!   A shard that enrolls for a fresh need yields nothing and stands outside that bound: its write steps keep
//!   their plan positions, ahead of the write steps the plan puts behind them, so its write that fails on every
//!   tick takes a write on every tick. The release of a census entry outside the view is no step of this rule: it
//!   is not counted among the plan's write steps, is never a tried step, and runs last in every call.
//!   A mark outlasts each survey that lists its shard and holds no records of it or no volume listing: such a
//!   survey plans no step of the shard, or fewer, and the bound counts the ticks of the other surveys. The
//!   stage of a `Replace` step's mark holds the survey's reading of the created volume's attachment as well:
//!   attached, missing or unread. A survey that reads the other of attached and missing ends the mark, so a
//!   naming write that failed holds back no attach request once the attachment is gone. A survey that leaves
//!   the reading unread keeps the mark. The mark of a call whose step ran the spare naming holds the attachment
//!   as attached, the reading of the listing that step read, whatever the survey's row showed: where the row
//!   omitted the instance and the attachment ends ahead of the next survey, that survey ends the mark. The stage
//!   holds two further readings. One is whether the survey's records make the correlated hold due
//!   (`plan::hold_due`): a survey that reads the other value ends the mark, so a latch that failed holds back
//!   no effect of its step once the hold is due no longer. The other is the health the loop's listing memory
//!   gives the created volume: available, impaired, lost or unread. A survey that reads another health than the
//!   mark's ends the mark, so the retirement of a lost volume that failed holds back no attach request once the
//!   volume lists available again, and a survey that leaves the health unread keeps the mark. While the loop
//!   retains a created-volume rejection (VERIFY-BEFORE-NAMING in `zone_loop::replace`) or an owed abandon
//!   satisfying `Owing::stands` (ABANDON-OWED, same module), the stage sets `Staged::kept` and treats
//!   attachment and health as unread. The mark survives changes to the row or health, so a retirement or a
//!   receipt write that fails on every tick keeps its mark while the volume's row alternates. A survey that
//!   reads another receipt, recorded state, hold or `Staged::kept` ends the mark. A witnessless owed abandon
//!   fails `Owing::stands` when the survey reads a pre-retirement state. The stage of a retirement that
//!   committed nothing then holds the survey's reading of the created volume's health, so its mark stands
//!   while the volume reads lost and ends once the volume lists available. While that health reads lost,
//!   the stage holds the attachment as unread, since the step abandons a lost volume before any attachment
//!   read (ABANDON-ENTRY in `zone_loop::replace`). The mark of a lost volume's retirement so stands while
//!   the volume's row alternates between its own instance and an empty attachment list. When a survey
//!   leaves the health unread, the stage holds the row's attachment reading. A later survey that reads the
//!   other of attached and missing ends the mark.
//!   The stage holds the row's attachment reading only while the created volume's surveyed record reads
//!   short of retired. When that record reads retired, the stage treats the attachment as unread: the
//!   step's own read of the record ends in the settling shard write of a spare the shard record names or
//!   in `Reason::Foreign`, ahead of every attachment read (VERIFY-BEFORE-NAMING in `zone_loop::replace`).
//!   The bound counts a `Replace` step again for each stage the surveys read of it, and for a
//!   naming mark it counts the ticks on which the survey's row and the step's listing agree: a naming that fails
//!   on each tick whose row omits an attachment its step lists loses its mark at each survey and yields on none
//!   of those ticks.
//!   While the mark and the survey both read the correlated hold due, the mark stands on the receipt's request alone.
//! - CALL-ROTATION: `ZoneLoop::order` permutes the `Attach` and `Detach` steps among
//!   their own positions, in three bands: a fresh need's attach that was never requested; then a fresh need's
//!   retry and every detach that was never requested; then every other attach, every detach the loop requested
//!   before, and each fresh need's retry that the loop sent after the last request of a detach of the plan that
//!   is due again. Within a band the step whose last request is oldest runs first, a step never requested before
//!   any other. A fresh need's first request so stays ahead of every other step, and its retry ahead of every
//!   standby need's attach on each tick whose plan holds no such detach. A detach that was never requested runs
//!   ahead of a fresh need's retry and of every standby need's attach: an instance that leaves the zone frees
//!   its volume first. A detach whose instance stays listed comes due again each `detach_settle_us`
//!   (DETACH-LISTED in `zone_loop::reclaim`) and then takes its turn in the third band by its last request: it
//!   keeps its request time through its settle time, while the plan holds it, across each survey that lists
//!   its shard and reads no records of it or no whole listing of its volume, which plans no detach, and, while
//!   the directory omits its shard, for `detach_settle_us + attach_stuck_us` after that request, which is
//!   `attach_stuck_us` past the time the detach is due again, so a detach keeps its place across each survey
//!   that omits its shard less than `attach_stuck_us` after that time, whichever of the two times is the
//!   longer. From the
//!   tick such a detach is due again until it sends, each fresh need's retry that went out after the detach's
//!   last request runs in the third band by its own last request, behind that detach; a retry sent no later than
//!   every such detach keeps the second band. The steps of the third band so take its calls in turn, and neither
//!   a retrying attach nor the detaches that stay listed hold the call budget against the other or against a
//!   later detach's first request. The bound for a standby need's attach: a standby need's attach or a detach of
//!   the third band that is due its request waits behind at most one call of each other such step, since a step
//!   that sends its request ranks behind it, and behind the first request of each detach never requested. A
//!   standby need's attach that waits is so sent behind at most `d + a` such calls, within `⌈(d + a + 1) / c⌉`
//!   ticks, whatever number of the `d` detaches the plan holds in that span stay listed: `a` counts the other
//!   standby needs' attaches and `c` the calls a tick leaves the `Attach` and `Detach` steps, `calls_per_tick`
//!   less the call kept below. Its first request waits behind no detach requested before. The bound counts the
//!   ticks on which no fresh need's attach takes a call and no step of the attach's shard stops it
//!   (ACKNOWLEDGED-ONLY), and counts a step once each time it enters the plan. The bound for a detach: a detach
//!   that is due again waits behind at most one call of each other `Attach` and `Detach` step of the plan, a
//!   fresh need's included, whatever number of them retry on every tick. A step ahead of it was never requested
//!   or was requested no later than the detach, and once it sends, its last request is the later one and it runs
//!   behind the detach, a fresh need's retry in the third band. Such a detach is so sent behind at most
//!   `f + a + d - 1` calls, within `⌈(f + a + d) / c⌉` ticks: `f` counts the fresh needs' attaches, `a` the
//!   standby needs' and `d` the detaches the plan holds in that span, the waiting one included, each counted once
//!   each time it enters the plan. The bound counts the ticks on which the plan holds the detach and no step of
//!   its shard stops it. The loop reorders `Replace` steps for pending, unheld receipts within their
//!   original slots by `replace_call` rank: the step of the shard whose `Replace` step least recently spent a
//!   call runs first, one that spent none before any other. The call is a create, a settling read or the
//!   replacement's attach request. The loop keeps its time by shard while the shard's receipt is pending,
//!   through every attempt and phase of the receipt and while the directory omits the shard, so a replacement
//!   that returns to the view takes its turn by the loop's last call for it. The plan lists the `Replace` steps
//!   together behind every other step of the view's shards. In a call whose plan holds a ranked `Replace` step
//!   that keeps a call, the `Attach` and `Detach` steps leave one call of the tick to the `Replace` steps: each
//!   of them runs, reads its listing, and waits `Budget` where it would send its request with one call left. A
//!   ranked step keeps a call where the survey reads it able to send one: an issued receipt whose layout meets the
//!   floor, over a loss the survey admits or of a layout the provider refuses, which its settling read needs; an
//!   open receipt whose layout `plan::unissuable` admits over a loss the survey admits; and a created receipt over
//!   such a loss whose volume lists
//!   available outside the loop's rejected volumes, whose volume record reads unused for the host of its attach
//!   event, whose host the view admits, whose shard record names no spare, and whose listing row is unread or
//!   omits that host's instance (`Mismatch::Missing`). Every other ranked step keeps no call: one whose effect on
//!   the tick is the hold's write, the spare naming, the retirement of a volume whose row shows another
//!   attachment, or an alarm that needs no budget, and one whose receipt names another generation than the one
//!   after the shard record's. A step keeps its call on a tick whether or not it sends one, as behind a settle time. A
//!   validated configuration so leaves the `Attach` and `Detach` steps
//!   `calls_per_tick - 1` calls, at least `enroll_inflight_max`. The bound: each call moves its `Replace` step
//!   behind the other ranked steps, so a ranked step outside the yielding ones that is due a call sends it within
//!   `m` ticks on which it finds the write that a create or a settling read spends with its call, where `m`
//!   counts the ranked steps that take a call in that span, itself and each step that enters the rotation
//!   included. Outcomes keep plan order.
//!   An attach whose entry the survey's record refuses with an alarm ahead of any request (`Unrequestable`)
//!   runs in a fourth band, behind every other `Attach` and `Detach` step: it sends nothing, and a repeat
//!   detach of its shard runs ahead of its alarm. The loop prunes the detach request times at each survey that
//!   holds a zone view (`ZoneLoop::turns`), actuated or not, so a detach that a survey planned away returns as
//!   never requested. A created receipt's `Replace` step requests its attach where the survey's row and the
//!   step's own listing both read the attaching instance missing. Where the row shows the instance and the
//!   step's listing omits it, the step waits `Moved` with no request, and the next survey keeps the call. The
//!   `m`-tick bound counts the ticks on which the row and the step's listing agree. The bounds for an attach
//!   and for a detach count a stop only from a step that precedes the waiting step in plan order
//!   (ACKNOWLEDGED-ONLY): a step the rotation runs behind a later-planned step of its shard runs whatever that
//!   step returned, as a fresh need's retry does behind an `End` of its shard that fails, and a step it runs
//!   ahead of an earlier-planned step leaves that step its run, as a detach that returns unknown does for an
//!   `End` of its shard.
//! - ACKNOWLEDGED-ONLY: a step advances only on the witness its `Reconciler` step returned in this call or on a read
//!   in this call that shows the effect made. After an unknown outcome or a record that moved, the steps of the
//!   shard that follow that step in both plan order and execution order wait for the next tick's survey. A step
//!   that CALL-ROTATION or WRITE-YIELD runs behind a step that follows it in plan order acts on its own reads
//!   from the same call. The next tick's survey rereads the records and listings
//!   first. A `Replace` step's outcome holds none of them back: the plan orders every other step of the shard
//!   ahead of it, and each of those makes its own reads of the records it writes.
//! - STANDBY-WRITE-ORDER: `record_standby` follows a census read, made in the same step, that lists the slot for the
//!   host at the step's target, and a complete survey listing of the volume that omits the host's instance. The
//!   attach request follows, in the same step, a shard record read at the step's target and active volume, a census
//!   read that lists the slot for the host at that target, a volume record read that shows the host's live entry
//!   unenrolled and bound to its directory instance and passes `reconcile::bindings_hold`, and a volume listing that
//!   omits the instance. The volume record
//!   supplies the same evidence as the `StandbyRecorded` witness of `Reconciler::record_standby`, so a restarted
//!   loop requests from the stored record. `designate` follows a census read that lists the slot at the step's
//!   target; `Reconciler::designate` rereads the census after the shard record and requires the host's enrolled
//!   pair. Each check holds for the records at its read; a write that commits later is the next tick's to read.
//!   When an enrolled host passes the binding check, the attach step returns `(Verdict::Advance, None)` and `designate`
//!   names the host standby. An enrolled slot host whose shard record names another host standby is the exception
//!   (`displaces` in `ZoneLoop::attach`): the step applies the LISTED-STANDBY checks to the slot host's enrolled entry
//!   and sends its request on a volume listing that omits the host's instance. The binding check compares
//!   the host's live entry with its directory instance, and an
//!   entry with a matching instance or `None` passes.
//!   The record step waits `Reason::RowUnlisted` where `record_standby` returns `ReconcileError::RowUnlisted`. That
//!   refusal precedes every store write of the step, so the step returns its write to the tick's budget.
//!   `Step::End` returns one write to the tick's budget for `Wait(Unlisted)` and `Alarm(Binding)`.
//!   When the replacement receipt records the shard's named spare as created at the generation after the shard
//!   record's, the attach step waits `Moved` ahead of its census read (SPARE-CLOSES-ATTACH in
//!   `failover::reconcile`).
//! - LISTED-STANDBY: the attach step sends its request for an enrolled entry when the shard record it read names
//!   the entry's host standby and the volume listing it read omits that host's instance. The step applies every
//!   other check of STANDBY-WRITE-ORDER to that entry. The census slot is optional for this request, because the
//!   shard record names the host. `Zone::omitted` in `zone_loop::plan` plans the step. The request restores the
//!   attachment recorded in the volume record. The step sends the same request for the enrolled entry of a slot host
//!   whose shard record names another host standby.
//! - REQUEST-RETURNED: the loop reads a request as returned at the first survey after the call that sent it. The
//!   attach and detach calls are synchronous and a survey follows the previous `actuate` on the same loop, so a
//!   survey time that the caller reads at the survey's entry is at or after the request's return or deadline,
//!   however long the call ran. `ZoneLoop::returned` stamps it, never before the request's own `now_us`. A
//!   request with no stamp is still settling.
//! - RECORD-SETTLED: `record` writes no attach entry for an instance on a volume while the survey's time is less than
//!   `detach_settle_us` after the return (REQUEST-RETURNED) of this loop's last detach request for that volume and
//!   instance, whatever the reply, and `attach` sends no request for an entry recorded meanwhile, as by a write
//!   whose outcome was unknown, so an attach request follows the return of that detach by the settle time.
//! - ATTACH-SETTLE: the loop spaces requests for one entry by at least `attach_settle_us` between the `now_us`
//!   values of the calls that made them, doubles the wait after each refusal up to `attach_stuck_us`, and requests
//!   only while the volume's listing omits the instance.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::attachments::{ControlPlane, InstanceId, Mismatch, Unlisted, check};
use crate::failover::loss::{Decision, Health, Phase, Provider, Receipt, Request, settles_by_read};
use crate::failover::reconcile::{
    Binding, Readiness, ReconcileError, StandbyGate, SurveyedReceipt, belongs, bindings_hold,
    contradicted_rows, foreign, misstated, nameable, reservable,
};
use crate::failover::records::{
    EventKind, Host, MIN_ERA, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::report::HostReport;
use crate::failover::report::status::{Alarmed, AttachOutcome, Reclaim as Reclaimed};
use crate::failover::retire::Target;
use crate::failover::standbys::{
    Attach, Entry, Need, Population, Refusal as PopulationRefusal, Slot,
};
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::disks::NoDisk;
use crate::failover::zone_loop::evidence::{HostEvidence, VolumeMemory};
use crate::failover::zone_loop::observe::{
    Exit, Observation, ShardRecords, ShardView, ZoneView, active_in, debtor,
};
use crate::failover::zone_loop::plan::{
    Plan, Step, Survey, attacher, closed_by_takeover, created, displaced, drained, evidenced,
    flips, listed_layout, lost_alone, next_generation, outgrown, peers, pending, refuses, relists,
    stated, unfenced_exit, unissuable, unstarted,
};
use crate::failover::zone_loop::reclaim::{
    Fresh, Marks, NO_ENTRY, Sent, relisted_steps, seen, serves,
};
use crate::failover::zone_loop::replace::{self, Owed, Rejected, Replaced};
use crate::failover::zone_loop::silent::UNHEALTHY_REPORTS;
use crate::failover::zone_loop::sources::{
    AttachRefusal, AttachReply, Attacher, Elapsed, RequestSink,
};
use crate::failover::zone_loop::status::ShardState;
use crate::failover::zone_loop::succession::{Drive, Picks, drive};
use crate::net::ownership::Shard;
use crate::storage::store::{Key, Refusal, Store, StoreError, WatermarkLog};

/// The TICK-ORDER refusal [`ZoneLoop::actuate`] returns before any effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discard {
    /// TICK-ORDER requires the survey to carry the identity of the loop's latest survey.
    /// A later survey, reopening the deploy phase, successfully rebuilding its gate, or calling `observe` outside
    /// a survey revoked the survey identity, or another loop issued the survey. Or its tick number or its reading
    /// of the moves differs from the loop's.
    Superseded,
    /// The loop already actuated this survey.
    Repeated,
    /// `now_us` precedes the survey's time.
    Rewound,
    /// `now_us` is `tick_us` or more past the survey's time.
    Overrun,
    /// The clock returned no reading on entry.
    Unread,
}

/// LATE-RUN: `run` counts late ticks since the last reset.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct LateRun {
    run: u32,
    tick: u64,
    refused: bool,
}

impl LateRun {
    pub(super) fn run(self) -> u32 {
        self.run
    }

    pub(super) fn surveyed(&mut self, tick: u64, spent_us: Option<u64>, tick_us: u64) {
        let refused = std::mem::take(&mut self.refused);
        match spent_us.is_some_and(|spent_us| spent_us >= tick_us) {
            true => self.count(tick),
            false if refused => {}
            false => self.run = 0,
        }
    }

    fn refused(&mut self, tick: u64) {
        self.count(tick);
        self.refused = true;
    }

    fn admitted(&mut self) {
        (self.run, self.refused) = (0, false);
    }

    fn count(&mut self, tick: u64) {
        if self.tick != tick {
            (self.run, self.tick) = (self.run.saturating_add(1), tick);
        }
    }
}

/// The condition a step's `Wait` or `Alarm` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The step's write or attach request returned an unknown outcome, or `ZoneLoop::designate` found the shard's
    /// active volume in `doubts`.
    Unknown,
    /// The records moved off the step's reads: a lost version condition, another target or active volume, or a
    /// census, shard record or volume record that refuses the step. After a step stops its shard, the loop skips
    /// the shard's steps that follow it in plan order for the rest of the tick and assigns each `Wait(Moved)`. A
    /// `Replace` step also waits `Moved` where the survey's row showed its replacement attached to the attaching
    /// host's instance and the step's own listing omits that instance. A `Replace` step whose replacement's attach
    /// event names a host other than the step's waits `Moved` too.
    Moved,
    /// A store read failed, or a store write ended before its first request byte (`Refusal::Unsent`) and left its
    /// record unchanged.
    Store,
    /// A readiness result of `Unfenced`, `Unjudged`, or `Refused` yields `OwnerNotReady`.
    /// `record_standby` returned `Conflict`. Possible causes include an unfenced generation and a volume at its attach
    /// limit. A `Conflict` from the shard write-back after its write leaves the attach entry recorded.
    OwnerNotReady,
    /// `record_standby` propagates `RowUnlisted` from `standby_successor` before writing.
    RowUnlisted,
    RowMismatch,
    /// [`Population::admit`] refused the reservation.
    Population(PopulationRefusal),
    /// The survey holds no accepted report of the host, no directory entry of it, or no records of the shard.
    Unreported,
    /// The volume's attachment listing failed or contains an invalid instance identifier.
    Unlisted,
    /// A timer of the step is running: the entry's last attach request is younger than its wait,
    /// the entry's last detach request is younger than `detach_settle_us`, the release holds fewer
    /// than two listings `detach_settle_us` apart that follow the last request's return by `detach_settle_us`, a
    /// new attach entry or its attach request waits for a detach request of its volume and instance to settle
    /// (RECORD-SETTLED), or this loop's last create of the shard's replacement is younger than its wait.
    Settling,
    /// The control plane refused the attach request.
    AttachRefused(AttachRefusal),
    /// The host's live entry binds no instance or an instance other than the directory entry's, the volume record
    /// the attach step reads fails `reconcile::bindings_hold`, or the survey's listing
    /// shows the host's instance while the volume record holds no live entry of the host. For an `End`: the
    /// host's live entry binds no instance and the end has none to bind to it, because the directory lists no
    /// entry for the host or an attach or ended entry of the record binds the instance it lists (END-BINDS). The
    /// plan refuses such an end and holds no step for it (`Plan::refused`).
    /// BIND-LISTED: `ZoneLoop::end` returns `Alarm(Binding)` where `Reconciler::end_attach_bound` returns
    /// `ReconcileError::RowUnlisted`.
    Binding,
    /// The host's accepted report names a binary era below [`MIN_ERA`].
    Era,
    /// The tick's write or call budget is spent, or an `Attach` or `Detach` step would send its request with only
    /// the call left that CALL-ROTATION keeps for the `Replace` steps.
    Budget,
    /// CALL-IN-TICK: The step returns `Overrun` before sending its provider request if the clock reads `ends_us`
    /// or later or returns no reading.
    Overrun,
    /// A store error withdrew the reconciler's client.
    Withdrawn,
    /// Any other refusal of a `Reconciler` step.
    Step(ReconcileError),
    /// The tick's evidence leaves the loss of the shard's active volume unconfirmed: the volume reads other than
    /// lost, or its shard's view has not been complete for `max(loss_ticks, LOSS_TICKS_MIN)` consecutive ticks.
    Unconfirmed,
    /// The shard's replacement receipt is held until the operator's release.
    Held,
    /// The replacement volume reads other than available in the tick's volume listing, or the survey's listing
    /// holds no row of it.
    Unhealthy,
    /// The plan found no host to attach the replacement volume.
    NoCandidate,
    /// The replacement volume's attachment listing shows another instance or a second attachment of its attaching
    /// host's instance, or, for a replacement the shard record names spare, no attachment of that instance; or the
    /// replacement's record reads retired, as after an earlier rejection.
    /// `Foreign` also applies when a loss flip's displaced volume lists an instance outside the set bound by its record,
    /// and when, at the fenced owner's `End` or release step, the active volume lists an instance that no attach or
    /// ended entry of the active volume's record binds.
    Foreign,
    /// The receipt's attempt is above `create_attempts_max`.
    Attempts,
    /// The loop keeps `replace::OWED_MAX` abandons owed, none of them this shard's, and the step's retirement
    /// would add one (ABANDON-OWED in `zone_loop::replace`).
    Owed,
    /// The shard record the survey read names a spare whose volume or host differs from the volume the replacement
    /// receipt records as created and the step's attaching host, the one that volume's attach event names or else
    /// the plan's choice.
    Spare,
    /// The replacement's attaching host reads other than live, or the directory lists it retired, or draining while
    /// it does not own the shard, or the host stands under a move outside the deploy gate at the replacement's flip.
    Attacher,
    /// The fence reached its deadline, `ZoneBounds::fence_us` (`FENCE_PERIODS × detach_settle_us`) after its start,
    /// or `ZoneLoop::stage_past` returned true (FENCE-STAGE in `zone_loop::replace`).
    /// For `Step::Detach` when `relisted(view, shard, host)` is true, `ZoneLoop::actuate` preserves
    /// `Verdict::Alarm(_)` and maps `Verdict::Advance` and `Verdict::Wait(_)` to `Verdict::Alarm(Reason::Fence)`.
    Fence,
    EntryCap,
    NoDisk(NoDisk),
}

/// A step's verdict. `Wait(Unknown)`, `Wait(Moved)` and every `Alarm` of a step other than a `Replace` stop the
/// steps of the shard that follow it in plan order and run later in this tick. An `Alarm(Fence)` of an `End`, a
/// `Detach` or a `ReleaseAttach` stops the later such steps of its own host alone. The verdict of a line the plan
/// refused (`Plan::refused`) is no step's and stops none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The step produced or observed its effect. The next survey plans the next phase.
    Advance,
    /// The step waits for a record change or timer expiry.
    Wait(Reason),
    /// The step reports a condition for the operator.
    Alarm(Reason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub step: Step,
    pub verdict: Verdict,
    /// The control plane's reply when the step sent an attach request.
    pub reply: Option<AttachReply>,
    /// What the step did to an attach entry on the reclaim path, when it did or learned something there.
    pub reclaim: Option<Reclaim>,
    /// The effect a [`Step::Replace`] made or observed.
    pub replaced: Option<Replaced>,
}

/// The reclaim result an [`Outcome`] reports for an `End`, `Detach`, `ReleaseAttach` or `RecordAttach` step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reclaim {
    /// `Reconciler::end_attach_bound` recorded the host's live entry ended, or found it ended.
    Ended,
    /// `Reconciler::end_attach_bound` returned an ended entry of a host its reread names owner or standby. The step
    /// waits `Moved` and the tick's loss evidence leaves the host out.
    EndedNamed,
    /// `Reconciler::end_attach_bound` refused the end and the shard record names the host owner.
    RefusedOwner,
    /// `Reconciler::end_attach_bound` refused the end and the shard record names the host standby.
    RefusedStandby,
    /// The step sent a detach request and the control plane accepted it or reported the instance already detached.
    DetachRequested,
    /// The step sent a detach request whose outcome is unknown.
    DetachUnknown,
    /// `Reconciler::release_attach` recorded the ended entry gone.
    Gone,
    /// The step's write succeeded on a volume record the survey read with `MAX_EVENTS` entries.
    Removed,
}

/// `first_us` and `last_us` record the `Budget::behind` readings after the entry's first and latest attach or
/// detach calls return.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Requested {
    shard: Shard,
    first_us: u64,
    pub(super) last_us: u64,
    /// CALL-ROTATION ranks the entry by the `now_us` of the call that sent its last request.
    turn_us: u64,
    pub(super) returned_us: Option<u64>,
    pub(super) refusals: u32,
    undated: bool,
}

impl Requested {
    fn date(&mut self, now_us: u64) {
        if std::mem::take(&mut self.undated) {
            let first = self.first_us == self.last_us;
            self.last_us = self.last_us.max(now_us);
            if first {
                self.first_us = self.last_us;
            }
        }
    }

    pub(super) fn wait_us(&self, settle_us: u64, stuck_us: u64) -> u64 {
        backoff_us(settle_us, stuck_us, self.refusals)
    }
}

/// The wait after `refusals` refused requests: `settle_us` doubled once per refusal, at most `stuck_us`.
pub(super) fn backoff_us(settle_us: u64, stuck_us: u64, refusals: u32) -> u64 {
    let factor = 1u64.checked_shl(refusals).unwrap_or(u64::MAX);
    settle_us.saturating_mul(factor).min(stuck_us)
}

pub(super) fn verdict_of(error: ReconcileError) -> Verdict {
    match error {
        ReconcileError::Store(StoreError::Unknown) => Verdict::Wait(Reason::Unknown),
        ReconcileError::Store(StoreError::Refused(Refusal::Condition) | StoreError::Stale(_))
        | ReconcileError::Stale
        | ReconcileError::Conflict => Verdict::Wait(Reason::Moved),
        ReconcileError::Store(
            StoreError::Unavailable | StoreError::Absent | StoreError::Refused(Refusal::Unsent),
        ) => Verdict::Wait(Reason::Store),
        ReconcileError::Store(
            StoreError::Regression(_)
            | StoreError::Withdrawn
            | StoreError::Namespace
            | StoreError::Log,
        ) => Verdict::Alarm(Reason::Withdrawn),
        ReconcileError::Population(refusal) => Verdict::Wait(Reason::Population(refusal)),
        ReconcileError::Held => Verdict::Wait(Reason::Held),
        ReconcileError::RowUnlisted => Verdict::Wait(Reason::RowUnlisted),
        ReconcileError::RowMismatch => Verdict::Wait(Reason::RowMismatch),
        other => Verdict::Alarm(Reason::Step(other)),
    }
}

pub(super) fn records(view: &ZoneView, shard: Shard) -> Option<&ShardRecords> {
    let found = view.shards.iter().find(|held| held.shard == shard)?;
    found.records.as_ref().ok()?.as_ref()
}

/// Whether `shard`'s pending, unheld receipt records a created volume whose row of `view`'s listing refuses the
/// receipt's layout (LAYOUT-LISTED). Its replace step runs on a tick whose budgets are spent, so its alarm
/// stands on every tick; each write of that step checks the write budget itself.
fn refused_listing(view: &ZoneView, shard: Shard) -> bool {
    let receipt = records(view, shard).and_then(flips);
    let receipt = receipt.filter(|receipt| !receipt.held);
    receipt.is_some_and(|receipt| matches!(listed_layout(receipt, view), Some(Err(_))))
}

/// Whether `shard`'s pending, unheld receipt records a created volume whose survey row shows a mismatch that
/// retires (VERIFY-BEFORE-NAMING in `zone_loop::replace`). Its replace step runs on a tick whose budgets are
/// spent; the retirement's write checks the write budget itself.
fn retiring_row(view: &ZoneView, shard: Shard) -> bool {
    let unheld = |held: &&ShardRecords| pending(held).is_some_and(|receipt| !receipt.held);
    let held = records(view, shard).filter(unheld);
    held.is_some_and(|held| retiring(view, held).is_some())
}

pub(super) fn retiring(view: &ZoneView, held: &ShardRecords) -> Option<(VolumeId, Mismatch)> {
    let made = flips(held)?.phase.volume()?;
    debtor(created(held, made)?)?;
    let mismatch = row_check(view, held, made)?.err()?;
    mismatch.retires().then_some((made, mismatch))
}

/// Write-yield tracking uses the key to match a planned step to a charged attempt from an earlier tick.
fn tried_key(step: Step) -> Step {
    match step {
        Step::Replace { shard, target, .. } => Step::Replace {
            shard,
            target,
            host: None,
        },
        step => step,
    }
}

pub(super) fn lane(step: &Step) -> Option<(Shard, Host)> {
    match *step {
        Step::End { shard, host, .. }
        | Step::Detach { shard, host }
        | Step::ReleaseAttach { shard, host } => Some((shard, host)),
        _ => None,
    }
}

fn relisted(view: &ZoneView, shard: Shard, host: Host) -> bool {
    records(view, shard).is_some_and(|held| held.active.deposed(host).is_some())
}

fn closes(ran: &Step, awaited: &Step) -> bool {
    let same = matches!(
        (ran, awaited),
        (Step::End { .. }, Step::End { .. })
            | (Step::ReleaseAttach { .. }, Step::ReleaseAttach { .. })
    );
    same && lane(ran) == lane(awaited)
}

/// The volume and instance a `Detach` step of `shard` for `host` requests the detach of, as `view` read them.
fn detaching(view: &ZoneView, shard: Shard, host: Host) -> Option<(VolumeId, InstanceId)> {
    let active = &records(view, shard)?.active;
    Some((active.volume, active.latest_entry(host)?.1.instance?))
}

/// A `true` result means `view` leaves a possible `Detach` of `shard` from `volume` unresolved.
fn unread(view: &ZoneView, shard: Shard, volume: VolumeId) -> bool {
    let Some(held) = view.shards.iter().find(|held| held.shard == shard) else {
        return false;
    };
    match held.records.as_ref().ok().and_then(Option::as_ref) {
        Some(records) => records.record.active == volume && view.listing(volume).is_none(),
        None => true,
    }
}

/// `unsurveyed` treats `Ok(None)` for a listed shard's records as an incomplete survey.
fn unsurveyed(view: &ZoneView, shard: Shard) -> bool {
    let Some(held) = view.shards.iter().find(|held| held.shard == shard) else {
        return false;
    };
    let records = held.records.as_ref().ok().and_then(Option::as_ref);
    records.is_none() || view.volumes.is_err()
}

fn report(view: &ZoneView, host: Host) -> Option<&HostReport> {
    let found = view.hosts.iter().find(|held| held.entry.host == host)?;
    found.report.as_deref()
}

pub(super) fn lost(view: &ZoneView, host: Host) -> bool {
    let found = view.hosts.iter().find(|held| held.entry.host == host);
    found.is_some_and(|held| held.verdict == HostEvidence::Lost)
}

fn unhealthy(view: &ZoneView, host: Host) -> bool {
    let found = view.hosts.iter().find(|held| held.entry.host == host);
    found.is_some_and(|held| held.unhealthy >= UNHEALTHY_REPORTS)
}

pub(super) fn listing(view: &ZoneView, volume: VolumeId) -> Option<&[String]> {
    view.listing(volume)
}

/// The attach and detach request times of each entry, keyed by its volume and its entry sequence number.
pub(crate) type Requests = BTreeMap<(VolumeId, u32), Requested>;

/// The entry's shard and the time of the survey that started a clock of [`ZoneLoop::stuck`] for it, keyed by its
/// volume and its entry sequence number.
pub(crate) type Sightings = BTreeMap<(VolumeId, u32), (Shard, u64)>;

/// The sightings of [`ZoneLoop::stuck`]: the entry's shard, the time of the survey that started the sighting and
/// whether the last survey that read the shard left it unjudged, which is where it found the entry waiting for its
/// first attach request under a listing of its volume that cannot tell. Keyed as [`Sightings`].
pub(crate) type Sighted = BTreeMap<(VolumeId, u32), (Shard, u64, bool)>;

/// Why the attach step sends no attach request for a host's entry, read from the volume record alone. The attach
/// step refuses by it ([`Unrequestable::verdict`]), and [`ZoneLoop::stuck`] reads an entry with any of them as
/// one that does not wait for its first attach request, so the two cannot differ on a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unrequestable {
    /// The record accepts no census reservation of the shard: `reconcile::reservable` refuses it, or it names
    /// another shard (`reconcile::nameable`), as `Reconciler::reserve` refuses it.
    Unreservable,
    /// The record holds no live entry of the host.
    Unattached,
    /// The host's live entry binds another instance than the directory lists for the host.
    Rebound,
    /// The host's live entry holds an enrolled pair: the attach landed, and the step advances with no request.
    Enrolled,
    /// The host's live entry binds no instance.
    Unbound,
    /// The record fails `reconcile::bindings_hold`: another live entry binds no instance, or two attach or ended
    /// entries bind one instance.
    Bindings,
}

impl Unrequestable {
    /// The attach step's verdict for the refusal.
    pub(super) fn verdict(self) -> Verdict {
        match self {
            Self::Unreservable | Self::Unattached => Verdict::Wait(Reason::Moved),
            Self::Rebound | Self::Unbound | Self::Bindings => Verdict::Alarm(Reason::Binding),
            Self::Enrolled => Verdict::Advance,
        }
    }
}

/// The attach step's preconditions for a request, as far as the volume record `held` decides them: the record
/// accepts census reservations of `shard`, the shard the step acts for, so it names no other shard
/// (HOLD-UNDER-NAMED-SHARD in `failover::flip`), `host` holds a live, unenrolled entry bound to `instance`, the
/// instance the directory lists for the host, and BIND-AT-ATTACH holds of the whole record. When `named` is true,
/// an enrolled entry passes: the shard record names `host` standby (LISTED-STANDBY), or `host` holds the census slot
/// while the record names another host standby (`displaces` in `ZoneLoop::attach`). Returns the entry's
/// sequence number, or the first refusal in the order of [`Unrequestable`].
pub(super) fn requestable(
    held: &VolumeRecord,
    shard: Shard,
    host: Host,
    instance: InstanceId,
    named: bool,
) -> Result<u32, Unrequestable> {
    if !reservable(held) || nameable(held, shard).is_err() {
        return Err(Unrequestable::Unreservable);
    }
    let seq = held.live(host).ok_or(Unrequestable::Unattached)?;
    let bound = held.event(seq).and_then(|event| event.instance);
    if bound.is_some_and(|bound| bound != instance) {
        return Err(Unrequestable::Rebound);
    }
    if held.enrolled(host).is_some() && !named {
        return Err(Unrequestable::Enrolled);
    }
    if bound.is_none() {
        return Err(Unrequestable::Unbound);
    }
    if !bindings_hold(held) {
        return Err(Unrequestable::Bindings);
    }
    Ok(seq)
}

/// What a survey's volume listing says of one entry's instance. A row shows the instance where any listing row of
/// the volume holds it, which is what starts the entry's clocks. The listing read whole, [`ZoneView::listing`], is
/// what the plan acts on: it answers only where the volume has a row, its rows agree and every identifier parses.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Listed {
    /// A row shows the instance and the listing read whole answers.
    Shown,
    /// A row shows the instance and the listing read whole cannot tell.
    ShownUnread,
    /// The listing read whole answers and omits the instance.
    Omitted,
    /// No row shows the instance, and the listing read whole cannot tell or the entry names no instance to ask
    /// about.
    Unknown,
}

impl Listed {
    /// Whether a row of the volume shows the instance.
    fn shown(self) -> bool {
        matches!(self, Self::Shown | Self::ShownUnread)
    }
}

/// What one survey found of a live, unenrolled entry of `shard`: whether it starts the entry's sighting (`starts`:
/// a row shows the entry's instance, or the entry does not wait),
/// finds the entry waiting for its first attach request (`waits`: the attach open, the shard's census slot on the
/// entry's host at the record's target, and a record that passes [`requestable`] for the instance the directory
/// lists for that host, the one the plan requests), what the volume's listing says of the entry's instance
/// (`listed`), and whether it finds the entry's host displacing a live named standby (`displacing`). The
/// listing's answer is one field so the value stays eight bytes wide: the survey's map holds eleven to a leaf.
struct Found {
    shard: Shard,
    starts: bool,
    waits: bool,
    listed: Listed,
    displacing: bool,
}

impl Found {
    /// Whether the survey leaves the entry's sighting unjudged: the entry waits for its first attach request and
    /// the listing read whole cannot tell whether its instance is attached, whatever a single row shows.
    fn unjudged(&self) -> bool {
        self.waits && matches!(self.listed, Listed::ShownUnread | Listed::Unknown)
    }
}

/// WRITE-YIELD: the planned write steps that were charged a write in an earlier call and did not advance, each with
/// the tick number of the last such call and, for a `Replace` step, the [`Stage`] that call's survey read.
pub(crate) type Tried = Vec<(Step, u64, Option<Stage>)>;

/// What a survey read of a shard's `Replace` step: `None` for a shard with no pending receipt.
pub(crate) type Stage = Option<Staged>;

/// The readings of one survey that [`Staged::stands`] compares across surveys. `receipt` holds the pending
/// receipt's request, attempt and phase and three flags: the receipt's `held`, its `released`, and whether the
/// shard record names the receipt's created volume spare. `recorded` holds that volume's state and event count.
/// `hold` holds whether the survey's records make the correlated hold due ([`hold_due`]), which decides whether
/// the step's effect is the hold's write. `kept` holds whether the loop keeps a rejection of the created volume or
/// an owed abandon that satisfies `replace::Owing::stands`. A due hold and a kept entry each determine the step's
/// write ahead of every read of the created volume's row, and the stage then reads `landed` and `health` as
/// `None`. `landed` holds the attachment reading for the created volume ([`landed`]); the mark of a call whose
/// step ran the spare naming holds `Some(true)`, the reading of the listing that step read. `health` holds the
/// health the loop's listing memory gives the created volume on the survey's tick, which decides whether the
/// step's effect is the volume's retirement; `None` is unread. While `health` is `Some(Health::Lost)` the stage
/// reads `landed` as `None`: the step's effect is the volume's abandon whatever the listing row shows. While
/// `recorded` holds a state at or past `VolumeState::Retired` the stage reads `landed` as `None`: the step's
/// read of that record ends in the settling shard write of a spare the shard record names or in
/// `Reason::Foreign`, ahead of every attachment read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Staged {
    receipt: (Request, u32, Phase, [bool; 3]),
    recorded: Option<(VolumeState, usize)>,
    hold: bool,
    kept: bool,
    witnessed: bool,
    landed: Option<bool>,
    health: Option<Health>,
}

impl Staged {
    /// Whether `read`, a later survey's value, is this stage: `receipt`, `recorded`, `hold` and `kept` are equal, the
    /// two `landed` values are equal or one of them is `None`, and so are the two `health` values.
    /// When both stages have `hold` set, `stands` compares the receipt's request alone.
    fn stands(&self, read: &Self) -> bool {
        if self.hold && read.hold {
            return self.receipt.0 == read.receipt.0;
        }
        let records = (self.receipt, self.recorded, self.hold, self.kept)
            == (read.receipt, read.recorded, read.hold, read.kept);
        let records = records && self.witnessed == read.witnessed;
        let landed = self.landed.is_none() || read.landed.is_none() || self.landed == read.landed;
        let health = self.health.is_none() || read.health.is_none() || self.health == read.health;
        records && landed && health
    }
}

/// `landed` checks the first listing row matching `made` against the instance that `view.directory` names for
/// the host of the volume's first event (`attachments::check`). `None` is unread: the listing failed or holds
/// no row matching `made`, `created(held, made)` returns `None`, the matching record has no events, or
/// `view.directory.host(host)` returns `None`.
fn landed(view: &ZoneView, held: &ShardRecords, made: VolumeId) -> Option<bool> {
    row_check(view, held, made).map(|checked| checked.is_ok())
}

/// `None` means the attachment status is unknown; `Some(Err(Mismatch::Missing))` means the listing row omits the
/// expected instance.
pub(super) fn row_check(
    view: &ZoneView,
    held: &ShardRecords,
    made: VolumeId,
) -> Option<Result<(), Mismatch>> {
    let host = created(held, made)?.events.first()?.host;
    let entry = view.directory.host(host)?;
    if misstated(&stated(&view.hosts), host, entry.instance) {
        return None;
    }
    let rows = view.volumes.as_ref().ok()?;
    let row = rows.iter().find(|row| row.volume == made)?;
    Some(check(&row.attachments, &entry.instance, []))
}

/// The stage `view` reads of `shard`'s replacement on tick `tick`, whose listing `volumes` holds.
fn stage(
    view: &ZoneView,
    shard: Shard,
    (volumes, tick, rejected, owed): (&VolumeMemory, u64, &Rejected, &Owed),
    hold: bool,
) -> Stage {
    let held = records(view, shard)?;
    let receipt = pending(held)?;
    let made = receipt.phase.volume();
    let volume = made.and_then(|made| created(held, made));
    let named = (held.record.spare).is_some_and(|(spare, _)| Some(spare) == made);
    let owing = owed.get(&shard).is_some_and(|owing| owing.stands(held));
    let kept = owing || made.is_some_and(|made| rejected.contains_key(&made));
    let witnessed = owing && (owed.get(&shard)).is_some_and(|owing| owing.retired.is_some());
    let flags = [receipt.held, receipt.released, named && !witnessed];
    let listed = made.filter(|_| !kept && !hold);
    let health = listed.and_then(|made| volumes.health(made, tick));
    let settled = volume.is_some_and(|volume| volume.state >= VolumeState::Retired);
    let rowed = listed.filter(|_| health != Some(Health::Lost) && !settled);
    Some(Staged {
        receipt: (receipt.request, receipt.attempt, receipt.phase, flags),
        recorded: (volume.filter(|_| !witnessed)).map(|volume| (volume.state, volume.events.len())),
        hold,
        kept,
        witnessed,
        landed: rowed.and_then(|made| landed(view, held, made)),
        health,
    })
}

/// Whether `survey`'s plan reads `shard` as enrolling for a fresh need.
fn fresh(survey: &Survey, shard: Shard) -> bool {
    let plan = survey.plan().shards.iter().find(|plan| plan.shard == shard);
    plan.is_some_and(|plan| {
        matches!(
            plan.state,
            ShardState::Enrolling {
                need: Need::Fresh,
                ..
            }
        )
    })
}

/// Whether `step` is charged against `writes_per_tick`.
fn writes(step: &Step) -> bool {
    !matches!(step, Step::Attach { .. } | Step::Detach { .. })
}

fn due(view: &ZoneView, (shard, volume): (Shard, VolumeId)) -> bool {
    let listed = view.shards.iter().any(|held| held.shard == shard);
    match records(view, shard) {
        Some(held) => held.record.active != volume && held.record.storable(),
        None => !listed,
    }
}

#[derive(Debug, Clone, Copy)]
enum Turn {
    Step(usize),
    Retire(Shard, VolumeId),
}

#[derive(Debug, Default)]
pub(crate) struct Early {
    waiting: Vec<Shard>,
    given: bool,
}

impl Early {
    fn owe(&mut self, shard: Shard) {
        if !self.waiting.contains(&shard) {
            self.waiting.push(shard);
        }
    }

    fn take(&mut self, view: &ZoneView, steps: &[Step], turns: &mut Vec<Turn>) -> Option<Shard> {
        let replaces = |step: &Step, shard: Shard| matches!(*step, Step::Replace { shard: of, .. } if of == shard);
        let planned = |shard: Shard| steps.iter().any(|step| replaces(step, shard));
        (self.waiting).retain(|&shard| planned(shard) || unsurveyed(view, shard));
        if std::mem::take(&mut self.given) {
            return None;
        }
        let runs = |shard: Shard| {
            let found =
                |turn: &Turn| matches!(*turn, Turn::Step(at) if replaces(&steps[at], shard));
            turns.iter().position(found)
        };
        let waiting = self.waiting.iter().enumerate();
        let (slot, at) = waiting
            .clone()
            .find_map(|(slot, &shard)| Some((slot, runs(shard)?)))?;
        let turn = turns.remove(at);
        turns.insert(0, turn);
        self.given = true;
        Some(self.waiting.remove(slot))
    }
}

/// Whether `step` is the release the plan gives a census entry whose shard is outside `view` (DIRECTORY-SCOPE in
/// `zone_loop::plan`). The plan releases a shard of the view only by the shard's read records.
fn outside(view: &ZoneView, step: &Step) -> bool {
    let listed = |shard: Shard| view.shards.iter().any(|held| held.shard == shard);
    matches!(step, Step::Release { shard, .. } if !listed(*shard))
}

/// The tick's remaining store-writing steps and its remaining attach and detach requests.
pub(super) struct Budget<'a> {
    writes: u32,
    calls: u32,
    /// The calls the `Attach` and `Detach` steps leave to the `Replace` steps (CALL-ROTATION).
    kept: u32,
    /// The survey's time plus `tick_us`.
    ends_us: u64,
    read_us: u64,
    clock: &'a mut dyn Elapsed,
    late: bool,
    missed: bool,
}

impl Budget<'_> {
    pub(super) fn spend_write(&mut self) -> bool {
        let left = self.writes > 0;
        self.writes -= u32::from(left);
        left
    }

    pub(super) fn reading(&mut self) -> Option<u64> {
        if self.missed {
            return None;
        }
        let read =
            (self.clock.elapsed_us()).filter(|read| *read >= self.read_us && *read < self.ends_us);
        self.missed = read.is_none();
        self.read_us = read.unwrap_or(self.read_us);
        read
    }

    /// CALL-IN-TICK: returns `Overrun` when the clock reads `ends_us` or later, or returns no reading.
    pub(super) fn in_tick(&mut self) -> Result<u64, Reason> {
        let read = self.clock.elapsed_us();
        let ahead = read.filter(|now_us| *now_us >= self.read_us);
        self.read_us = ahead.unwrap_or(self.read_us);
        match ahead.filter(|now_us| *now_us < self.ends_us) {
            Some(now_us) => Ok(now_us),
            None => {
                self.late = true;
                self.missed = true;
                Err(Reason::Overrun)
            }
        }
    }

    /// `behind` timestamps a request's return: the clock's reading when it is at least `ahead_us`, the reading
    /// that admitted the request's spend, and `ends_us` otherwise.
    pub(super) fn behind(&mut self, ahead_us: u64) -> Sent {
        let read = self.clock.elapsed_us();
        let floor_us = ahead_us.max(self.read_us);
        self.missed |= read.is_none_or(|now_us| now_us < floor_us || now_us >= self.ends_us);
        let behind = read.filter(|now_us| *now_us >= ahead_us);
        self.read_us = behind.unwrap_or(self.read_us);
        Sent {
            at_us: behind.unwrap_or(ahead_us),
            returned_us: None,
            undated: behind.is_none(),
        }
    }

    pub(super) fn next_entry_us(&self, tick_us: u64) -> u64 {
        self.ends_us.saturating_add(tick_us).saturating_sub(1)
    }

    pub(super) fn shared_calls_left(&self) -> bool {
        self.calls > self.kept
    }

    /// Returns `Budget` when no call is left. Otherwise, spends one call after [`Budget::in_tick`] succeeds.
    pub(super) fn spend_call(&mut self) -> Result<u64, Reason> {
        if self.calls == 0 {
            return Err(Reason::Budget);
        }
        let ahead_us = self.in_tick()?;
        self.calls -= 1;
        Ok(ahead_us)
    }

    /// Returns `Budget` once only the kept calls are left. Otherwise, spends one call for the request of an
    /// `Attach` or `Detach` step after [`Budget::in_tick`] succeeds.
    pub(super) fn spend_shared_call(&mut self) -> Result<u64, Reason> {
        if self.calls <= self.kept {
            return Err(Reason::Budget);
        }
        let ahead_us = self.in_tick()?;
        self.calls -= 1;
        Ok(ahead_us)
    }

    /// Returns `Budget` when either allowance is exhausted. Otherwise, spends one write and one call together
    /// after [`Budget::in_tick`] succeeds.
    pub(super) fn spend_write_and_call(&mut self) -> Result<(), Reason> {
        if self.writes == 0 || self.calls == 0 {
            return Err(Reason::Budget);
        }
        self.in_tick()?;
        self.writes -= 1;
        self.calls -= 1;
        Ok(())
    }

    /// Returns one spent call to the tick's budget.
    pub(super) fn return_call(&mut self) {
        self.calls = self.calls.saturating_add(1);
    }

    pub(super) fn return_write(&mut self) {
        self.writes = self.writes.saturating_add(1);
    }

    pub(super) fn writes_left(&self) -> bool {
        self.writes > 0
    }

    pub(super) fn calls_left(&self) -> usize {
        self.calls as usize
    }
}

/// What the steps of one actuation share: the survey's view and time, the view's shards in ascending order, the
/// call's time, the loop's first survey time, the attaches this call ended, per volume, the instance
/// identifiers the listings read by this call's attach and detach steps returned, and the shards whose `Replace`
/// step reached the spare naming in this call, each over a listing it read that shows the replacement attached.
pub(super) struct Tick<'a> {
    pub(super) view: &'a ZoneView,
    /// The view's shards, ascending by shard, which the Reserve step's standby credit looks a shard's record up in,
    /// as the plan's does.
    pub(super) ordered: Vec<&'a ShardView>,
    pub(super) now_us: u64,
    pub(super) surveyed_us: u64,
    pub(super) started_us: u64,
    pub(super) ended: BTreeSet<(Shard, Host)>,
    pub(super) fresh: Fresh,
    pub(super) named: BTreeSet<Shard>,
    pub(super) settling: BTreeSet<Shard>,
    pub(super) fenced: BTreeSet<Shard>,
    pub(super) marks: Marks,
    /// The shards whose named standby the survey read silent (SILENT-STANDBY in `zone_loop::silent`).
    pub(super) silent: &'a BTreeSet<Shard>,
    pub(super) taking: &'a BTreeSet<Shard>,
    pub(super) failed: &'a BTreeSet<(Shard, Host)>,
    pub(super) picks: &'a Picks,
}

impl Tick<'_> {
    /// The loss evidence a reservation or a release of `shard`'s census entry takes for `host`: the host reads
    /// `Lost`, the survey's records of the shard show that it yields the slot (DRAIN-YIELDS, `plan::drained`),
    /// the survey read it as the shard's silent standby (SILENT-STANDBY), it stands at the unhealthy count while the
    /// record names another standby or none, its held report states a refused check of its host-local record for
    /// the shard (`plan::refuses`), or this call ended its attach of the shard's active volume.
    fn lost(&self, record: &ShardRecord, volume: &VolumeRecord, host: Host) -> bool {
        let shard = record.shard;
        let held = records(self.view, shard);
        let named = record.standby == Some(host);
        let yields = !named
            && held.is_some_and(|held| {
                drained(self.view, held, host) || outgrown(self.view, held, host)
            });
        let surveyed = held.is_some_and(|held| held.record.standby == Some(host));
        let silent = named && surveyed && self.silent.contains(&shard);
        let paired = volume.enrolled(host).is_some();
        let stands = held.is_none_or(|held| {
            let surveyed = &held.active;
            surveyed.live(host) == volume.live(host)
                && surveyed.enrolled(host) == volume.enrolled(host)
        });
        // LISTED-STANDBY: beside a live owner, a whole listing of the volume omits the instance of the enrolled
        // named standby.
        let row = self.view.directory.host(host);
        let ids = listing(self.view, volume.volume);
        let shows = |ids: &[String]| {
            row.is_some_and(|row| ids.iter().any(|id| id == row.instance.as_str()))
        };
        let owner = self
            .view
            .hosts
            .iter()
            .find(|held| held.entry.host == record.owner);
        let live = owner.is_some_and(|held| held.verdict == HostEvidence::Live);
        let gone = owner.is_some_and(|held| held.verdict == HostEvidence::Lost);
        let silent = silent && (!gone || (stands && !volume.ended(record.owner)));
        let waits = self.taking.contains(&shard);
        let unlisted = live && !waits && ids.is_some_and(|ids| !shows(ids));
        let slot = !(named && paired) || unlisted;
        let timed = slot && stands && self.failed.contains(&(shard, host));
        let unhealthy = !named && unhealthy(self.view, host);
        let refuses = held.is_some() && refuses(report(self.view, host), record);
        let failed = yields || silent || timed || unhealthy || refuses;
        lost(self.view, host) || failed || self.ended.contains(&(shard, host))
    }
}

impl Plan {
    /// For each reporting-only step, [`ZoneLoop::actuate`] maps `Some(reason)` to `Verdict::Alarm(reason)` and `None`
    /// to the verdict of `ZoneLoop::failed` for [`ReconcileError::Conflict`]. The order is `Plan::refused`,
    /// `Plan::capped`, `Plan::relisted`, `Plan::deferred`, `Plan::mismatched`, then `Plan::parked`, each list in its
    /// own order. An enrollment step in `Plan::refused` carries `None`. A step in two lists yields one pair for each.
    /// `ZoneLoop::actuate` returns one outcome per pair, in iterator order, after the outcomes for `Plan::steps`.
    pub(crate) fn unrun(&self) -> impl Iterator<Item = (Step, Option<Reason>)> + '_ {
        let refused = self.refused.iter().map(|&step| match step {
            Step::End { .. } | Step::Detach { .. } => (step, Some(Reason::Binding)),
            _ => (step, None),
        });
        let capped = (self.capped.iter()).map(|&step| (step, Some(Reason::EntryCap)));
        let relisted = (self.relisted.iter()).map(|&step| (step, Some(Reason::Fence)));
        let mismatched = (self.mismatched.iter()).map(|&step| (step, Some(Reason::RowMismatch)));
        let parked = (self.parked.iter()).map(|&step| (step, Some(Reason::Binding)));
        let deferred = (self.deferred.iter()).map(|&step| (step, Some(Reason::Fence)));
        let lines = refused.chain(capped).chain(relisted).chain(deferred);
        lines.chain(mismatched).chain(parked)
    }
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// Runs `survey`'s plan and returns each step's outcome in plan order,
    /// followed by an `Alarm(Binding)` for each `End` or `Detach` in `Plan::refused`, the verdict of a
    /// [`ReconcileError::Conflict`] for each enrollment step in `Plan::refused`, an `Alarm(EntryCap)` for each `End` in
    /// `Plan::capped`, an `Alarm(Fence)` for each `Detach` in `Plan::relisted`, an `Alarm(RowMismatch)` for each step
    /// in `Plan::mismatched`, an `Alarm(Binding)` for each `RecordAttach` in `Plan::parked`, and an `Alarm(Fence)` for
    /// each host of `Plan::awaited` whose wait reaches the fence's bound (`ZoneLoop::overdue_steps`). An earlier
    /// `Alarm(Fence)` of the call counts as that host's outcome.
    /// `actuate` takes `now_us` from `clock` on entry and checks `clock` again before each call spend.
    ///
    /// # Errors
    ///
    /// A [`Discard`] before any effect when TICK-ORDER refuses the call.
    pub fn actuate(
        &mut self,
        gate: &StandbyGate,
        survey: &Survey,
        mut clock: impl Elapsed,
        effects: &mut (impl Attacher + ControlPlane + Provider + RequestSink),
    ) -> Result<Vec<Outcome>, Discard> {
        let now_us = clock.elapsed_us().ok_or(Discard::Unread)?;
        let admitted = self.admits(survey, now_us);
        match admitted {
            Err(Discard::Overrun) => {
                self.survey.slots.overran();
                self.late.refused(survey.status().tick);
            }
            Ok(_) => self.late.admitted(),
            Err(_) => {}
        }
        let (surveyed_us, started_us) = admitted?;
        self.actuated = survey.status().tick;
        self.page_zero.unfenced.clear();
        self.page_zero.unlisted = !survey.status().complete.volumes;
        self.page_zero.unread = false;
        let surveyed = (self.actuated, surveyed_us);
        let marks = self.settle_marks(gate);
        let Ok(view) = &survey.observation().zone else {
            return Ok(Vec::new());
        };
        self.forget(view, now_us);
        self.barriers.clear();
        let settle_us = self.bounds.config().detach_settle_us;
        let settling = |returned: u64| surveyed_us.saturating_sub(returned) < settle_us;
        (self.detached).retain(|_, sent| sent.returned_us.is_none_or(settling));
        let mut ordered: Vec<&ShardView> = view.shards.iter().collect();
        ordered.sort_by_key(|shard| shard.shard);
        let mut tick = Tick {
            view,
            ordered,
            now_us,
            surveyed_us,
            started_us,
            ended: BTreeSet::new(),
            fresh: BTreeMap::new(),
            named: BTreeSet::new(),
            settling: BTreeSet::new(),
            fenced: BTreeSet::new(),
            marks,
            silent: survey.silent(),
            taking: survey.taking(),
            failed: survey.failed(),
            picks: &survey.plan().picks,
        };
        let config = self.bounds.config();
        let mut budget = Budget {
            writes: config.writes_per_tick,
            calls: config.calls_per_tick,
            kept: 0,
            ends_us: surveyed_us.saturating_add(config.tick_us),
            read_us: now_us,
            clock: &mut clock,
            late: false,
            missed: false,
        };
        // `stopped` holds each shard's lowest plan index among executed steps that returned a stopping verdict,
        // excluding `Step::Replace`.
        let mut stopped: BTreeMap<Shard, usize> = BTreeMap::new();
        let mut unreserved: BTreeSet<Shard> = BTreeSet::new();
        let mut overdue: BTreeMap<(Shard, Host), usize> = BTreeMap::new();
        let mut raced = BTreeSet::new();
        let steps = &survey.plan().steps;
        let admitted = self.keep_refusals(view, &*effects);
        self.keep_rejections(view);
        let mut outcomes: Vec<Option<Outcome>> = vec![None; steps.len()];
        let mut late: Vec<Step> = Vec::new();
        let listed = (&self.volumes, self.ticks, &self.rejected, &self.owed);
        let due: BTreeSet<Shard> = (view.shards.iter())
            .filter(|held| self.latches(view, held.shard))
            .map(|held| held.shard)
            .collect();
        // An incomplete survey preserves every mark in `self.tried` for the affected shard.
        self.tried.retain_mut(|(tried, _, staged)| {
            let shard = tried.shard();
            if unsurveyed(view, shard) {
                return true;
            }
            let hold = due.contains(&shard);
            let read = stage(view, shard, listed, hold);
            let latched = match (&*staged, &read) {
                (Some(Some(marked)), Some(read)) => {
                    (marked.hold && read.hold) || (marked.witnessed && read.witnessed)
                }
                (Some(None), None) => hold,
                _ => false,
            };
            let stands = match (staged.as_mut(), read) {
                (None, _) => true,
                (Some(Some(marked)), Some(read)) if marked.stands(&read) => {
                    marked.landed = marked.landed.or(read.landed);
                    marked.health = marked.health.or(read.health);
                    true
                }
                (Some(marked), read) => marked.is_none() && read.is_none(),
            };
            let mut keys = steps.iter().copied().map(tried_key);
            let planned = keys.find(|held| match latched {
                true => held.shard() == shard && matches!(held, Step::Replace { .. }),
                false => *held == *tried,
            });
            *tried = planned.unwrap_or(*tried);
            stands && planned.is_some()
        });
        let order = self.order(survey, view, now_us);
        budget.kept = u32::from(steps.iter().any(|step| self.calls(view, step, &*effects)));
        let mut turns = self.yielding(survey, view, order);
        let early = self.early.take(view, steps, &mut turns);
        for turn in turns {
            let at = match turn {
                Turn::Step(at) => at,
                Turn::Retire(shard, volume) => {
                    self.retire_displaced(view, (shard, volume), &mut budget);
                    continue;
                }
            };
            let step = steps[at];
            let shard = step.shard();
            let spent = match step {
                Step::Replace { .. } => {
                    let exhausted = budget.writes == 0 && budget.calls == 0;
                    // An overdue `Step::Replace` runs even when `budget.writes` and `budget.calls` are both zero
                    // so it can raise the `Fence` alarm. If the survey shows an instance that the fence's witness
                    // binds, `Step::Replace` writes the barrier at zero budget cost.
                    let overdue = (records(view, shard))
                        .is_some_and(|held| self.fence_sighted(&tick, shard, held).is_some())
                        || self.loss_overdue(&tick, shard);
                    exhausted && !self.free(view, shard) && !overdue
                }
                _ if writes(&step) => budget.writes == 0,
                _ => budget.calls == 0,
            };
            let first = early == Some(shard) && matches!(step, Step::Replace { .. });
            let withheld = match first {
                true => budget.calls.saturating_sub(1),
                false => 0,
            };
            budget.calls -= withheld;
            let (left, calls) = (budget.writes, budget.calls);
            budget.late = false;
            let holds = matches!(step, Step::Replace { .. }) && self.latches(view, shard);
            let behind = |(&(of, host), &first): (&(Shard, Host), &usize)| {
                let own = lane(&step).is_some_and(|(_, own)| own == host);
                of == shard && own && first < at
            };
            let enrolls = matches!(
                step,
                Step::RecordAttach { .. } | Step::Attach { .. } | Step::Designate { .. }
            );
            let stops = stopped.get(&shard).is_some_and(|&first| first < at)
                || (enrolls && unreserved.contains(&shard));
            let held = !holds && (stops || overdue.iter().any(behind));
            let ran = !held && !spent;
            let (verdict, reply, reclaim, replaced) = if held {
                (Verdict::Wait(Reason::Moved), None, None, None)
            } else if spent {
                (Verdict::Wait(Reason::Budget), None, None, None)
            } else if let Step::Replace {
                shard,
                target,
                host,
            } = step
            {
                let planned = (shard, target, host);
                let (verdict, replaced) =
                    self.replace(gate, &mut tick, planned, &mut budget, effects);
                let reply = match replaced {
                    Some(Replaced::Requested(reply)) => Some(reply),
                    _ => None,
                };
                (verdict, reply, None, replaced)
            } else {
                let (verdict, reply, reclaim) =
                    self.step(gate, &mut tick, step, &mut budget, effects);
                (verdict, reply, reclaim, None)
            };
            let verdict = match step {
                Step::Replace { .. } if replaced == Some(Replaced::Flipped) => verdict,
                Step::Replace { .. } => self.stage_bound(&tick, shard, verdict),
                Step::Detach { host, .. } if relisted(view, shard, host) => match verdict {
                    Verdict::Alarm(_) => verdict,
                    Verdict::Advance | Verdict::Wait(_) => Verdict::Alarm(Reason::Fence),
                },
                _ => verdict,
            };
            if let Step::RecordAttach { shard, host, .. } | Step::Attach { shard, host, .. } = step
            {
                self.survey.slots.stepped(shard, host, verdict);
            }
            if matches!(step, Step::Reserve { .. }) && verdict != Verdict::Advance {
                unreserved.insert(shard);
            }
            let mismatched = verdict == Verdict::Alarm(Reason::RowMismatch);
            if matches!(step, Step::Replace { .. }) && mismatched && self.loss_overdue(&tick, shard)
            {
                late.push(step);
            }
            self.count(surveyed, step, verdict, reply, reclaim);
            if matches!(step, Step::Replace { .. }) {
                if budget.calls < calls {
                    self.called.insert(shard, now_us);
                    budget.kept = 0;
                    self.early.waiting.retain(|owed| *owed != shard);
                }
                if budget.late && budget.calls == calls && !first {
                    self.early.owe(shard);
                }
            }
            budget.calls += withheld;
            if ran && self.charged(view, &step) {
                let key = tried_key(step);
                let refused = budget.late && budget.writes == left;
                if (left > 0 && !refused) || verdict == Verdict::Advance {
                    self.tried.retain(|(tried, ..)| *tried != key);
                }
                if budget.writes < left && verdict != Verdict::Advance {
                    let staged = matches!(step, Step::Replace { .. }).then(|| {
                        let memory = (&self.volumes, self.ticks, &self.rejected, &self.owed);
                        let hold = self.latches(view, shard);
                        let mut read = stage(view, shard, memory, hold);
                        if let Some(read) = read.as_mut().filter(|_| tick.named.contains(&shard)) {
                            read.landed = Some(true);
                        }
                        read
                    });
                    self.tried.push((key, survey.status().tick, staged));
                }
            }
            let stops = matches!(
                verdict,
                Verdict::Wait(Reason::Unknown | Reason::Moved) | Verdict::Alarm(_)
            );
            // A shard's yielding steps can run after its `Replace` step. Each makes its own reads of the records
            // it writes, so the `Replace` step's verdict stops none of them.
            let open = matches!(verdict, Verdict::Wait(Reason::Unknown | Reason::Moved));
            if ran && open && matches!(step, Step::End { .. }) {
                raced.extend(lane(&step));
            }
            match lane(&step) {
                Some(lane) if verdict == Verdict::Alarm(Reason::Fence) => {
                    let first = overdue.entry(lane).or_insert(at);
                    *first = at.min(*first);
                }
                _ if stops && ran && !matches!(step, Step::Replace { .. }) => {
                    let first = stopped.entry(shard).or_insert(at);
                    *first = at.min(*first);
                }
                _ => {}
            }
            outcomes[at] = Some(Outcome {
                step,
                verdict,
                reply,
                reclaim,
                replaced,
            });
        }
        let mut unheld = self.unplanned_barriers(gate, &tick, &mut budget);
        unheld.extend(self.held_barriers(gate, &tick));
        // `ZoneLoop::leftovers` can spend calls reserved for `Replace` to detach a retired displaced volume's
        // attachments.
        budget.kept = 0;
        self.leftovers(gate, &mut tick, &mut budget, effects);
        // A kept refusal the provider no longer gives stands through this call's steps, since the plan gave the
        // receipt's step no unit of `replacements_inflight_max`.
        for shard in admitted {
            self.unissued.remove(&shard);
        }
        self.deploy(survey, now_us, &mut budget, effects);
        let mut lines: Vec<Outcome> = unheld;
        for (step, reason) in survey.plan().unrun() {
            let verdict = match reason {
                Some(reason) => Verdict::Alarm(reason),
                None => self.failed(ReconcileError::Conflict),
            };
            self.count(surveyed, step, verdict, None, None);
            lines.push(Outcome {
                step,
                verdict,
                reply: None,
                reclaim: None,
                replaced: None,
            });
        }
        let verdict = Verdict::Alarm(Reason::Fence);
        let overdue = self.overdue_steps(&tick, &survey.plan().awaited, &raced);
        let overdue = relisted_steps(&tick).into_iter().chain(overdue);
        let overdue = overdue.map(|step| (step, false));
        for (step, late) in overdue.chain(late.into_iter().map(|step| (step, true))) {
            let alarmed = |of: &Outcome| of.verdict == verdict && lane(&of.step) == lane(&step);
            let closed = |of: &Outcome| of.verdict == Verdict::Advance && closes(&of.step, &step);
            let mut rows = outcomes.iter().flatten().chain(&lines);
            if !late && rows.any(|of| alarmed(of) || closed(of)) {
                continue;
            }
            self.count(surveyed, step, verdict, None, None);
            lines.push(Outcome {
                step,
                verdict,
                reply: None,
                reclaim: None,
                replaced: None,
            });
        }
        Ok(outcomes.into_iter().flatten().chain(lines).collect())
    }

    /// Feeds a `Reconciler` step's error to the status's events and returns its verdict.
    pub(super) fn failed(&mut self, error: ReconcileError) -> Verdict {
        self.telemetry.events.failed(error);
        verdict_of(error)
    }

    /// Feeds a `Conflict` to the status's events and returns its alarm, for records that a retry cannot change.
    pub(super) fn conflicted(&mut self) -> Verdict {
        self.telemetry.events.failed(ReconcileError::Conflict);
        Verdict::Alarm(Reason::Step(ReconcileError::Conflict))
    }

    pub(super) fn mismatched(&mut self) -> Verdict {
        self.telemetry.events.failed(ReconcileError::RowMismatch);
        Verdict::Alarm(Reason::RowMismatch)
    }

    fn alarms(&self, view: &ZoneView, shard: Shard) -> bool {
        let Some(held) = records(view, shard) else {
            return false;
        };
        let Some(receipt) = flips(held).filter(|receipt| !receipt.held) else {
            return unstarted(held, self.unissued.get(&shard));
        };
        let limit = self.bounds.config().create_attempts_max;
        let refused = unissuable(receipt, self.unissued.get(&shard)).is_some();
        let uncreated = receipt.phase.volume().is_none();
        uncreated && !self.hold_due(view, held) && (receipt.attempt > limit || refused)
    }

    fn charged(&self, view: &ZoneView, step: &Step) -> bool {
        let alarms = matches!(step, Step::Replace { shard, .. } if self.alarms(view, *shard));
        writes(step) && !outside(view, step) && !alarms
    }

    /// A `free` result keeps `shard`'s `Replace` step eligible when both `budget.writes` and `budget.calls` are
    /// zero.
    pub(super) fn free(&self, view: &ZoneView, shard: Shard) -> bool {
        let starts_held = |held: &ShardRecords| {
            let decision = unfenced_exit(&self.bounds, view, held);
            pending(held).is_none() && matches!(decision, Decision::Hold(Some(_)))
        };
        records(view, shard).is_some_and(starts_held)
            || self.latches(view, shard)
            || self.alarms(view, shard)
            || refused_listing(view, shard)
            || retiring_row(view, shard)
            || records(view, shard).is_some_and(disowned)
            || records(view, shard).is_some_and(|held| contradicted(view, held))
            || records(view, shard).is_some_and(closed_by_takeover)
    }

    fn latches(&self, view: &ZoneView, shard: Shard) -> bool {
        let claims = |held| matches!(drive(view, held), Some(Drive::Claim { held: true }));
        records(view, shard).is_some_and(|held| self.hold_due(view, held) || claims(held))
    }

    fn loss_overdue(&self, tick: &Tick<'_>, shard: Shard) -> bool {
        records(tick.view, shard).is_some_and(|held| {
            self.fence_overdue(tick, shard, held) || self.stage_past(tick, shard, held)
        })
    }

    /// Whether `step` keeps one call of the tick from the `Attach` and `Detach` steps. Only a ranked `Replace` step
    /// outside `Self::free` keeps a call, and only where its receipt names the generation after the shard
    /// record's. `Self::free` holds for a receipt whose layout `plan::unissuable` refuses, whose step raises its
    /// layout alarm with no call where it reaches the create step. An issued receipt keeps a call over a loss that
    /// `complete_loss` admits,
    /// where its step repeats the create, and over a layout that `provider` refuses, where its step makes the
    /// settling read, which needs no admitted loss; over an admitted layout and a loss the survey does not admit its
    /// step waits `Unconfirmed` and keeps none. An open receipt keeps a call over a loss that `complete_loss` admits.
    /// A created receipt keeps a call over such a loss when five conditions hold: the volume lists available outside
    /// the rejected volumes; the volume's record reads `unused` for the host of its attach event; `replace::admits`
    /// admits that host; the shard record names no spare; and the survey's listing row of the volume is unread or
    /// fails `attachments::check` for that host's instance with `Mismatch::Missing`, which is where the step's
    /// effect is the attach request. A row that fails the check another way sends the volume to retirement, a
    /// write with no provider call (VERIFY-BEFORE-NAMING in `zone_loop::replace`). A
    /// row that passes the check shows the attach landed: the step's effect is then the spare naming, a write,
    /// which a replacement record that names another shard or none refuses on every tick. The step holds to the
    /// same reading: where the row passes the check and the step's own listing omits the instance, the step
    /// waits `Moved` and sends no request (`ZoneLoop::replace`).
    /// A created receipt also reserves one call for `ZoneLoop::promote` to request detaches when `complete_loss`
    /// admits the loss, the volume appears as available, the rejected set excludes the volume, its record reads
    /// `unused` for the host of its attach event, `replace::admits` admits that host, the shard record names the
    /// volume spare under that host, and `Moves::holds` is false for that host. When the host is moving, `promote`
    /// returns `Wait(Attacher)` before requesting any detaches, and the `Attach` and `Detach` steps use the call.
    /// A step whose survey records already show its witness's refusal (`disowned`) is `Self::free` and keeps none.
    pub(super) fn calls(&self, view: &ZoneView, step: &Step, provider: &impl Provider) -> bool {
        let shard = step.shard();
        if self.replace_call(view, step).is_none() || self.free(view, shard) {
            return false;
        }
        let Some(held) = records(view, shard) else {
            return false;
        };
        let Some(receipt) = pending(held) else {
            return false;
        };
        if !next_generation(&held.record, receipt) {
            return false;
        }
        let exit = held.exit();
        let sealed = matches!(exit, Exit::Outside | Exit::Sealed);
        let admitted = evidenced(&self.bounds, view, held);
        match receipt.phase {
            Phase::Issued if exit == Exit::Ended || lost_alone(&self.bounds, held) => true,
            Phase::Issued => admitted || settles_by_read(provider, &receipt.layout),
            Phase::Open => admitted,
            Phase::Created(made) => {
                let kept_loss = self.loss_kept(shard, held) && held.judgement.complete;
                let admitted = admitted || kept_loss;
                let attacher = created(held, made).and_then(debtor);
                let live = attacher
                    .is_some_and(|host| replace::admits(view, &held.record, host).is_none());
                let available = self.volumes.health(made, self.ticks) == Some(Health::Available);
                let kept = !self.rejected.contains_key(&made);
                let requests = held.record.spare.is_none();
                let landed = landed(view, held, made) == Some(true);
                let named = (held.record.spare).is_some_and(|(spare, host)| {
                    spare == made && attacher == Some(host) && !self.moving().holds(host)
                });
                admitted
                    && available
                    && live
                    && kept
                    && ((requests && !landed) || (named && sealed))
            }
        }
    }

    /// Feeds one step's reservation, attach record, attach request and reclamation results to the status's events.
    /// Each counts the step's result, which includes a result another loop's write already satisfied. `replace`
    /// counts its own decisions, creates and attach records; each `Reconciler` step's error counts where the step
    /// returns it (`ZoneLoop::failed`), a store read's error and a `Conflict` the step turns into a wait included.
    /// `at` identifies the tick and the time of the survey passed to `actuate`.
    fn count(
        &mut self,
        at: (u64, u64),
        step: Step,
        verdict: Verdict,
        reply: Option<AttachReply>,
        reclaim: Option<Reclaim>,
    ) {
        let reason = match verdict {
            Verdict::Alarm(Reason::Foreign) => Some(Alarmed::Foreign),
            Verdict::Alarm(Reason::Fence) => Some(Alarmed::Fence),
            _ => None,
        };
        if let Some(reason) = reason {
            (self.telemetry).alarmed((reason, step.shard()), at, true);
        }
        let events = &mut self.telemetry.events;
        match (step, verdict) {
            (Step::Reserve { .. }, Verdict::Advance) => events.reserved(Ok(())),
            (Step::Reserve { .. }, Verdict::Wait(Reason::Population(refusal))) => {
                events.reserved(Err(refusal));
            }
            (Step::RecordAttach { .. }, Verdict::Advance) => {
                events.attached(AttachOutcome::Recorded)
            }
            _ => {}
        }
        match reply {
            Some(AttachReply::Accepted | AttachReply::AlreadyListed) => {
                events.attached(AttachOutcome::Requested);
            }
            Some(AttachReply::Refused(_)) => events.attached(AttachOutcome::Failed),
            Some(AttachReply::Unknown) => events.attached(AttachOutcome::Unknown),
            None => {}
        }
        if let Some(reclaim) = reclaim {
            events.reclaimed(match reclaim {
                Reclaim::Ended => Reclaimed::Ended,
                Reclaim::EndedNamed => Reclaimed::EndedNamed,
                Reclaim::RefusedOwner => Reclaimed::RefusedOwner,
                Reclaim::RefusedStandby => Reclaimed::RefusedStandby,
                Reclaim::DetachRequested => Reclaimed::DetachRequested,
                Reclaim::DetachUnknown => Reclaimed::DetachUnknown,
                Reclaim::Gone => Reclaimed::Gone,
                Reclaim::Removed => Reclaimed::Removed,
            });
        }
    }

    /// WRITE-YIELD: `order` with the yielding write steps moved after every other step, when the plan holds more
    /// write steps than `writes_per_tick`. A shard yields from its first tried write step on: that step and the
    /// shard's later write steps other than its `Replace` step, in plan order. Yielding shards run in the order of
    /// the last charged call of their first tried step, the least recent first. A `Replace` step yields when it is
    /// tried itself, in the order of its own last charged call. A shard that enrolls for a fresh need keeps its
    /// places. The release of a census entry outside `view` is no write step of this count.
    fn yielding(&self, survey: &Survey, view: &ZoneView, order: Vec<usize>) -> Vec<Turn> {
        let steps = &survey.plan().steps;
        let budget = self.bounds.config().writes_per_tick as usize;
        let counted = |step: &&Step| self.charged(view, step);
        let planned = steps.iter().filter(counted).count();
        let displaced: Vec<_> = (self.displaced.iter())
            .filter(|&(&pair, _)| due(view, pair))
            .collect();
        let owed: BTreeSet<(Shard, VolumeId)> = (steps.iter())
            .filter_map(|step| match *step {
                Step::Detach { shard, host } => {
                    let active = &records(view, shard)?.active;
                    let (seq, _) = active.latest_entry(host)?;
                    let confirmed = self.confirmed.contains(&(shard, active.volume, seq));
                    (!confirmed).then_some((shard, active.volume))
                }
                _ => None,
            })
            .collect();
        let asked = planned
            .saturating_add(displaced.len())
            .saturating_add(owed.len());
        let contended = asked > budget;
        let mut yields: BTreeMap<Shard, (u64, usize)> = BTreeMap::new();
        for (step, tick, _) in self.tried.iter().filter(|_| contended) {
            let Some(at) = steps.iter().position(|held| tried_key(*held) == *step) else {
                continue;
            };
            if fresh(survey, step.shard()) {
                continue;
            }
            let held = yields.entry(step.shard()).or_insert((*tick, at));
            if at < held.1 {
                *held = (*tick, at);
            }
        }
        let own = |at: usize| {
            let key = tried_key(steps[at]);
            let mark = self.tried.iter().find(|(tried, ..)| *tried == key);
            mark.map(|&(_, tick, _)| tick)
        };
        let retried = |shard: Shard| {
            let volume = records(view, shard)?.active.volume;
            Some(self.retried.get(&(shard, volume))?.failed)
        };
        let detaches = |shard: Shard| {
            let of = |step: &Step| matches!(*step, Step::Detach { shard: of, .. } if of == shard);
            steps.iter().any(of)
        };
        // A yielding `Replace` step takes its place in `last` from its own mark's tick.
        let turn = |at: usize| {
            let first = yields.get(&steps[at].shard());
            let first = first.filter(|_| self.charged(view, &steps[at]));
            match steps[at] {
                Step::Replace { .. } => first.and(own(at)),
                Step::Detach { shard, .. } => retried(shard),
                Step::Release { shard, .. } if detaches(shard) && retried(shard).is_some() => {
                    retried(shard)
                }
                _ => first
                    .filter(|&&(_, first)| at >= first)
                    .map(|&(tick, _)| tick),
            }
        };
        let (released, planned): (Vec<usize>, Vec<usize>) =
            (order.into_iter()).partition(|&at| outside(view, &steps[at]));
        let mut run: Vec<Turn> = Vec::new();
        let mut last: Vec<((u64, Shard, usize), Turn)> = Vec::new();
        for at in planned {
            match turn(at) {
                Some(tick) => last.push(((tick, steps[at].shard(), at), Turn::Step(at))),
                None => run.push(Turn::Step(at)),
            }
        }
        for (&(shard, volume), &tried) in displaced {
            let retire = Turn::Retire(shard, volume);
            match tried {
                Some(tick) => last.push(((tick, shard, steps.len()), retire)),
                None => run.push(retire),
            }
        }
        last.sort_by_key(|&(turn, _)| turn);
        run.extend(last.into_iter().map(|(_, turn)| turn));
        let reserves = |turn: &Turn, shard: Shard| match *turn {
            Turn::Step(at) => matches!(steps[at], Step::Reserve { shard: of, .. } if of == shard),
            Turn::Retire(..) => false,
        };
        let mut at = 0;
        while at < run.len() {
            let reserve = match run[at] {
                Turn::Step(step) => match steps[step] {
                    Step::Attach { shard, .. } => run.iter().position(|turn| reserves(turn, shard)),
                    _ => None,
                },
                Turn::Retire(..) => None,
            };
            match reserve.filter(|&reserve| reserve > at) {
                Some(reserve) => {
                    let attach = run.remove(at);
                    run.insert(reserve, attach);
                }
                None => at += 1,
            }
        }
        run.extend(released.into_iter().map(Turn::Step));
        run
    }

    /// The order in which `actuate` runs the plan's steps: plan order, with the `Attach` and `Detach` steps permuted
    /// among their own positions by band, then last request time, then plan order. The loop orders
    /// `Replace` steps for pending, unheld receipts within their original slots by `replace_call` rank, breaking
    /// ties by plan order. An attach's time
    /// is its entry's last request; a detach's is the last detach request for its volume and instance, which
    /// [`ZoneLoop::turns`] keeps while the plan holds the detach, the survey leaves it [`unread`], or the
    /// directory omits its shard and the request is younger than `detach_settle_us + attach_stuck_us`. A
    /// detach with such a
    /// time runs in the third band, behind the attaches and detaches of that band that were requested before it;
    /// a detach with none runs in the second band. A fresh need's retry runs in the third band when its last
    /// request is later than that of a detach of the plan that is due again at `now_us`, which is where the
    /// detach's step sends its repeat request ([`ZoneLoop::detach_settling`]); every other retry of a fresh need
    /// runs in the second band. An attach whose surveyed entry [`requestable`] refuses with an alarm runs in a
    /// fourth band, behind every other `Attach` and `Detach` step.
    fn order(&self, survey: &Survey, view: &ZoneView, now_us: u64) -> Vec<usize> {
        let steps = &survey.plan().steps;
        let fresh = |shard: Shard| fresh(survey, shard);
        let attached = |shard: Shard, host: Host| {
            let active = &records(view, shard)?.active;
            let requested = self.requests.get(&(active.volume, active.live(host)?))?;
            Some(requested.turn_us)
        };
        let turn = |shard: Shard, host: Host| {
            let entry = detaching(view, shard, host)?;
            let &(_, at, _) = self.detach_turns.get(&entry)?;
            Some((entry, at))
        };
        let detached = |shard: Shard, host: Host| turn(shard, host).map(|(_, at)| at);
        // The oldest last request among the plan's detaches that are due their request again.
        let due = |step: &Step| match *step {
            Step::Detach { shard, host } => {
                let (entry, at) = turn(shard, host)?;
                (!self.detach_settling(&entry, now_us)).then_some(at)
            }
            _ => None,
        };
        let due = steps.iter().filter_map(due).min();
        let alarms = |shard: Shard, host: Host| {
            let read = records(view, shard).zip(view.directory.host(host));
            let refused = read.and_then(|(held, entry)| {
                let named = held.record.standby.is_some();
                requestable(&held.active, shard, host, entry.instance, named).err()
            });
            refused.is_some_and(|refused| matches!(refused.verdict(), Verdict::Alarm(_)))
        };
        let mut calls: Vec<usize> = (0..steps.len())
            .filter(|&at| matches!(steps[at], Step::Attach { .. } | Step::Detach { .. }))
            .collect();
        let slots = calls.clone();
        calls.sort_by_key(|&at| {
            let (band, last) = match steps[at] {
                Step::Attach { shard, host, .. } if alarms(shard, host) => (3, None),
                Step::Attach { shard, host, .. } => {
                    let last = attached(shard, host);
                    let band = match (fresh(shard), last) {
                        (true, None) => 0,
                        (true, Some(last)) if due.is_some_and(|due| due < last) => 2,
                        (true, Some(_)) => 1,
                        (false, _) => 2,
                    };
                    (band, last)
                }
                Step::Detach { shard, host } => {
                    let last = detached(shard, host);
                    (if last.is_some() { 2 } else { 1 }, last)
                }
                _ => (2, None),
            };
            (band, last.map_or(0, |at| at.saturating_add(1)), at)
        });
        let mut order: Vec<usize> = (0..steps.len()).collect();
        for (slot, at) in slots.into_iter().zip(calls) {
            order[slot] = at;
        }
        let called = |at: usize| self.replace_call(view, &steps[at]);
        let mut replaces: Vec<usize> = (0..steps.len())
            .filter(|&at| called(at).is_some())
            .collect();
        let slots = replaces.clone();
        replaces.sort_by_key(|&at| (called(at), at));
        for (slot, at) in slots.into_iter().zip(replaces) {
            order[slot] = at;
        }
        order
    }

    /// `replace_call` ranks `Replace` steps for pending, unheld receipts. Rank 0 means the loop holds no call time
    /// for the shard; a call time `at` gives rank `at.saturating_add(1)`. `actuate` records the `now_us` of each
    /// call in which the shard's `Replace` step spends a call, which is a create, a settling read or the
    /// replacement's attach request, and `forget` keeps that time while the shard's receipt is pending. Every
    /// other step ranks `None`.
    fn replace_call(&self, view: &ZoneView, step: &Step) -> Option<u64> {
        let Step::Replace { shard, .. } = *step else {
            return None;
        };
        let receipt = records(view, shard).and_then(flips)?;
        let last = self.called.get(&shard);
        (!receipt.held).then(|| last.map_or(0, |at| at.saturating_add(1)))
    }

    /// The live, unenrolled entries the plan treats as stuck at `now_us`. An entry with a request time is stuck once its
    /// last attach request is `attach_stuck_us` old. An entry with no request time is stuck `attach_stuck_us` after
    /// its first sighting: a survey in which a listing row of its volume shows its instance, or which finds the
    /// entry in any state but waiting for its first attach request. That is the shard's census slot on another host
    /// or absent, `Attach::of` returning `Closed` for the entry, so the plan withholds its attach, and, on the
    /// entry's own slot, each state in which the entry can take no request, named below. An entry that can never
    /// get a request has no request time to count from, so every such state starts the clock that ends it
    /// (`Zone::ends` in `plan`) or returns its slot's unit (`Zone::holds_slot`).
    /// From then on the sighting ages through every survey that reads the shard, in every state but one. A survey
    /// that finds the entry waiting for its first attach request ends the sighting where the volume's listing, read
    /// whole as the plan reads it ([`ZoneView::listing`]), omits the instance. The entry waits where its attach is
    /// open, the census slot is on its host at the record's target and the volume record passes [`requestable`],
    /// the attach step's own preconditions, for the instance the directory lists for that host: the plan makes
    /// that request on the first tick on which the slot holds a unit and no hold withholds the step, and the
    /// request time is the entry's clock. A slot its host takes after a sighting aged therefore holds its in-flight
    /// unit (`Zone::holds_slot` in `plan`). Where the entry waits so and the listing read whole cannot tell, whether
    /// or not one of its rows shows the instance, the survey keeps the sighting and leaves the entry out of the set
    /// it returns: the next listing that reads ends the sighting or shows the instance, and until then the slot
    /// keeps its unit. An entry that can take no request gets its sighting on its own slot and keeps it judged: a
    /// slot at an earlier target, which an owner bump leaves, where the plan starts the shard anew through
    /// `Zone::choose`; a record the attach step refuses by [`Unrequestable`], which no survey can tell from the
    /// step otherwise; and a host the directory does not list, for which the step has no instance to request.
    /// While a census slot host
    /// displaces a live named standby (SLOT-HOST in `plan`), its entry with no request time is stuck `attach_stuck_us`
    /// after the first survey in the run that observes the displacement; a survey that reads the shard and finds the
    /// entry outside that state ends the run. An entry is also stuck once a
    /// survey listing has shown its instance for `enroll_stuck_us`.
    ///
    /// HOLD-UNDER-NAMED-SHARD (`failover::flip`): a shard whose active volume's record names another shard has no
    /// row here. The entries of that volume are the named shard's to judge: where two shard records name one
    /// active volume, the row of the shard the record does not name starts no clock on an entry that waits for
    /// the named shard's first request, and a sighting that shard held ends at the next survey that reads it.
    pub(super) fn stuck(
        &mut self,
        observation: &Observation,
        now_us: u64,
    ) -> BTreeSet<(VolumeId, u32)> {
        let last_us = self
            .survey
            .times()
            .map_or(now_us, |(_, _, last_us)| last_us);
        let gap_us = now_us.saturating_sub(last_us);
        let later = |at: &mut u64| *at = at.saturating_add(gap_us).min(now_us);
        for entry in self.survey.slots.paused_attaches() {
            if let Some(requested) = self.requests.get_mut(&entry) {
                later(&mut requested.first_us);
            }
        }
        for entry in self.survey.slots.withheld_attaches() {
            if let Some(requested) = self.requests.get_mut(&entry) {
                later(&mut requested.last_us);
            }
            if let Some((_, at, _)) = self.sighted.get_mut(&entry) {
                later(at);
            }
            if let Some((_, at)) = self.displacing.get_mut(&entry) {
                later(at);
            }
            if let Some((_, at)) = self.attached.get_mut(&entry) {
                later(at);
            }
        }
        if let Ok(view) = &observation.zone {
            let mut read = BTreeMap::new();
            let mut waiting = BTreeMap::new();
            let rows = view.volumes.as_ref().ok();
            let census = view.census.as_ref().ok();
            let stated = stated(&view.hosts);
            for held in &view.shards {
                let records = held.records.as_ref().ok().and_then(Option::as_ref);
                read.insert(held.shard, records.is_some());
                let Some(records) = records else {
                    continue;
                };
                let volume = &records.active;
                // HOLD-UNDER-NAMED-SHARD: a volume whose record names another shard is that shard's to judge. The
                // rows of this shard start and keep no clock on its entries, which share their keys with the
                // named shard's rows, and the shard's place in `read` lets a sighting it held expire.
                if foreign(volume, held.shard) {
                    continue;
                }
                if records.record.reach != Reach::Shared {
                    continue;
                }
                let slot = census.and_then(|census| census.slot(held.shard));
                let proven = self.quiet_proven(held.shard);
                for (seq, host) in volume.live_attaches() {
                    if volume.enrolled(host).is_some() {
                        continue;
                    }
                    let instance = volume.event(seq).and_then(|event| event.instance);
                    let shown = instance.is_some_and(|instance| {
                        let mut rows = rows.into_iter().flatten();
                        rows.any(|row| {
                            row.volume == volume.volume
                                && row.attachments.iter().any(|id| id == instance.as_str())
                        })
                    });
                    let withheld = Attach::of(volume, host, self.bounds.bounds()) == Attach::Closed;
                    // The plan requests the attach of the instance the directory lists for the host
                    // (`Zone::listed`) on a slot at the record's target (`Zone::enroll`), and the attach step
                    // sends it only for a record that passes `requestable`.
                    let own = slot.is_some_and(|slot| {
                        slot.host == host && slot.target == Target::of(&records.record)
                    });
                    let requested = || {
                        let listed = view.directory.host(host);
                        listed.is_some_and(|entry| {
                            requestable(volume, held.shard, host, entry.instance, false).is_ok()
                                && !misstated(&stated, host, entry.instance)
                        })
                    };
                    let waits = !withheld && own && requested();
                    // An entry that does not wait gets no request as the survey finds things, so its sighting
                    // starts here and is its clock.
                    let starts = shown || !waits;
                    let displacing = displaced(view, records, slot, proven) == Some(host);
                    let whole = view.listing(volume.volume);
                    let omits = instance.is_some_and(|instance| {
                        whole.is_some_and(|ids| ids.iter().all(|id| id != instance.as_str()))
                    });
                    let listed = match (shown, whole.is_some()) {
                        (true, true) => Listed::Shown,
                        (true, false) => Listed::ShownUnread,
                        (false, _) if omits => Listed::Omitted,
                        (false, _) => Listed::Unknown,
                    };
                    let found = Found {
                        shard: held.shard,
                        starts,
                        waits,
                        listed,
                        displacing,
                    };
                    waiting.insert((volume.volume, seq), found);
                }
            }
            // A clock outlasts a survey that failed to read its shard and ends once the shard left the view. A survey
            // that read the shard keeps the clock of an entry it found there in the clock's own state. For a
            // sighting that state is every state but one: the entry waits for its first attach request and the
            // listing read whole omits its instance. That ends the sighting, since the request time is the
            // entry's clock from there. Where the entry waits and the listing read whole cannot tell, the
            // sighting keeps its age and is left unjudged for this survey.
            (self.sighted).retain(|entry, (shard, _, unjudged)| match read.get(shard) {
                Some(true) => (waiting.get(entry)).is_some_and(|found| {
                    *unjudged = found.unjudged();
                    found.shard == *shard && !(found.waits && found.listed == Listed::Omitted)
                }),
                Some(false) => true,
                None => false,
            });
            (self.displacing).retain(|entry, (shard, _)| match read.get(shard) {
                Some(true) => waiting.get(entry).is_some_and(|found| found.displacing),
                Some(false) => true,
                None => false,
            });
            (self.attached).retain(|entry, (shard, _)| match read.get(shard) {
                Some(true) => (waiting.get(entry))
                    .is_some_and(|found| found.shard == *shard && found.listed != Listed::Omitted),
                Some(false) => true,
                None => false,
            });
            for (entry, found) in waiting {
                let since = (found.shard, now_us);
                if found.starts {
                    let sighting = (found.shard, now_us, found.unjudged());
                    self.sighted.entry(entry).or_insert(sighting);
                }
                if found.listed.shown() {
                    self.attached.entry(entry).or_insert(since);
                }
                if found.displacing {
                    self.displacing.entry(entry).or_insert(since);
                }
            }
        }
        let config = self.bounds.config();
        let (stuck_us, enroll_us) = (config.attach_stuck_us, config.enroll_stuck_us);
        let old = |at: u64| now_us.saturating_sub(at) >= stuck_us;
        let requested = (self.requests.iter())
            .filter(|(_, requested)| old(requested.last_us))
            .map(|(&entry, _)| entry);
        let judged = (self.sighted.iter())
            .filter(|(_, (_, _, unjudged))| !unjudged)
            .map(|(entry, (_, at, _))| (entry, at));
        let displacing = (self.displacing.iter()).map(|(entry, (_, at))| (entry, at));
        let sighted = (judged.chain(displacing))
            .filter(|(entry, at)| !self.requests.contains_key(entry) && old(**at))
            .map(|(&entry, _)| entry);
        let attached = (self.attached.iter())
            .filter(|(_, (_, at))| now_us.saturating_sub(*at) >= enroll_us)
            .map(|(&entry, _)| entry);
        requested.chain(sighted).chain(attached).collect()
    }

    /// The live, unenrolled entries of named standbys whose first attach request is `attach_stuck_us` old at
    /// `now_us`. The attach step requests a named standby's attach past that bound, so its last request stays
    /// recent and [`Self::stuck`] leaves the entry out. The plan reads this set in `Zone::holds_slot` alone, where it
    /// returns the in-flight unit of the standby's census slot to the tick's other starts. The entry stays in the
    /// set for as long as the loop keeps its request time, so the slot asks for no unit again and its attach step
    /// stays planned without one (UNITS in `plan`). HOLD-UNDER-NAMED-SHARD (`failover::flip`): a shard whose active
    /// volume's record names another shard has no row here, as it has none in [`Self::stuck`]: the entries of
    /// that volume share their keys with the named shard's.
    pub(super) fn overdue(
        &self,
        observation: &Observation,
        now_us: u64,
    ) -> BTreeSet<(VolumeId, u32)> {
        let Ok(view) = &observation.zone else {
            return BTreeSet::new();
        };
        let stuck_us = self.bounds.config().attach_stuck_us;
        let read = (view.shards.iter()).filter_map(|held| held.records.as_ref().ok()?.as_ref());
        read.filter_map(|records| {
            let volume = &records.active;
            if foreign(volume, records.record.shard) {
                return None;
            }
            let standby = records.record.standby?;
            let enrolled = volume.enrolled(standby).is_some();
            let entry = (volume.volume, volume.live(standby).filter(|_| !enrolled)?);
            let first_us = self.requests.get(&entry)?.first_us;
            (now_us.saturating_sub(first_us) >= stuck_us).then_some(entry)
        })
        .collect()
    }

    /// `turns` retains a detach request time when `planned` contains its key, when [`unread`] returns true, or
    /// when `view` omits its shard and the request is younger than `detach_settle_us + attach_stuck_us` at
    /// `now_us`: the detach is due again `detach_settle_us` after the request, and the time outlasts that by
    /// `attach_stuck_us`.
    pub(super) fn turns(&mut self, view: &ZoneView, steps: &[Step], now_us: u64) {
        let planned = |step: &Step| match *step {
            Step::Detach { shard, host } => detaching(view, shard, host),
            _ => None,
        };
        let planned: BTreeSet<(VolumeId, InstanceId)> = steps.iter().filter_map(planned).collect();
        let config = self.bounds.config();
        let delisted_us = (config.detach_settle_us).saturating_add(config.attach_stuck_us);
        let omitted = |shard: Shard, at: u64| {
            let listed = view.shards.iter().any(|held| held.shard == shard);
            !listed && now_us.saturating_sub(at) < delisted_us
        };
        self.detach_turns.retain(|entry, &mut (shard, _, sent)| {
            planned.contains(entry) || unread(view, shard, entry.0) || omitted(shard, sent.at_us)
        });
    }

    fn admits(&self, survey: &Survey, now_us: u64) -> Result<(u64, u64), Discard> {
        let Some((tick, started_us, surveyed_us)) = self.survey.times() else {
            return Err(Discard::Superseded);
        };
        let issued = self.survey.issued(survey);
        if !issued || survey.status().tick != tick || *survey.moves() != self.moving() {
            return Err(Discard::Superseded);
        }
        if self.actuated >= tick {
            return Err(Discard::Repeated);
        }
        let elapsed = now_us.checked_sub(surveyed_us).ok_or(Discard::Rewound)?;
        if elapsed >= self.bounds.config().tick_us {
            return Err(Discard::Overrun);
        }
        Ok((surveyed_us, started_us))
    }

    /// Drops the request times of each entry whose shard `view` read with another active volume, or with the entry
    /// absent from the active volume's record, or marked gone in that record. The attach request of a shard's
    /// replacement, entry 0 of the volume its receipt of a later generation records as created, keeps its time while
    /// `view` reads that receipt. A shard that `view` lists with no records keeps its request times.
    /// A shard that `view` omits keeps them for the longer of `attach_stuck_us` and `detach_settle_us` after the
    /// last request's return (REQUEST-RETURNED), so a shard that returns to the directory still settles its last
    /// detach request from that return (RELEASE-SETTLED).
    /// Drops the kept listing when `view` omits the shard, reports a different active volume, or reports an active
    /// volume whose record marks the entry gone or omits it.
    /// Drops the time of a shard's last `Replace` call (`Self::replace_call`) when `view` reads the shard's records
    /// with no pending receipt. A shard that `view` omits, or lists with no records, keeps that time.
    /// `forget` drops a witnessless owed abandon when the survey reads the record of the entry's volume short of
    /// retired.
    /// `forget` drops a shard's fence when the survey's records of the shard hold another active volume or another
    /// receipt attempt than its witness, and when the directory omits the shard. Where those records name another
    /// active volume in the fence's place, it queues the retirement of the fence's displaced volume.
    fn forget(&mut self, view: &ZoneView, now_us: u64) {
        let read = || {
            (view.shards.iter())
                .filter_map(|held| Some((held.shard, held.records.as_ref().ok()?.as_ref()?)))
        };
        let by_shard: BTreeMap<Shard, &VolumeRecord> = read()
            .map(|(shard, records)| (shard, &records.active))
            .collect();
        let replacing: BTreeSet<(Shard, VolumeId)> = read()
            .filter_map(|(shard, records)| Some((shard, pending(records)?.phase.volume()?)))
            .collect();
        let kept = |held: &VolumeRecord, seq: u32| {
            (held.event(seq)).is_some_and(|event| event.kind != EventKind::Gone)
        };
        let listed: BTreeSet<Shard> = view.shards.iter().map(|held| held.shard).collect();
        let config = self.bounds.config();
        let (stuck_us, settle_us) = (config.attach_stuck_us, config.detach_settle_us);
        let delisted_us = stuck_us.max(settle_us);
        let recent = |returned: u64| now_us.saturating_sub(returned) < delisted_us;
        self.requests.retain(
            |(volume, seq), requested| match by_shard.get(&requested.shard) {
                Some(_) if *seq == 0 && replacing.contains(&(requested.shard, *volume)) => true,
                Some(held) => held.volume == *volume && kept(held, *seq),
                None if listed.contains(&requested.shard) => true,
                None => requested.returned_us.is_none_or(recent),
            },
        );
        self.clean
            .retain(|(shard, volume, seq), _| match by_shard.get(shard) {
                Some(held) => held.volume == *volume && kept(held, *seq),
                None => listed.contains(shard),
            });
        (self.confirmed).retain(|(shard, volume, seq)| match by_shard.get(shard) {
            Some(held) => held.volume == *volume && held.event(*seq).is_some(),
            None => listed.contains(shard),
        });
        (self.retried).retain(|(shard, volume), retry| {
            let (read, omitted) = (by_shard.get(shard), !listed.contains(shard));
            if omitted {
                return recent(retry.listed_us);
            }
            retry.listed_us = now_us;
            read.is_none_or(|held| held.volume == *volume)
        });
        self.deposing.retain(
            |(shard, target, volume, seq), _| match records(view, *shard) {
                Some(held) => {
                    let (record, active) = (&held.record, &held.active);
                    let own = active.event(*seq).map(|event| event.host) == Some(record.owner);
                    let missing = *seq == NO_ENTRY && active.latest(record.owner).is_none();
                    let stands = own || missing || kept(active, *seq);
                    active.volume == *volume && Target::of(record) == *target && stands
                }
                None => listed.contains(shard),
            },
        );
        self.unissued
            .retain(|shard, kept| match records(view, *shard) {
                Some(held) => {
                    let (request, attempt, _) = *kept;
                    let issues = |receipt: &Receipt| {
                        receipt.phase.volume().is_none()
                            && (receipt.request, receipt.attempt) == (request, attempt)
                    };
                    unstarted(held, Some(kept)) || pending(held).is_some_and(issues)
                }
                None => listed.contains(shard),
            });
        (self.called)
            .retain(|shard, _| records(view, *shard).is_none_or(|held| pending(held).is_some()));
        self.hold_barred
            .retain(|shard, kept| match records(view, *shard) {
                Some(held) => pending(held).is_some_and(|receipt| {
                    receipt.held && (receipt.request, receipt.attempt) == *kept
                }),
                None => listed.contains(shard),
            });
        let (displaced, abandoned) = (&mut self.displaced, &mut self.abandoned);
        abandoned.retain(|shard, &mut entry| match records(view, *shard) {
            Some(held) => serves(entry, held),
            None => listed.contains(shard),
        });
        (self.fences).retain(|shard, fencing| match records(view, *shard) {
            Some(held) => {
                // A survey that reads another active volume in the fence's place owes the displaced volume's
                // retirement, whichever reconciler wrote the flip (RETIRE-DISPLACED in `zone_loop::replace`).
                if let Some(volume) = fencing.superseded(held) {
                    displaced.entry((*shard, volume)).or_insert(None);
                }
                let stands = fencing.stands(held);
                if let Some(entry) = fencing.abandoned(held).filter(|_| !stands) {
                    abandoned.insert(*shard, entry);
                }
                stands
            }
            None => listed.contains(shard),
        });
        (self.unfenced).retain(|shard, volume| match records(view, *shard) {
            Some(held) => {
                if held.record.active != *volume {
                    displaced.entry((*shard, *volume)).or_insert(None);
                }
                false
            }
            None => true,
        });
        self.owed
            .retain(|shard, owing| match records(view, *shard) {
                Some(held) => owing.stands(held),
                None => listed.contains(shard),
            });
    }

    fn step(
        &mut self,
        gate: &StandbyGate,
        tick: &mut Tick<'_>,
        step: Step,
        budget: &mut Budget<'_>,
        effects: &mut (impl Attacher + ControlPlane),
    ) -> (Verdict, Option<AttachReply>, Option<Reclaim>) {
        let zone = self.bounds.config().zone;
        let view = tick.view;
        match step {
            Step::Reserve {
                shard,
                host,
                target,
            } => {
                let Some(report) = report(view, host) else {
                    return (Verdict::Wait(Reason::Unreported), None, None);
                };
                let cap = self.bounds.config().population_cap;
                let population = Population { cap };
                let bounds = self.bounds.bounds();
                let known = |held| active_in(&tick.ordered, held);
                let lost = |record: &ShardRecord, volume: &VolumeRecord, host| {
                    tick.lost(record, volume, host)
                };
                budget.writes -= 1;
                let reserved = (self.reconciler).reserve(
                    gate,
                    &population,
                    bounds,
                    zone,
                    shard,
                    target,
                    report,
                    known,
                    lost,
                );
                let verdict = match reserved {
                    Ok(_) => {
                        // UNITS in `plan`: the plan admitted this reservation under the in-flight limit, so the
                        // slot holds its unit from the survey that first reads it.
                        self.survey.units.push((shard, host, target));
                        Verdict::Advance
                    }
                    Err(ReconcileError::Population(refusal)) => {
                        Verdict::Wait(Reason::Population(refusal))
                    }
                    Err(error) => self.failed(error),
                };
                (verdict, None, None)
            }
            Step::RecordAttach {
                shard,
                host,
                target,
            } => {
                let planned = (shard, host, target);
                let (verdict, removed) = self.record(gate, tick, planned, &mut budget.writes);
                (verdict, None, removed.then_some(Reclaim::Removed))
            }
            Step::Attach {
                shard,
                host,
                target,
            } => {
                let planned = (shard, host, target);
                let at = (tick.now_us, &mut tick.fresh);
                let (verdict, reply) = self.attach(view, planned, at, budget, effects);
                (verdict, reply, None)
            }
            Step::Designate {
                shard,
                host,
                target,
            } => {
                let planned = (shard, host, target);
                let verdict = self.designate(gate, tick, planned, &mut budget.writes);
                (verdict, None, None)
            }
            Step::Release {
                shard,
                host,
                target,
            } => {
                let held = Entry { target, host };
                let lost = |record: &ShardRecord, volume: &VolumeRecord, host| {
                    tick.lost(record, volume, host)
                };
                let relisted = |record: &ShardRecord, volume: &VolumeRecord, host| {
                    let (peers, stated) = (view.directory.peers(), stated(&view.hosts));
                    // A listing of this call that shows the instance keeps the slot, and so does an answer of
                    // this call that was not read or a row of it that is no instance ID, as the survey's do.
                    let unread = self.unread_now.contains(&record.active);
                    let sighted = |instance: InstanceId| {
                        let shows =
                            |id: &String| InstanceId::new(id).is_none_or(|shown| shown == instance);
                        unread || seen(&tick.fresh, record.active).any(shows)
                    };
                    relists(view, (&peers, &stated), record, volume, (host, sighted))
                };
                budget.writes -= 1;
                let release = (self.reconciler).release(gate, zone, shard, held, lost, relisted);
                let released = match release {
                    Ok(false) => Verdict::Advance,
                    Ok(true) => Verdict::Wait(Reason::Moved),
                    Err(error) => self.failed(error),
                };
                (released, None, None)
            }
            Step::End {
                shard,
                host,
                fenced,
            } => {
                budget.writes -= 1;
                let (verdict, reclaim) = self.end(gate, tick, (shard, host), fenced, budget);
                // `ZoneLoop::end` returns these verdicts before writing to the store, so the tick can reuse the
                // reserved write.
                if matches!(
                    verdict,
                    Verdict::Wait(Reason::Unlisted | Reason::Overrun)
                        | Verdict::Alarm(Reason::Binding | Reason::RowMismatch)
                ) {
                    budget.return_write();
                }
                (verdict, None, reclaim)
            }
            Step::Detach { shard, host } => {
                let (verdict, reclaim) = self.detach(gate, tick, shard, host, budget, effects);
                (verdict, None, reclaim)
            }
            Step::ReleaseAttach { shard, host } => {
                let (verdict, reclaim) =
                    self.release_attach(gate, tick, shard, host, budget, effects);
                (verdict, None, reclaim)
            }
            Step::Replace { .. } => {
                unreachable!("`actuate` hands every `Step::Replace` to `replace` before `step`")
            }
        }
    }

    fn slot(&mut self, shard: Shard, host: Host, target: Target) -> Result<Slot, Verdict> {
        let zone = self.bounds.config().zone;
        let census = self.reconciler.read_census(zone);
        let census = census.map_err(|error| self.failed(error.into()))?;
        let slot = Slot::held(&census, shard, host).filter(|slot| slot.target() == target);
        slot.ok_or(Verdict::Wait(Reason::Moved))
    }

    pub(super) fn settled_us(&self) -> u64 {
        let config = self.bounds.config();
        config.tick_us.saturating_add(config.detach_settle_us)
    }

    /// REQUEST-RETURNED: stamps `now_us`, a survey's time, as the return of every request sent since the last
    /// survey, or the request's own time when that is later.
    pub(super) fn returned(&mut self, now_us: u64) {
        for requested in self.requests.values_mut() {
            requested.date(now_us);
            let returned = now_us.max(requested.last_us);
            requested.returned_us.get_or_insert(returned);
        }
        for sent in self.detached.values_mut() {
            sent.returned_at(now_us);
        }
        for (_, _, sent) in self.detach_turns.values_mut() {
            sent.returned_at(now_us);
        }
        for create in self.creates.values_mut() {
            create.stamp(now_us);
        }
        let tick_us = self.bounds.config().tick_us;
        for fencing in self.fences.values_mut() {
            fencing.stamp(now_us, tick_us);
        }
        for sent in self.deposing.values_mut() {
            sent.returned_at(now_us);
        }
        for kept in self.clean.values_mut() {
            kept.date(now_us);
        }
    }

    /// `shown` returns the survey's identifiers for `volume`, followed by those of `seen(&tick.fresh, volume)`.
    /// It returns `None` when [`Self::newest`] returns `None`, when the survey holds no listing of `volume`, or when
    /// one of those identifiers fails [`InstanceId::new`].
    pub(super) fn shown(&self, tick: &Tick<'_>, volume: VolumeId) -> Option<Vec<String>> {
        self.newest(tick, volume)?;
        let listed = listing(tick.view, volume)?;
        let rows = || listed.iter().chain(seen(&tick.fresh, volume));
        let read = rows().all(|id| InstanceId::new(id).is_some());
        read.then(|| rows().cloned().collect())
    }

    fn record(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (shard, host, target): (Shard, Host, Target),
        writes: &mut u32,
    ) -> (Verdict, bool) {
        let view = tick.view;
        let found = (
            records(view, shard),
            view.directory.host(host),
            report(view, host),
        );
        let (Some(records), Some(entry), Some(report)) = found else {
            return (Verdict::Wait(Reason::Unreported), false);
        };
        let era = report.host.build.era;
        if era < MIN_ERA {
            return (Verdict::Alarm(Reason::Era), false);
        }
        let volume = records.record.active;
        let Some(listed) = self.shown(tick, volume) else {
            self.page_zero.unlisted = true;
            return (Verdict::Wait(Reason::Unlisted), false);
        };
        if listed.iter().any(|id| id == entry.instance.as_str()) {
            return (Verdict::Wait(Reason::Binding), false);
        }
        let held = &records.active;
        if self.detach_reaches(tick, shard, entry.instance, None) {
            return (Verdict::Wait(Reason::Settling), false);
        }
        if let Err(verdict) = self.slot(shard, host, target) {
            return (verdict, false);
        }
        match self.reconciler.standby_ready(shard, volume, host) {
            Ok(Readiness::Ready) if self.survey.slots.unready(shard, host) => {
                self.survey.slots.owner_ready(shard, host);
                return (Verdict::Wait(Reason::Budget), false);
            }
            Ok(Readiness::Ready) => {}
            Ok(Readiness::Unfenced(read)) => {
                self.survey.slots.owner_waits(shard, host);
                self.page_zero.unfenced.insert(shard, read);
                return (Verdict::Wait(Reason::OwnerNotReady), false);
            }
            Ok(Readiness::Unjudged | Readiness::Refused) => {
                self.survey.slots.owner_waits(shard, host);
                return (Verdict::Wait(Reason::OwnerNotReady), false);
            }
            Err(error) => {
                self.page_zero.unread = true;
                return (self.failed(error.into()), false);
            }
        }
        let unbound = peers(view.directory.hosts().iter());
        let stated = stated(&view.hosts);
        let binding = Binding {
            instance: entry.instance,
            unbound: &unbound,
            listing: Some(&listed),
            stated: &stated,
        };
        let bounds = self.bounds.bounds();
        *writes -= 1;
        let latest = held.latest_entry(host).map(|(seq, _)| seq);
        let surveyed = (SurveyedReceipt(records.receipt_version), latest);
        let entry = (shard, volume, host, era);
        let recorded =
            (self.reconciler).record_standby_over(gate, entry, bounds, &binding, Some(surveyed));
        match recorded {
            Ok(recorded) => (Verdict::Advance, recorded.removed() > 0),
            Err(ReconcileError::Conflict) => {
                self.telemetry.events.failed(ReconcileError::Conflict);
                (Verdict::Wait(Reason::OwnerNotReady), false)
            }
            Err(ReconcileError::RowUnlisted) => {
                // BIND-LISTED refuses ahead of every store write of the step, so the tick keeps this write.
                *writes = writes.saturating_add(1);
                (self.failed(ReconcileError::RowUnlisted), false)
            }
            Err(ReconcileError::RowMismatch) => {
                *writes = writes.saturating_add(1);
                (self.failed(ReconcileError::RowMismatch), false)
            }
            Err(error) => (self.failed(error), false),
        }
    }

    fn attach(
        &mut self,
        view: &ZoneView,
        (shard, host, target): (Shard, Host, Target),
        (now_us, fresh): (u64, &mut Fresh),
        budget: &mut Budget<'_>,
        effects: &mut (impl Attacher + ControlPlane),
    ) -> (Verdict, Option<AttachReply>) {
        let (Some(records), Some(entry)) = (records(view, shard), view.directory.host(host)) else {
            return (Verdict::Wait(Reason::Unreported), None);
        };
        let (volume, instance) = (records.record.active, entry.instance);
        let tenure = match self.reconciler.read::<ShardRecord>(Key::Shard(shard)) {
            Ok(read) => read.into_value(),
            Err(error) => return (self.failed(error.into()), None),
        };
        let shared = tenure.reach == Reach::Shared && tenure.storable();
        if Target::of(&tenure) != target || tenure.active != volume || !shared {
            return (Verdict::Wait(Reason::Moved), None);
        }
        match self.reconciler.spare_pending(&tenure) {
            Ok(false) => {}
            Ok(true) => return (Verdict::Wait(Reason::Moved), None),
            Err(error) => return (self.failed(error), None),
        }
        let named = tenure.standby == Some(host);
        // LISTED-STANDBY: naming `host` as standby makes the census slot optional for its enrolled entry.
        let zone = self.bounds.config().zone;
        let slotted = match self.reconciler.read_census(zone) {
            Ok(census) => {
                let slot = Slot::held(&census, shard, host);
                slot.is_some_and(|slot| slot.target() == target)
            }
            Err(StoreError::Absent) if named => false,
            Err(error) => return (self.failed(error.into()), None),
        };
        if !slotted && !named {
            return (Verdict::Wait(Reason::Moved), None);
        }
        // The record that admits the request is read behind the listing, so an entry that ended or a volume
        // that left service while the provider answered is read as it stands: the step lists here, reads the
        // volume's record, and judges the listing last.
        let listed = effects.attachments(&volume);
        match &listed {
            Ok(ids) => self.saw(fresh, volume, ids),
            Err(Unlisted) => self.unread(volume),
        }
        let read = match self.reconciler.read::<VolumeRecord>(Key::Volume(volume)) {
            Ok(read) => read,
            Err(error) => return (self.failed(error.into()), None),
        };
        if !slotted && read.value().enrolled(host).is_none() {
            return (Verdict::Wait(Reason::Moved), None);
        }
        let displaces = slotted && !named && tenure.standby.is_some();
        let seq = match requestable(read.value(), shard, host, instance, named || displaces) {
            Ok(seq) => seq,
            Err(refused) => return (refused.verdict(), None),
        };
        if misstated(&stated(&view.hosts), host, instance) {
            return (self.mismatched(), None);
        }
        match listed {
            Err(Unlisted) => {
                return (Verdict::Wait(Reason::Unlisted), None);
            }
            Ok(ids) if ids.iter().any(|id| id == instance.as_str()) => {
                self.survey.slots.attached(shard, host, named, now_us);
                return (Verdict::Advance, None);
            }
            Ok(ids) if ids.iter().any(|id| InstanceId::new(id).is_none()) => {
                return (Verdict::Wait(Reason::Unlisted), None);
            }
            Ok(_) => {}
        }
        if self.detached.contains_key(&(volume, instance)) {
            return (Verdict::Wait(Reason::Settling), None);
        }
        let config = self.bounds.config();
        let (settle_us, stuck_us) = (config.attach_settle_us, config.attach_stuck_us);
        if let Some(requested) = self.requests.get(&(volume, seq)) {
            let waited = now_us.saturating_sub(requested.last_us);
            let ends = tenure.standby != Some(host) && read.value().enrolled(host).is_none();
            let window = ends && now_us.saturating_sub(requested.first_us) >= stuck_us;
            if window || waited < requested.wait_us(settle_us, stuck_us) {
                return (Verdict::Wait(Reason::Settling), None);
            }
        }
        let ahead_us = match budget.spend_shared_call() {
            Ok(ahead_us) => ahead_us,
            Err(reason) => return (Verdict::Wait(reason), None),
        };
        let reply = effects.attach(volume, instance);
        let sent = budget.behind(ahead_us);
        let requested = self.request(volume, seq, shard, (now_us, sent));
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
        (verdict, Some(reply))
    }

    /// `sent_us` records the `Budget::behind` reading after the latest attach or detach call for entry `seq` of
    /// `volume` returns. `turn_us` records that call's `now_us` for CALL-ROTATION.
    pub(super) fn request(
        &mut self,
        volume: VolumeId,
        seq: u32,
        shard: Shard,
        (turn_us, sent): (u64, Sent),
    ) -> &mut Requested {
        let requested = self.requests.entry((volume, seq)).or_insert(Requested {
            shard,
            first_us: sent.at_us,
            last_us: sent.at_us,
            turn_us,
            returned_us: None,
            refusals: 0,
            undated: sent.undated,
        });
        (requested.last_us, requested.turn_us) = (sent.at_us, turn_us);
        (requested.returned_us, requested.undated) = (None, sent.undated);
        requested
    }

    fn designate(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (shard, host, target): (Shard, Host, Target),
        writes: &mut u32,
    ) -> Verdict {
        let view = tick.view;
        let (Some(records), Some(entry)) = (records(view, shard), view.directory.host(host)) else {
            return Verdict::Wait(Reason::Unreported);
        };
        let volume = records.record.active;
        if self.doubts.volumes.contains(&volume) {
            return Verdict::Wait(Reason::Unknown);
        }
        let slot = match self.slot(shard, host, target) {
            Ok(slot) => slot,
            Err(verdict) => return verdict,
        };
        let read = match self.reconciler.read::<VolumeRecord>(Key::Volume(volume)) {
            Ok(read) => read.into_value(),
            Err(error) => return self.failed(error.into()),
        };
        let live = read.live(host);
        let bound = live.and_then(|seq| read.event(seq)?.instance);
        if bound.is_some_and(|bound| bound != entry.instance) {
            return Verdict::Alarm(Reason::Binding);
        }
        if live.is_some_and(|seq| self.detach_reaches(tick, shard, entry.instance, Some(seq))) {
            return Verdict::Wait(Reason::Settling);
        }
        let owner = records.record.owner;
        let named = records.record.standby.is_some_and(|named| named != host);
        // The plan designates a slot host over a standing standby where the survey's listing shows the host's
        // instance, and attaches it where that listing omits it (`Zone::enroll`). A later listing of this call
        // that reads whole and omits the instance leaves the choice to the next survey.
        let slotted = view
            .census
            .as_ref()
            .ok()
            .and_then(|census| census.slot(shard));
        let displaces =
            displaced(view, records, slotted, tick.silent.contains(&shard)) == Some(host);
        let later = tick.fresh.get(&volume).and_then(|read| read.last());
        let later = later.filter(|_| !self.unread_now.contains(&volume));
        let omitted = |ids: &Vec<String>| {
            let other = |id: &String| InstanceId::new(id).is_some_and(|id| id != entry.instance);
            ids.iter().all(other)
        };
        if displaces && later.is_some_and(omitted) {
            return Verdict::Wait(Reason::Moved);
        }
        let succeeds = named && tick.silent.contains(&shard) && lost(view, owner);
        if succeeds && read.ended(owner) {
            return Verdict::Wait(Reason::Moved);
        }
        *writes -= 1;
        let surveyed = SurveyedReceipt(records.receipt_version);
        match (self.reconciler).designate_over(gate, &slot, volume, Some(surveyed)) {
            Ok(_) => Verdict::Advance,
            Err(error) => self.failed(error),
        }
    }
}

/// Whether the survey's records of a shard already show the refusal of its flip's witness (FLIP-ENTRY in
/// `zone_loop::replace`): the shard record names as spare the volume its receipt records as created, and that
/// volume's record names another shard or none, or the active volume's record names another shard. The witness
/// refuses `ForeignVolume` there ahead of every detach, call and write, so the step keeps no call of the tick
/// (`ZoneLoop::calls`) and runs on a tick whose budgets are spent (`ZoneLoop::free`). Its own reads still judge a
/// record that changed behind the survey.
fn disowned(held: &ShardRecords) -> bool {
    let shard = held.record.shard;
    if nameable(&held.active, shard).is_err() {
        return true;
    }
    let Some(Phase::Created(made)) = pending(held).map(|receipt| receipt.phase) else {
        return false;
    };
    let named = held.record.spare.is_some_and(|(spare, _)| spare == made);
    let spare = (held.spare.as_ref()).filter(|spare| spare.volume == made);
    named && spare.is_some_and(|spare| belongs(spare, shard).is_err())
}

fn contradicted(view: &ZoneView, held: &ShardRecords) -> bool {
    let Some(Phase::Created(made)) = pending(held).map(|receipt| receipt.phase) else {
        return false;
    };
    let (peers, stated) = (view.directory.peers(), stated(&view.hosts));
    let attaching =
        attacher(held).and_then(|host| Some((host, view.directory.host(host)?.instance)));
    if attaching.is_some_and(|(host, row)| misstated(&stated, host, row)) {
        return true;
    }
    if !held.record.spare.is_some_and(|(spare, _)| spare == made) {
        return false;
    }
    let (_, refused) = contradicted_rows(&held.active, &peers, &stated);
    let listing = view.listing(held.record.active);
    let listed = |instance: InstanceId| {
        listing.is_some_and(|ids| ids.iter().any(|id| id == instance.as_str()))
    };
    (refused.iter()).any(|&(instance, marked, _)| marked || listed(instance))
}
