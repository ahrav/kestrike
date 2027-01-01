//! Budgeted maintenance: one caller-scheduled call composes fill service,
//! one certification call, slot service, the expiry sweep and headroom
//! eviction under persistent cursors, and reports exact counts and flags.
//!
//! Stages, in the persistent cycle Fills, Certify, Reclaim, Expiry,
//! Headroom, one bounded unit each per call: fill service on a run of
//! shards' tables from the shard cursor, at most one certification call, slot
//! service on the volume (Reclaim), and
//! headroom steps in the volume's single domain. Reclaim, Expiry, and
//! Headroom run only when the volume has finished attaching. The Fills run covers every
//! shard the allowance funds beyond the minima of the stages still to run
//! in the call, at most once around the shards, so a call funded for the
//! whole run covers every shard and a smaller allowance covers a prefix and
//! leaves the cursor on the next shard.
//! Certification precedes Reclaim, so a
//! certificate completed in a cycle makes its retired records eligible for
//! that cycle's Reclaim. Reclaim is the slot service, whose two pass
//! cursors the close service shares. A Reclaim call the allowance cut short
//! leaves work only while the service found a parked mark or a retired slot
//! pending, so a volume with neither reports none.
//! Each stage's cursor advances after
//! its unit whatever the unit found, so ordinary service, certification or
//! close-service callers sharing the underlying cursors can never make a
//! stage repeat, and a caller that keeps funding calls reaches every stage
//! and shard in turn. A busy or poisoned inner gate is counted
//! and skipped, never waited on. The call stops in front of a stage its
//! allowance cannot fund, leaving the cursor there and naming the short
//! dimension in `stopped_by`.
//!
//! `more_work == false` means consecutive clean calls have accumulated
//! coverage of every shard's fill table: each clean call adds the tables its
//! Fills run covered, a call with work left starts the count over, and a
//! storage without an index counts each clean call as covering its one empty
//! table. A Reclaim stage whose service call counted a nonzero
//! `awaiting_journal` has work left. The count holds each parked resident
//! the call's park pass retired while a volume was attached, each
//! retired slot with no right or anchor left that `reusable` refused, and
//! each slot that an eviction retired while its anchor alone held it.
//! A later call's retired pass returns a
//! counted slot once no right or anchor remains and `reusable` admits its
//! position: service releases an anchor once the slot's retirement era lies
//! below the certified era. The count reads zero once the
//! open volume's metadata halts. A stage skipped for a missing clock sample (`clock_unavailable`)
//! or a poisoned gate (`contended`, `certify_stall`) leaves the call clean,
//! and the report keeps those observations separate. A call funded
//! for the whole Fills run reports done on its own, and each done starts a
//! new run, so a volume that falls short afterwards is examined within the
//! calls whose runs cover the shards again.
//!
//! Work. Every stage is CPU work, so a stage's minimum is CPU steps and its
//! operation and byte minima are zero: reclaiming an extent returns it to
//! the allocator and coalesces it. A Headroom step that forms the kept run
//! (KEPT-RUN) also reads up to `window::PASS` slot records and rereads the
//! records of up to 128 window holders at each decision, and the CPU
//! allowance is debited for none of these reads. The report's `operations` and
//! `transfer_bytes` are what the call debited from the operation and byte
//! allowances, zero for every stage, and `reclaimed_bytes` is the bytes of
//! the full charged extents (header, payload and padding) Reclaim returned
//! to the allocator's free set in this call; an extent the hold set takes
//! after a failed write adds no byte.
//!
//! Minimum. [`Storage::maintain_minimum`] is the root gate attempt plus the
//! largest stage minimum, derived from the configuration: fill service's
//! try and one record, certification's sighting and its minimum over the
//! registration records, Reclaim's [`Storage::service_minimum`] (which includes the
//! largest visit's return work once per service pass), and the removal minimum the expiry
//! sweep and eviction share (the selection controls and one visit) plus the
//! commit bundle, headroom adding its predicate read. A Reclaim visit of a
//! slot that holds an extent sequence
//! returns its last held extent; the final visit returns the last extent,
//! the block and the slot. Zero or less than the minimum refuses
//! before the root gate with nothing debited and no cursor moved.
//!
//! Held capacity never counts as headroom, promised units count as held,
//! and in-flight evictions count as headroom for LOW-UNITS and FREE-SLOTS.
//!
//! KEPT-RUN. The kept run is a high-water mark that starts at zero with the
//! storage's tables and lives in memory alone. Operations that raise it
//! under the pool gate: a claim of one extent that the allocator refuses for
//! no fit raises it to the claim's units and returns `PayloadFull`, a
//! builder's placement that finds no free run before moving any units raises
//! it to the units of the extent it waits for, and a warm load's fold raises
//! it to the units of the longest one-extent object it installed.
//! Warm loading sets the target before the first claim.
//!
//! FREE-SLOTS. A claim moves one slot from free to `Filling`, which leaves
//! the reading unchanged, and its publication moves the slot out of the
//! count. A claim that arrives while `f` slots are `Filling` and none is in
//! flight finds at least `min_free_slots - f` free slots when the reading
//! meets its threshold.
//!
//! A return increases `longest_run` only when the resulting contiguous free
//! range exceeds the previous longest run. Subsequent headroom decisions
//! count the victim's in-flight units. An eviction step
//! whose remaining members are all held stops without a victim.
//! Maintenance never claims a reservation:
//! reservation outcomes are unchanged.
//!
//! The stage loop runs each stage at most once; Expiry selects at most one
//! victim.
//!
//! Report readings, where `claimable_units == 0` means the free units sit
//! at or below the clean reserve `R` plus the escrow `U` of units promised
//! to builders: `claimable_units == 0` with detached extents and no
//! candidate, held by leases; `more_work` with `budget_exhausted`,
//! under-funded; `claimable_units == 0`, `in_flight_units > 0`, watermark met,
//! and the last certification stalled, grace blocked. The grace reading
//! and an eviction step that finds no candidate among held or detached
//! members set `blocked_by_readers_or_io`. Flags are computed from the
//! cursor and exact ledger state, except that the grace reading uses this
//! module's last certification call's outcome; the cumulative statistics
//! saturate and decide nothing. Neither `budget_exhausted` nor
//! `blocked_by_readers_or_io` is admission success.
//!
//! Close. The admission cutoff is read before each stage; a closed cutoff
//! stops the call with its report so far and `more_work`. A call on closed
//! storage delegates to [`Storage::close_service`] without taking this
//! module's gate, and the close service never takes it, so `Drained` still
//! follows only actual releases.
//!
//! Gates: this module's root gate and the close service's gate are the two
//! roots and never held together; under the root, exactly one of the pool
//! gate, a shard gate or the grace maintenance gate is held at a time, every one by a
//! single try, except that a removal's commit makes one pool-gate try under its shard gate when an in-flight pass
//! needs the member's entry. A panic under the root gate poisons it: later calls refuse
//! `Poisoned` until admission closes, after which they delegate to the close
//! service. A panic between inner gates poisons only the root, and
//! reservation, close and drain keep working; one under the pool gate or a shard
//! gate also poisons that gate, as any holder's panic does, and one under
//! the grace maintenance gate poisons it, so the next certification closes
//! admission.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::allocation::{AllocationId, RetireOutcome};
use super::attempt::{FILL_SERVICE_PER_RECORD, FillServiceError};
use super::budget::{BudgetDimension, WorkBudget, WorkKind};
use super::closing::{CloseError, ClosingReport};
use super::evict::{
    Admit, AllowanceRound, BESIDE, Commit, EvictError, EvictReport, HAND_PASS, SELECT_MIN,
    SweepWords,
};
use super::expire::Hands;
use super::fill;
use super::finalize::Phase;
use super::gate::{GateError, RootGate};
use super::os::Platform;
use super::owner::Storage;
use super::prefetch::hint_read;
use super::probe::{self, Primitive};
use super::recovery::LSN_SHIFT;
use super::release::{ServiceError, certify_minimum};
use super::runs::{Reading, RunWords, takes};
use super::volume::VolumeWatermarks;
use super::window::{Stepped, Window};
use crate::index::ShardIndex;

/// Steps the headroom stage pays to read its predicate under the selection
/// hold: one comparison.
pub(super) const PREDICATE_READ: usize = 1;

/// Steps the certify stage pays before its call: the era, the certificate
/// and the grace gate word, one visit each.
const CERTIFY_SIGHTING: usize = 3;

/// Steps the Fills run charges a shard without a fill table: the visit that
/// reads the shard's entry in the root image.
const ABSENT_TABLE: usize = 1;

const SUFFIX_QUEUE_HALF_A_BATCH_LEAVES_FREE: u64 = 2;

const KEPT_MOST: u32 = 64;

const UNPRESSED_VICTIMS: usize = 2;

/// Evictions owe a mark where the volume lacks more than one part in `OWED_PART` of it.
pub(crate) const OWED_PART: u64 = 8;

const FIT_MOST: u8 = 16;

const PROBE_EVERY: u64 = 16;

/// The stage the cursor stands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(usize)]
pub enum MaintainStage {
    #[default]
    Fills = 0,
    Certify = 1,
    /// Slot service: abandoned and retired records' extents return.
    Reclaim = 2,
    Expiry = 3,
    Headroom = 4,
}

impl MaintainStage {
    pub(super) const ALL: [Self; 5] = [
        Self::Fills,
        Self::Certify,
        Self::Reclaim,
        Self::Expiry,
        Self::Headroom,
    ];

    fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
}

