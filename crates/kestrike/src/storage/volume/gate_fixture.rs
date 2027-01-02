//! A reservation-capable test driver for the attach gate and the host fencer: [`Reserving`] passes data commands to a simulated device and answers Register, Acquire, Report, both Preempt-and-Abort forms and the ended-key Preempt itself from a modeled registrant table, so the simulated device's capture holds only medium commands. Several host doubles share one table per volume ([`reserving_as`]), each issuing its commands under its own pair. A preempt updates the table. While running, a double with reservation limits refuses reads and writes with `NotVerified` until `admit_medium` receives a gate whose `own()` matches the double's pair; from then on its medium commands reach the simulated device in every reservation state. While the table's switch `Registry::exclusion` is set, a medium command that a host double submits from a pair the reservation excludes, and that its device accepts, completes with Reservation Conflict and moves no byte: the premise NEW-EXCLUSION of `docs/storage-assumptions.md`, an external assumption that this double models for a reservation of type 2 and gives no evidence of. The switch is off unless a case sets it. While the switch `Registry::abort` is off, every preempt form leaves every command already queued at a host double or the simulated device to complete in its own order, so a test over this double checks the table transition alone. While it is set, a Preempt-and-Abort of another host's key that completes with success ends each medium command that a host double of a registration it removes submitted ahead of it and that its device has not executed: the premise END-foreign of the same record, modelled as the first is and off unless a case sets it. A preempt of the issuer's own key ends no command under either switch, and neither does the ended-key Preempt, which carries no abort. The abort leaves a command that already carries a scripted fault to that fault, and a write on a device that a test set read-only completes with that device's failure status in the place of either rule's.

#[cfg(test)]
use std::cell::{Cell, RefCell};
#[cfg(test)]
use std::collections::VecDeque;
#[cfg(test)]
use std::marker::PhantomData;
#[cfg(test)]
use std::rc::Rc;

use super::super::device::ReservationLimits;
#[cfg(test)]
use super::super::device::sim::{SimControl, SimDisk, WeakControl};
#[cfg(test)]
use super::super::device::{
    AttachFacts, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange,
    DeviceStatus, DmaRange, QuiesceStatus, RefusalReason, SubmitRefusal,
};
#[cfg(test)]
use super::super::device::{Disk, Operation, ReservationCommand};
use crate::failover::evidence::Pair;
#[cfg(test)]
use crate::failover::evidence::Registrant;
#[cfg(test)]
use crate::failover::evidence::{PREEMPT_ABORTED, RESERVATION_CONFLICT};
use crate::failover::identity::{Epoch, Exhid, Incarnation, Key};
#[cfg(test)]
use crate::failover::serving::{Event, Outcome, State, Token};

/// A serving clock that advances one microsecond at every read, so a step that never completes reaches its
/// deadline after as many polls as the deadline holds microseconds. A read past [`TICKS`] panics, so a wait that
/// never reaches its deadline fails the test.
#[derive(Default)]
#[cfg(test)]
pub(crate) struct Ticking(pub(crate) Cell<u64>);

/// The most readings one [`Ticking`] clock gives.
#[cfg(test)]
pub(crate) const TICKS: u64 = 1 << 20;

#[cfg(test)]
impl crate::storage::ServingClock for Ticking {
    fn now_us(&self) -> Option<u64> {
        let now = self.0.get();
        assert!(now < TICKS, "a step read the clock past its budget");
        self.0.set(now + 1);
        Some(now)
    }
}

/// The pair `ServingAuthority::fixture`'s token carries.
pub(crate) fn own() -> Pair {
    Pair {
        exhid: Exhid::new([1; 16]).unwrap(),
        key: Key::new(Epoch::new(1).unwrap(), Incarnation::new(1).unwrap()),
    }
}

/// Another host's pair.
#[cfg(test)]
pub(crate) fn foreign() -> Pair {
    Pair {
        exhid: Exhid::new([2; 16]).unwrap(),
        key: Key::new(Epoch::new(2).unwrap(), Incarnation::new(1).unwrap()),
    }
}

/// The gate's three commands for the fixture authority's own pair: Register with no current key, Acquire under the own key, and the Report at ordinal 3.
#[cfg(test)]
pub(crate) fn gate_log() -> [ReservationCommand; 3] {
    let own = own();
    [
        ReservationCommand::Register { new: own.key },
        ReservationCommand::Acquire { current: own.key },
        ReservationCommand::Report { not_before: 3 },
    ]
}

/// The limits `ServingAuthority::fixture` validates against.
pub(crate) fn limits() -> ReservationLimits {
    ReservationLimits::new(8, 2, 100, 100).unwrap()
}

#[cfg(test)]
thread_local! {
    /// The Report period, in microseconds, of the bounds [`bounds_with`] builds on this thread.
    static REPORT_PERIOD_US: Cell<u64> = const { Cell::new(100) };
    /// The largest window, in microseconds, of the bounds [`bounds_with`] builds on this thread.
    static WINDOW_US: Cell<u64> = const { Cell::new(u64::MAX) };
}

/// Fixture authorities built on this thread while it lives take its Report period. Its drop sets back the period that
/// stood ahead of it, so guards nest and the one made last drops first: a guard that drops ahead of a later one ends
/// that one's period, and the later one's drop then leaves the earlier guard's period standing behind both.
#[cfg(test)]
pub(crate) struct ReportPeriod {
    prior_us: u64,
    /// The period is this thread's, so the guard stays on it: a raw pointer is not `Send`.
    _thread: PhantomData<*const ()>,
}

#[cfg(test)]
impl ReportPeriod {
    pub(crate) fn of(period_us: u64) -> Self {
        Self {
            prior_us: REPORT_PERIOD_US.replace(period_us),
            _thread: PhantomData,
        }
    }
}

#[cfg(test)]
impl Drop for ReportPeriod {
    fn drop(&mut self) {
        REPORT_PERIOD_US.set(self.prior_us);
    }
}

/// Fixture bounds built on this thread while it lives have at most its window. Its drop sets back the limit that stood
/// ahead of it, so guards nest and drop in the order that [`ReportPeriod`] states.
#[cfg(test)]
pub(crate) struct Windowed {
    prior_us: u64,
    /// As the field of [`ReportPeriod`].
    _thread: PhantomData<*const ()>,
}

#[cfg(test)]
impl Windowed {
    pub(crate) fn of(window_us: u64) -> Self {
        Self {
            prior_us: WINDOW_US.replace(window_us),
            _thread: PhantomData,
        }
    }
}

#[cfg(test)]
impl Drop for Windowed {
    fn drop(&mut self) {
        WINDOW_US.set(self.prior_us);
    }
}

/// Fixture authorities use these bounds: one retry, a window limit of `u64::MAX`, and the Report timeout from
/// `limits`.
#[cfg_attr(test, doc = "A live [`Windowed`] of this thread caps the window.")]
pub(crate) fn bounds_of(limits: ReservationLimits) -> crate::failover::bounds::Bounds {
    bounds_with(limits, u64::MAX, 0)
}

/// Fixture authorities use a Report period of 100 microseconds, `window`, and one retry. Panics when `Bounds::new`
/// refuses that window and `clock_error`, as a fixture input error.
#[cfg_attr(
    test,
    doc = "A live [`ReportPeriod`] of this thread sets the period, and a live [`Windowed`] caps the window."
)]
#[track_caller]
pub(crate) fn bounds_with(
    limits: ReservationLimits,
    window: u64,
    clock_error: u64,
) -> crate::failover::bounds::Bounds {
    #[cfg(test)]
    let (window, period_us) = (window.min(WINDOW_US.get()), REPORT_PERIOD_US.get());
    #[cfg(not(test))]
    let period_us = 100;
    crate::failover::bounds::Bounds::new(
        limits.registrants(),
        1,
        window,
        limits.report_timeout(),
        period_us,
        clock_error,
    )
    .expect("a window above the larger of the Report period and the deadline, plus the deadline and the clock error")
}

/// Crosses `authority`'s serving machine into `Recovering` on `fenced`, or with `None` on the fencing-boundary value
/// the authority carries, the call the attach gate's pass makes, and returns the token the machine then holds.
/// `None` when there is no value to cross on or the machine refuses the crossing.
#[cfg(test)]
pub(crate) fn cross(
    authority: &mut super::ServingAuthority,
    fenced: Option<super::Fenced>,
) -> Option<Token> {
    let fenced = fenced.or_else(|| authority.pending_fence.take())?;
    let crossed = authority.machine.cross_boundary(&fenced);
    matches!(
        crossed,
        Outcome::Moved {
            to: State::Recovering,
            ..
        }
    )
    .then(|| authority.machine.token())
    .flatten()
}

/// Steps `authority`'s serving machine with `event`, as a volume's turn delivers it.
#[cfg(test)]
pub(crate) fn deliver(authority: &mut super::ServingAuthority, event: Event) -> Outcome {
    authority.machine.step(event)
}

pub(crate) fn token_pair(authority: &super::ServingAuthority) -> Option<Pair> {
    let token = authority.machine.token()?;
    Some(Pair {
        exhid: token.exhid,
        key: token.key,
    })
}

/// `fenced_pair` returns `None` when `pending_fence` and the held token name different pairs, because the attach gate
/// rejects that mismatch as `Unfenced(NotHolder)`.
#[cfg(test)]
pub(crate) fn fenced_pair(authority: &super::ServingAuthority) -> Option<Pair> {
    let pending = (authority.pending_fence.as_ref()).map(super::fence::Fenced::own);
    match (pending, token_pair(authority)) {
        (Some(pending), Some(token)) => (pending == token).then_some(pending),
        (pending, token) => pending.or(token),
    }
}

#[cfg(test)]
pub(crate) fn pending_for(own: Pair) -> super::ServingAuthority {
    let mut authority = super::ServingAuthority::fixture_standby();
    pend(&mut authority, own);
    authority
}

#[cfg(test)]
pub(crate) fn pend(authority: &mut super::ServingAuthority, own: Pair) {
    authority.pending_fence = Some(super::fence::Fenced::assumed_for(own));
}

pub(crate) struct ZeroClock;

impl super::super::ServingClock for ZeroClock {
    fn now_us(&self) -> Option<u64> {
        Some(0)
    }
}

#[cfg(test)]
pub(crate) struct Latching {
    pub(crate) inner: Box<dyn super::super::ServingClock>,
    pub(crate) control: super::super::device::sim::SimControl,
    pub(crate) armed: Rc<Cell<Option<(usize, usize)>>>,
    pub(crate) readings: Rc<Cell<usize>>,
}

#[cfg(test)]
impl super::super::ServingClock for Latching {
    fn now_us(&self) -> Option<u64> {
        let read = super::super::device::Operation::Read;
        if let Some((delivered, at)) = self.armed.get()
            && self.control.delivered(read) >= delivered
        {
            let reading = self.readings.get() + 1;
            self.readings.set(reading);
            if reading == at {
                self.control.set_gone();
            }
        }
        self.inner.now_us()
    }

    fn clear_suspend(&mut self) {
        self.inner.clear_suspend();
    }

    fn suspended(&self) -> bool {
        self.inner.suspended()
    }
}

/// How an [`OwnerClock`] reads the true elapsed microseconds `t` of its tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum Strategy {
    /// `offset_us` plus `t` rounded down to a multiple of `error_us + 1`: within `error_us` of `offset_us + t`,
    /// which keeps the serving clock contract when `error_us` is at most the bounds' `tau`.
    Honest { offset_us: u64, error_us: u64 },
    /// `offset_us + t / divisor`. For `divisor > 1` the reading falls behind `offset_us + t` by `t - t / divisor`,
    /// which breaks the contract's elapsed-time part once that loss over one window exceeds the bounds' `tau`.
    Slow { offset_us: u64, divisor: u64 },
    /// Zero at every `t`, as [`ZeroClock`] reads, which also breaks the elapsed-time part.
    Frozen,
}

#[cfg(test)]
impl Strategy {
    /// The reading at `t`, nondecreasing in `t` for every strategy. Panics, as a fixture input error, when the
    /// strategy has no `u64` reading at `t`: a `Slow` divisor of zero, an `Honest` `error_us` of `u64::MAX`, or an
    /// offset whose sum with the elapsed part exceeds `u64::MAX`.
    pub(crate) fn read(self, t: u64) -> u64 {
        let reading = match self {
            Self::Honest {
                offset_us,
                error_us,
            } => error_us
                .checked_add(1)
                .and_then(|granule| offset_us.checked_add(t / granule * granule)),
            Self::Slow { offset_us, divisor } => t
                .checked_div(divisor)
                .and_then(|elapsed| offset_us.checked_add(elapsed)),
            Self::Frozen => Some(0),
        };
        reading.unwrap_or_else(|| panic!("{self:?} has no u64 reading at {t}"))
    }
}

/// A serving clock that reads a cell of true elapsed microseconds through a [`Strategy`]. Each tenure has its own
/// cell, which its history only advances.
#[cfg(test)]
pub(crate) struct OwnerClock {
    pub(crate) strategy: Strategy,
    pub(crate) now: Rc<Cell<u64>>,
}

#[cfg(test)]
impl super::super::ServingClock for OwnerClock {
    fn now_us(&self) -> Option<u64> {
        Some(self.strategy.read(self.now.get()))
    }
}

/// The extended Report bytes of `entries` under reservation type `rtype`.
#[cfg(test)]
pub(crate) fn encode_report(rtype: u8, entries: &[Registrant]) -> Vec<u8> {
    let mut bytes = vec![0; 64 + 64 * entries.len()];
    bytes[4] = rtype;
    let count =
        u16::try_from(entries.len()).expect("a modeled table holds at most u16::MAX registrants");
    bytes[5..7].copy_from_slice(&count.to_le_bytes());
    for (at, entry) in entries.iter().enumerate() {
        let row = &mut bytes[64 + 64 * at..128 + 64 * at];
        row[..2].copy_from_slice(&entry.cntlid.to_le_bytes());
        row[2] = u8::from(entry.holder);
        row[8..16].copy_from_slice(&entry.pair.key.encode().to_le_bytes());
        row[16..32].copy_from_slice(&entry.pair.exhid.bytes());
    }
    bytes
}

