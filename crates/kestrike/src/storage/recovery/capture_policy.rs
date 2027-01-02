//! When a capture pass starts and how fast its checkpoint units are submitted.
//!
//! # Triggers
//!
//! While the policy is idle, a pass is due when the byte count reaches `byte_trigger`, `time_ceiling_ns` elapses, or a planned restart stops fills. Both thresholds measure from the most recent `started` call or idle `unchanged` call, whichever came later. A caller calls `unchanged` in place of starting a pass when its membership matches the last published pass.
//!
//! # Pacing and the boost
//!
//! Side-list pressure switches submissions from the paced interval to the fast interval. A capacity covering `n_max` keeps the paced interval because a whole snapshot of one-extent members fits the side list.
//!
//! # Sizing
//!
//! A pass walks `slot_bound` slots, empty slots included, at `UNIT_ENTRIES` slot visits per submitted unit. `reserve` budgets removals at `max_removals_per_second` over the worst boosted remainder: one paced interval before the writer observes pressure, then every unit at the fast interval, each delayed by up to `decision_ns`. `CapturePolicy::new` requires `q_cap >= min(2 * reserve, n_max)`. When `q_cap < n_max`, the boost threshold `q_cap - reserve` leaves a whole reserve of headroom.
//!
//! The sizing assumes a writer that calls `unit_due` within `decision_ns` of each due time, visits `UNIT_ENTRIES` slots per submitted unit, and calls `submitted` for each unit it submits.