/// The persistent stage cursors and the root gate, outside every mapping,
/// written only under that gate. A call ends its hold through the guard's
/// release alone, so the guard drops only when a stage panics, and the
/// gate's kind makes that drop poison it also in a call made by a thread
/// that was already unwinding.
pub(super) struct MaintainCursor {
    pub(super) gate: RootGate,
    pub(super) stage: AtomicUsize,
    fill_shard: AtomicUsize,
    /// Fill tables covered by the run of consecutive calls whose every unit
    /// finished with nothing left; the storage has no work only once such a
    /// run covered every shard.
    clean_cover: AtomicUsize,
    /// Whether the last certification call left the certificate below the
    /// era without advancing it: its pass still running, the certificate
    /// unmoved, or the grace gate poisoned. A busy grace gate does not
    /// count.
    certify_stalled: std::sync::atomic::AtomicBool,
    /// The run of headroom commits refused as `Poisoned` or `Corrupt` while
    /// the domain stayed short; any other commit or a domain that is not
    /// short resets it. Headroom keeps `more_work` set while the run is
    /// shorter than two passes over the domain's members.
    refused_commits: AtomicUsize,
    pub(super) allowance: AllowanceRound,
    pub(super) sweep: SweepWords,
    pub(super) horizon: super::horizon::Horizon,
    pub(super) restart_at_tail: std::sync::atomic::AtomicBool,
    /// After a failed read, a stage runs between attempts to complete the pending eviction.
    stages_first: std::sync::atomic::AtomicBool,
    /// `kept_limit` holds `1` until the Headroom stage's first reading, then
    /// stores each reading's `min_free_slots` capped at [`KEPT_MOST`].
    pub(super) kept_limit: std::sync::atomic::AtomicU32,
    /// `left_short` holds the [`DomainReport::lacks`] score from the last Headroom selection step.
    left_short: AtomicU64,
    fit: std::sync::atomic::AtomicU8,
    probe: AtomicU64,
    /// [`Preview::next`](super::evict::Preview) of the last preview with
    /// fewer than `FIT_MOST / 2` fitting candidates, or `u64::MAX`.
    preview: AtomicU64,
    pub(super) victims: [AtomicU64; BESIDE],
    pub(super) victim_at: AtomicUsize,
    /// Saturating totals over every call; they decide nothing.
    pub(super) evicted: AtomicU64,
    pub(super) expired: AtomicU64,
    pub(super) short_stages: AtomicU64,
    pub(super) evicted_units: AtomicU64,
    pub(super) by_place: AtomicU64,
    pub(super) hand_back: AtomicU64,
    /// The last oldest member whose commit was refused, as [`hand_back`](Self::hand_back) names one. While it stands
    /// at the tail the hand selects.
    pub(super) oldest_refused: AtomicU64,
    pub(super) refused: AtomicU64,
    pub(super) hand_backs: AtomicU64,
    pub(super) expiry_hands: Hands,
    pub(super) runs: RunWords,
    window: std::sync::Mutex<Window>,
    /// The inputs as the last open call left them; [`Storage::maintain_due`] compares them.
    seen: Seen,
}

impl MaintainCursor {
    pub(super) fn start() -> Self {
        Self {
            gate: RootGate::open(),
            stage: AtomicUsize::new(0),
            fill_shard: AtomicUsize::new(0),
            clean_cover: AtomicUsize::new(0),
            certify_stalled: std::sync::atomic::AtomicBool::new(false),
            refused_commits: AtomicUsize::new(0),
            allowance: AllowanceRound::none(),
            sweep: SweepWords::none(),
            horizon: super::horizon::Horizon::unknown(),
            restart_at_tail: std::sync::atomic::AtomicBool::new(false),
            stages_first: std::sync::atomic::AtomicBool::new(false),
            kept_limit: std::sync::atomic::AtomicU32::new(1),
            left_short: AtomicU64::new(0),
            fit: std::sync::atomic::AtomicU8::new(0),
            probe: AtomicU64::new(0),
            preview: AtomicU64::new(u64::MAX),
            victims: [const { AtomicU64::new(0) }; BESIDE],
            victim_at: AtomicUsize::new(0),
            evicted: AtomicU64::new(0),
            expired: AtomicU64::new(0),
            short_stages: AtomicU64::new(0),
            evicted_units: AtomicU64::new(0),
            by_place: AtomicU64::new(0),
            hand_back: AtomicU64::new(super::evict::NO_HAND_BACK),
            oldest_refused: AtomicU64::new(super::evict::NO_HAND_BACK),
            refused: AtomicU64::new(0),
            hand_backs: AtomicU64::new(0),
            expiry_hands: Hands::none(),
            runs: RunWords::none(),
            window: std::sync::Mutex::new(Window::idle()),
            seen: Seen::none(),
        }
    }

    pub(super) fn judged_under(&self, frontier: u64) {
        self.seen.under.store(frontier, Ordering::Relaxed);
    }

    pub(super) fn take_runs(&self, kept: u64, units: u64, extents: u64) {
        if takes(kept, units) {
            self.runs.taken.fetch_add(extents, Ordering::Relaxed);
        }
    }

    pub(super) fn window(&self) -> std::sync::MutexGuard<'_, Window> {
        self.window
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn fits(&self) -> bool {
        self.fit.load(Ordering::Relaxed) > 0
    }
}

/// The inputs that move between maintenance calls, each as the last open call left it.
struct Seen {
    /// `holds` tracks pool gate holds because the volume's tables change only while the gate is held. Its start,
    /// `u32::MAX`, marks the gate-hold input as changed for the first maintenance call.
    holds: std::sync::atomic::AtomicU32,
    /// Retired slots wait for the journal's durable `prefix`; `halted` ends that wait.
    under: AtomicU64,
    halted: std::sync::atomic::AtomicBool,
    /// The era, which each retirement raises, and the certificate, which releases anchors.
    era: AtomicU64,
    certified: AtomicU64,
    /// Marks that dropped owners parked for the slot service.
    marks: AtomicUsize,
    /// Slots the expiry sweep owes the index.
    owed: AtomicUsize,
    settled: std::sync::atomic::AtomicBool,
    more_work: std::sync::atomic::AtomicBool,
}

impl Seen {
    fn none() -> Self {
        Self {
            holds: std::sync::atomic::AtomicU32::new(u32::MAX),
            under: AtomicU64::new(0),
            halted: std::sync::atomic::AtomicBool::new(false),
            era: AtomicU64::new(0),
            certified: AtomicU64::new(0),
            marks: AtomicUsize::new(0),
            owed: AtomicUsize::new(0),
            settled: std::sync::atomic::AtomicBool::new(false),
            more_work: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

/// Cumulative statistics over every call. They saturate and decide nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaintainTotals {
    pub evicted: u64,
    pub expired: u64,
    /// Headroom stages whose selection hold read the domain short, whatever
    /// the stage then committed.
    pub short_stages: u64,
    pub evicted_units: u64,
    /// `placed` counts window steps that commit `Evicted`.
    pub placed: u64,
    pub refused: u64,
    pub hand_backs: u64,
}

/// What one stage's unit did in this call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StageReport {
    /// The stage ran its unit.
    pub ran: bool,
    /// Records, slots or members the unit visited.
    pub visited: usize,
    /// The unit finished its own work without a budget stop, a busy or
    /// poisoned gate, or an unavailable clock.
    ///
    /// Reclaim's work is its pending obligations, so a slot walk cut short
    /// with no parked mark or retired slot pending is done, and one that
    /// returned an extent ahead of its slot's final return, or whose
    /// service call counted a nonzero `awaiting_journal`, is not. A done
    /// Reclaim leaves retired slots possible: the count reads zero once the
    /// open volume's metadata halts, and rights and grace still hold slots.
    pub done: bool,
}

/// Why certification did not advance the certificate in this call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertifyStall {
    /// The grace maintenance gate was busy.
    Busy,
    /// The grace maintenance gate was poisoned; admission is closed.
    Poisoned,
    /// The pass is still in progress across calls.
    InProgress,
    /// A pass completed or was not needed, and the certificate did not
    /// move: a pinned reader holds grace, or nothing retired since.
    NoProgress,
}

/// The volume domain's exact state, read under the pool gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DomainReport {
    /// Whole free units of the volume. The units of in-flight extents join
    /// them when their extents return.
    pub free_units: u64,
    /// Free units in whole charges of the largest admitted object's first
    /// extent (63 units when that object spans several extents), read in the
    /// hold that reads `free_units`: each maximal free run of a part counts its
    /// largest multiple of that charge, so this is at most `free_units`, and a run
    /// shorter than the charge counts zero.
    pub placeable_units: u64,
    /// Units of the largest admitted object's first extent, the charge `placeable_units` counts in.
    pub charge_units: u64,
    /// The payload's units less `free_units`.
    pub used_units: u64,
    /// True when the volume's tables select eviction victims by place.
    pub ordered: bool,
    /// The clean reserve `R`, which every claim leaves free.
    pub reserve_units: u64,
    /// Units above the clean reserve and the escrow of units promised to
    /// builders, or zero when those cover the free units. A claim of `C`
    /// charged units passes the clean reserve check exactly when
    /// `C <= claimable_units`.
    pub claimable_units: u64,
    /// The escrow `U`: units promised to builders and not yet placed. Each
    /// placement takes its units from the free units and the escrow
    /// together, so headroom counts them as consumed.
    pub escrow_units: u64,
    /// Units of the extents committed removals hold in flight.
    pub in_flight_units: u64,
    /// Slots committed removals hold in flight.
    pub in_flight: usize,
    pub detached: usize,
    pub members: usize,
    pub low_units: u64,
    pub free_slots: usize,
    /// Slots in the `Filling` state: claimed and unpublished.
    pub filling_slots: usize,
    /// The fill rate can raise `min_free_slots` above the configured mark.
    pub min_free_slots: usize,
    /// An eviction mark is pending.
    pub pending_mark: bool,
    /// Units of retired objects not yet returned.
    pub retired_units: u64,
    /// The retired allowance `T`.
    pub retired_limit: u64,
    pub apart_units: u64,
    pub apart_limit: u64,
    pub read_limit: u64,
    /// The longest run of free units. On a volume of several parts, the longest indexed run inside one part, at most `2^24 - 1` units.
    pub longest_run: u64,
    /// KEPT-RUN's threshold in units.
    pub kept_run: u64,
    pub unfit_units: u64,
    pub late_units: u64,
    pub sweep_step: u64,
    pub sweep_taken: u32,
    pub runs_free: u64,
    pub runs_out: u64,
    pub runs_wanted: u64,
    /// `credit_units` measures the positive increase in `Reading::loose` over `base`. `base` starts at zero and
    /// records `Reading::loose` from the latest reading with `wanted == 1` or `missing == 0`.
    pub credit_units: u64,
}