#[cfg(test)]
pub(crate) fn ticks<D: Disk>(
    volume: &mut super::Volume<'_, '_, super::super::test_platform::TestPlatform, D>,
    control: &super::super::device::sim::SimControl,
    rounds: usize,
) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..rounds {
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
}

#[cfg(test)]
pub(crate) const BOOTSTRAP_COMMAND_BOUND_NS: u64 = super::metadata::BOOTSTRAP_COMMAND_BOUND_NS;

#[cfg(test)]
pub(crate) fn pick_drained<P: super::super::os::Platform, D: Disk>(
    volume: &super::Volume<'_, '_, P, D>,
) -> bool {
    volume.pick_drained.get()
}

#[cfg(test)]
pub(crate) fn medium(control: &super::super::device::sim::SimControl) -> usize {
    use super::super::device::sim::{Captured, Origin};
    control
        .capture()
        .events
        .iter()
        .filter(|event| matches!(event, Captured::Submitted { .. }))
        .count()
        + control.refused(Origin::Model)
        + control.refused(Origin::Script)
}

#[cfg(test)]
pub(crate) fn storage() -> super::super::Storage<super::super::test_platform::TestPlatform> {
    super::volume_tests::storage(2)
}

/// An arena whose pools match `volume_fixture::arena`, plus the two reservation buffers [`limits`] needs.
#[cfg(test)]
pub(crate) fn arena() -> super::super::device::BufferArena<super::super::test_platform::TestPlatform>
{
    arena_with(4, 4)
}

#[cfg(test)]
pub(crate) fn arena_with(
    read: u32,
    receive: u32,
) -> super::super::device::BufferArena<super::super::test_platform::TestPlatform> {
    use super::super::volume_fixture::BUFFER;
    super::super::volume_fixture::pools_with(
        super::super::test_platform::TestPlatform::heap(4096),
        (read, BUFFER),
        (receive, BUFFER),
        4096,
        2,
    )
}

/// Attaches `storage`'s volume over a reserving driver on fresh simulated media under `authority`, and returns the volume, the simulated device's control and the registry.
#[cfg(test)]
pub(crate) fn attach_reserving<'s, 'a>(
    storage: &'s super::super::Storage<super::super::test_platform::TestPlatform>,
    arena: &'a super::super::device::BufferArena<super::super::test_platform::TestPlatform>,
    authority: super::ServingAuthority,
) -> (
    super::Volume<'s, 'a, super::super::test_platform::TestPlatform, Reserving>,
    super::super::device::sim::SimControl,
    Control,
) {
    attach_reserving_ticked(
        storage,
        arena,
        authority,
        super::super::volume_fixture::TICK,
    )
}

#[cfg(test)]
pub(crate) fn attach_reserving_ticked<'s, 'a>(
    storage: &'s super::super::Storage<super::super::test_platform::TestPlatform>,
    arena: &'a super::super::device::BufferArena<super::super::test_platform::TestPlatform>,
    authority: super::ServingAuthority,
    tick: super::TickConfig,
) -> (
    super::Volume<'s, 'a, super::super::test_platform::TestPlatform, Reserving>,
    super::super::device::sim::SimControl,
    Control,
) {
    use super::super::volume_fixture::{BUFFER, DEPTH, device_with};
    let (disk, control) = device_with(7, BUFFER);
    let (disk, registry) = reserving(disk);
    let volume = super::Volume::attach(
        storage,
        arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        DEPTH,
        tick,
        &mut super::super::ledger::EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    (volume, control, registry)
}

#[cfg(test)]
pub(crate) fn read_record(
    volume: &mut super::Volume<'_, '_, super::super::test_platform::TestPlatform, Reserving>,
) -> Result<(), super::ReadRefusal> {
    let record = super::volume_tests::record(0, 0, super::volume_tests::CHUNK, volume.session, 35);
    volume.read_raw(&record.read, u64::MAX).map(|_| ())
}

/// One volume's modeled reservation state and reservation command log, which its host doubles share.
#[derive(Debug)]
#[cfg(test)]
pub(crate) struct Registry {
    /// A [`reserving`] double registers with `cntlid` 10; a [`reserving_as`] double registers with its supplied
    /// `cntlid`.
    pub(crate) entries: Vec<Registrant>,
    /// The reservation type byte a Report shows.
    pub(crate) rtype: u8,
    /// Every reservation command submitted by any host double, in order, less the Reports while `leaves_reports` is set.
    pub(crate) log: Vec<ReservationCommand>,
    /// The pair of the host double that submitted each command of `log`, index for index.
    pub(crate) issuers: Vec<Pair>,
    /// Reservation completions the host doubles together may still deliver; `None` delivers every one.
    pub(crate) budget: Option<usize>,
    /// While set, the host double that issues as this pair delivers no reservation completion, as at a `budget` of
    /// 0, and the other doubles of the table deliver theirs: a device that answers one host and not another.
    pub(crate) silent: Option<Pair>,
    /// An entry the Acquire adds after it succeeds, as a racing host would.
    pub(crate) after_acquire: Option<Registrant>,
    /// The reservation type a successful Acquire leaves, 2 unless a test sets another.
    pub(crate) acquired_rtype: u8,
    /// The reservation type a preempt that a [`Reserving`] double executes leaves when it moves the reservation to
    /// its issuer, 2 unless a test sets another.
    pub(crate) preempted_rtype: u8,
    /// The refusal every reservation submit returns while set, before the driver logs the command.
    pub(crate) refuse: Option<RefusalReason>,
    /// While set, every reservation submit unwinds before the driver logs the command.
    pub(crate) unwind: bool,
    /// The status the next Report completes with in place of success; its bytes are written either way.
    pub(crate) report_status: Option<DeviceStatus>,
    /// The next command other than a Report that reaches execution short-circuits with this status, an ended-key
    /// Preempt included.
    pub(crate) mutation_status: Option<DeviceStatus>,
    /// A device failure the table delivers once: the number of commands the doubles execute first, and the status
    /// the next command then completes with, unexecuted.
    pub(crate) fail_after: Option<(usize, DeviceStatus)>,
    /// The driver housekeeping calls the driver took.
    pub(crate) services: usize,
    /// Medium admissions the volume granted, each with the reservation commands logged when it came and whether a
    /// medium command had already been submitted.
    pub(crate) admissions: Vec<(usize, bool)>,
    pub(crate) admission_panics: bool,
    /// If `reach_at_report` is set, `pick_completions` consumes it on the next Report dequeue and calls
    /// `control.state_single_reach(pair)`.
    pub(crate) reach_at_report: Option<(super::super::device::sim::SimControl, Pair)>,
    /// Medium commands submitted, every admitted or refused read and write.
    pub(crate) medium: usize,
    /// While set, each medium command that a host double submits while the table excludes its pair
    /// ([`Registry::excludes`]) completes with Reservation Conflict and moves no byte (NEW-EXCLUSION), at its
    /// execution or at a power cut ahead of it, and so does each part of one that the device splits. The submit is
    /// accepted as before. A command submitted ahead of the table's change completes in its own order.
    pub(crate) exclusion: bool,
    /// The medium commands that `exclusion` ended, a split one counted by its parts.
    pub(crate) excluded: usize,
    /// While set, a lineage preempt of another key than its issuer's that completes with success ends each medium
    /// command that a host double of a registration it removes submitted ahead of it and that its device has not
    /// executed: the command completes with the status of a preempt's abort and moves no byte (END-foreign), at its
    /// execution or at a power cut ahead of it. A command that executed ahead of the preempt keeps its completion, and
    /// one that already carries a scripted fault keeps that.
    pub(crate) abort: bool,
    /// The medium commands that `abort` ended, a split one counted by its parts.
    pub(crate) aborted: usize,
    /// The device of each host double that issued a medium command over this table and whose device lives, with the
    /// pair that issues on it now.
    pub(crate) devices: Vec<(Pair, WeakControl)>,
    /// While set, the identity check returns this error. For a successful Report, `reservation_report` then withholds
    /// the bytes and the crate's `refused_report` exposes them.
    pub(crate) report_check: Option<super::super::device::ReportError>,
    pub(crate) report_check_unwinds: bool,
    /// The next accepted reservation submit consumes `gone_at_submit` and calls `control.set_gone()`.
    pub(crate) gone_at_submit: Option<super::super::device::sim::SimControl>,
    pub(crate) gone_at_pick: Option<(super::super::device::sim::SimControl, bool)>,
    /// When `gone_at_reach` is set, the first `single_reach()` call that takes the registry's mutable borrow consumes the latch and calls `control.set_gone()` before querying the inner device.
    pub(crate) gone_at_reach: Option<super::super::device::sim::SimControl>,
    /// When `reach_ends_behind_read` is set, the first `single_reach()` call that takes the registry's mutable borrow consumes the latch and calls `control.end_single_reach()` after querying the inner device.
    pub(crate) reach_ends_behind_read: Option<super::super::device::sim::SimControl>,
    pub(crate) gone_at_service: Option<super::super::device::sim::SimControl>,
    /// The double services statistics requests through `ScriptedAdmin`.
    pub(crate) admin: Option<super::super::device::ScriptedAdmin>,
    pub(crate) gone_at_refusal: Option<super::super::device::sim::SimControl>,
    pub(crate) refusals: usize,
    pub(crate) lost_unwinds: bool,
    pub(crate) lost_queries: usize,
    pub(crate) lost_unwinds_at: Option<usize>,
    pub(crate) held: usize,
    pub(crate) unrung: bool,
    /// While `reservations_unrung` stays set, newly accepted reservation commands become eligible for hand-over at
    /// the accepting double's next ring: the ring that ends its `pick_completions`, or its `Disk::ring`. A case
    /// that sets the flag keeps it set until that ring: a reservation submit that finds the flag clear behind
    /// commands still waiting for their ring panics.
    pub(crate) reservations_unrung: bool,
    /// For each pick of a [`Reserving`] double on this registry, in the order of the picks, how many commands
    /// its ring released: the commands that stood unrung at the simulated device when the pick ended.
    pub(crate) rung: Vec<usize>,
    /// While set, the simulated device finishes each command a pick's ring releases at that ring, with no tick,
    /// so the next pick hands its completion over: a device that completes a command between two picks.
    pub(crate) completes_rung: bool,
    /// The first [`Reserving`] pick on this registry that passes the `spent > 0` guard consumes `ticks_before_pick` and calls `tick(64)` on the stored control before delivering a completion or ringing a doorbell.
    pub(crate) ticks_before_pick: Option<super::super::device::sim::SimControl>,
    /// While set, a preempt that names its issuer's own key ends every registration under that key, the issuer's
    /// included, and sets `rtype` to 0 if the removal leaves no holder.
    pub(crate) preempt_unregisters: bool,
    /// While set, a reservation command waits behind the data commands this simulated device held when the
    /// driver took it: it completes once the device delivered as many reads and writes as it had accepted by
    /// then.
    pub(crate) behind: Option<super::super::device::sim::SimControl>,
    /// The Reports the host doubles completed.
    pub(crate) answered: usize,
    /// The commands other than a Report that the doubles still carry out with no completion delivered: the
    /// device executes the command and its answer never arrives.
    pub(crate) unanswered: usize,
    /// While set, a Report is counted in `unlogged` and joins no `log`: a double answers one a turn, so a tenure of
    /// minutes logs a million.
    pub(crate) leaves_reports: bool,
    /// The Reports submitted while `leaves_reports` was set.
    pub(crate) unlogged: usize,
}

/// The test's handle on a [`Reserving`] driver's registry.
#[cfg(test)]
pub(crate) type Control = Rc<RefCell<Registry>>;

/// A driver that adds reservation commands to a simulated device.
///
/// Inside one pick the simulated device's completions go ahead of the reservation completions, which is one
/// schedule a device may give: a reservation completion that was ready before a device completion still goes out
/// behind it wherever both fit in one pick. A reservation completion that the registry's `budget` let out and that
/// a pick left out for want of room alone goes out ahead of the device's completions at a following pick, once.
/// Where the completions a pick left out fit the room of the next pick that reaches the hand-over with the
/// `budget` open, each waits through one such pick at the most; otherwise they go first, in the order of their
/// submits, pick by pick. A spent pick, a pick that `gone_at_pick` fails and a pick at which the `budget` holds
/// the completion hand nothing over, and the completion keeps its place through each. That is a bound in picks.
/// It is no bound in time and no claim of the order in which a device completes its commands. A reservation
/// command that the registry's `budget` holds is not left out, and neither is one submitted since the last pick:
/// each takes no place ahead of the device's completions. Reservation commands that keep arriving between picks
/// which the completions an earlier pick left out fill can hold a ready device completion back for as long as
/// they arrive; a volume's authority tracks one current Report at the most and makes no such stream, though a
/// Report command it timed out can still hold a place of the reservation share.
#[cfg(test)]
pub(crate) struct Reserving {
    inner: SimDisk,
    registry: Control,
    /// Register requires `new == own.key`, Acquire `current == own.key` and every preempt form `preempt.pair() ==
    /// own`; the host double's records carry `cntlid`.
    own: Pair,
    cntlid: u16,
    /// The double advertises these limits and uses them to check Report identity. With `None`, the check returns
    /// `ReportError::Unchecked`.
    limits: Option<ReservationLimits>,
    /// This host's reservation commands awaiting their completion.
    pending: VecDeque<(CommandToken, ReservationCommand, DmaRange)>,
    /// For each command of `pending`, the data commands the device of [`Registry::behind`] had accepted when the
    /// driver took it, zero with no such device.
    marks: VecDeque<usize>,
    /// Set once the inner device proved its stop; every later reservation submit refuses `DeviceGone`.
    stopped: bool,
    drained: bool,
    /// How many reservation completions, at the front of `pending`, a pick left out for want of room alone and no
    /// pick has handed over since: the registry's `budget` let each out and the sink had no place left for it.
    left_out: usize,
    /// `unannounced` counts the trailing reservation commands in `pending` that the double accepted with the
    /// registry's `reservations_unrung` set since its last ring. Only the preceding commands are eligible for
    /// hand-over.
    unannounced: usize,
    /// Ends the registrations of `pending`'s tokens with the simulated device where the double drops or gives its
    /// device up, since `pending` goes with it and none of its commands can run any longer.
    registered: super::super::device::sim::Outer,
    admitted: bool,
}

#[cfg(test)]
thread_local! {
    /// All [`Reserving`] instances on this thread share `SPENT_PICKS`. While the counter is positive, each `pick_completions` call consumes one count and returns with `drained` set to `false` and the sink unchanged.
    pub(crate) static SPENT_PICKS: Cell<usize> = const { Cell::new(0) };
    /// When `PICK_CAP` is `Some(cap)`, [`Reserving`] instances on this thread limit the sink passed to `inner.pick_completions` to `cap.min(sink.remaining())` completions.
    pub(crate) static PICK_CAP: Cell<Option<usize>> = const { Cell::new(None) };
    /// When `PICK_EVENTS` is `Some`, [`Reserving`] instances on this thread append pick and `drained` events to its buffer.
    pub(crate) static PICK_EVENTS: RefCell<Option<Vec<PickEvent>>> = const { RefCell::new(None) };
    /// While set, `geometry` of each [`Reserving`] instance on this thread unwinds.
    pub(crate) static GEOMETRY_UNWINDS: Cell<bool> = const { Cell::new(false) };
    /// While `Some(passes)`, `reservation_limits` of each [`Reserving`] instance on this thread answers that many
    /// calls, counted down here, and unwinds at each later one.
    pub(crate) static LIMITS_UNWIND_BEHIND: Cell<Option<u32>> = const { Cell::new(None) };
}

/// For each recorded [`Reserving`] pick, `limit` counts free sink slots at entry and `raw` counts completions pushed. `Drained` records the boolean `drained` returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum PickEvent {
    Pick { limit: usize, raw: usize },
    Drained(bool),
}

