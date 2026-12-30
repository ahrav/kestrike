//! A reservation-capable test driver for the attach gate and the host fencer: [`Reserving`] passes data commands to a simulated device and answers Register, Acquire, Report, both Preempt-and-Abort forms and the ended-key Preempt itself from a modeled registrant table, so the simulated device's capture holds only medium commands. Several host doubles share one table per volume ([`reserving_as`]), each issuing its commands under its own pair. A preempt updates the table. While running, a double with reservation limits refuses reads and writes with `NotVerified` until `admit_medium` receives a gate whose `own()` matches the double's pair; from then on its medium commands reach the simulated device in every reservation state. Every preempt form leaves every command already queued at a host double or the simulated device to complete in its own order, so a test over this double checks the table transition alone.

#[cfg(test)]
use std::cell::{Cell, RefCell};
#[cfg(test)]
use std::collections::VecDeque;
#[cfg(test)]
use std::rc::Rc;

use super::super::device::ReservationLimits;
#[cfg(test)]
use super::super::device::sim::SimDisk;
#[cfg(test)]
use super::super::device::{
    AttachFacts, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange,
    DeviceStatus, DmaRange, QuiesceStatus, RefusalReason, SubmitRefusal,
};
#[cfg(test)]
use super::super::device::{Disk, Operation, ReservationCommand};
use crate::failover::evidence::Pair;
#[cfg(test)]
use crate::failover::evidence::RESERVATION_CONFLICT;
#[cfg(test)]
use crate::failover::evidence::Registrant;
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

/// Fixture authorities use these bounds: one retry, a window limit of `u64::MAX`, and the Report timeout from
/// `limits`.
pub(crate) fn bounds_of(limits: ReservationLimits) -> crate::failover::bounds::Bounds {
    bounds_with(limits, u64::MAX, 0)
}

/// Fixture authorities use a Report period of 100 microseconds and one retry. Panics when `Bounds::new` refuses
/// `window` and `clock_error`, as a fixture input error.
#[track_caller]
pub(crate) fn bounds_with(
    limits: ReservationLimits,
    window: u64,
    clock_error: u64,
) -> crate::failover::bounds::Bounds {
    crate::failover::bounds::Bounds::new(
        limits.registrants(),
        1,
        window,
        limits.report_timeout(),
        100,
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
#[cfg(test)]
pub(crate) fn reserving_as(
    inner: SimDisk,
    registry: &Control,
    own: Pair,
    cntlid: u16,
) -> Reserving {
    Reserving {
        inner,
        registry: Rc::clone(registry),
        own,
        cntlid,
        limits: Some(limits()),
        pending: VecDeque::new(),
        marks: VecDeque::new(),
        stopped: false,
        drained: false,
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

    pub(crate) fn into_disk(self) -> SimDisk {
        self.inner
    }
}

#[cfg(test)]
impl Registry {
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
                return self.preempt(own, preempt.pair(), preempt.preempted());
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

    fn mark_unrung(&mut self, token: CommandToken) {
        if self.registry.borrow().unrung {
            self.inner.leave_unrung(token);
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
        match PICK_CAP.with(Cell::get) {
            Some(cap) => {
                let room = cap.min(sink.remaining());
                let mut capped = Vec::with_capacity(room);
                self.inner
                    .pick_completions(&mut CompletionSink::new(&mut capped, room));
                for completion in capped {
                    sink.push(completion)
                        .expect("the capped pick stayed inside the sink's room");
                }
            }
            None => self.inner.pick_completions(sink),
        }
        let mut registry = self.registry.borrow_mut();
        crate::instrument::unmeasured(|| {
            while registry.budget != Some(0) && sink.remaining() > 0 {
                let ended = registry.behind.as_ref().map(data_commands_ended);
                if (self.marks.front().zip(ended)).is_some_and(|(mark, ended)| *mark > ended) {
                    break;
                }
                let Some((token, command, memory)) = self.pending.pop_front() else {
                    break;
                };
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
                if let Some(budget) = registry.budget.as_mut() {
                    *budget -= 1;
                }
            }
        });
        let held = registry.budget == Some(0);
        drop(registry);
        self.drained = self.inner.drained() && (self.pending.is_empty() || held);
    }
}

// SAFETY: The double returns refused data commands before device dispatch or data-buffer access. It forwards admitted data commands unchanged to the simulated device, which upholds the data-command contract. A reservation command writes its memory only while it is pending, before its completion posts; each accepted token gets exactly one completion unless a `Stopped` quiesce comes first, which drops the pending reservation commands, so no reservation memory is touched after `Stopped`, and every later reservation submit refuses `DeviceGone`. `single_reach` returns the simulated device's statement unchanged (I11). `admit_medium` records the call. With `limits` set the call stays at the double: a gate whose `own()` matches the double's pair admits the double's reads and writes, and the simulated device keeps its medium commands refused while a scripted statement stands. With `limits` at `None` it forwards the caller's gate value unchanged, which opens the medium only for the pair the scripted statement names. I12 a pick runs the simulated device's pick first and then takes each reservation command out of `pending` right before its one push, so a pick of that device that unwinds leaves every pending reservation command for a later pick; with `PICK_CAP` set, no case scripts that device's pick to unwind behind its pushes.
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
            self.mark_unrung(token);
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
            self.mark_unrung(token);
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
            self.mark_unrung(token);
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
            if registry.leaves_reports && command.is_report() {
                registry.unlogged += 1;
            } else {
                registry.log.push(command);
                registry.issuers.push(own);
            }
            self.pending.push_back((token, command, memory));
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
        self.inner.ring();
        let pushed = limit - sink.remaining();
        trace(PickEvent::Pick { limit, raw: pushed });
    }

    fn drained(&self) -> bool {
        trace(PickEvent::Drained(self.drained));
        self.drained
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.inner.quiesce();
        if status == QuiesceStatus::Stopped {
            self.pending.clear();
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