impl DomainReport {
    /// The `low_units` check treats units promised to builders as consumed and credits units that in-flight evictions
    /// will return.
    fn low_short(&self) -> bool {
        self.counted_units() < self.low_units
    }

    /// Counting all `free_units` can mask a run shortage from LOW-UNITS when free space is fragmented.
    fn counted_units(&self) -> u64 {
        let whole = self.placeable_units + self.charge_units - 1;
        let free = if self.policy_keeps_runs() {
            whole.min(self.free_units)
        } else if self.runs_wanted > 1 && self.runs_short() {
            (whole + self.credit_units).min(self.free_units)
        } else {
            self.free_units.saturating_sub(self.unfit_units)
        };
        free.saturating_sub(self.escrow_units) + self.in_flight_units
    }

    /// The score accounts for shortfalls against `low_units` and `min_free_slots` after `slots` more evictions,
    /// of `units` units in all, join the evictions in flight.
    fn lacks(&self, units: u64, slots: usize) -> u64 {
        let slots = self.free_slots + self.filling_slots + self.in_flight + slots;
        let units = self.counted_units().saturating_add(units);
        self.low_units.saturating_sub(units) + self.min_free_slots.saturating_sub(slots) as u64
    }

    /// When `policy_keeps_runs` returns true, `low_short` uses `placeable_units` as its free-unit baseline.
    fn policy_keeps_runs(&self) -> bool {
        let payload_units = self.used_units + self.free_units;
        self.ordered && self.free_units <= payload_units / 32
    }

    /// LOW-UNITS treats `escrow_units` as consumed because builders have a claim on those units.
    fn units_short(&self) -> bool {
        self.low_short() || self.runs_short()
    }

    pub(super) fn runs_short(&self) -> bool {
        let free = (self.runs_free).max(u64::from(self.longest_run >= self.kept_run));
        self.kept_run != 0 && free + self.runs_out < self.runs_wanted.max(1)
    }

    /// A claim preserves free-slot headroom by moving one slot from free to `Filling`; publication consumes
    /// that credit.
    fn slots_short(&self) -> bool {
        self.free_slots + self.filling_slots + self.in_flight < self.min_free_slots
    }

    pub(crate) fn short(&self) -> bool {
        self.members > 0 && (self.units_short() || self.slots_short())
    }

    pub(super) fn pressed(&self) -> bool {
        self.longest_run < self.kept_run
            || 2 * self.free_slots < self.min_free_slots
            || 2 * self.free_units.saturating_sub(self.escrow_units) < self.low_units
    }

    /// True where the volume lacks more than one part in [`OWED_PART`] of its slots' or its units' mark, with the
    /// slots being filled and those of the evictions in flight counted as [`lacks`](Self::lacks) counts them.
    fn owes(&self, slots_mark: usize) -> bool {
        let slots = self.free_slots + self.filling_slots + self.in_flight;
        let over = |mark: u64, counted| mark.saturating_sub(counted) > mark.div_ceil(OWED_PART);
        over(slots_mark as u64, slots as u64) || over(self.low_units, self.counted_units())
    }

    /// True when `members * charge_units > 8 * used_units`: the mean member holds under an eighth of
    /// `charge_units`.
    fn members_small(&self) -> bool {
        self.members as u64 * self.charge_units > 8 * self.used_units
    }

    fn admit(&self) -> Admit {
        if !self.short() {
            return Admit::Rest;
        }
        let ahead = self.runs_wanted > 1 && self.runs_short();
        let counted =
            !ahead && self.low_short() && (self.policy_keeps_runs() || !self.members_small());
        if !self.runs_short() || self.slots_short() || counted {
            return Admit::Policy;
        }
        Admit::Place(u32::try_from(self.kept_run).unwrap_or(u32::MAX))
    }
}

/// The runs as one reading and the window stand, all under one hold on the pool gate.
struct Runs {
    kept: u64,
    free: u64,
    out: u64,
    wanted: u64,
    credit: u64,
    slots: usize,
}

impl Runs {
    fn stand(window: &Window, at: Reading) -> Self {
        let (out, wanted) = window.ahead.stand(&at);
        let wanted = match window.begun() {
            true => wanted.max(at.free + out + 1),
            false => wanted,
        };
        Self {
            kept: at.kept,
            free: at.free,
            out,
            wanted,
            credit: window.ahead.credit(&at),
            slots: window.ahead.slots(&at) as usize,
        }
    }
}

/// Exact identity removed by one maintenance stage. The allocation names
/// its slot and incarnation; the fingerprint names its index routing key.
/// A call's removals reach the sink of [`Storage::maintain_into`] in commit
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovedMember {
    pub fingerprint: u64,
    pub allocation: AllocationId,
}

/// What one open maintenance call did. Every count is this call's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MaintainReport {
    pub started_in: MaintainStage,
    /// Fill service on the shards the Fills run reached: `visited` counts
    /// the records examined over every reached table, and `done` holds when
    /// every table's unit finished without a budget stop, a busy or poisoned
    /// gate, or a malformed table.
    pub fills: StageReport,
    /// The count includes each shard reached by the Fills run in this call
    /// once, regardless of its decision: a table serviced, sighted all-Free,
    /// or found busy, poisoned or malformed, or a shard whose `F` is zero.
    pub fill_tables: usize,
    pub certify: StageReport,
    pub reclaim: StageReport,
    pub expiry: StageReport,
    pub headroom: StageReport,
    pub evicted: usize,
    /// Residents the sweep removed as expired.
    pub expired: usize,
    /// Pending eviction marks found stale when applied.
    pub stale_marks: usize,
    /// Inner gate attempts that found the gate busy or poisoned, fill or
    /// shard tables found malformed (their gate poisoned), commits
    /// refused `Contended`, and reads of the suffix queue by the Headroom
    /// stage that found the capture mutex held or poisoned.
    pub contended: usize,
    /// Evictions and expiries the tenure's suffix refused to record: the log is full, stalled, past its bound, not yet
    /// open or closed. The stage counts them as done with no more work, so a later call after the owner's rest
    /// retries them.
    pub suffix_refused: usize,
    /// Members, or residents the sweep stopped at, retained because a lease
    /// holds them.
    pub held: usize,
    /// Commits refused because the key's replacement attempt is current and
    /// undeparted.
    pub replacing: usize,
    /// Members, or residents the sweep stopped at, retained because they
    /// are not published.
    pub unpublished: usize,
    /// Parked retirements detached on sighting.
    pub detached_seen: usize,
    /// The headroom domain this call examined, as the stage's last pass
    /// read it under its selection hold.
    pub domain: Option<DomainReport>,
    pub certify_stall: Option<CertifyStall>,
    /// A stage still has work: the call stopped early, a unit stopped on its
    /// budget or met a busy gate, Reclaim returned an extent ahead of its
    /// slot's final return or counted a nonzero `awaiting_journal`, a pass
    /// is in progress, the expiry step
    /// reached a commit that removed, found its candidate already removed,
    /// was refused as replacing or met a busy shard, the examined domain is
    /// short and its run of `Poisoned` or `Corrupt` headroom commits spans
    /// fewer than two passes over its members, or the calls since the last
    /// such outcome, or since the last call that returned without it, have
    /// not yet covered every shard.
    ///
    /// Set when certification advances because covered anchors need slot
    /// service.
    pub more_work: bool,
    /// See the module's report readings: grace blocked with the volume held
    /// while evictions in flight keep `units_short` false, or no candidate
    /// among held or detached members.
    pub blocked_by_readers_or_io: bool,
    pub beyond_allowance: bool,
    pub window_resting: bool,
    /// The budget stopped execution before a stage or a repeated Headroom
    /// step.
    /// `budget_exhausted` equals `stopped_by.is_some()`.
    pub budget_exhausted: bool,
    /// The budget dimension that stopped execution before a stage or a
    /// repeated Headroom step.
    pub stopped_by: Option<BudgetDimension>,
    /// Bytes of the full charged extents (header, payload and padding)
    /// Reclaim returned to the allocator's free set in this call. An extent
    /// the hold set takes after a failed write adds no byte.
    pub reclaimed_bytes: usize,
    /// Storage commands this call debited from the operation allowance.
    pub operations: usize,
    /// Aligned transfer bytes this call debited from the byte allowance.
    pub transfer_bytes: usize,
    /// The clock gave the expiry step no sample; it skipped its stage.
    pub clock_unavailable: bool,
}

/// One removal step's retained members and mark counts, as the eviction and
/// expiry reports both carry them.
struct Retention {
    held: usize,
    unpublished: usize,
    detached_seen: usize,
    stale_marks: usize,
}

impl MaintainReport {
    /// The eviction and expiry stages share `Commit::Evicted`; `evicting`
    /// identifies which stage removed the member.
    fn tally(
        &mut self,
        kept: Retention,
        commit: Option<Commit>,
        evicting: bool,
        removed: &mut dyn FnMut(RemovedMember),
    ) {
        self.held += kept.held;
        self.unpublished += kept.unpublished;
        self.detached_seen += kept.detached_seen;
        self.stale_marks += kept.stale_marks;
        match commit {
            Some(Commit::Evicted {
                victim,
                fingerprint,
                ..
            }) => {
                if evicting {
                    self.evicted += 1;
                } else {
                    self.expired += 1;
                }
                removed(RemovedMember {
                    fingerprint,
                    allocation: victim,
                });
            }
            Some(Commit::Replacing) => self.replacing += 1,
            Some(Commit::Contended | Commit::Poisoned | Commit::Corrupt) => self.contended += 1,
            Some(Commit::History) => self.suffix_refused += 1,
            Some(Commit::Absent) | None => {}
        }
    }

    pub(crate) fn lets_turns_pass(&self) -> bool {
        let stalled = matches!(
            self.certify_stall,
            Some(CertifyStall::Busy | CertifyStall::Poisoned | CertifyStall::InProgress)
        );
        self.headroom.ran
            && self.expiry.done
            && self.expired == 0
            && !self.budget_exhausted
            && !self.clock_unavailable
            && self.contended == 0
            && !stalled
            && self.domain.is_some_and(|domain| !domain.runs_short())
    }
}