/// `traced` sets `PICK_EVENTS` to an empty buffer while `act` runs. It returns `act`'s result with the events appended in that span and restores the value `PICK_EVENTS` held at entry.
#[cfg(test)]
pub(crate) fn traced<T>(act: impl FnOnce() -> T) -> (T, Vec<PickEvent>) {
    struct Restored(Option<Vec<PickEvent>>);
    impl Drop for Restored {
        fn drop(&mut self) {
            PICK_EVENTS.set(self.0.take());
        }
    }
    let _restored = Restored(PICK_EVENTS.replace(Some(Vec::new())));
    let done = act();
    let events = PICK_EVENTS.take().unwrap_or_default();
    (done, events)
}

#[cfg(test)]
fn trace(event: PickEvent) {
    crate::instrument::unmeasured(|| {
        PICK_EVENTS.with_borrow_mut(|events| {
            if let Some(events) = events {
                events.push(event);
            }
        });
    });
}

/// The reads and writes `device` delivered over its life.
#[cfg(test)]
fn data_commands_ended(device: &super::super::device::sim::SimControl) -> usize {
    device.delivered(Operation::Read) + device.delivered(Operation::Write)
}

/// `inner` with an empty registrant table, and the handle on it.
#[cfg(test)]
pub(crate) fn reserving(inner: SimDisk) -> (Reserving, Control) {
    let registry = registry();
    (reserving_as(inner, &registry, own(), 10), registry)
}

/// Pass the same handle to [`reserving_as`] for hosts that share a volume.
#[cfg(test)]
pub(crate) fn registry() -> Control {
    Rc::new(RefCell::new(Registry::default()))
}

/// An empty registrant table: no registrant, reservation type 0, every completion delivered, and a successful
/// Acquire and a preempt that moves the reservation to its issuer each leave type 2.
#[cfg(test)]
impl Default for Registry {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            rtype: 0,
            log: Vec::new(),
            issuers: Vec::new(),
            budget: None,
            silent: None,
            after_acquire: None,
            acquired_rtype: 2,
            preempted_rtype: 2,
            refuse: None,
            unwind: false,
            report_status: None,
            mutation_status: None,
            fail_after: None,
            services: 0,
            admissions: Vec::new(),
            admission_panics: false,
            reach_at_report: None,
            medium: 0,
            exclusion: false,
            excluded: 0,
            abort: false,
            aborted: 0,
            devices: Vec::new(),
            report_check: None,
            gone_at_submit: None,
            gone_at_pick: None,
            gone_at_reach: None,
            reach_ends_behind_read: None,
            gone_at_service: None,
            admin: None,
            gone_at_refusal: None,
            refusals: 0,
            report_check_unwinds: false,
            lost_unwinds: false,
            lost_queries: 0,
            lost_unwinds_at: None,
            held: 0,
            unrung: false,
            reservations_unrung: false,
            rung: Vec::new(),
            completes_rung: false,
            ticks_before_pick: None,
            preempt_unregisters: false,
            behind: None,
            answered: 0,
            unanswered: 0,
            leaves_reports: false,
            unlogged: 0,
        }
    }
}

/// A host double over `inner` that shares `registry`, the one reservation table of a volume, and issues its
/// commands as `own` from controller `cntlid`.
///
/// # Panics
///
/// When `inner` holds a command, an undelivered completion or a split command that waits for the end of a part that
/// a fault lost. An abort of the table ([`Registry::abort`]) takes each command on a double's device for one of the
/// double's own pair, and a split command keeps its token until its last part ends, so a double that takes over the
/// device of another one takes it idle.
#[cfg(test)]
pub(crate) fn reserving_as(
    inner: SimDisk,
    registry: &Control,
    own: Pair,
    cntlid: u16,
) -> Reserving {
    let device = inner.control();
    let idle = device.outstanding() == 0 && device.long_parts().is_empty();
    assert!(idle, "a host double takes its device idle");
    Reserving {
        registered: inner.outer(),
        inner,
        registry: Rc::clone(registry),
        own,
        cntlid,
        limits: Some(limits()),
        pending: VecDeque::new(),
        marks: VecDeque::new(),
        stopped: false,
        drained: false,
        left_out: 0,
        unannounced: 0,
        admitted: false,
    }
}

#[cfg(test)]
impl Reserving {
    /// The double checks Reports against the same `limits` it advertises.
    pub(crate) fn with_limits(self, limits: ReservationLimits) -> Self {
        Self {
            limits: Some(limits),
            ..self
        }
    }

    pub(crate) fn without_reservations(self) -> Self {
        Self {
            limits: None,
            ..self
        }
    }

    pub(crate) fn with_medium_open(self) -> Self {
        Self {
            admitted: true,
            ..self
        }
    }

    /// The simulated device, with the double's queue ended: the device keeps no registration of a reservation
    /// command the double held. The table forgets a device that it gives up idle, so no abort ends a command that the
    /// device's next driver submits. A device that still holds a command stays noted for the double's pair, and an
    /// abort ends what it then holds.
    pub(crate) fn into_disk(self) -> SimDisk {
        let device = self.inner.control();
        if device.outstanding() == 0 {
            (self.registry.borrow_mut().devices).retain(|(_, noted)| !noted.names(&device));
        }
        self.inner
    }
}

#[cfg(test)]
impl Registry {
    /// The reservation completions the host double issuing as `issuer` may still deliver; `None` is every one.
    fn budget_of(&self, issuer: Pair) -> Option<usize> {
        match self.silent == Some(issuer) {
            true => Some(0),
            false => self.budget,
        }
    }

    /// Whether the table's reservation excludes a medium command of `pair`: a reservation of type 2, Exclusive
    /// Access, stands and another pair holds it. A table that nobody holds excludes nobody.
    fn excludes(&self, pair: Pair) -> bool {
        let holder = self.entries.iter().find(|entry| entry.holder);
        self.rtype == 2 && holder.is_some_and(|holder| holder.pair != pair)
    }

    /// Notes that the double of `own` issued a medium command on `device`, in the place of a pair whose double gave
    /// that device up.
    fn issues(&mut self, own: Pair, device: &SimControl) {
        let noted = (self.devices.iter_mut()).find(|(_, noted)| noted.names(device));
        match noted {
            Some((pair, _)) => *pair = own,
            None => crate::instrument::unmeasured(|| {
                self.devices.retain(|(_, noted)| noted.upgrade().is_some());
                self.devices.push((own, device.downgrade()));
            }),
        }
    }

    /// Ends the medium commands of the host doubles of `removed` that their devices have not executed
    /// ([`Registry::abort`]).
    fn abort_commands(&mut self, removed: &[Pair]) {
        let aborted = DeviceStatus::Nvme(PREEMPT_ABORTED << 1);
        let devices = self.devices.iter();
        for (_, device) in devices.filter(|(pair, _)| removed.contains(pair)) {
            let Some(device) = device.upgrade() else {
                continue;
            };
            // The device ends no command that executed or that carries a scripted fault.
            let held = device.held().into_iter();
            let ended = held.filter(|held| device.try_end(held.token, aborted).is_ok());
            self.aborted += ended.count();
        }
    }

    /// The Report commands submitted to the driver, answered or still pending.
    pub(crate) fn reports(&self) -> usize {
        let logged = self.log.iter().filter(|command| command.is_report());
        self.unlogged + logged.count()
    }

    /// The Report commands the host double issuing as `issuer` submitted, answered or still pending.
    ///
    /// # Panics
    ///
    /// When `log` and `issuers` differ in length: the tally pairs the two index for index, and a command logged with
    /// no issuer pairs each later command with the issuer of the command after it.
    pub(crate) fn reports_by(&self, issuer: Pair) -> usize {
        assert_eq!(
            self.log.len(),
            self.issuers.len(),
            "each logged command has its issuer"
        );
        let logged = self.log.iter().zip(&self.issuers);
        (logged.filter(|(command, by)| command.is_report() && **by == issuer)).count()
    }

    /// The host double issues the command as `own` from controller `cntlid`; `execute` returns its status. A Report
    /// writes its bytes into `memory`, and every preempt form calls [`Registry::preempt`] with the command's issuing
    /// pair, so a type-2 preempt whose PRKEY no registrant carries completes with status 0 and changes nothing. Status 0
    /// is this double's default; the Linux NVMe target answers Reservation Conflict there, and a test that needs that
    /// answer scripts it through `mutation_status`. Neither answer is evidence of EBS behavior.
    fn execute(
        &mut self,
        command: ReservationCommand,
        memory: DmaRange,
        own: Pair,
        cntlid: u16,
    ) -> DeviceStatus {
        let conflict = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
        if !command.is_report()
            && let Some(status) = self.mutation_status.take()
        {
            return status;
        }
        match command {
            ReservationCommand::Register { new } => {
                match self
                    .entries
                    .iter()
                    .find(|entry| entry.pair.exhid == own.exhid)
                {
                    None => self.entries.push(Registrant {
                        cntlid,
                        holder: false,
                        pair: Pair {
                            exhid: own.exhid,
                            key: new,
                        },
                    }),
                    Some(entry) if entry.pair.key == new => {}
                    Some(_) => return conflict,
                }
            }
            ReservationCommand::Acquire { current } => {
                let foreign_holder = self
                    .entries
                    .iter()
                    .any(|entry| entry.holder && entry.pair.key != current);
                let Some(entry) = self
                    .entries
                    .iter_mut()
                    .find(|entry| entry.pair.exhid == own.exhid && entry.pair.key == current)
                else {
                    return conflict;
                };
                if foreign_holder {
                    return conflict;
                }
                entry.holder = true;
                self.rtype = self.acquired_rtype;
                if let Some(extra) = self.after_acquire.take() {
                    self.entries.push(extra);
                }
            }
            ReservationCommand::Report { .. } => {
                let mut bytes = encode_report(self.rtype, &self.entries);
                let len = memory.byte_len() as usize;
                bytes.resize(len, 0);
                // SAFETY: the table handed this memory to the driver with the command and takes it back only at the completion this execution posts; `len` is its length.
                unsafe {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), memory.addr().as_ptr(), len);
                }
                if let Some(status) = self.report_status.take() {
                    return status;
                }
            }
            ReservationCommand::PreemptAndAbort(preempt) => {
                return self.preempt(own, preempt.pair(), preempt.pair().key);
            }
            ReservationCommand::PreemptLineage(preempt) => {
                let preempted = preempt.preempted();
                // A preempt of the issuer's own key ends no command, of another host under that key either.
                let aborts = self.abort && preempt.pair().key != preempted;
                let named = self.entries.iter().map(|entry| entry.pair);
                let removed: Vec<Pair> = named
                    .filter(|pair| aborts && pair.key == preempted)
                    .collect();
                let status = self.preempt(own, preempt.pair(), preempted);
                if aborts && status == DeviceStatus::Nvme(0) {
                    self.abort_commands(&removed);
                }
                return status;
            }
            ReservationCommand::PreemptEnded(preempt) => {
                return self.preempt(own, preempt.pair(), preempt.ended());
            }
        }
        DeviceStatus::Nvme(0)
    }

    /// Preemption requires a registered `issuer` with `issuer.exhid == own.exhid`. When `preempted` is the holder's
    /// key, the issuer stays registered and becomes the one holder of a reservation of type `preempted_rtype`;
    /// otherwise every registration under `preempted` ends, including the issuer's when `issuer.key == preempted`.
    fn preempt(&mut self, own: Pair, issuer: Pair, preempted: Key) -> DeviceStatus {
        if issuer.exhid != own.exhid || !self.entries.iter().any(|entry| entry.pair == issuer) {
            return DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
        }
        if self.preempt_unregisters && issuer.key == preempted {
            self.entries.retain(|entry| entry.pair.key != preempted);
            if !self.entries.iter().any(|entry| entry.holder) {
                self.rtype = 0;
            }
            return DeviceStatus::Nvme(0);
        }
        let transfers = self
            .entries
            .iter()
            .any(|entry| entry.holder && entry.pair.key == preempted);
        self.entries
            .retain(|entry| entry.pair.key != preempted || (transfers && entry.pair == issuer));
        if transfers {
            for entry in &mut self.entries {
                entry.holder = entry.pair == issuer;
            }
            self.rtype = self.preempted_rtype;
        }
        DeviceStatus::Nvme(0)
    }
}