use super::super::geometry::EXTENT_LIMIT;
use super::super::ledger::EngineBudget;
use super::capture::{CaptureEntry, CaptureError};
use crate::failover::records::UNIT_ENTRIES;
/// `CapturePolicy::new` validates `CaptureConfig` before constructing a policy.
#[derive(Debug, Clone, Copy)]
pub struct CaptureConfig {
    /// Most members one pass may checkpoint.
    pub n_max: usize,
    /// `slot_bound` limits the pool's total slot count, including empty slots. A pass can admit at most `min(n_max, slot_bound)` members.
    pub slot_bound: usize,
    /// Changed bytes that make a pass due.
    pub byte_trigger: u64,
    /// Nanoseconds since the most recent `started` call or idle `unchanged` call that make a pass due.
    pub time_ceiling_ns: u64,
    /// Interval between units before the boost.
    pub paced_unit_ns: u64,
    /// Interval between units after the boost.
    pub fast_unit_ns: u64,
    /// Maximum writer delay after a pacing deadline, included in removal reserve sizing.
    pub decision_ns: u64,
    /// Removal rate the side-list reserve is sized for.
    pub max_removals_per_second: u64,
    /// `q_cap` counts side-list entries. A capacity of `min(n_max, slot_bound)` entries covers one pass's snapshot where `extent_words` holds every member's extents.
    pub q_cap: usize,
    /// Side-list capacity in extent words; at least `min(q_cap, n_max)`, one word per entry.
    pub extent_words: usize,
}
/// Trigger and pacing state for one storage's captures. Time arguments are nanoseconds on one monotonic clock.
#[derive(Debug)]
pub struct CapturePolicy {
    config: CaptureConfig,
    // Covers pressure-detection delay and the remaining fast submissions.
    reserve: usize,
    // bytes fed since `last_start`
    bytes: u64,
    // the time of the most recent `started` call or idle `unchanged` call
    last_start: u64,
    // earliest time the next unit may be submitted
    next_unit: u64,
    in_flight: bool,
    boosted: bool,
    halved: bool,
    run_units: u32,
    walk_slots: u32,
    by_room: bool,
    defer_blocks: u64,
    // the interval of a pass that nothing waits for, 0 where it is the paced one
    spread_unit_ns: u64,
    hurried: bool,
    stretched: bool,
}
impl CaptureConfig {
    /// Whether the side list has an entry for every member of one pass's snapshot: `q_cap >= min(n_max, slot_bound)`. Members of several extents can exhaust `extent_words` first.
    pub fn covers_snapshot(&self) -> bool {
        self.q_cap >= self.n_max.min(self.slot_bound)
    }
}
impl CapturePolicy {
    /// `CapturePolicy::new` validates `config`, derives `reserve`, charges the worst-case capture memory to `budget`, and starts the time ceiling at `now`.
    ///
    /// The charge covers `min(q_cap, n_max)` side-list entries plus the entry a visit returns and the entry an overflowing removal drops. It caps extent words at `EXTENT_LIMIT` per entry and `extent_words + 2 * EXTENT_LIMIT` in total; the side list is capped at `extent_words` words, so a pass holds no more words than the charge covers.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` rejects a zero bound or interval, `paced_unit_ns < fast_unit_ns`, `q_cap` below the sizing floor, `extent_words` below `min(q_cap, n_max)`, and arithmetic overflow. `Memory` rejects a charge past the budget's limit; the budget is unchanged.
    pub fn new(
        config: CaptureConfig,
        now: u64,
        budget: &mut EngineBudget,
    ) -> Result<Self, CaptureError> {
        let c = config;
        let zero = [c.n_max, c.slot_bound, c.q_cap, c.extent_words].contains(&0)
            || [
                c.byte_trigger,
                c.time_ceiling_ns,
                c.fast_unit_ns,
                c.decision_ns,
            ]
            .contains(&0);
        if zero || c.max_removals_per_second == 0 || c.paced_unit_ns < c.fast_unit_ns {
            return Err(CaptureError::InvalidConfig);
        }
        let units = 1 + c.slot_bound.div_ceil(UNIT_ENTRIES as usize);
        let duration = u128::from(c.paced_unit_ns)
            + u128::from(c.decision_ns)
            + (units as u128 + 1) * (u128::from(c.fast_unit_ns) + u128::from(c.decision_ns));
        if duration > u128::from(u64::MAX) {
            return Err(CaptureError::InvalidConfig);
        }
        let reserve = (duration * u128::from(c.max_removals_per_second)).div_ceil(1_000_000_000);
        let reserve = usize::try_from(reserve).map_err(|_| CaptureError::InvalidConfig)?;
        let minimum = reserve
            .checked_mul(2)
            .ok_or(CaptureError::InvalidConfig)?
            .min(c.n_max);
        if c.q_cap < minimum || (units as u128) * u128::from(c.paced_unit_ns) > u128::from(u64::MAX)
        {
            return Err(CaptureError::InvalidConfig);
        }
        if c.extent_words < c.q_cap.min(c.n_max) {
            return Err(CaptureError::InvalidConfig);
        }
        let entries = c
            .q_cap
            .min(c.n_max)
            .checked_add(2)
            .ok_or(CaptureError::InvalidConfig)?;
        let limit = EXTENT_LIMIT as usize;
        let words = entries
            .saturating_mul(limit)
            .min(c.extent_words.saturating_add(2 * limit));
        let bytes = entries
            .checked_mul(std::mem::size_of::<CaptureEntry>())
            .and_then(|b| {
                words
                    .checked_mul(std::mem::size_of::<u64>())
                    .and_then(|w| b.checked_add(w))
            })
            .ok_or(CaptureError::InvalidConfig)?;
        budget.charge(bytes).map_err(CaptureError::Memory)?;
        Ok(Self {
            config,
            reserve,
            bytes: 0,
            last_start: now,
            next_unit: now,
            in_flight: false,
            boosted: false,
            halved: false,
            run_units: 1,
            walk_slots: UNIT_ENTRIES as u32,
            by_room: false,
            defer_blocks: 0,
            spread_unit_ns: 0,
            hurried: false,
            stretched: false,
        })
    }
    /// `in_runs` sets `run_units`, the most units one checkpoint-unit command of a pass carries. A policy from `new` holds 1.
    pub fn in_runs(mut self, run_units: u32) -> Result<Self, CaptureError> {
        if run_units == 0 {
            return Err(CaptureError::InvalidConfig);
        }
        self.run_units = run_units;
        Ok(self)
    }
    /// `walking` sets `walk_slots`, the slots one walk turn of a pass visits, empty slots included. A policy from `new` holds `UNIT_ENTRIES`.
    pub fn walking(mut self, walk_slots: u32) -> Result<Self, CaptureError> {
        if walk_slots == 0 {
            return Err(CaptureError::InvalidConfig);
        }
        self.walk_slots = walk_slots;
        Ok(self)
    }
    /// `resting_by_room` sets [`by_room`](Self::by_room). A policy from `new` holds `false`.
    pub fn resting_by_room(mut self, by_room: bool) -> Self {
        self.by_room = by_room;
        self
    }
    pub fn deferring(mut self, defer_blocks: u64) -> Self {
        self.defer_blocks = defer_blocks;
        self
    }
    /// `spreading` sets the interval between the units of a pass until [`hurry`](Self::hurry), [`press`](Self::press)
    /// or [`press_half`](Self::press_half). A policy from `new` holds 0, and its passes keep the paced interval.
    pub fn spreading(mut self, spread_unit_ns: u64) -> Self {
        self.spread_unit_ns = spread_unit_ns;
        self
    }
    /// Adds `bytes` toward `byte_trigger`, saturating. Bytes changed during a pass count toward the next one.
    pub fn changed_bytes(&mut self, bytes: u64) {
        self.bytes = self.bytes.saturating_add(bytes);
    }
    /// Whether a pass should start at `now`: none in flight and a trigger holds (bytes, time ceiling, or `planned_restart && fill_stopped`).
    pub fn due(&self, now: u64, planned_restart: bool, fill_stopped: bool) -> bool {
        !self.in_flight
            && (self.bytes >= self.config.byte_trigger
                || now.saturating_sub(self.last_start) >= self.config.time_ceiling_ns
                || (planned_restart && fill_stopped))
    }
    /// With no pass in flight, `unchanged` clears the byte count and restarts the time ceiling at `now`, as `started` does, and leaves the policy idle. During a pass, `unchanged` preserves the policy's state.
    pub fn unchanged(&mut self, now: u64) {
        if !self.in_flight {
            self.bytes = 0;
            self.last_start = now;
        }
    }
    /// Records a pass started at `now`: clears the byte count and the boost, restarts the time ceiling, and makes the first unit due immediately.
    ///
    /// # Errors
    ///
    /// `InFlight` if a pass is already recorded in flight.
    pub fn started(&mut self, now: u64) -> Result<(), CaptureError> {
        if self.in_flight {
            return Err(CaptureError::InFlight);
        }
        self.in_flight = true;
        self.boosted = false;
        self.halved = false;
        self.hurried = false;
        self.stretched = false;
        self.bytes = 0;
        self.last_start = now;
        self.next_unit = now;
        Ok(())
    }
    /// During a pass whose `q_cap` is below `n_max`, the first call that sees `side_entries >= q_cap - reserve` latches the boost and makes a unit due at once; `started` clears the latch. With no pass in flight the result is false and the state is unchanged.
    pub fn unit_due(&mut self, now: u64, side_entries: usize) -> bool {
        if self.config.q_cap < self.config.n_max
            && side_entries >= self.config.q_cap.saturating_sub(self.reserve)
        {
            self.press(now);
        }
        self.in_flight && now >= self.next_unit
    }
    /// During a pass, the first `press` latches the boost and makes a unit due immediately.
    pub fn press(&mut self, now: u64) {
        if self.in_flight && !self.boosted {
            self.boosted = true;
            self.next_unit = self.next_unit.min(now);
        }
    }
    /// During a pass of a spreading policy, the first `hurry` sets the paced interval and makes a unit due
    /// immediately. A caller hurries a pass that a start, a stop or a first publication waits for.
    pub fn hurry(&mut self, now: u64) {
        if self.in_flight && self.spread_unit_ns > 0 && !self.hurried {
            self.hurried = true;
            self.next_unit = self.next_unit.min(now);
        }
    }
    pub fn unit_price(&self) -> Option<(u64, u64)> {
        let pressed = self.in_flight && (self.boosted || self.halved);
        pressed.then_some((self.interval(), self.config.paced_unit_ns))
    }
    pub fn graded(&self) -> bool {
        self.config.fast_unit_ns.saturating_mul(3) < self.config.paced_unit_ns
    }
    pub fn presses(&self) -> bool {
        self.config.fast_unit_ns < self.config.paced_unit_ns
    }
    pub fn pressed(&self) -> bool {
        self.in_flight && self.boosted
    }
    /// Whether a pass's walk takes its target share of the thread by the journal's room. Such a pass, graded or not,
    /// starts by the projection's lead and has one unit command out at a time. Its units' interval is the least that
    /// lies between two commands, and the device can take longer.
    pub fn by_room(&self) -> bool {
        self.by_room
    }
    /// A pass keeps two unit commands outstanding while a graded policy stands pressed or half pressed, and its walk
    /// does not rest [`by_room`](Self::by_room).
    pub fn pairs(&self) -> bool {
        self.graded() && !self.by_room && self.unit_price().is_some()
    }
    /// During a graded pass, the first `press_half` before `press` sets the unit interval to `2 * fast_unit_ns`
    /// and makes a unit due immediately.
    pub fn press_half(&mut self, now: u64) {
        if self.in_flight && self.graded() && !self.boosted && !self.halved {
            self.halved = true;
            self.next_unit = self.next_unit.min(now);
        }
    }
    fn interval(&self) -> u64 {
        match (self.boosted, self.halved) {
            (true, _) => self.config.fast_unit_ns,
            (false, true) => self.config.fast_unit_ns.saturating_mul(2),
            (false, false) if self.hurried => self.config.paced_unit_ns,
            (false, false) => self.paced_unit_ns(),
        }
    }
    /// `submitted` schedules the next unit one interval after the actual submission time `now`, using the fast interval once boosted and the paced interval otherwise.
    ///
    /// # Errors
    ///
    /// - `Idle` if no pass is in flight.
    /// - `NotDue` if `now` precedes the scheduled time of the next unit.
    /// - `InvalidConfig` if the next due time overflows `u64`.
    pub fn submitted(&mut self, now: u64) -> Result<(), CaptureError> {
        self.submitted_run(now, 1)
    }
    /// `submitted_run` schedules the next unit `units` intervals after the submission time `now`. Boosted runs use `fast_unit_ns`; paced runs use `paced_unit_ns`.
    ///
    /// # Errors
    ///
    /// - `Idle` if no pass is in flight.
    /// - `NotDue` if `now` precedes the scheduled time of the next unit.
    /// - `InvalidConfig` if the next due time overflows `u64`.
    pub fn submitted_run(&mut self, now: u64, units: u32) -> Result<(), CaptureError> {
        if !self.in_flight {
            return Err(CaptureError::Idle);
        }
        if now < self.next_unit {
            return Err(CaptureError::NotDue);
        }
        let interval = self.interval();
        self.next_unit = interval
            .checked_mul(u64::from(units))
            .and_then(|span| now.checked_add(span))
            .ok_or(CaptureError::InvalidConfig)?;
        self.stretched |= interval > self.config.paced_unit_ns;
        Ok(())
    }
    /// Records the pass ended; the time ceiling keeps counting from the pass's start.
    pub fn finished(&mut self) {
        self.in_flight = false;
    }
    pub fn n_max(&self) -> usize {
        self.config.n_max
    }
    pub fn slot_bound(&self) -> usize {
        self.config.slot_bound
    }
    /// Returns `true` once the running or the last pass spaced a unit by more than the paced interval of its config.
    pub fn stretched(&self) -> bool {
        self.stretched
    }
    pub fn hurried_unit_ns(&self) -> u64 {
        self.config.paced_unit_ns
    }
    /// The interval between the units of a pressed pass.
    pub fn pressed_unit_ns(&self) -> u64 {
        self.config.fast_unit_ns
    }
    /// The interval between the units of a pass that nothing presses or hurries.
    pub fn paced_unit_ns(&self) -> u64 {
        self.config.paced_unit_ns.max(self.spread_unit_ns)
    }
    pub fn run_units(&self) -> u32 {
        self.run_units
    }
    pub fn walk_slots(&self) -> u32 {
        self.walk_slots
    }
    pub fn defer_blocks(&self) -> u64 {
        self.defer_blocks
    }
    pub fn covers_snapshot(&self) -> bool {
        self.config.covers_snapshot()
    }
    /// The side-list capacity handed to `Capture::start`: `q_cap` entries and `extent_words` words.
    pub fn side_cap(&self) -> super::SideCap {
        super::SideCap {
            entries: self.config.q_cap,
            words: self.config.extent_words,
        }
    }
}