/// An open call's report, or the close service's once admission closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "every maintenance call returns its report by value; a boxed variant would allocate in each call"
)]
pub enum Maintained {
    Open(MaintainReport),
    Closed(ClosingReport),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintainDue {
    Now,
    /// The last open call exhausted the work available for its inputs, and each input holds the value that
    /// call recorded.
    Settled {
        more_work: bool,
    },
}

/// Why a maintenance call did nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintainError {
    /// The owner is finalizing or drained.
    NotLive,
    /// The storage was configured without watermarks.
    NotConfigured,
    /// Less than [`Storage::maintain_minimum`] remained; nothing debited.
    BudgetExhausted,
    /// Another call holds the root gate; the attempt is charged.
    Contended,
    /// A call that panicked poisoned the root gate; the attempt is charged.
    Poisoned,
    /// The closed-storage delegation's refusal. Its `BudgetExhausted`,
    /// `Contended` and `Poisoned` concern the close service's allowance and
    /// gate, not this module's.
    Close(CloseError),
}

#[cfg(test)]
thread_local! {
    /// Runs before each stage with the stage about to run, so a test can
    /// close admission or panic at a stage boundary.
    pub(super) static INTERPOSE_BEFORE_STAGE: std::cell::Cell<Option<fn(MaintainStage)>> =
        const { std::cell::Cell::new(None) };
    /// Runs once before headroom's selection takes the pool gate, so a test
    /// can change the volume's capacity under the stage's feet.
    pub(super) static INTERPOSE_BEFORE_HEADROOM_SELECT: std::cell::Cell<Option<fn()>> =
        const { std::cell::Cell::new(None) };
    /// While set, every Headroom step reads the domain whole, so a test can hold a history against itself.
    pub(super) static READ_WHOLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Headroom steps on this thread that carried an earlier step's reading.
    pub(super) static CARRIED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl<P: Platform> Storage<P> {
    /// One budgeted maintenance call; see the module documentation.
    ///
    /// # Errors
    ///
    /// [`MaintainError`]: `NotLive`, `NotConfigured` and `BudgetExhausted`
    /// change nothing and debit nothing; `Contended` and `Poisoned` debit
    /// the root gate attempt only.
    // Forced inline, as `maintain_into` is: the open report is a local of the
    // caller's frame, the stages write it there through `&mut`, and
    // `Maintained::Open` is built from it there.
    #[inline(always)]
    pub fn maintain(&self, budget: &mut WorkBudget) -> Result<Maintained, MaintainError> {
        let mut report = MaintainReport::default();
        Ok(match self.maintain_into(budget, &mut report, |_| {})? {
            None => Maintained::Open(report),
            Some(closing) => Maintained::Closed(closing),
        })
    }

    /// [`maintain`](Self::maintain) for a caller that keeps the open report
    /// in its own frame and follows each removal. An open call writes its
    /// counts into `report` and returns `None`. A call on closed storage
    /// returns the close service's report and leaves `report` unchanged.
    /// `report` must equal [`MaintainReport::default`] on entry; debug builds
    /// assert it.
    ///
    /// `report` records counts; `removed` receives each member's identity.
    /// It runs once for each member an open call removes, in the call's
    /// execution order, under the root gate with every inner gate released,
    /// so `report.evicted + report.expired` counts its runs. The budget
    /// bounds the number of removals; `report` has fixed size.
    ///
    /// # Errors
    ///
    /// As `maintain`; `report` is then unchanged and `removed` has not run.
    // Forced inline: within `maintain`, a successful open call returns the
    // constant `Ok(None)` and a successful closed call returns `Ok(Some(_))`,
    // so the optimizer resolves that match at each return and the open path
    // builds `Maintained::Open` from the report in the frame of `maintain`'s
    // caller.
    #[inline(always)]
    pub(crate) fn maintain_into(
        &self,
        budget: &mut WorkBudget,
        report: &mut MaintainReport,
        mut removed: impl FnMut(RemovedMember),
    ) -> Result<Option<ClosingReport>, MaintainError> {
        debug_assert_eq!(*report, MaintainReport::default());
        if self.phase() != Phase::Live {
            return Err(MaintainError::NotLive);
        }
        if self.is_closed() {
            return self
                .close_service(budget)
                .map(Some)
                .map_err(MaintainError::Close);
        }
        self.maintain_open(budget, report, &mut removed)?;
        Ok(None)
    }

    /// The open call of [`maintain`](Self::maintain) on a live storage whose
    /// admission the caller read open: takes the root gate and runs the
    /// stages, writing this call's counts into `report`, which arrives equal
    /// to [`MaintainReport::default`].
    ///
    /// # Errors
    ///
    /// `NotConfigured`, `BudgetExhausted`, `Contended` or `Poisoned`, as
    /// `maintain` documents them; `report` is then unchanged.
    fn maintain_open(
        &self,
        budget: &mut WorkBudget,
        report: &mut MaintainReport,
        removed: &mut dyn FnMut(RemovedMember),
    ) -> Result<(), MaintainError> {
        let Some(marks) = self.pool.watermarks() else {
            return Err(MaintainError::NotConfigured);
        };
        let minima = self.stage_minima();
        budget
            .preflight(self.maintain_minimum())
            .map_err(|_| MaintainError::BudgetExhausted)?;
        let apart = self.apart_steps();
        budget
            .debit(WorkKind::CoordinationAttempt)
            .expect("the preflight covered the root attempt");
        let guard = self.maintain.gate.try_lock().map_err(|error| match error {
            GateError::Contended => MaintainError::Contended,
            GateError::Poisoned => MaintainError::Poisoned,
        })?;
        let cursor = &self.maintain;
        let io_before = (budget.operations_used(), budget.bytes_used());
        let mut held = budget.withhold(apart);
        let mut stage = MaintainStage::ALL[cursor.stage.load(Ordering::Relaxed)];
        report.started_in = stage;
        if !self.readiness.attach_unfinished() {
            self.leave_stage(budget, report, removed);
        }
        let mut pressed = false;
        // Headroom removal steps reuse the expiry stage's last clock sample when available.
        let mut sampled = None;
        let mut whole = true;
        for position in 0..MaintainStage::ALL.len() {
            #[cfg(test)]
            if let Some(interpose) = INTERPOSE_BEFORE_STAGE.with(std::cell::Cell::get) {
                interpose(stage);
            }
            // This read pairs with no second location: a stage that runs
            // past a close it did not see is one that started before the
            // close, and its own cutoff checks decide as they would then.
            // `Relaxed` spares each stage the AArch64 `SeqCst` load's wait
            // for the previous stage's gate release to drain; the cutoff
            // never clears, so a closed read stops correctly.
            if self.closed().load(Ordering::Relaxed) {
                report.more_work = true;
                whole = false;
                break;
            }
            let deferred =
                matches!(stage, MaintainStage::Headroom) && report.expired != 0 && !pressed;
            // A stage's operation and byte minima are zero, so only CPU can
            // leave it short.
            if !deferred && budget.remaining() < minima[stage as usize] {
                report.budget_exhausted = true;
                report.stopped_by = Some(BudgetDimension::Cpu);
                report.more_work = true;
                whole = false;
                break;
            }
            match stage {
                MaintainStage::Reclaim | MaintainStage::Expiry | MaintainStage::Headroom
                    if self.readiness.attach_unfinished() => {}
                MaintainStage::Fills => {
                    // The stages still to run in this call keep their minima,
                    // so the run funds shards from the allowance above them.
                    let reserve = (position + 1..MaintainStage::ALL.len())
                        .map(|later| minima[stage_at(report.started_in, later) as usize])
                        .sum();
                    self.fill_stage(reserve, budget, report);
                }
                MaintainStage::Certify => self.certify_stage(budget, report),
                MaintainStage::Reclaim => {
                    budget.restore(held);
                    whole &= self.reclaim_stage(budget, report);
                    held = budget.withhold(apart);
                }
                MaintainStage::Expiry => {
                    (pressed, sampled) =
                        self.expiry_stage(minima[stage as usize], budget, report, removed);
                }
                // Headroom evicts to preserve capacity for new fills only while the pool accepts them.
                MaintainStage::Headroom if self.pool.fills_stopped() => {}
                MaintainStage::Headroom if deferred => {
                    report.more_work = true;
                }
                MaintainStage::Headroom => {
                    let minimum = minima[stage as usize];
                    self.headroom_stage(marks, (minimum, sampled), budget, report, removed);
                }
            }
            stage = stage.next();
            cursor.stage.store(stage as usize, Ordering::Relaxed);
        }
        budget.restore(held);
        if stage == MaintainStage::Headroom && report.headroom.ran {
            (cursor.stage).store(MaintainStage::Expiry as usize, Ordering::Relaxed);
        }
        // A clean call adds the tables its Fills run covered, one for a
        // storage without an index, and done needs the run to cover every
        // shard; each done starts a new run.
        let clean = if report.more_work {
            0
        } else {
            cursor
                .clean_cover
                .load(Ordering::Relaxed)
                .saturating_add(report.fill_tables.max(1))
        };
        let done = clean >= self.cover();
        cursor
            .clean_cover
            .store(if done { 0 } else { clean }, Ordering::Relaxed);
        report.more_work = !done;
        self.see(whole && self.settled(report), !report.reclaim.done);
        saturating_add(&cursor.evicted, report.evicted);
        saturating_add(&cursor.expired, report.expired);
        report.operations = budget.operations_used() - io_before.0;
        report.transfer_bytes = budget.bytes_used() - io_before.1;
        guard.release();
        Ok(())
    }

    fn settled(&self, report: &MaintainReport) -> bool {
        let eras = self.eras();
        let certified = match report.certify_stall {
            Some(CertifyStall::NoProgress) => true,
            None => report.started_in != MaintainStage::Reclaim,
            Some(_) => false,
        } && eras.era.load(Ordering::Relaxed)
            <= eras.certified.load(Ordering::Relaxed);
        let stages = [
            report.fills,
            report.certify,
            report.reclaim,
            report.expiry,
            report.headroom,
        ];
        stages.iter().all(|stage| stage.ran)
            && report.fills.done
            && report.fill_tables.max(1) >= self.cover()
            && certified
            && report.expiry.done
            && report.expiry.visited == 0
            && report.headroom.done
            && report.domain.is_some_and(|domain| !domain.short())
            && report.evicted + report.expired + report.stale_marks + report.detached_seen == 0
            && report.contended == 0
            && !report.clock_unavailable
            && !self.pool.pending_mark().is_pending()
    }

    /// The caller's root gate guard serializes writes to the input snapshot.
    fn see(&self, settled: bool, more_work: bool) {
        let seen = &self.maintain.seen;
        seen.settled.store(settled, Ordering::Relaxed);
        seen.more_work.store(more_work, Ordering::Relaxed);
        let words = self.pool.journal_words();
        let eras = self.eras();
        let pool = &self.pool;
        let holds = u32::from(pool.holds.load(Ordering::Relaxed));
        seen.holds.store(holds, Ordering::Relaxed);
        seen.halted
            .store(words.halted.load(Ordering::Relaxed), Ordering::Relaxed);
        seen.era
            .store(eras.era.load(Ordering::Relaxed), Ordering::Relaxed);
        seen.certified
            .store(eras.certified.load(Ordering::Relaxed), Ordering::Relaxed);
        let marks = pool.telemetry().pending_marks.load(Ordering::Relaxed);
        seen.marks.store(marks, Ordering::Relaxed);
        seen.owed
            .store(pool.sweep_owed.load(Ordering::Relaxed), Ordering::Relaxed);
    }

    pub(crate) fn set_large_places(&self, places: u32) {
        (self.maintain.runs.large_places).store(places, Ordering::Relaxed);
    }

    /// The fill rate can raise the free-slot mark above its configured value, up to `most` slots.
    pub(crate) fn follow_fills(&self, most: usize) {
        (self.maintain.runs.slots_most).store(most as u64, Ordering::Relaxed);
    }

    pub fn await_runs(&self, waiting: u32, refused: u64, now_us: u64) {
        self.maintain
            .runs
            .refused_run
            .fetch_max(refused, Ordering::Relaxed);
        self.maintain
            .runs
            .awaited_us
            .store(now_us, Ordering::Relaxed);
        self.maintain.runs.waiters.store(waiting, Ordering::Relaxed);
    }

    /// A waiter waits for a run when the kept run has at least one unit and the body needs more than half its
    /// units; otherwise the waiter waits for units.
    pub fn takes_run(&self, units: u64) -> bool {
        takes(self.pool.telemetry().kept_run(), units)
    }

    pub(crate) fn names_runs(&self, names: bool) {
        self.maintain.window().names_runs(names);
    }

    /// Asks the suffix log to seal early the block of the run that the last of `waiting` uploads waits for
    /// ([`Ahead::awaited`](super::runs::Ahead::awaited)), once for each block. A call that finds the capture mutex held
    /// asks nothing, and the next call asks again.
    pub(crate) fn hasten_returns(&self, waiting: u32) {
        let ahead = &mut self.maintain.window().ahead;
        if let Some(block) = ahead.awaited(u64::from(waiting))
            && self.with_suffix_counted(|log| log.hasten(block)).is_ok()
        {
            ahead.hastened(block);
        }
    }

    pub fn maintain_due(&self) -> MaintainDue {
        let Some(pool) = self.live_pool() else {
            return MaintainDue::Now;
        };
        let seen = &self.maintain.seen;
        if self.closed().load(Ordering::Relaxed)
            || !seen.settled.load(Ordering::Relaxed)
            || pool.failed_writes.asks()
            || pool.tail_units().owed() != 0
        {
            return MaintainDue::Now;
        }
        let words = pool.journal_words();
        let eras = self.eras();
        let moved = u32::from(pool.holds.load(Ordering::Relaxed))
            != seen.holds.load(Ordering::Relaxed)
            || (seen.more_work.load(Ordering::Relaxed)
                && words
                    .prefix
                    .load(Ordering::Relaxed)
                    .min(self.returns.certain.load(Ordering::Relaxed))
                    != seen.under.load(Ordering::Relaxed))
            || words.halted.load(Ordering::Relaxed) != seen.halted.load(Ordering::Relaxed)
            || eras.era.load(Ordering::Relaxed) != seen.era.load(Ordering::Relaxed)
            || eras.certified.load(Ordering::Relaxed) != seen.certified.load(Ordering::Relaxed)
            || pool.telemetry().pending_marks.load(Ordering::Relaxed)
                != seen.marks.load(Ordering::Relaxed)
            || pool.sweep_owed.load(Ordering::Relaxed) != seen.owed.load(Ordering::Relaxed);
        match moved {
            true => MaintainDue::Now,
            // An eviction that an upload refused is tried again behind a timed rest, which follows `more_work: false`.
            false => MaintainDue::Settled {
                more_work: seen.more_work.load(Ordering::Relaxed)
                    && pool.failed_writes.leaving(0).is_none(),
            },
        }
    }

    /// An open call requires an allowance of at least the root gate attempt plus the largest stage minimum plus
    /// [`apart_steps`](Self::apart_steps).
    pub fn maintain_minimum(&self) -> usize {
        self.stage_minima()
            .into_iter()
            .fold(0, usize::max)
            .checked_add(1 + self.apart_steps())
            .expect("validation bounds every stage minimum below usize::MAX")
    }

    pub(crate) fn maintain_steps(&self, multiple: usize) -> usize {
        let apart = self.apart_steps();
        (self.maintain_minimum() - apart)
            .saturating_mul(multiple)
            .saturating_add(apart)
    }

    /// Victims evicted, residents expired, short headroom stages and the
    /// evicted victims' units over every call, saturating.
    pub fn maintain_totals(&self) -> MaintainTotals {
        MaintainTotals {
            evicted: self.maintain.evicted.load(Ordering::Relaxed),
            expired: self.maintain.expired.load(Ordering::Relaxed),
            short_stages: self.maintain.short_stages.load(Ordering::Relaxed),
            evicted_units: self.maintain.evicted_units.load(Ordering::Relaxed),
            placed: self.maintain.by_place.load(Ordering::Relaxed),
            refused: self.maintain.refused.load(Ordering::Relaxed),
            hand_backs: self.maintain.hand_backs.load(Ordering::Relaxed),
        }
    }

    /// The exact state of the volume's domain, read under the pool gate,
    /// which this waits for like [`pool_report`](Self::pool_report); `None`
    /// for an owner that is not live, a storage configured without
    /// watermarks, or a poisoned gate.
    ///
    /// # Panics
    ///
    /// When the read finds the volume's tables malformed; the panic poisons
    /// the gate, also on a thread that was already unwinding.
    pub fn domain_report(&self) -> Option<DomainReport> {
        let live = self.live_pool()?;
        let marks = live.watermarks()?;
        // The read's return ends the hold through `release`, so its drop is a
        // panic of the read, and that drop poisons the gate also in a report
        // made by a thread that was already unwinding.
        let mut access = live.lock()?.poison_on_unwind();
        let report = self.read_domain(&mut access.tables(), marks);
        access.release();
        Some(report)
    }

    /// Fill tables a clean run must cover before the storage reports no more
    /// work: every shard's, and at least one.
    fn cover(&self) -> usize {
        self.index()
            .map_or(0, |index| index.geometry.shards().len())
            .max(1)
    }

    /// Each stage's minimum, indexed by the stage's discriminant. Every term
    /// is configuration read from no mapping, so the minimum is answered in
    /// every phase, a drained owner's included.
    pub(super) fn stage_minima(&self) -> [usize; MaintainStage::ALL.len()] {
        let removal = PREDICATE_READ + SELECT_MIN + self.commit_bundle();
        [
            1 + FILL_SERVICE_PER_RECORD,
            CERTIFY_SIGHTING + certify_minimum(self.root_image.registrations.len()),
            self.service_minimum() - self.apart_steps(),
            removal,
            removal,
        ]
    }

    // Each stage is its own function, so a call that runs few stages saves
    // and spills only for those stages.
    /// The Fills run: fill service on each shard from the shard cursor, at
    /// most once around. The first shard needs only the stage's minimum and
    /// its pass may spend from the whole allowance. `reserve` covers the
    /// remaining stages in this call, and the run enters each later shard
    /// only while the allowance above `reserve` pays for that shard:
    /// [`ABSENT_TABLE`] for a shard whose `F` is zero, or the table's
    /// [`pass_bound`]. A sighting runs only when that allowance also pays for
    /// the following pass, so each later shard preserves the reserve. A table
    /// whose header names an occupied record goes straight to its pass, which
    /// a sighting would find it owes.
    #[inline(never)]
    fn fill_stage(&self, reserve: usize, budget: &mut WorkBudget, report: &mut MaintainReport) {
        report.fills.ran = true;
        let shards = self
            .index()
            .map_or(0, |index| index.geometry.shards().len());
        if shards == 0 {
            report.fills.done = true;
            return;
        }
        let mut done = true;
        let mut at = self.maintain.fill_shard.load(Ordering::Relaxed);
        if at >= shards {
            at = 0;
        }
        let mut words = self.fill_words(ShardIndex(at));
        while report.fill_tables < shards {
            let decision = words.map_or(ABSENT_TABLE, |(words, _)| pass_bound(words.len()));
            if report.fill_tables > 0 && budget.remaining() < reserve.saturating_add(decision) {
                break;
            }
            let shard = ShardIndex(at);
            at = if at + 1 == shards { 0 } else { at + 1 };
            let table = words;
            words = self.fill_words(ShardIndex(at));
            if let Some((next, _)) = words {
                hint_read(next.as_ptr().cast());
            }
            report.fill_tables += 1;
            let Some((table, occupied)) = table else {
                probe::note(Primitive::Load);
                budget
                    .debit_n(WorkKind::Visit, ABSENT_TABLE)
                    .expect("the stage minimum or the entry check funded the absent table");
                continue;
            };
            if !occupied && let Some(records) = sight_free(table, reserve, budget) {
                report.fills.visited += records;
                continue;
            }
            match self.service_fills(shard, 1, budget) {
                Ok(served) => {
                    report.fills.visited += served.examined;
                    done &= !served.budget_exhausted;
                    report.more_work |= served.budget_exhausted;
                }
                Err(FillServiceError::Corrupt(served)) => {
                    report.fills.visited += served.examined;
                    report.contended += 1;
                    done = false;
                }
                Err(error) => {
                    report.contended += 1;
                    report.more_work |= error == FillServiceError::Contended;
                    done = false;
                }
            }
        }
        self.maintain.fill_shard.store(at, Ordering::Relaxed);
        report.fills.done = done;
    }

    /// The state words of `shard`'s fill table and whether its header names an
    /// occupied record, or `None` for a shard with `F = 0`.
    fn fill_words(&self, shard: ShardIndex) -> Option<(&[AtomicU64], bool)> {
        let table = self.fill_table(shard)?;
        // SAFETY: the storage is live under the root gate, `table` is one of
        // its root image's tables, and the run reads only the shared words.
        let view = unsafe { self.fill_view(table) };
        Some((view.states, view.control.top.load(Ordering::Relaxed) != 0))
    }

    /// The result indicates whether slot service completed the work possible with unchanged inputs.
    #[inline(never)]
    fn reclaim_stage(&self, budget: &mut WorkBudget, report: &mut MaintainReport) -> bool {
        report.reclaim.ran = true;
        match self.service(budget) {
            Ok(served) => {
                report.reclaim.visited = served.visited;
                // A pass cut short leaves work only while an obligation was
                // pending, and an extent returned ahead of its slot's final
                // return leaves that slot for a later visit.
                // A slot the park pass retired while a volume was attached,
                // or a retired slot with no right or anchor left that
                // `reusable` refused,
                // returns at a later call's retired pass once no right or
                // anchor remains and `reusable` admits its position, so
                // it leaves work; the count is zero once the open volume's
                // metadata halts.
                let unfinished = (served.budget_exhausted && served.pending)
                    || served.partial != 0
                    || served.awaiting_journal != 0
                    || served.tail_units_left != 0;
                report.reclaim.done = !unfinished;
                report.reclaimed_bytes = served.reclaimed_bytes;
                report.more_work |= unfinished;
                let cut = served.budget_exhausted && served.pending;
                let waits = served.awaiting_journal == 0 || served.visited == 0;
                !cut && served.partial == 0
                    && served.held == 0
                    && served.tail_units_left == 0
                    && waits
            }
            Err(ServiceError::Gate(error)) => {
                report.contended += 1;
                report.more_work |= error == GateError::Contended;
                false
            }
            Err(_) => {
                report.more_work = true;
                false
            }
        }
    }

    #[inline(never)]
    fn certify_stage(&self, budget: &mut WorkBudget, report: &mut MaintainReport) {
        report.certify.ran = true;
        // Read on this thread before the call, so coherence places it no
        // later than any certificate the call publishes.
        let eras = self.eras();
        let before = eras.certified.load(Ordering::Relaxed);
        // The certificate never exceeds the era and a pass begins only above
        // the certificate, so an era read at or below it has no retirement to
        // certify and no pass in progress: the stage decides from these two
        // reads and the gate word, charged as three visits whether the gate
        // word is read, and takes the grace gate only to find the poisoning
        // that closes admission. A retirement the era read misses is
        // certified by a later call.
        let gate = self.maintenance_gate();
        probe::note_n(Primitive::Load, CERTIFY_SIGHTING);
        budget
            .debit_n(WorkKind::Visit, CERTIFY_SIGHTING)
            .expect("the stage minimum covered the sighting");
        if eras.era.load(Ordering::Relaxed) <= before && !gate.is_poisoned() {
            report.certify.done = true;
            report.certify_stall = Some(CertifyStall::NoProgress);
            self.maintain
                .certify_stalled
                .store(false, Ordering::Relaxed);
            return;
        }
        let stall = match self.certify(budget) {
            Ok(certified) => {
                report.certify.visited = certified.visited;
                report.certify.done = certified.certified.is_some();
                match certified.certified {
                    None => Some(CertifyStall::InProgress),
                    Some(era) if era == before => Some(CertifyStall::NoProgress),
                    Some(_) => None,
                }
            }
            Err(ServiceError::Gate(GateError::Contended)) => {
                report.contended += 1;
                report.more_work = true;
                Some(CertifyStall::Busy)
            }
            Err(ServiceError::Gate(GateError::Poisoned)) => {
                report.contended += 1;
                Some(CertifyStall::Poisoned)
            }
            Err(_) => Some(CertifyStall::InProgress),
        };
        report.more_work |= matches!(stall, None | Some(CertifyStall::InProgress));
        report.certify_stall = stall;
        // A busy grace gate means another certifier is running, which may be
        // progress. Any other stall blocks recovery only while a retirement
        // is still uncertified: the certificate lies below the era.
        // Both loads feed only this advisory reading, so they are relaxed: a
        // stale pair can misread one call's stall, which the next call
        // corrects, while an acquire load would wait, on AArch64, for a
        // release store the call just made, such as the grace gate's, to
        // drain.
        let uncertified = eras.certified.load(Ordering::Relaxed) < eras.era.load(Ordering::Relaxed);
        self.maintain.certify_stalled.store(
            uncertified && stall.is_some() && stall != Some(CertifyStall::Busy),
            Ordering::Relaxed,
        );
    }

    #[inline(never)]
    fn leave_stage(
        &self,
        budget: &mut WorkBudget,
        report: &mut MaintainReport,
        removed: &mut dyn FnMut(RemovedMember),
    ) {
        let Some(live) = self.live_pool() else {
            return;
        };
        let stages_first = &self.maintain.stages_first;
        let tries = !stages_first.swap(false, Ordering::Relaxed);
        let mut from = 0;
        while let Some((at, bits, slot, low)) = live.failed_writes.leaving(from) {
            if !tries {
                report.more_work |= live.failed_writes.asks();
                return;
            }
            stages_first.store(true, Ordering::Relaxed);
            from = at + 1;
            let kept = Retention {
                held: 0,
                unpublished: 0,
                detached_seen: 0,
                stale_marks: 0,
            };
            match self.leave_step((slot, low), budget) {
                // The owner's rest ends ahead of the next try, which finds an upload that ended.
                Ok(commit @ Some(Commit::Replacing)) => {
                    report.tally(kept, commit, true, removed);
                    live.failed_writes.tried(at, bits, true);
                }
                Ok(commit @ Some(Commit::Contended | Commit::History)) => {
                    report.tally(kept, commit, true, removed);
                    live.failed_writes.tried(at, bits, false);
                    report.more_work = true;
                }
                Ok(commit) => {
                    report.tally(kept, commit, true, removed);
                    live.failed_writes.left(at, bits);
                }
                Err(_) => {
                    live.failed_writes.tried(at, bits, false);
                    report.more_work = true;
                    return;
                }
            }
        }
    }

    #[inline(never)]
    fn expiry_stage(
        &self,
        minimum: usize,
        budget: &mut WorkBudget,
        report: &mut MaintainReport,
        removed: &mut dyn FnMut(RemovedMember),
    ) -> (bool, Option<u64>) {
        report.expiry.ran = true;
        let mut pressed = false;
        let mut sampled = None;
        loop {
            let swept = match self.expire_step(budget) {
                Ok(swept) => swept,
                Err(error) => {
                    report.contended += 1;
                    report.more_work |= error == EvictError::Gate(GateError::Contended);
                    return (pressed, sampled);
                }
            };
            pressed |= swept.pressed;
            sampled = swept.sampled;
            report.expiry.visited += swept.visited;
            report.expiry.done = !swept.budget_exhausted
                && !swept.clock_unavailable
                && !matches!(
                    swept.commit,
                    Some(Commit::Contended | Commit::Poisoned | Commit::Corrupt)
                );
            report.clock_unavailable |= swept.clock_unavailable;
            report.tally(
                Retention {
                    held: swept.held,
                    unpublished: swept.unpublished,
                    detached_seen: swept.detached_seen,
                    stale_marks: swept.stale_marks,
                },
                swept.commit,
                false,
                removed,
            );
            // A removal that happened, here or by another caller, or
            // may happen soon leaves more to sweep, as the sweep stopped
            // at its candidate; a poisoned or malformed shard never will.
            let pending = matches!(
                swept.commit,
                Some(
                    Commit::Evicted { .. } | Commit::Absent | Commit::Replacing | Commit::Contended
                )
            );
            report.more_work |= swept.budget_exhausted || pending;
            let recorded = matches!(
                swept.commit,
                Some(Commit::Evicted {
                    retirement: RetireOutcome::Recorded,
                    ..
                })
            );
            let again = recorded
                && !self.closed().load(Ordering::Relaxed)
                && !self.maintain.window().chosen()
                && self.queue_admits_repeat() == Ok(true)
                && budget.remaining() >= minimum;
            if !again {
                return (pressed, sampled);
            }
        }
    }

    /// `report.headroom.done` describes the final step.
    #[inline(never)]
    fn headroom_stage(
        &self,
        marks: VolumeWatermarks,
        (minimum, sampled): (usize, Option<u64>),
        budget: &mut WorkBudget,
        report: &mut MaintainReport,
        removed: &mut dyn FnMut(RemovedMember),
    ) {
        report.headroom.ran = true;
        #[cfg(test)]
        if let Some(interpose) = INTERPOSE_BEFORE_HEADROOM_SELECT.with(std::cell::Cell::take) {
            interpose();
        }
        let left = self.maintain.left_short.load(Ordering::Relaxed);
        let mut first = true;
        let mut hand_left = HAND_PASS;
        let mut still = 0;
        loop {
            report.headroom.done = false;
            // The predicate is read under the selection hold, so an extent or a
            // slot freed before the hold is counted before a victim is chosen,
            // and a busy gate costs the attempt alone.
            let mut short = false;
            let admit = |tables: &mut super::tables::Tables<'_>, budget: &mut WorkBudget| {
                budget
                    .debit(WorkKind::Comparison)
                    .expect("the stage minimum covered the predicate read");
                let read = match report.domain.as_mut() {
                    Some(read) if self.carries(tables, read, still) => {
                        self.read_counters(tables, read);
                        // A refund takes no gate, so the two samples of the escrow can differ.
                        debug_assert_eq!(
                            *read,
                            DomainReport {
                                escrow_units: read.escrow_units,
                                claimable_units: read.claimable_units,
                                ..self.read_domain(tables, marks)
                            },
                            "a claim or a return passed between two steps of one stage"
                        );
                        #[cfg(test)]
                        CARRIED.set(CARRIED.get() + 1);
                        read
                    }
                    _ => {
                        let (runs, tail) = self.turn_runs(tables, marks);
                        still = tail;
                        report.domain.insert(self.domain_over(tables, marks, runs))
                    }
                };
                let step = self.inserted();
                let due =
                    step.wrapping_sub(self.maintain.probe.load(Ordering::Relaxed)) >= PROBE_EVERY;
                if !read.ordered && read.late_units > 1 && !self.maintain.fits() && due {
                    self.maintain.probe.store(step, Ordering::Relaxed);
                    let from = self.maintain.preview.load(Ordering::Relaxed);
                    let preview = self.candidates_fit(tables, read.late_units, FIT_MOST, from);
                    let passed = preview.fit >= FIT_MOST / 2;
                    if passed {
                        self.maintain.fit.store(preview.fit, Ordering::Relaxed);
                        read.unfit_units = tables.short_units(read.late_units);
                        if preview.first != super::policy::POLICY_NONE {
                            tables.queue().set_hand(preview.first);
                        }
                    }
                    let next = if passed { u64::MAX } else { preview.next };
                    self.maintain.preview.store(next, Ordering::Relaxed);
                }
                short = read.short();
                let limit = u32::try_from(marks.min_free_slots).unwrap_or(u32::MAX);
                let limit = limit.min(KEPT_MOST);
                self.maintain.kept_limit.store(limit, Ordering::Relaxed);
                let met = !short && read.longest_run >= read.kept_run;
                if met {
                    tables.domain.bound_since = 0;
                }
                if read.kept_run != 0 && !read.runs_short() {
                    self.maintain.window().end();
                } else if read.policy_keeps_runs() {
                    self.maintain.window().leave();
                }
                let admit = match read.admit() {
                    Admit::Place(_) if read.low_short() && self.maintain.window().resting() => {
                        if first {
                            self.maintain.window().rested();
                        }
                        Admit::Policy
                    }
                    admit => admit,
                };
                match admit {
                    Admit::Policy if read.owes(marks.min_free_slots) => Admit::Owed,
                    admit => admit,
                }
            };
            let evicted = match self.removal_step(budget, (hand_left, sampled), admit) {
                Ok(evicted) => evicted,
                Err(EvictError::Gate(error)) => {
                    // A poisoned pool gate stays poisoned; only a busy one may
                    // free up.
                    report.contended += 1;
                    report.more_work |= error == GateError::Contended;
                    return;
                }
                Err(EvictError::TornDown | EvictError::BudgetExhausted) => {
                    unreachable!(
                        "an open call runs on a live storage and checked the stage minimum"
                    )
                }
            };
            hand_left -= evicted.visited.min(hand_left);
            if short && first {
                saturating_add(&self.maintain.short_stages, 1);
            }
            if let Some(stepped) = evicted.window {
                self.window_step(stepped, &evicted, report, removed);
                let recorded = matches!(
                    evicted.commit,
                    Some(Commit::Evicted {
                        retirement: RetireOutcome::Recorded,
                        ..
                    })
                );
                let again = recorded || stepped == Stepped::Ended;
                if !again || !self.may_repeat(minimum, budget, report) {
                    return;
                }
                first = false;
                continue;
            }
            let recorded = matches!(
                evicted.commit,
                Some(Commit::Evicted {
                    retirement: RetireOutcome::Recorded,
                    ..
                })
            );
            let domain = report
                .domain
                .as_ref()
                .expect("the selection hold read the domain");
            if matches!(evicted.commit, Some(Commit::Evicted { .. }))
                && evicted.units as u64 >= domain.kept_run
            {
                let tail = self.pool.suffix_tail.load(Ordering::Acquire);
                let ahead = &mut self.maintain.window().ahead;
                ahead.made(tail);
                if domain.runs_wanted > 1 {
                    ahead.named(tail);
                }
            }
            if matches!(evicted.commit, Some(Commit::Evicted { .. })) {
                saturating_add(&self.maintain.evicted_units, evicted.units);
                let before = self.maintain.fit.load(Ordering::Relaxed);
                if domain.late_units > 1 && before > 0 {
                    let fit = match evicted.room || evicted.units as u64 >= domain.late_units {
                        true => (before + 1).min(FIT_MOST),
                        false => before - 1,
                    };
                    self.maintain.fit.store(fit, Ordering::Relaxed);
                    if fit == 0 {
                        self.maintain
                            .probe
                            .store(self.inserted(), Ordering::Relaxed);
                    }
                }
            }
            // When `claimable_units == 0`, evictions in flight keep `units_short` false
            // and certification stalls, only readers leaving grace can recover capacity.
            let only_in_flight =
                domain.claimable_units == 0 && domain.in_flight_units > 0 && !domain.units_short();
            if only_in_flight && self.maintain.certify_stalled.load(Ordering::Relaxed) {
                report.blocked_by_readers_or_io = true;
            }
            report.window_resting |= domain.longest_run < domain.kept_run
                && evicted.visited > 0
                && evicted.commit.is_none()
                && !evicted.budget_exhausted;
            let members = domain.members;
            let pressed = domain.pressed();
            let lacks = match evicted.commit {
                Some(Commit::Evicted { .. }) => domain.lacks(evicted.units as u64, 1),
                _ => domain.lacks(0, 0),
            };
            self.maintain.left_short.store(lacks, Ordering::Relaxed);
            let awaited = domain.free_slots == 0 && domain.in_flight > 0;
            // The hold applied any pending mark before the predicate, so its
            // count is tallied whether or not a victim was chosen.
            report.headroom.visited += evicted.visited;
            report.tally(
                Retention {
                    held: evicted.held,
                    unpublished: evicted.unpublished,
                    detached_seen: evicted.detached_seen,
                    stale_marks: evicted.stale_marks,
                },
                evicted.commit,
                true,
                removed,
            );
            let refused = &self.maintain.refused_commits;
            report.contended += usize::from(evicted.hand_gate.is_some());
            if !short {
                refused.store(0, Ordering::Relaxed);
                report.headroom.done = true;
                if awaited {
                    self.ask_suffix();
                }
                return;
            }
            if evicted.beyond_allowance {
                // Only returns of retired extents make room for this victim;
                // Reclaim's stage carries that work.
                refused.store(0, Ordering::Relaxed);
                report.headroom.done = true;
                report.beyond_allowance = true;
                report.blocked_by_readers_or_io |= evicted.blocked_by_readers_or_io;
                self.ask_suffix();
                return;
            }
            if evicted.commit == Some(Commit::History) {
                refused.store(0, Ordering::Relaxed);
                report.headroom.done = true;
                return;
            }
            if matches!(evicted.commit, Some(Commit::Poisoned | Commit::Corrupt)) {
                if evicted.hand_gate == Some(GateError::Contended) {
                    report.more_work = true;
                    return;
                }
                // The hand has passed the refused member. Before SIEVE chooses an
                // evictable member of a healthy shard, it refuses each member of a
                // poisoned shard at most once per pass and clears a visited member
                // in the first of two passes, so only a run of refusals spanning
                // two passes over the members leaves no commit a funded call can
                // make.
                let run = refused.load(Ordering::Relaxed).saturating_add(1);
                refused.store(run, Ordering::Relaxed);
                report.more_work |= run < 2 * members;
                return;
            }
            if evicted.commit.is_some() {
                refused.store(0, Ordering::Relaxed);
            }
            report.headroom.done =
                !evicted.budget_exhausted && evicted.commit != Some(Commit::Contended);
            report.blocked_by_readers_or_io |= evicted.blocked_by_readers_or_io;
            // The domain was short when read; a later step or call decides again.
            report.more_work = true;
            if !recorded {
                return;
            }
            if !pressed && report.evicted >= UNPRESSED_VICTIMS && (left == 0 || lacks <= left) {
                return;
            }
            if hand_left == 0 {
                report.headroom.done = false;
                return;
            }
            if !self.may_repeat(minimum, budget, report) {
                return;
            }
            first = false;
        }
    }

    fn may_repeat(&self, minimum: usize, budget: &WorkBudget, report: &mut MaintainReport) -> bool {
        if self.closed().load(Ordering::Relaxed) {
            report.headroom.done = false;
            return false;
        }
        match self.queue_admits_repeat() {
            Ok(true) => {}
            Ok(false) => return false,
            Err(GateError::Poisoned) => report.contended += 1,
            Err(GateError::Contended) => {
                report.contended += 1;
                report.headroom.done = false;
                return false;
            }
        }
        if budget.remaining() < minimum {
            // When `budget.remaining() < minimum`, `report.headroom.done`
            // stays false because the last domain read preceded the eviction.
            report.headroom.done = false;
            report.budget_exhausted = true;
            report.stopped_by = Some(BudgetDimension::Cpu);
            return false;
        }
        true
    }

    fn window_step(
        &self,
        stepped: Stepped,
        evicted: &EvictReport,
        report: &mut MaintainReport,
        removed: &mut dyn FnMut(RemovedMember),
    ) {
        self.maintain.refused_commits.store(0, Ordering::Relaxed);
        report.headroom.visited += evicted.scanned;
        let kept = Retention {
            held: 0,
            unpublished: 0,
            detached_seen: 0,
            stale_marks: evicted.stale_marks,
        };
        report.tally(kept, evicted.commit, true, removed);
        match evicted.commit {
            Some(Commit::Evicted { .. }) => {
                saturating_add(&self.maintain.evicted_units, evicted.units);
                saturating_add(&self.maintain.by_place, 1);
                let tail = self.pool.suffix_tail.load(Ordering::Acquire);
                self.maintain.window().ahead.made(tail);
            }
            Some(Commit::Poisoned | Commit::Corrupt) => self.maintain.window().refuse(),
            _ => {}
        }
        report.headroom.done = match stepped {
            Stepped::Passing | Stepped::Ended => false,
            Stepped::Named => evicted.commit != Some(Commit::Contended),
            Stepped::Waiting | Stepped::Allowance | Stepped::Resting => true,
        };
        let refused = matches!(evicted.commit, Some(Commit::History | Commit::Replacing));
        report.more_work |= match stepped {
            Stepped::Passing | Stepped::Ended => true,
            Stepped::Named => !refused,
            Stepped::Waiting | Stepped::Allowance | Stepped::Resting => false,
        };
        report.beyond_allowance |= stepped == Stepped::Allowance;
        if stepped == Stepped::Allowance {
            self.ask_suffix();
        }
        report.blocked_by_readers_or_io |= stepped == Stepped::Resting;
        report.window_resting |= stepped == Stepped::Resting;
    }

    /// Whether the Headroom stage may repeat: the suffix reports no queue, or fewer pending blocks than half of its
    /// queue's bound, rounded down. The read is one try of the capture mutex on the owner thread, so a try that
    /// finds the mutex held raises the pool's count of lost tries by one beside the stage's own `contended`. A
    /// poisoned mutex returns `GateError::Poisoned` and leaves the pool's count unchanged; the stage counts it with
    /// `contended` and admits the repeat.
    fn queue_admits_repeat(&self) -> Result<bool, GateError> {
        let queue = self.pool.capture_lock_counted()?.suffix.backlog(|| None);
        Ok(queue
            .is_none_or(|queue| queue.blocks < queue.limit / SUFFIX_QUEUE_HALF_A_BATCH_LEAVES_FREE))
    }

    fn ask_suffix(&self) {
        let due = self.pool.suffix_due.load(Ordering::Relaxed);
        if due == 0 || due >= super::capture::RESTS {
            return;
        }
        if let Ok(mut capture) = self.pool.capture_lock_counted() {
            capture.suffix.ask();
            self.pool.suffix_wake(&capture.suffix);
        }
    }

    fn inserted(&self) -> u64 {
        self.pool.insert_step.load(Ordering::Relaxed)
    }

    /// Whether `read`, which an earlier step of this Headroom stage read, holds the domain's state under this hold
    /// but for the fields that [`read_counters`](Self::read_counters) reads. `still` is that step's
    /// [`Ahead::still`](super::runs::Ahead::still).
    ///
    /// Each claim and each return moves the free units, so while those stand, the sizes of late claims and the
    /// longest run stand too. With no run kept, wanted or refused and no upload waiting for one, another turn of
    /// the goal up to the tail `still` changes nothing.
    #[inline(always)]
    fn carries(
        &self,
        tables: &mut super::tables::Tables<'_>,
        read: &DomainReport,
        still: u64,
    ) -> bool {
        #[cfg(test)]
        if READ_WHOLE.get() {
            return false;
        }
        let runs = &self.maintain.runs;
        let plain = !read.ordered && read.late_units <= 1 && read.runs_wanted == 1;
        plain
            && self.pool.telemetry().kept_run() == 0
            && runs.refused_run.load(Ordering::Relaxed) == 0
            && runs.waiters.load(Ordering::Relaxed) == 0
            && self.pool.suffix_tail.load(Ordering::Acquire) <= still
            && tables.free_units() == read.free_units
            && tables.placeable_units() == read.placeable_units
    }

    /// Moves the window's goal by one reading of the runs and returns the runs as that reading leaves them, both
    /// under one hold of the window's lock, with the tail up to which another reading leaves the goal as it is.
    fn turn_runs(
        &self,
        tables: &mut super::tables::Tables<'_>,
        marks: VolumeWatermarks,
    ) -> (Runs, u64) {
        let refused = self.maintain.runs.refused_run.swap(0, Ordering::Relaxed);
        let (_, charge_units) = tables.payload_and_charge();
        (self.pool.telemetry()).keep_run(tables, refused.min(charge_units));
        let mut at = self.read_runs(tables, marks);
        at.waiting = at.waiting.max(u64::from(refused != 0));
        let (wanted, runs, still) = {
            let mut window = self.maintain.window();
            let (_, wanted) = window.ahead.read(&at);
            (wanted, Runs::stand(&window, at), window.ahead.still(&at))
        };
        let pressed = wanted > 1 && 2 * at.free < wanted;
        (self.maintain.runs.pressed).store(pressed, Ordering::Relaxed);
        (runs, still)
    }

    fn read_runs(
        &self,
        tables: &mut super::tables::Tables<'_>,
        marks: VolumeWatermarks,
    ) -> Reading {
        let (_, charge_units) = tables.payload_and_charge();
        let placeable_units = tables.placeable_units();
        let kept_run = self.pool.telemetry().kept_run();
        let charge = charge_units.max(1);
        let free = match kept_run {
            0 => 0,
            kept if kept >= charge_units => placeable_units / charge,
            kept => {
                let long = tables.free_units().saturating_sub(tables.short_units(kept));
                (long / (2 * kept - 1)).max(placeable_units / charge * (charge / kept))
            }
        };
        let certified = self.maintain.seen.under.load(Ordering::Relaxed);
        let first = tables.ordered();
        let first = first.map(|slot| tables.journal().position(slot) >> LSN_SHIFT);
        Reading {
            tail: self.pool.suffix_tail.load(Ordering::Acquire),
            under: (first.into_iter())
                .chain(self.returns.held_from())
                .fold(certified, u64::min),
            kept: kept_run,
            taken: self.maintain.runs.taken.load(Ordering::Relaxed),
            free,
            loose: tables.free_units().saturating_sub(placeable_units),
            waiting: u64::from(self.maintain.runs.waiters.load(Ordering::Relaxed)),
            most: match tables.places() {
                0 => marks.low_units.min(marks.retired_units) / charge.min(kept_run.max(1)),
                _ => 1,
            },
            large_places: u64::from(self.maintain.runs.large_places.load(Ordering::Relaxed)),
            now_us: self.maintain.runs.awaited_us.load(Ordering::Relaxed),
            filled: self.inserted(),
            slots_most: self.maintain.runs.slots_most.load(Ordering::Relaxed),
        }
    }

    /// The domain's exact state under the caller's hold on the pool gate.
    pub(super) fn read_domain(
        &self,
        tables: &mut super::tables::Tables<'_>,
        marks: VolumeWatermarks,
    ) -> DomainReport {
        let at = self.read_runs(tables, marks);
        let runs = Runs::stand(&self.maintain.window(), at);
        self.domain_over(tables, marks, runs)
    }

    /// [`read_domain`](Self::read_domain) with the `runs` that the caller read under the same hold.
    #[inline(always)]
    fn domain_over(
        &self,
        tables: &mut super::tables::Tables<'_>,
        marks: VolumeWatermarks,
        runs: Runs,
    ) -> DomainReport {
        let free_units = tables.free_units();
        let (payload_units, charge_units) = tables.payload_and_charge();
        let ordered = tables.places() != 0;
        let late_units = tables.late_units();
        let unfit_units = match !ordered && self.maintain.fits() {
            true => tables.short_units(late_units),
            false => 0,
        };
        let mut read = DomainReport {
            free_units,
            placeable_units: tables.placeable_units(),
            charge_units,
            used_units: payload_units - free_units,
            ordered,
            reserve_units: self.pool.image.reserve_units,
            low_units: marks.low_units,
            min_free_slots: marks.min_free_slots.max(runs.slots),
            retired_limit: marks.retired_units,
            apart_limit: marks.apart_units,
            read_limit: marks.read_units,
            longest_run: tables.longest_part_run(),
            kept_run: runs.kept,
            unfit_units,
            late_units,
            runs_free: runs.free,
            runs_out: runs.out,
            runs_wanted: runs.wanted,
            credit_units: runs.credit,
            ..DomainReport::default()
        };
        self.read_counters(tables, &mut read);
        read
    }

    /// Reads into `read` the fields that a removal, a refund without the gate or a sweep moves while no extent is
    /// claimed or returned.
    #[inline(always)]
    fn read_counters(&self, tables: &mut super::tables::Tables<'_>, read: &mut DomainReport) {
        let domain = *tables.domain;
        // One escrow sample prices both fields, so a gate-free refund
        // between two reads cannot leave them disagreeing.
        let escrow_units = self.pool.telemetry().escrow();
        let sweep = self.sweep();
        read.escrow_units = escrow_units;
        read.claimable_units =
            super::reserve::claimable(read.free_units, read.reserve_units, escrow_units);
        read.in_flight_units = domain.in_flight_units;
        read.in_flight = domain.in_flight as usize;
        read.detached = domain.detached as usize;
        read.members = domain.members as usize;
        read.free_slots = tables.state.ledger.free;
        read.filling_slots = tables.state.ledger.filling;
        read.pending_mark = self.pool.pending_mark().is_pending();
        read.retired_units = domain.retired_units;
        read.apart_units = domain.apart_units;
        read.sweep_step = sweep.start;
        read.sweep_taken = sweep.victims;
    }
}