#[cfg(test)]
impl Reserving {
    /// While running, a double with reservation limits refuses reads and writes with `NotVerified` until `admit_medium` receives a gate whose `own()` matches `self.own`. A stopped double skips the admission check.
    fn medium_submitted(&mut self) -> Result<(), SubmitRefusal> {
        self.registry.borrow_mut().medium += 1;
        if self.limits.is_some() && !self.admitted && !self.stopped {
            self.inner.count_model_refusal();
            return Err(SubmitRefusal {
                reason: RefusalReason::NotVerified,
                code: None,
            });
        }
        Ok(())
    }

    /// Behind a medium submit that the device accepted, for each command that the device holds of it, the parts of a
    /// split one: it stays unrung where the registry says so, and the exclusion ends it where the table excludes this
    /// double's pair.
    fn medium_accepted(&mut self, token: CommandToken) {
        let mut registry = self.registry.borrow_mut();
        let device = self.inner.control();
        registry.issues(self.own, &device);
        let excluded = registry.exclusion && registry.excludes(self.own);
        if !registry.unrung && !excluded {
            return;
        }
        let conflict = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
        let parts = device.parts(token);
        let whole = parts.is_empty().then_some(token);
        for command in parts.into_iter().chain(whole) {
            if registry.unrung {
                self.inner.leave_unrung(command);
            }
            if excluded {
                (device.try_end(command, conflict))
                    .expect("a command that the device just accepted waits with no fault");
                registry.excluded += 1;
            }
        }
    }

    fn pick_into(&mut self, sink: &mut CompletionSink<'_>) {
        self.drained = false;
        let spent = SPENT_PICKS.with(|picks| picks.replace(picks.get().saturating_sub(1)));
        if spent > 0 {
            return;
        }
        let ticked = self.registry.borrow_mut().ticks_before_pick.take();
        if let Some(control) = ticked {
            control.tick(64);
        }
        let latch = self.registry.borrow_mut().gone_at_pick.take();
        if let Some((control, fails)) = latch {
            control.set_gone();
            if fails {
                self.registry.borrow_mut().held = self.pending.len();
                return;
            }
        }
        if self.left_out > 0 {
            self.hand_over(sink, self.left_out);
        }
        match PICK_CAP.with(Cell::get) {
            Some(cap) => {
                let room = cap.min(sink.remaining());
                let mut capped = Vec::with_capacity(room);
                let picked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    self.inner
                        .pick_completions(&mut CompletionSink::new(&mut capped, room));
                }));
                // If `pick_completions` panics, the caller's sink still receives each completion in `capped` exactly once before the unwind resumes.
                for completion in capped {
                    sink.push(completion)
                        .expect("the capped pick stayed inside the sink's room");
                }
                if let Err(payload) = picked {
                    std::panic::resume_unwind(payload);
                }
            }
            None => self.inner.pick_completions(sink),
        }
        self.hand_over(sink, self.pending.len());
        let budget = self.registry.borrow().budget_of(self.own);
        // What the budget lets out and the hand-over above did not take found no room in the sink.
        let announced = self.pending.len() - self.unannounced;
        let ready = budget.map_or(announced, |budget| budget.min(announced));
        self.left_out = self.left_out.max(ready);
        self.drained = self.inner.drained() && (announced == 0 || budget == Some(0));
    }

    /// Hands over at most `most` of the pending reservation completions that the registry's `budget` lets out, in
    /// the order of their submits, for as long as the sink has room. Each command executes right before its push,
    /// and each one taken lowers the count of the left-out completions, which stand at the front of `pending`.
    /// The method limits `most` to the commands ahead of the `unannounced` suffix of `pending`; a caller may pass
    /// more.
    fn hand_over(&mut self, sink: &mut CompletionSink<'_>, most: usize) {
        let mut most = most.min(self.pending.len() - self.unannounced);
        let mut registry = self.registry.borrow_mut();
        crate::instrument::unmeasured(|| {
            while most > 0 && registry.budget_of(self.own) != Some(0) && sink.remaining() > 0 {
                let ended = registry.behind.as_ref().map(data_commands_ended);
                if (self.marks.front().zip(ended)).is_some_and(|(mark, ended)| *mark > ended) {
                    break;
                }
                let Some((token, command, memory)) = self.pending.pop_front() else {
                    break;
                };
                most -= 1;
                self.left_out = self.left_out.saturating_sub(1);
                self.marks.pop_front();
                registry.answered += usize::from(command.is_report());
                if matches!(command, ReservationCommand::Report { .. })
                    && let Some((control, pair)) = registry.reach_at_report.take()
                {
                    control
                        .state_single_reach(pair, crate::failover::single_reach::tests::instance());
                }
                let status = match registry.fail_after {
                    Some((0, status)) => {
                        registry.fail_after = None;
                        status
                    }
                    Some((executed, status)) => {
                        registry.fail_after = Some((executed - 1, status));
                        registry.execute(command, memory, self.own, self.cntlid)
                    }
                    None => registry.execute(command, memory, self.own, self.cntlid),
                };
                if !command.is_report() && registry.unanswered > 0 {
                    registry.unanswered -= 1;
                    continue;
                }
                sink.push(Completion { token, status })
                    .expect("the sink had room for this completion");
                self.inner.settle_outer(token);
                if let Some(budget) = registry.budget.as_mut() {
                    *budget -= 1;
                }
            }
        });
    }
}

// SAFETY: The double returns refused data commands before device dispatch or data-buffer access. It forwards admitted data commands unchanged to the simulated device, which upholds the data-command contract; while the table's `exclusion` or `abort` is set, the status that the double or the table then scripts on such a command is a fault of that device, which moves no byte of the command and completes it once. A reservation command writes its memory only while it is pending, before its completion posts; each accepted token gets at most one completion, and exactly one unless its command's execution unwinds between its pop and its push, the registry's `unanswered` count takes its completion, or a `Stopped` quiesce comes first, which drops the pending reservation commands, so no reservation memory is touched after `Stopped`, and every later reservation submit refuses `DeviceGone`. Each accepted reservation token is registered with the simulated device from its submit until its completion reaches the caller's sink, a `Stopped` quiesce, or the end of the double, by its drop or by `into_disk`, where its queue goes with it; that device refuses an injection that names a registered token, so an injected completion reports no command that can still write its memory. `single_reach` returns the simulated device's statement unchanged (I11). `admit_medium` records the call. With `limits` set the call stays at the double: a gate whose `own()` matches the double's pair admits the double's reads and writes, and the simulated device keeps its medium commands refused while a scripted statement stands. With `limits` at `None` it forwards the caller's gate value unchanged, which opens the medium only for the pair the scripted statement names. I12 a pick takes each reservation command out of `pending`, executes it and pushes its one completion, so each pushed completion is its token's one report. A command not pushed stays pending for a later pick, but for one whose execution unwinds between its pop and its push and one whose completion the registry's `unanswered` count takes: that command is gone, with no completion, which keeps memory safe: its range is never written again, and the table keeps the buffer until a proven stop. No case scripts that unwind. A spent pick and a pick that `gone_at_pick` fails return ahead of the hand-over and of the simulated device's pick: each takes no command out of `pending` and pushes nothing. Where a pick left ready reservation completions out for want of room alone, a later pick hands those over first, as many as its room and the registry's `budget` take, and runs the simulated device's pick behind them, so a pick of that device that unwinds there leaves the completions handed over pushed, once, and every other reservation command pending for a later pick; in every other pick that reaches the simulated device's pick, that pick runs first, and one that unwinds leaves every pending reservation command for a later pick. With `PICK_CAP` set, the double moves each completion that device's pick pushed into the caller's sink, behind the pick's return and behind its unwind alike, before the unwind resumes, so each pushed completion reaches the caller once. I13 `pick_arrived` is that same pick with no ring behind it, of the simulated device's doorbell or of the double's own queue, so it reports under the rules above and releases no data command a submit left unrung; a reservation command accepted with the registry's `reservations_unrung` set stays pending through each `pick_arrived` until the ring that ends a `pick_completions`, or a `ring`, announces it, and every other pending reservation command stands released from its submit and is eligible for the ordinary hand-over in either pick, its scripted failures and suppressed pushes among them.
#[cfg(test)]
unsafe impl Disk for Reserving {
    fn geometry(&self) -> DeviceGeometry {
        if GEOMETRY_UNWINDS.get() {
            std::panic::resume_unwind(Box::new("the driver's geometry unwound"));
        }
        self.inner.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.medium_submitted()?;
        // SAFETY: the caller's contract passes through.
        let accepted = unsafe { self.inner.submit_read(token, device, memory) };
        if accepted.is_ok() {
            self.medium_accepted(token);
        }
        accepted
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.medium_submitted()?;
        // SAFETY: the caller's contract passes through.
        let accepted = unsafe { self.inner.submit_write(token, device, memory) };
        if accepted.is_ok() {
            self.medium_accepted(token);
        }
        accepted
    }

    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[DmaRange],
    ) -> Result<(), SubmitRefusal> {
        self.medium_submitted()?;
        // SAFETY: The caller satisfies `inner.submit_write_list`'s preconditions because the wrapper forwards `token`, `device`, and `pieces` unchanged.
        let accepted = unsafe { self.inner.submit_write_list(token, device, pieces) };
        if accepted.is_ok() {
            self.medium_accepted(token);
        }
        accepted
    }

    fn admit_medium(&mut self, gate: &super::Fenced) {
        let mut registry = self.registry.borrow_mut();
        let logged = registry.log.len();
        let after_medium = registry.medium > 0;
        registry.admissions.push((logged, after_medium));
        assert!(!registry.admission_panics, "the scripted admission panics");
        if self.limits.is_none() {
            self.inner.admit_medium(gate);
        } else if gate.own() == self.own {
            self.admitted = true;
        }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        match LIMITS_UNWIND_BEHIND.get() {
            Some(0) => {
                std::panic::resume_unwind(Box::new("the driver's reservation limits unwound"))
            }
            Some(passes) => LIMITS_UNWIND_BEHIND.set(Some(passes - 1)),
            None => {}
        }
        self.limits
    }

    fn single_reach(&self) -> Option<super::super::device::SingleReach<'_>> {
        let latch = (self.registry.try_borrow_mut())
            .ok()
            .and_then(|mut registry| registry.gone_at_reach.take());
        if let Some(control) = latch {
            control.set_gone();
        }
        let stated = self.inner.single_reach();
        let latch = (self.registry.try_borrow_mut())
            .ok()
            .and_then(|mut registry| registry.reach_ends_behind_read.take());
        if let Some(control) = latch {
            control.end_single_reach();
        }
        stated
    }

    fn lost(&self) -> bool {
        let unwinds = (self.registry.try_borrow_mut()).is_ok_and(|mut registry| {
            registry.lost_queries += 1;
            let query = registry.lost_queries;
            let counted = registry.lost_unwinds_at.take_if(|at| *at == query);
            std::mem::take(&mut registry.lost_unwinds) || counted.is_some()
        });
        if unwinds {
            std::panic::panic_any("the loss query unwinds");
        }
        self.inner.lost()
    }

    fn loss_word(&self) -> Option<crate::storage::LossWord> {
        self.inner.loss_word()
    }

    fn check_reservation_report(
        &self,
        bytes: &[u8],
    ) -> Result<(), super::super::device::ReportError> {
        let unwinds = (self.registry.try_borrow_mut())
            .is_ok_and(|mut registry| std::mem::take(&mut registry.report_check_unwinds));
        if unwinds {
            std::panic::resume_unwind(Box::new("the Report check unwinds"));
        }
        if let Some(error) = self.registry.borrow().report_check {
            return Err(error);
        }
        let limits = self
            .limits
            .ok_or(super::super::device::ReportError::Unchecked)?;
        super::super::device::check_report_identity(bytes, limits, self.own)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if self.stopped {
            return Err(SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                code: None,
            });
        }
        let mut registry = self.registry.borrow_mut();
        if let Some(reason) = registry.refuse {
            registry.refusals += 1;
            if let Some(control) = registry.gone_at_refusal.take() {
                control.set_gone();
            }
            return Err(SubmitRefusal { reason, code: None });
        }
        if registry.unwind {
            drop(registry);
            std::panic::panic_any("the reservation submit unwinds");
        }
        let own = self.own;
        let attached = match command {
            ReservationCommand::Register { new } => new == own.key,
            ReservationCommand::Acquire { current } => current == own.key,
            ReservationCommand::Report { .. } => true,
            ReservationCommand::PreemptAndAbort(preempt) => preempt.pair() == own,
            ReservationCommand::PreemptLineage(preempt) => preempt.pair() == own,
            ReservationCommand::PreemptEnded(preempt) => preempt.pair() == own,
        };
        if !attached {
            return Err(SubmitRefusal {
                reason: RefusalReason::NotVerified,
                code: None,
            });
        }
        crate::instrument::unmeasured(|| {
            self.inner.hold_outer(token);
            if registry.leaves_reports && command.is_report() {
                registry.unlogged += 1;
            } else {
                registry.log.push(command);
                registry.issuers.push(own);
            }
            assert!(
                registry.reservations_unrung || self.unannounced == 0,
                "a reservation command accepted with `reservations_unrung` clear stands behind {} that wait for \
                 their ring, and would announce them with no ring",
                self.unannounced
            );
            self.pending.push_back((token, command, memory));
            self.unannounced += usize::from(registry.reservations_unrung);
            let accepted = |device: &super::super::device::sim::SimControl| {
                device.accepted(Operation::Read) + device.accepted(Operation::Write)
            };
            self.marks
                .push_back(registry.behind.as_ref().map_or(0, accepted));
        });
        if let Some(control) = registry.gone_at_submit.take() {
            control.set_gone();
        }
        Ok(())
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        let limit = sink.remaining();
        self.pick_into(sink);
        crate::instrument::unmeasured(|| {
            let completes = self.registry.borrow().completes_rung;
            let released = self.inner.ring(completes);
            self.unannounced = 0;
            self.registry.borrow_mut().rung.push(released);
        });
        let pushed = limit - sink.remaining();
        trace(PickEvent::Pick { limit, raw: pushed });
    }

    /// The pick with no ring: it hands over what [`pick_completions`](Disk::pick_completions) would and leaves
    /// every unrung command at the simulated device unrung, so the registry's `rung` gains no entry. A
    /// reservation command that is announced is eligible for the hand-over of `pick_completions`, its scripted
    /// failures and suppressed pushes among them, and each `unannounced` command stays pending. `pick_arrived`
    /// returns the number of completions it pushed.
    fn pick_arrived(&mut self, sink: &mut CompletionSink<'_>) -> usize {
        let limit = sink.remaining();
        self.pick_into(sink);
        let pushed = limit - sink.remaining();
        trace(PickEvent::Pick { limit, raw: pushed });
        pushed
    }

    fn drained(&self) -> bool {
        trace(PickEvent::Drained(self.drained));
        self.drained
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.inner.quiesce();
        if status == QuiesceStatus::Stopped {
            self.pending.clear();
            self.inner.drop_outer();
            self.left_out = 0;
            self.unannounced = 0;
            self.marks.clear();
            self.stopped = true;
        }
        status
    }

    fn service(&mut self) {
        let latch = {
            let mut registry = self.registry.borrow_mut();
            registry.services += 1;
            registry.gone_at_service.take()
        };
        if let Some(control) = latch {
            control.set_gone();
        }
        if let Some(admin) = &mut self.registry.borrow_mut().admin {
            admin.service();
            if admin.lost() {
                self.inner.turn_gone();
            }
        }
        self.inner.service();
    }

    fn service_waits(&self) -> bool {
        (self.registry.borrow().admin.as_ref()).is_some_and(|admin| admin.waits())
    }

    fn statistics_handle(&self) -> Option<super::super::device::StatisticsHandle> {
        (self.registry.borrow().admin.as_ref()).and_then(|admin| admin.handle())
    }

    fn ring(&mut self) -> u32 {
        self.unannounced = 0;
        Disk::ring(&mut self.inner)
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.inner.attach_facts()
    }

    fn write_lane(&mut self, lane: Option<(u32, u64)>) {
        self.inner.write_lane(lane);
    }
}

/// The Report tally by issuing pair refuses a table that logged a command with no issuer: counted over that table,
/// each later command would pair with the issuer of the command after it.
#[test]
#[should_panic(expected = "each logged command has its issuer")]
fn a_report_tally_by_issuer_refuses_a_command_logged_with_no_issuer() {
    let mut table = Registry::default();
    table.log.push(ReservationCommand::Report { not_before: 0 });
    let _ = table.reports_by(own());
}

/// A reservation completion that the registry's budget lets out, and that a pick left out because the simulated
/// device's completions took every place of the sink, goes out first in the next pick, once, and the device's
/// completion it displaces there goes out in the pick behind, once. Eight reads stand ready here, enough to fill
/// two picks of four places: a double that hands a reservation completion over into the room the device's
/// completions leave in the sink leaves the Report out of the second pick as well.
#[test]
fn a_reservation_completion_a_full_pick_left_out_goes_out_first_in_the_next_pick_and_once() {
    use super::super::device::sim::SimConfig;
    use super::super::volume_fixture::{attached, config_for};
    const ROOM: usize = 4;
    let mut pages = [[0u8; 4096]; 9];
    let device = DeviceRange::new(0, 4096).unwrap();
    // The queue must hold the Report and eight reads at once.
    let (disk, control) = attached(SimConfig {
        queue_depth: 10,
        ..config_for(7)
    });
    let (driver, registry) = reserving(disk);
    let mut driver = driver.with_medium_open();
    let limits = driver
        .reservation_limits()
        .expect("premise: the double advertises reservation limits");
    // Range 0 backs the Report, whose length the contract takes from the validated limits; ranges 1 to 8 back one
    // read each.
    let memory: [DmaRange; 9] = std::array::from_fn(|n| {
        let len = if n == 0 { limits.report_bytes() } else { 4096 };
        page_range(&mut pages[n], len)
    });
    registry.borrow_mut().budget = Some(0);
    let report = ReservationCommand::Report { not_before: 0 };
    // SAFETY: page 0 backs this Report alone, in a range of the length the double's limits give a Report; no
    // reference to `pages` is live, and the pages outlive `driver`, whose third pick below delivers the Report's
    // completion.
    unsafe { driver.submit_reservation(CommandToken::from_raw(100), report, memory[0]) }
        .expect("premise: the driver accepts a Report");
    for read in 1..=8 {
        let token = CommandToken::from_raw(read);
        // SAFETY: page `read` backs this read alone, no reference to `pages` is live, and the pages outlive
        // `driver`, whose picks below deliver every read's completion.
        unsafe { driver.submit_read(token, device, memory[read as usize]) }
            .expect("premise: the driver accepts a read");
        control.post(token);
    }
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![1, 2, 3, 4], false),
        "premise: while the budget holds the Report, a pick takes four of the eight reads that stand ready"
    );
    for read in [1, 2, 3, 4] {
        let token = CommandToken::from_raw(read + 8);
        // SAFETY: the pick above delivered the completion of the read that page `read` backed, so the page backs
        // this read alone; no reference to `pages` is live, and the pages outlive `driver`, whose picks below
        // deliver this read's completion.
        unsafe { driver.submit_read(token, device, memory[read as usize]) }
            .expect("premise: the driver accepts a read");
        control.post(token);
    }
    registry.borrow_mut().budget = None;
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![5, 6, 7, 8], false),
        "eight reads stand ready for the pick's four places, and the released Report finds no room behind them"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![100, 9, 10, 11], false),
        "the Report that the pick before had no room for goes out first, and three of the four reads that stand ready follow it"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![12], true),
        "the read the Report displaced goes out in the next pick, and neither the Report nor a read goes out twice"
    );
    assert_eq!(picked(&mut driver, ROOM), (Vec::new(), true));
}

/// One pick of `room` places: the tokens of the completions it returns, in their order, and the double's answer to
/// `drained` behind it.
#[cfg(test)]
fn picked(driver: &mut Reserving, room: usize) -> (Vec<u64>, bool) {
    let mut out = Vec::with_capacity(room);
    driver.pick_completions(&mut CompletionSink::new(&mut out, room));
    let tokens = out.iter().map(|completion: &Completion| completion.token);
    (tokens.map(CommandToken::raw).collect(), driver.drained())
}

/// `page_range` checks that `len` fits `page` before submission because `Registry::execute` copies a Report of the
/// length its range states.
///
/// The caller must keep `page` alive and at a stable address and reserve it for the command while the command is
/// outstanding. A case that unwinds at an assertion with a command outstanding makes no further call of the
/// driver or of its control, which drop ahead of the pages: the simulated device and the double run a command,
/// and so write its memory, only inside such a call. That holds for a simulated device alone.
///
/// # Panics
///
/// `page_range` panics if `len` exceeds 4096 bytes.
#[cfg(test)]
fn page_range(page: &mut [u8; 4096], len: u32) -> DmaRange {
    let bytes = page
        .get_mut(..len as usize)
        .expect("premise: the command's range fits its page");
    DmaRange::new(std::ptr::NonNull::from(bytes).cast(), 0, len)
}

/// A reservation command submitted behind a pick takes no place ahead of the simulated device's completions: no
/// pick left it out. A first pick of two places takes two of three ready reads and leaves a ready Report out for
/// want of room; a second Report is then submitted. The next pick hands the first Report over first, the third
/// read takes the place behind it, and the second Report goes out in the pick behind. A double that marks its
/// queue with one flag, at which the next pick hands every pending reservation completion over first, returns
/// the second Report in the third read's place.
#[test]
fn a_reservation_command_submitted_behind_a_pick_takes_no_place_ahead_of_the_device() {
    use super::super::volume_fixture::{BUFFER, device_with};
    const ROOM: usize = 2;
    let mut pages = [[0u8; 4096]; 5];
    let device = DeviceRange::new(0, 4096).unwrap();
    let (disk, control) = device_with(7, BUFFER);
    let (driver, _registry) = reserving(disk);
    let mut driver = driver.with_medium_open();
    let limits = driver
        .reservation_limits()
        .expect("premise: the double advertises reservation limits");
    // Ranges 0 and 1 back one Report each, in the length the double's limits give a Report; ranges 2 to 4 back one
    // read each.
    let memory: [DmaRange; 5] = std::array::from_fn(|n| {
        let len = if n < 2 { limits.report_bytes() } else { 4096 };
        page_range(&mut pages[n], len)
    });
    let report = ReservationCommand::Report { not_before: 0 };
    // SAFETY: page 0 backs this Report alone, no reference to `pages` is live, and the pages outlive `driver`,
    // whose second pick below delivers the Report's completion.
    unsafe { driver.submit_reservation(CommandToken::from_raw(100), report, memory[0]) }
        .expect("premise: the driver accepts a Report");
    for read in 1..=3 {
        let token = CommandToken::from_raw(read);
        // SAFETY: page `read + 1` backs this read alone, no reference to `pages` is live, and the pages outlive
        // `driver`, whose picks below deliver every read's completion.
        unsafe { driver.submit_read(token, device, memory[read as usize + 1]) }
            .expect("premise: the driver accepts a read");
        control.post(token);
    }
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![1, 2], false),
        "premise: three reads stand ready for the pick's two places, and the Report finds no room behind them"
    );
    // SAFETY: page 1 backs this Report alone, no reference to `pages` is live, and the pages outlive `driver`,
    // whose second pick below delivers the Report's completion.
    unsafe { driver.submit_reservation(CommandToken::from_raw(101), report, memory[1]) }
        .expect("premise: the driver accepts a second Report");
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![100, 3], false),
        "the Report the pick before left out goes out first and the ready read behind it; no pick left the second Report out"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![101], true),
        "the second Report, which the pick before left out for want of room, goes out, and nothing goes out twice"
    );
    assert_eq!(picked(&mut driver, ROOM), (Vec::new(), true));
}

/// Two reservation completions that one pick left out for want of room alone, more than the next pick has places
/// for, go out first, in the order of their submits, pick by pick: a first pick of one place takes a ready read
/// and leaves two ready Reports out, the second pick takes the first Report, and the third takes the second Report
/// ahead of a read that stands ready by then, which goes out in the pick behind. A double that spends a pick's
/// mark whole at the next pick's first hand-over, and marks anew only what the device's completions crowded out,
/// returns the read at the third pick and leaves the second Report out for want of room a second time. A third
/// Report, submitted once both have gone out, takes no place ahead of a read that stands ready: no pick left it
/// out. A double whose hand-over leaves its count of left-out completions as it stood returns the third Report in
/// that read's place.
#[test]
fn reservation_completions_a_pick_left_out_beyond_the_next_pick_s_room_go_out_first_pick_by_pick() {
    use super::super::volume_fixture::{BUFFER, device_with};
    const ROOM: usize = 1;
    let mut pages = [[0u8; 4096]; 5];
    let device = DeviceRange::new(0, 4096).unwrap();
    let (disk, control) = device_with(7, BUFFER);
    let (driver, _registry) = reserving(disk);
    let mut driver = driver.with_medium_open();
    let limits = driver
        .reservation_limits()
        .expect("premise: the double advertises reservation limits");
    // Ranges 0 and 1 each back one Report; ranges 2 through 4 each back one read.
    let memory: [DmaRange; 5] = std::array::from_fn(|n| {
        let len = if n < 2 { limits.report_bytes() } else { 4096 };
        page_range(&mut pages[n], len)
    });
    let report = ReservationCommand::Report { not_before: 0 };
    for page in [0, 1] {
        let token = CommandToken::from_raw(100 + page as u64);
        // SAFETY: page `page` backs this Report alone, no reference to `pages` is live, and the pages outlive
        // `driver`, whose second and third picks below deliver the two Reports' completions.
        unsafe { driver.submit_reservation(token, report, memory[page]) }
            .expect("premise: the driver accepts a Report");
    }
    let post_read = |driver: &mut Reserving, read: u64| {
        let token = CommandToken::from_raw(read);
        // SAFETY: page `read + 1` backs this read alone, no reference to `pages` is live, and the pages outlive
        // `driver`, whose picks below deliver this read's completion.
        unsafe { driver.submit_read(token, device, memory[read as usize + 1]) }
            .expect("premise: the driver accepts a read");
        control.post(token);
    };
    post_read(&mut driver, 1);
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![1], false),
        "premise: the ready read takes the pick's one place, and the two Reports find no room behind it"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![100], false),
        "the first of the two Reports the pick before left out goes out first, and the pick has no place for the second"
    );
    post_read(&mut driver, 2);
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![101], false),
        "the second Report, left out for want of room alone, keeps its place ahead of the read that stands ready"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![2], true),
        "the read the second Report displaced goes out in the next pick, and nothing goes out twice"
    );
    // SAFETY: the second pick above delivered the completion of the Report that page 0 backed, so the page backs
    // this Report alone; no reference to `pages` is live, and the pages outlive `driver`.
    unsafe { driver.submit_reservation(CommandToken::from_raw(102), report, memory[0]) }
        .expect("premise: the driver accepts a third Report");
    post_read(&mut driver, 3);
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![3], false),
        "both Reports that a pick left out have gone, and no pick left the third out, so the ready read takes the pick's one place; a double whose hand-over leaves its count of left-out completions as it stood, or whose pick's end adds the ready completions to that count, returns the third Report here"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![102], true),
        "the third Report, which the pick before left out for want of room, goes out, and nothing goes out twice"
    );
    assert_eq!(picked(&mut driver, ROOM), (Vec::new(), true));
}