/// The Fills run accepts an all-Free observation of a table's state words
/// as coverage of the table. The sighting needs the allowance above
/// `reserve` to fund it and a full gated pass behind it, and charges one
/// visit per word whatever it found, so a word other than Free leaves the
/// pass fully funded. The reads are relaxed: a departure after its state
/// word is read can leave the observation all-Free.
fn sight_free(words: &[AtomicU64], reserve: usize, budget: &mut WorkBudget) -> Option<usize> {
    let records = words.len();
    let funded = records
        .saturating_add(pass_bound(records))
        .saturating_add(reserve);
    if records == 0 || budget.remaining() < funded {
        return None;
    }
    budget
        .debit_n(WorkKind::Visit, records)
        .expect("the allowance covered the sighting");
    probe::note_n(Primitive::Load, records);
    let any = words
        .iter()
        .fold(fill::FREE, |any, state| any | state.load(Ordering::Relaxed));
    (any == fill::FREE).then_some(records)
}

/// The most steps one gated fill service pass can spend: one gate attempt,
/// and each record's visit and possible release.
fn pass_bound(records: usize) -> usize {
    records
        .saturating_mul(FILL_SERVICE_PER_RECORD)
        .saturating_add(1)
}

/// The stage a call that started in `first` runs at `position`, from zero.
fn stage_at(first: MaintainStage, position: usize) -> MaintainStage {
    MaintainStage::ALL[(first as usize + position) % MaintainStage::ALL.len()]
}

fn saturating_add(total: &AtomicU64, add: usize) {
    let sum = total.load(Ordering::Relaxed).saturating_add(add as u64);
    total.store(sum, Ordering::Relaxed);
}