/// A reservation completion that a pick left out for want of room alone keeps its place through a pick at which
/// the registry's `budget` holds it. A first pick of one place takes a ready read and leaves a ready Report out;
/// the budget then holds the Report through a second pick, which takes a second read; with the budget lifted, the
/// third pick hands the Report over ahead of a third read that stands ready, which goes out in the pick behind. A
/// double that marks its queue with one flag, which a pick under a held budget takes down, returns the third read
/// at the third pick and leaves the Report out for want of room a second time, and so does a count that each
/// pick's end sets anew from what the budget lets out then.
#[test]
fn a_left_out_reservation_completion_keeps_its_place_through_a_pick_the_budget_holds_it_at() {
    use super::super::volume_fixture::{BUFFER, device_with};
    const ROOM: usize = 1;
    let mut pages = [[0u8; 4096]; 4];
    let device = DeviceRange::new(0, 4096).unwrap();
    let (disk, control) = device_with(7, BUFFER);
    let (driver, registry) = reserving(disk);
    let mut driver = driver.with_medium_open();
    let limits = driver
        .reservation_limits()
        .expect("premise: the double advertises reservation limits");
    // Range 0 backs the Report, in the length the double's limits give a Report; ranges 1 to 3 back one read each.
    let memory: [DmaRange; 4] = std::array::from_fn(|n| {
        let len = if n == 0 { limits.report_bytes() } else { 4096 };
        page_range(&mut pages[n], len)
    });
    let report = ReservationCommand::Report { not_before: 0 };
    // SAFETY: page 0 backs this Report alone, no reference to `pages` is live, and the pages outlive `driver`,
    // whose third pick below delivers the Report's completion.
    unsafe { driver.submit_reservation(CommandToken::from_raw(100), report, memory[0]) }
        .expect("premise: the driver accepts a Report");
    let post_read = |driver: &mut Reserving, read: u64| {
        let token = CommandToken::from_raw(read);
        // SAFETY: page `read` backs this read alone, no reference to `pages` is live, and the pages outlive
        // `driver`, whose picks below deliver this read's completion.
        unsafe { driver.submit_read(token, device, memory[read as usize]) }
            .expect("premise: the driver accepts a read");
        control.post(token);
    };
    post_read(&mut driver, 1);
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![1], false),
        "premise: the ready read takes the pick's one place, and the Report the budget lets out finds no room"
    );
    registry.borrow_mut().budget = Some(0);
    post_read(&mut driver, 2);
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![2], true),
        "premise: the budget holds the Report at this pick, which takes the second read and reads drained"
    );
    registry.borrow_mut().budget = None;
    post_read(&mut driver, 3);
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![100], false),
        "the Report the first pick left out for want of room alone goes out ahead of the read that stands ready"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![3], true),
        "the read the Report displaced goes out in the next pick, and nothing goes out twice"
    );
    assert_eq!(picked(&mut driver, ROOM), (Vec::new(), true));
}

/// A positive budget bounds the completions a full pick leaves out to the ones the budget lets out. Two Reports
/// are pending under a budget of one, and a ready read fills a pick of one place, which leaves out the one Report
/// the budget let out. With the budget lifted, a pick of two places hands that Report over first and a ready read
/// behind it, and the second Report goes out in the pick behind. A double that counts every pending reservation
/// completion as left out whenever the budget is above zero returns both Reports at the second pick and leaves
/// the read out.
#[test]
fn a_budget_of_one_leaves_one_of_two_reports_out_of_a_full_pick() {
    use super::super::volume_fixture::{BUFFER, device_with};
    let mut pages = [[0u8; 4096]; 4];
    let device = DeviceRange::new(0, 4096).unwrap();
    let (disk, control) = device_with(7, BUFFER);
    let (driver, registry) = reserving(disk);
    let mut driver = driver.with_medium_open();
    let limits = driver
        .reservation_limits()
        .expect("premise: the double advertises reservation limits");
    let memory: [DmaRange; 4] = std::array::from_fn(|n| {
        let len = if n < 2 { limits.report_bytes() } else { 4096 };
        page_range(&mut pages[n], len)
    });
    let report = ReservationCommand::Report { not_before: 0 };
    for page in [0, 1] {
        let token = CommandToken::from_raw(100 + page as u64);
        // SAFETY: page `page` backs this Report alone, no reference to `pages` is live, and the pages outlive
        // `driver`.
        unsafe { driver.submit_reservation(token, report, memory[page]) }
            .expect("premise: the driver accepts a Report");
    }
    for read in [1, 2] {
        let token = CommandToken::from_raw(read);
        // SAFETY: page `read + 1` backs this read alone, no reference to `pages` is live, and the pages outlive
        // `driver`.
        unsafe { driver.submit_read(token, device, memory[read as usize + 1]) }
            .expect("premise: the driver accepts a read");
        control.post(token);
    }
    registry.borrow_mut().budget = Some(1);
    assert_eq!(
        picked(&mut driver, 1),
        (vec![1], false),
        "premise: two reads stand ready for the pick's one place, and the budget lets one of the two Reports out, which finds no room"
    );
    registry.borrow_mut().budget = None;
    assert_eq!(
        picked(&mut driver, 2),
        (vec![100, 2], false),
        "the one Report the budget let out at the full pick goes out first and the ready read behind it; the budget held the second Report there, so no pick left it out, and a double that counts every pending Report as left out whenever the budget is above zero returns it in the read's place"
    );
    assert_eq!(
        picked(&mut driver, 2),
        (vec![101], true),
        "the second Report, which the pick before left out for want of room, goes out, and nothing goes out twice"
    );
    assert_eq!(picked(&mut driver, 2), (Vec::new(), true));
}

/// A pick of the simulated device that unwinds behind the first hand-over leaves each left-out completion reported
/// once. A first pick of one place takes a ready read and leaves two ready Reports out; the second pick hands the
/// first Report over, and the device's pick behind it unwinds, so the caller's sink holds that Report alone. The
/// next pick returns the second Report ahead of a read that stands ready, and the first Report does not go out
/// again. A double that takes a command out of its queue only once the device's pick has returned hands the first
/// Report over a second time.
#[test]
fn a_device_pick_that_unwinds_behind_a_hand_over_leaves_each_left_out_completion_reported_once() {
    use super::super::device::sim::Unwind;
    use super::super::volume_fixture::{BUFFER, device_with};
    const ROOM: usize = 1;
    let mut pages = [[0u8; 4096]; 4];
    let device = DeviceRange::new(0, 4096).unwrap();
    let (disk, control) = device_with(7, BUFFER);
    let (driver, _registry) = reserving(disk);
    let mut driver = driver.with_medium_open();
    let limits = driver
        .reservation_limits()
        .expect("premise: the double advertises reservation limits");
    let memory: [DmaRange; 4] = std::array::from_fn(|n| {
        let len = if n < 2 { limits.report_bytes() } else { 4096 };
        page_range(&mut pages[n], len)
    });
    let report = ReservationCommand::Report { not_before: 0 };
    for page in [0, 1] {
        let token = CommandToken::from_raw(100 + page as u64);
        // SAFETY: page `page` backs this Report alone, no reference to `pages` is live, and the pages outlive
        // `driver`.
        unsafe { driver.submit_reservation(token, report, memory[page]) }
            .expect("premise: the driver accepts a Report");
    }
    for read in [1, 2] {
        let token = CommandToken::from_raw(read);
        // SAFETY: page `read + 1` backs this read alone, no reference to `pages` is live, and the pages outlive
        // `driver`.
        unsafe { driver.submit_read(token, device, memory[read as usize + 1]) }
            .expect("premise: the driver accepts a read");
        control.post(token);
    }
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![1], false),
        "premise: the first read takes the pick's one place, and the two Reports find no room behind it"
    );
    control.unwind_next(Some(Unwind::Pick));
    let mut out = Vec::with_capacity(ROOM);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        driver.pick_completions(&mut CompletionSink::new(&mut out, ROOM));
    }));
    let payload = unwound.expect_err("premise: the pick unwinds");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the driver unwound"),
        "premise: the unwind is the one scripted for the simulated device's pick"
    );
    let tokens: Vec<u64> = (out.iter())
        .map(|completion: &Completion| completion.token.raw())
        .collect();
    assert_eq!(
        tokens,
        [100],
        "the first Report reached the caller's sink ahead of the simulated device's pick, which unwound"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![101], false),
        "the second Report keeps its place ahead of the read that stands ready, and the first, reported ahead of the unwind, does not go out again; a double that takes a command out of its queue once the device's pick has returned hands the first Report over a second time"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![2], true),
        "the read the second Report displaced goes out in the next pick, and nothing goes out twice"
    );
    assert_eq!(picked(&mut driver, ROOM), (Vec::new(), true));
}

/// A `PICK_CAP`-limited pick forwards completions even when the simulated device unwinds after pushing them.
/// Both `poll` and `poll_arrived` record the loss and deliver the pushed read's terminal exactly once before
/// propagating the unwind, and every buffer returns to the arena.
#[test]
fn a_capped_device_pick_that_unwinds_behind_its_push_leaves_the_pushed_completion_reported_once() {
    use super::super::device::sim::Unwind;
    use super::super::device::{Admission, CommandTable, PoolKind, Terminal};
    use super::super::ledger::EngineBudget;
    use super::super::volume_fixture::{BUFFER, DEPTH, device_with};
    for reaping in [false, true] {
        let arena = arena();
        let (disk, control) = device_with(7, BUFFER);
        let driver = reserving(disk).0.with_medium_open();
        let mut table =
            CommandTable::new(driver, &arena, DEPTH, &mut EngineBudget::new(usize::MAX))
                .map_err(|(error, _)| error)
                .expect("premise: the table takes the double");
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let token = table
            .submit_read(buffer, DeviceRange::new(0, 4096).unwrap())
            .map_err(|rejected| rejected.refusal)
            .expect("premise: the driver accepts the read");
        control.post(token);
        control.unwind_next(Some(Unwind::Pushed));
        let mut out = Vec::with_capacity(4);
        PICK_CAP.set(Some(1));
        let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if reaping {
                table.poll_arrived(&mut out);
            } else {
                table.poll(&mut out);
            }
        }));
        PICK_CAP.set(None);
        let payload =
            polled.expect_err("the unwind of the device's pick reaches the poll's caller");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"the driver unwound"),
            "premise: the unwind is the one scripted for the simulated device's pick"
        );
        let [
            Terminal::Read {
                token: named,
                status,
                ..
            },
        ] = &out[..]
        else {
            panic!(
                "reaping {reaping}: the poll delivers the read the device pushed ahead of its unwind; a double that copies the capped pick's completions into the caller's sink on a normal return alone drops it: {out:?}"
            );
        };
        assert_eq!(
            (*named, *status),
            (token, DeviceStatus::Kernel(4096)),
            "reaping {reaping}: the terminal is the posted read's own"
        );
        let report = table.report();
        assert_eq!(
            (
                report.admission,
                table.recorded_loss(),
                report.pending,
                report.abandoned,
                report.free_slots
            ),
            (Admission::Lost, true, 0, 0, u32::from(DEPTH)),
            "reaping {reaping}: the unwound poll loses the table and leaves no command out"
        );
        let mut again = Vec::with_capacity(4);
        table.poll(&mut again);
        assert!(
            again.is_empty(),
            "reaping {reaping}: the read's terminal goes out once: {again:?}"
        );
        assert_eq!(
            table.report().stale,
            0,
            "reaping {reaping}: the table met one completion for the read; a double that forwards the pushed completion twice leaves the second counted as stale"
        );
        let pool = arena.report(PoolKind::ReadResponse);
        assert_eq!(
            (pool.count, pool.free, pool.storage, pool.quarantined),
            (4, 3, 0, 0),
            "reaping {reaping}: the terminal holds the read's buffer, the one buffer of the pool's four that is out"
        );
        drop((out, again, table));
        assert!(
            arena.release().is_ok(),
            "reaping {reaping}: every buffer came back with its terminal"
        );
    }
}

/// The simulated device refuses an injected completion for a reservation command the double still holds. A Report
/// waits under a budget of zero, where it can still write its page, and an injection that names its token is
/// refused as pending. Once the Report's own completion has gone out, once, the device accepts an injection for
/// the token again. A double that keeps the tokens it accepts in its own queue alone has the first injection
/// accepted, and a table then hands the Report's buffer back while the Report can still write it.
#[test]
fn an_injection_that_names_a_reservation_command_the_double_holds_is_refused_as_pending() {
    use super::super::device::sim::{Injection, ScriptKind, ScriptReason, ScriptRefusal};
    use super::super::volume_fixture::{BUFFER, device_with};
    const ROOM: usize = 2;
    let mut page = [0u8; 4096];
    let (disk, control) = device_with(7, BUFFER);
    let (mut driver, registry) = reserving(disk);
    let limits = driver
        .reservation_limits()
        .expect("premise: the double advertises reservation limits");
    let memory = page_range(&mut page, limits.report_bytes());
    registry.borrow_mut().budget = Some(0);
    let token = CommandToken::from_raw(100);
    let report = ReservationCommand::Report { not_before: 0 };
    // SAFETY: the page backs this Report alone, no reference to `page` is live, and the page outlives `driver`.
    unsafe { driver.submit_reservation(token, report, memory) }
        .expect("premise: the driver accepts a Report");
    let second = Completion {
        token,
        status: DeviceStatus::Nvme(0),
    };
    let pending = ScriptRefusal {
        kind: ScriptKind::Injection,
        reason: ScriptReason::Pending(token),
    };
    assert_eq!(
        control.try_inject(second, Injection::Duplicate),
        Err(pending),
        "the budget holds the Report, which can still write its page, so the control refuses a completion for its token; a double that keeps the tokens it accepts in its own queue alone has this injection accepted"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (Vec::new(), true),
        "premise: the budget holds the Report, and the refused injection posted nothing"
    );
    registry.borrow_mut().budget = None;
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![100], true),
        "the Report's own completion goes out"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (Vec::new(), true),
        "the Report's completion went out once"
    );
    assert_eq!(
        control.try_inject(second, Injection::Duplicate),
        Ok(()),
        "the Report's completion reached the caller, so the control accepts a second report for its token"
    );
    assert_eq!(picked(&mut driver, ROOM), (vec![100], true));
}

/// The registrations of a double end with the double. A Report waits under a budget of zero and an injection that
/// names its token is refused as pending. Once the double has given its device up through `into_disk`, or has
/// dropped, its queue is gone and the Report can run no longer, and the device accepts an injection for the
/// token. A device that keeps the registration behind the double's end refuses that injection as pending with no
/// command left that could write the page.
#[test]
fn an_injection_that_names_a_report_of_a_double_that_is_gone_is_accepted() {
    use super::super::device::sim::{Injection, ScriptKind, ScriptReason, ScriptRefusal};
    use super::super::volume_fixture::{BUFFER, device_with};
    for extracted in [true, false] {
        let mut page = [0u8; 4096];
        let (disk, control) = device_with(7, BUFFER);
        let (mut driver, registry) = reserving(disk);
        let limits = driver
            .reservation_limits()
            .expect("premise: the double advertises reservation limits");
        let memory = page_range(&mut page, limits.report_bytes());
        registry.borrow_mut().budget = Some(0);
        let token = CommandToken::from_raw(100);
        let report = ReservationCommand::Report { not_before: 0 };
        // SAFETY: the page backs this Report alone, no reference to `page` is live, and the page outlives `driver`,
        // whose end below ends the Report with its queue.
        unsafe { driver.submit_reservation(token, report, memory) }
            .expect("premise: the driver accepts a Report");
        let second = Completion {
            token,
            status: DeviceStatus::Nvme(0),
        };
        let pending = ScriptRefusal {
            kind: ScriptKind::Injection,
            reason: ScriptReason::Pending(token),
        };
        assert_eq!(
            control.try_inject(second, Injection::Duplicate),
            Err(pending),
            "extracted {extracted}: premise: the double holds the Report, so the control refuses a completion for its token"
        );
        let disk = if extracted {
            Some(driver.into_disk())
        } else {
            drop(driver);
            None
        };
        assert_eq!(
            control.try_inject(second, Injection::Duplicate),
            Ok(()),
            "extracted {extracted}: the double's queue ended with it, so no Report of the token can run"
        );
        drop(disk);
    }
}

/// The device refuses an injection for the tokens a double holds and for no other. A Report waits under a budget
/// of zero, and an injection that names a token no command carries is accepted and goes out at the next pick,
/// beside the Report the budget still holds. A device that refuses every injection while a double holds a
/// reservation command passes the cases that inject the held token alone.
#[test]
fn an_injection_that_names_another_token_passes_while_the_double_holds_a_report() {
    use super::super::device::sim::Injection;
    use super::super::volume_fixture::{BUFFER, device_with};
    const ROOM: usize = 2;
    let mut page = [0u8; 4096];
    let (disk, control) = device_with(7, BUFFER);
    let (mut driver, registry) = reserving(disk);
    let limits = driver
        .reservation_limits()
        .expect("premise: the double advertises reservation limits");
    let memory = page_range(&mut page, limits.report_bytes());
    registry.borrow_mut().budget = Some(0);
    let report = ReservationCommand::Report { not_before: 0 };
    // SAFETY: the page backs this Report alone, no reference to `page` is live, and the page outlives `driver`.
    unsafe { driver.submit_reservation(CommandToken::from_raw(100), report, memory) }
        .expect("premise: the driver accepts a Report");
    let other = Completion {
        token: CommandToken::from_raw(101),
        status: DeviceStatus::Nvme(0),
    };
    assert_eq!(
        control.try_inject(other, Injection::Foreign),
        Ok(()),
        "no command carries token 101, so the held Report's registration does not refuse it"
    );
    assert_eq!(
        picked(&mut driver, ROOM),
        (vec![101], true),
        "the injection goes out, and the budget still holds the Report"
    );
}

/// A `silent` pair holds back the completions of the double that issues as it and of no other. Two doubles share one
/// table and each has a Report pending while the option names the first. A pick of each then delivers the second's
/// Report alone, and the first's goes out once the option is lifted. A double that reads the option as its own
/// whichever pair it names holds the second's Report back as well.
#[test]
fn a_silent_pair_holds_back_its_own_double_s_report_and_lets_another_issuer_s_out() {
    use super::super::volume_fixture::{BUFFER, device_with};
    const ROOM: usize = 2;
    let mut pages = [[0u8; 4096]; 2];
    let registry = registry();
    let issuers = [(own(), 10), (foreign(), 11)];
    let mut doubles = issuers
        .map(|(pair, cntlid)| reserving_as(device_with(7, BUFFER).0, &registry, pair, cntlid));
    registry.borrow_mut().silent = Some(own());
    for (n, (double, page)) in (100..).zip(doubles.iter_mut().zip(&mut pages)) {
        let limits = double
            .reservation_limits()
            .expect("premise: the double advertises reservation limits");
        let memory = page_range(page, limits.report_bytes());
        let report = ReservationCommand::Report { not_before: 0 };
        // SAFETY: the page backs this Report alone, no reference to it is live behind this call, and the pages
        // outlive `doubles`.
        unsafe { double.submit_reservation(CommandToken::from_raw(n), report, memory) }
            .expect("premise: the double accepts a Report");
    }
    let [silent, other] = &mut doubles;
    assert_eq!(
        [picked(silent, ROOM), picked(other, ROOM)],
        [(Vec::new(), true), (vec![101], true)],
        "the option names the first double's pair, so the second's Report alone goes out"
    );
    registry.borrow_mut().silent = None;
    assert_eq!(
        [picked(silent, ROOM), picked(other, ROOM)],
        [(vec![100], true), (Vec::new(), true)],
        "the first double's Report waited for the option to be lifted"
    );
}

/// A reservation submit whose token an injection already posted breaks the driver's precondition, as a data submit
/// of that token does, and the double panics on it. A double that accepts the submit has the injection delivered
/// as the command's completion while the command can still write its memory.
#[test]
#[should_panic(expected = "an outer submission breaks the Disk precondition")]
fn a_reservation_submit_over_a_posted_injection_of_its_token_panics() {
    use super::super::device::sim::Injection;
    use super::super::volume_fixture::{BUFFER, device_with};
    let mut page = [0u8; 4096];
    let (disk, control) = device_with(7, BUFFER);
    let (mut driver, _registry) = reserving(disk);
    let limits = driver
        .reservation_limits()
        .expect("premise: the double advertises reservation limits");
    let memory = page_range(&mut page, limits.report_bytes());
    let token = CommandToken::from_raw(100);
    let foreign = Completion {
        token,
        status: DeviceStatus::Nvme(0),
    };
    control.inject(foreign, Injection::Foreign);
    let report = ReservationCommand::Report { not_before: 0 };
    // SAFETY: the page backs this Report alone, no reference to `page` is live, and the page outlives `driver`.
    let _ = unsafe { driver.submit_reservation(token, report, memory) };
}

#[test]
fn a_reserving_double_refuses_a_read_and_a_write_until_a_gate_value_names_its_own_pair() {
    use super::super::device::Operation;
    use super::super::volume_fixture::{BUFFER, device_with};
    let mut pages = [[0u8; 4096]; 7];
    let memory: [DmaRange; 7] = std::array::from_fn(|n| {
        DmaRange::new(std::ptr::NonNull::from(&mut pages[n]).cast(), 0, 4096)
    });
    let device = DeviceRange::new(0, 4096).unwrap();
    let (disk, control) = device_with(7, BUFFER);
    let (mut double, registry) = reserving(disk);
    let mut next = 0_usize;
    let mut sent = |double: &mut Reserving, write: bool| {
        let (token, memory) = (CommandToken::from_raw(next as u64 + 1), memory[next]);
        next += 1;
        // SAFETY: Each command has exclusive access to its own page. The borrows used to build `memory` end before submission, and `pages` outlives the receiving double.
        let submitted = unsafe {
            match write {
                true => double.submit_write(token, device, memory),
                false => double.submit_read(token, device, memory),
            }
        };
        submitted.map_err(|refusal| refusal.reason)
    };
    let refused = Err(RefusalReason::NotVerified);
    assert_eq!(
        (sent(&mut double, false), sent(&mut double, true)),
        (refused, refused),
        "with no gate value passed"
    );
    double.admit_medium(&super::Fenced::assumed_for(foreign()));
    assert_eq!(
        (sent(&mut double, false), sent(&mut double, true)),
        (refused, refused),
        "behind a gate value for another pair"
    );
    assert_eq!(
        (
            control.accepted(Operation::Read),
            control.accepted(Operation::Write)
        ),
        (0, 0),
        "a refused command stays with the double"
    );
    assert_eq!(medium(&control), 4, "each refused command counts");
    double.admit_medium(&super::Fenced::assumed_for(own()));
    assert_eq!(
        (sent(&mut double, false), sent(&mut double, true)),
        (Ok(()), Ok(())),
        "behind a gate value for the double's own pair"
    );
    assert_eq!(
        (
            control.accepted(Operation::Read),
            control.accepted(Operation::Write)
        ),
        (1, 1)
    );
    assert_eq!(
        (registry.borrow().medium, registry.borrow().admissions.len()),
        (6, 2),
        "the registry counts each submit, refused or admitted, and each gate value"
    );
    let (disk, plain_control) = device_with(8, BUFFER);
    let mut plain = reserving(disk).0.without_reservations();
    assert_eq!(sent(&mut plain, false), Ok(()));
    assert_eq!(plain_control.accepted(Operation::Read), 1);
}

/// A rule of the table that ends a medium command of [`own`]'s double.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
enum Rule {
    Exclusion,
    Abort,
}

#[cfg(test)]
impl Rule {
    /// The status that the rule gives a command.
    fn status(self) -> DeviceStatus {
        match self {
            Self::Exclusion => DeviceStatus::Nvme(RESERVATION_CONFLICT << 1),
            Self::Abort => DeviceStatus::Nvme(PREEMPT_ABORTED << 1),
        }
    }
}

/// How [`own`]'s double submits the command of a [`Ruling`]: a write or a read that its device runs in `parts`
/// parts, with the doorbell held back where `unrung` is set.
#[derive(Debug, Clone, Copy)]
#[cfg(test)]
struct Sent {
    write: bool,
    parts: u32,
    unrung: bool,
}

#[cfg(test)]
impl Sent {
    /// A read and a write, each whole and in two parts, and each with the doorbell rung and held back.
    fn each() -> [Self; 8] {
        std::array::from_fn(|arm| Self {
            write: arm & 1 != 0,
            parts: if arm & 2 != 0 { 2 } else { 1 },
            unrung: arm & 4 != 0,
        })
    }
}

/// One 8 KiB command of [`own`]'s double, with what the rule `on` left of it. The command's memory holds `0x22` and
/// its range of the medium `0x11`. The memory is the caller's: `'b` borrows it for as long as a `Ruling` lives, so no
/// caller moves, reads or frees it while the device can hold the command.
#[cfg(test)]
struct Ruling<'b> {
    driver: Reserving,
    control: super::super::device::sim::SimControl,
    registry: Control,
    memory: DmaRange,
    borrowed: std::marker::PhantomData<&'b mut [u8; RULED]>,
}

/// The length of a [`Ruling`]'s command.
#[cfg(test)]
const RULED: usize = 8192;

#[cfg(test)]
impl<'b> Ruling<'b> {
    const TOKEN: CommandToken = CommandToken::from_raw(1);

    /// Submits the command over `bytes` and lets the rule `on` act.
    fn over(on: Option<Rule>, sent: Sent, bytes: &'b mut [u8; RULED]) -> Self {
        let mut ruling = Self::stands(on, sent, bytes);
        (ruling.submits(sent.write)).expect("premise: the double's device accepts the command");
        let held = ruling.control.held().len();
        assert_eq!(
            held, sent.parts as usize,
            "premise: the parts at the device"
        );
        ruling.acts();
        ruling
    }

    /// The double ahead of the command, over the memory `bytes`. Under the exclusion [`foreign`] holds as the command
    /// comes, and under the abort, and with no rule on, [`own`] does.
    fn stands(on: Option<Rule>, sent: Sent, bytes: &'b mut [u8; RULED]) -> Self {
        use super::super::volume_fixture::{BUFFER, device_with};
        let (disk, control) = device_with(7, BUFFER);
        control.set_part(RULED as u32 / sent.parts);
        control.shared_media().borrow_mut()[..RULED].fill(0x11);
        bytes.fill(0x22);
        let (driver, registry) = reserving(disk);
        let foreign_holds = on == Some(Rule::Exclusion);
        let mut table = registry.borrow_mut();
        table.exclusion = on == Some(Rule::Exclusion);
        table.abort = on == Some(Rule::Abort);
        table.unrung = sent.unrung;
        table.rtype = 2;
        table.entries = [(own(), !foreign_holds), (foreign(), foreign_holds)]
            .map(|(pair, holder)| Registrant {
                cntlid: 1,
                holder,
                pair,
            })
            .to_vec();
        drop(table);
        let memory = std::ptr::NonNull::from(bytes).cast();
        Self {
            driver: driver.with_medium_open(),
            control,
            registry,
            memory: DmaRange::new(memory, 0, RULED as u32),
            borrowed: std::marker::PhantomData,
        }
    }

    fn submits(&mut self, write: bool) -> Result<(), SubmitRefusal> {
        let device = DeviceRange::new(0, RULED as u32).unwrap();
        // SAFETY: `memory` is the caller's bytes, which back this command alone. Their borrow `'b` keeps them in place
        // and every other use away for as long as `self` lives. `self` gives them back at `ends`, behind the command's
        // completion, or drops with the device, which runs a command in calls of its two halves alone.
        unsafe {
            match write {
                true => (self.driver).submit_write(Self::TOKEN, device, self.memory),
                false => (self.driver).submit_read(Self::TOKEN, device, self.memory),
            }
        }
    }

    /// [`foreign`]'s lineage preempt, which completes, where [`own`] holds. Where [`foreign`] does, the exclusion
    /// acts at the submit.
    fn acts(&self) {
        if !self.registry.borrow().exclusion {
            preempts(&self.registry, foreign(), self.memory);
        }
    }

    /// The completions of the command behind a tick of the device, the byte its range of the medium holds throughout,
    /// and the counts of the two rules. A command that waits for the doorbell takes one turn more ahead of that tick,
    /// whose pick rings: no tick runs it there, and the pick hands nothing over. The command's memory is the caller's
    /// again behind this call.
    ///
    /// # Panics
    ///
    /// When the pick hands no completion of the command over, behind which alone the device is done with its memory.
    fn ends(mut self) -> (Vec<Completion>, Option<u8>, (usize, usize)) {
        if self.registry.borrow().unrung {
            assert_eq!(self.turn(), Vec::new(), "a command ended ahead of its ring");
        }
        let out = self.turn();
        let done = out.iter().any(|ended| ended.token == Self::TOKEN);
        assert!(done, "the device holds the command's memory: {out:?}");
        let table = self.registry.borrow();
        (out, self.medium(), (table.excluded, table.aborted))
    }

    /// A tick of the device and the completions of the double's pick behind it.
    fn turn(&mut self) -> Vec<Completion> {
        self.control.tick(64);
        let mut out = Vec::with_capacity(4);
        (self.driver).pick_completions(&mut CompletionSink::new(&mut out, 4));
        out
    }

    /// The byte that the command's range of the medium holds throughout.
    fn medium(&self) -> Option<u8> {
        uniform(&self.control.shared_media().borrow()[..RULED])
    }
}

/// The byte that `bytes` holds throughout.
#[cfg(test)]
fn uniform(bytes: &[u8]) -> Option<u8> {
    let first = *bytes.first()?;
    bytes.iter().all(|byte| *byte == first).then_some(first)
}

/// A rule of the table ends a command that the device runs in two parts as it ends a whole one: the command
/// completes once, with the rule's status, and no byte moves, in its memory or on the medium. With no rule on the
/// same command moves every byte. The same holds of a command whose doorbell is held back, behind its ring: each part
/// waits for it. A double that names the caller's token alone finds no such command at the device: its exclusion lets
/// both parts run, and its doorbell unwinds ahead of the rule.
#[test]
fn a_rule_that_ends_a_command_ends_each_part_of_a_split_one_and_no_byte_moves() {
    for sent in Sent::each() {
        let completes = |status| {
            let token = Ruling::TOKEN;
            vec![Completion { token, status }]
        };
        let ends = |on| {
            let mut bytes = [0; RULED];
            let (ended, medium, counts) = Ruling::over(on, sent, &mut bytes).ends();
            (ended, [uniform(&bytes), medium], counts)
        };
        let (moved, parts) = (if sent.write { 0x22 } else { 0x11 }, sent.parts as usize);
        let whole = completes(DeviceStatus::Kernel(RULED as i32));
        assert_eq!(
            ends(None),
            (whole, [Some(moved); 2], (0, 0)),
            "control: no rule, {sent:?}"
        );
        for rule in [Rule::Exclusion, Rule::Abort] {
            let counts = match rule {
                Rule::Exclusion => (parts, 0),
                Rule::Abort => (0, parts),
            };
            assert_eq!(
                ends(Some(rule)),
                (completes(rule.status()), [Some(0x22), Some(0x11)], counts),
                "{rule:?}, {sent:?}"
            );
        }
    }
}

/// A write that a rule of the table ended lands no byte where a power cut comes ahead of its completion, whole or in
/// two parts, and ahead of its ring where the doorbell is held back. With no rule on, some of the same cuts land the
/// same write, and as many of them land it where a scripted error status waits on it: a cut reads no fault. A rule that
/// leaves the command such a fault alone leaves the write to the cut.
#[test]
fn a_write_that_a_rule_ended_lands_nothing_at_a_power_cut_ahead_of_its_completion() {
    use super::super::device::sim::Fault;
    for sent in Sent::each().into_iter().filter(|sent| sent.write) {
        let landed = |on, scripted: Option<Fault>| {
            let lands = |seed: &u64| {
                let mut bytes = [0; RULED];
                let ruling = Ruling::over(on, sent, &mut bytes);
                if let Some(fault) = scripted {
                    let parts = ruling.control.held().into_iter();
                    parts.for_each(|part| ruling.control.fault(part.token, fault));
                }
                ruling.control.cut(*seed);
                ruling.medium() != Some(0x11)
            };
            (0..16).filter(lands).count()
        };
        let (bare, status) = (landed(None, None), Fault::Status(Rule::Abort.status()));
        assert!(bare > 0, "control: no rule, {sent:?}");
        let scripted = landed(None, Some(status));
        assert_eq!(scripted, bare, "control: a scripted status, {sent:?}");
        for rule in [Rule::Exclusion, Rule::Abort] {
            assert_eq!(landed(Some(rule), None), 0, "{rule:?}, {sent:?}");
        }
    }
}

/// A split write whose second part is scripted to unwind leaves no part at the device, so a rule that acts between the
/// unwind and the next tick has none to end: no byte lands at the tick or at a power cut in its place, and no
/// completion comes. A device that keeps the first part keeps it past both rules here, where no submit of the double
/// has returned.
#[test]
fn a_split_write_whose_submit_unwinds_leaves_no_part_that_runs_past_a_rule() {
    use super::super::device::sim::Unwind;
    let sent = Sent {
        write: true,
        parts: 2,
        unrung: false,
    };
    for rule in [Rule::Abort, Rule::Exclusion] {
        for cut in std::iter::once(None).chain((0..16).map(Some)) {
            let mut bytes = [0; RULED];
            let mut ruling = Ruling::stands(Some(rule), sent, &mut bytes);
            ruling.control.unwind_after(1, Some(Unwind::Submit));
            let submits = std::panic::AssertUnwindSafe(|| ruling.submits(sent.write));
            let unwound = std::panic::catch_unwind(submits);
            assert!(
                unwound.is_err(),
                "premise: the second part's submit unwinds"
            );
            ruling.acts();
            let ended = match cut {
                None => ruling.turn(),
                Some(seed) => {
                    ruling.control.cut(seed);
                    Vec::new()
                }
            };
            let left = (ended, ruling.medium());
            assert_eq!(left, (Vec::new(), Some(0x11)), "{rule:?}, cut {cut:?}");
        }
    }
}

/// The lineage preempt of `issuer` over [`own`], the holder of the table of `registry`, which completes with success.
/// It leaves `memory` untouched.
#[cfg(test)]
fn preempts(registry: &Control, issuer: Pair, memory: DmaRange) {
    use crate::failover::evidence::{Report, ReservationType};
    let mut table = registry.borrow_mut();
    let entries = table.entries.clone();
    let report = Report {
        submitted_at: 0,
        rtype: ReservationType::ExclusiveAccess,
        regctl: entries.len() as u32,
        entries: &entries,
    };
    let recorded = entries.iter().map(|entry| &entry.pair);
    let bounds = bounds_of(limits());
    let preempt =
        crate::storage::LineagePreempt::resolve(&report, recorded, &[own()], issuer, &bounds)
            .expect("premise: the Report shows the recorded holder");
    let preempt = ReservationCommand::PreemptLineage(preempt);
    let status = table.execute(preempt, memory, issuer, 1);
    assert_eq!(status, DeviceStatus::Nvme(0), "premise: the preempt");
}

/// A double that takes the device of another one issues on it for its own pair alone, over the earlier one's table and
/// over a table of its own: an abort at the preempt of the earlier pair's registration ends no command of the later
/// one. The later double reads its pair from the earlier table in the call that builds it, as a caller does that holds
/// the table borrowed. A table that keeps the earlier pair on the device ends the later pair's read there, and one that
/// puts the later pair in its place alone never learns of a pair that issues over another table.
#[test]
fn a_preempt_of_the_pair_that_gave_a_device_up_ends_no_command_of_the_pair_that_took_it() {
    use super::super::volume_fixture::{BUFFER, device_with};
    let taker = Pair {
        exhid: Exhid::new([3; 16]).unwrap(),
        ..foreign()
    };
    for shared in [true, false] {
        let another = registry();
        let mut pages = [[0u8; 4096]; 2];
        let memory = pages.each_mut().map(|page| page_range(page, 4096));
        let device = DeviceRange::new(0, 4096).unwrap();
        let (disk, control) = device_with(7, BUFFER);
        let (earlier, registry) = reserving(disk);
        let mut earlier = earlier.with_medium_open();
        registry.borrow_mut().abort = true;
        registry.borrow_mut().rtype = 2;
        registry.borrow_mut().entries = [(own(), true), (foreign(), false), (taker, false)]
            .map(|(pair, holder)| Registrant {
                cntlid: 1,
                holder,
                pair,
            })
            .to_vec();
        // SAFETY: page 0 backs this read alone, no reference to `pages` is live, and the pages outlive the device, whose
        // next pick delivers the read's completion.
        unsafe { earlier.submit_read(CommandToken::from_raw(1), device, memory[0]) }
            .expect("premise: the device accepts the earlier pair's read");
        control.tick(1);
        assert_eq!(picked(&mut earlier, 4), (vec![1], true), "premise");

        let disk = earlier.into_disk();
        let table = if shared { &registry } else { &another };
        let later = reserving_as(disk, table, registry.borrow().entries[2].pair, 2);
        let mut later = later.with_medium_open();
        // SAFETY: page 1 backs this read alone, no reference to `pages` is live, and the pages outlive the device, whose
        // next pick delivers the read's completion.
        unsafe { later.submit_read(CommandToken::from_raw(2), device, memory[1]) }
            .expect("premise: the device accepts the later pair's read");
        preempts(&registry, foreign(), memory[1]);
        control.tick(1);
        let mut out = Vec::with_capacity(4);
        later.pick_completions(&mut CompletionSink::new(&mut out, 4));
        let read = Completion {
            token: CommandToken::from_raw(2),
            status: DeviceStatus::Kernel(4096),
        };
        let left = (out, registry.borrow().aborted);
        assert_eq!(left, (vec![read], 0), "over the earlier table: {shared}");
    }
}

/// A lineage preempt ends no command where its PRKEY is its issuer's own key: a table laid by hand in which the
/// preempted holder shares that key under another host ID. The issuer stays registered and takes the reservation, and
/// the write that it has at its device completes and lands, as the displaced host's does. A table that takes every pair
/// under the key ahead of the preempt for a removed one ends the issuer's own write.
#[test]
fn a_lineage_preempt_of_a_key_that_its_issuer_shares_ends_no_command() {
    use super::super::volume_fixture::{BUFFER, device_with};
    let sharer = Pair {
        key: own().key,
        ..foreign()
    };
    for writer in [sharer, own()] {
        let registry = registry();
        let mut table = registry.borrow_mut();
        (table.abort, table.rtype) = (true, 2);
        table.entries = [(own(), true), (sharer, false)]
            .map(|(pair, holder)| Registrant {
                cntlid: 1,
                holder,
                pair,
            })
            .to_vec();
        drop(table);
        let mut page = [0x22; 4096];
        let memory = page_range(&mut page, 4096);
        let (disk, control) = device_with(7, BUFFER);
        let mut double = reserving_as(disk, &registry, writer, 1).with_medium_open();
        let (token, device) = (
            CommandToken::from_raw(1),
            DeviceRange::new(0, 4096).unwrap(),
        );
        // SAFETY: the page backs this write alone, no reference to it is live, and it outlives the device.
        unsafe { double.submit_write(token, device, memory) }
            .expect("premise: the device accepts the write");
        preempts(&registry, sharer, memory);
        control.tick(1);
        let mut out = Vec::with_capacity(4);
        double.pick_completions(&mut CompletionSink::new(&mut out, 4));
        let status = DeviceStatus::Kernel(4096);
        let landed = uniform(&control.device(0, 4096));
        let table = registry.borrow();
        let left: Vec<_> = (table.entries.iter())
            .map(|entry| (entry.pair, entry.holder))
            .collect();
        assert_eq!(
            (out, landed, table.aborted, left),
            (
                vec![Completion { token, status }],
                Some(0x22),
                0,
                vec![(sharer, true)]
            ),
            "the write of {writer:?}"
        );
    }
}

/// A double refuses a device whose split command lost one part to a fault: no command waits there and no completion,
/// and the device still holds the command's token for the end that never comes. A double that counts the commands and
/// the completions alone takes that device, and a split command that reuses the token meets the earlier one's entry in
/// the device's ledger.
#[test]
#[should_panic(expected = "a host double takes its device idle")]
fn a_double_over_a_device_that_waits_for_a_lost_part_of_a_split_command_panics() {
    use super::super::device::sim::Fault;
    let sent = Sent {
        write: false,
        parts: 2,
        unrung: false,
    };
    let mut bytes = [0; RULED];
    let mut ruling = Ruling::stands(None, sent, &mut bytes);
    ruling.submits(sent.write).expect("premise: both parts");
    let part = ruling.control.held()[0].token;
    ruling.control.fault(part, Fault::DropCommand);
    let ended = ruling.turn();
    let left = (ended, ruling.control.outstanding());
    assert_eq!(left, (Vec::new(), 0), "premise: one part lost, one picked");
    let _ = reserving_as(ruling.driver.into_disk(), &ruling.registry, foreign(), 1);
}

/// A double refuses a device that still holds a command of another double, since an abort would take that command
/// for one of the later double's pair.
#[test]
#[should_panic(expected = "a host double takes its device idle")]
fn a_double_over_a_device_that_holds_a_command_of_another_one_panics() {
    let mut bytes = [0; RULED];
    let ruling = Ruling::over(None, Sent::each()[0], &mut bytes);
    let _ = reserving_as(ruling.driver.into_disk(), &ruling.registry, foreign(), 1);
}
