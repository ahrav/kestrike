use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::tests::{
    Wire, attachment, content, custody_reading, endpoint_on, host_over, inline, release_from,
    warm_volume, warm_volume_holding,
};
use super::{
    Attachment, Served, Teardown, Unbrought, bring_up, recovery_line, serve, teardown, turn,
};
use crate::failover::evidence::RESERVATION_CONFLICT;
use crate::failover::fresh::tests::registrant;
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, ShardRecord, VolumeRecord, delta_blocks};
use crate::failover::report::{Exceeded, Observed};
use crate::failover::restart::tests::{own, shard_now, volume_id};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Deposing, Event, State};
use crate::failover::takeover::tests::{
    Unfenced, c_host, c_pair, fence_owner, rewrite, stored_c, takeover_of,
};
use crate::host::fencer_tests::{Driving, commands, fencer_of, shared_table};
use crate::host::recover::{Recovery, Role};
use crate::host::recover_tests::{own_holds, recovered, recovered_on, tenure};
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate, Rerun};
use crate::net::link::{Faults, Landed, LinkEnd, Net, network};
use crate::net::owner_tests::{Mux, collect, sourced_client};
use crate::net::ownership::{ActivatedEpoch, session_of};
use crate::net::{Client, Outcome as Fetched, Owner, Releases, RequestId, SessionState, Status};
use crate::storage::device::sim::{Fault, Media, SimControl, SimDisk, Stage as Ready, Unwind};
use crate::storage::device::{Call, DeviceNotes, Grown, ScriptedAdmin, calls, statistics_page};
use crate::storage::gate_fixture::Ticking;
use crate::storage::gate_fixture::{Control, OwnerClock, Reserving, Strategy, arena_with};
use crate::storage::portable::scripted::{ClockScript, ScriptedClock, TEST_EARLIEST};
use crate::storage::portable::{Reading, Trust};
use crate::storage::store::Key;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store_tests::{client as store_client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{block_unit, object_key, region, storage};
use crate::storage::{
    AuthorityRefusal, Bomb, BufferArena, DeviceStatus, Dropped, EngineBudget, IO_UNIT,
    MetadataOutcome, RecoveryPhase, RecoveryReport, Storage,
};

/// The microseconds one round lasts.
pub(crate) const ROUND_US: u64 = 100;
thread_local! {
    pub(crate) static ROUND_CAP: Cell<u64> = const { Cell::new(20_000) };
}
/// The network end of the stage's client, and the end of its owner.
pub(crate) const CLIENT_END: usize = 0;
pub(crate) const OWNER_END: usize = 1;

pub(crate) type TestOwner<'w, D = Reserving> = Owner<'w, 'w, 'w, TestPlatform, D, Mux<'w>>;

/// One `Live` tenure of this host over the warm volume, restarted at `E = 5`, with a client on one link to its
/// owner. The tenure's serving clock reads `now`, which each round advances by [`ROUND_US`].
pub(crate) struct Stage<'w, D: crate::storage::Disk = Reserving> {
    pub(crate) owner: Option<TestOwner<'w, D>>,
    pub(crate) rounds: Rounds<'w>,
    pub(crate) store: Shared,
    pub(crate) storage: &'w Storage<TestPlatform>,
    pub(crate) arena: &'w BufferArena<TestPlatform>,
    pub(crate) media: Media,
    pub(crate) registry: Control,
    /// The volume clock repeats `TRUSTED` (or the caller's reading under `staged_reading_on`) until a test queues
    /// another reading.
    pub(crate) clock: ClockScript,
    /// The drain bound each `serve` and `teardown` of the stage takes.
    pub(crate) patience: u64,
}

/// The world outside the owner: each round advances the link and the clock cell, polls the client and ticks the
/// device, unless `frozen` holds the device's commands.
pub(crate) struct Rounds<'w> {
    pub(crate) client: RefCell<Client<'w, LinkEnd<'w>>>,
    net: Rc<RefCell<Net<'w>>>,
    pub(crate) control: SimControl,
    pub(crate) now: Rc<Cell<u64>>,
    turn: Cell<u64>,
    /// [`Rounds::round`] latches `capped` before panicking when `turn >= ROUND_CAP`. `Stage::serve_until` and
    /// `Stage::teardown` panic when it is set.
    capped: Cell<bool>,
    pub(crate) frozen: Cell<bool>,
    /// The bytes `serve` wrote to its record sink so far.
    record: Rc<RefCell<Vec<u8>>>,
    /// How the record sink answers a write, and the write calls it took.
    sink: Cell<Answer>,
    writes: Cell<u32>,
    /// The destructors that ran for the payload of an [`Answer::Bomb`] write.
    dropped: Dropped,
    /// The serving clock's readings so far.
    pub(crate) clock_reads: Rc<Cell<u32>>,
    /// Microseconds added to every round's time, so a test can move the clock past the round bound.
    pub(crate) skip: Cell<u64>,
    /// `late` pairs each request ID whose `Fetched::Complete` [`Rounds::fetched_late`] defers with the round of first observation.
    late: RefCell<Vec<(RequestId, u64)>>,
    /// `Some(units)` arms the rounds: each round calls [`end_second_use`] over `units` until it returns `true`.
    once: RefCell<Option<Range<u64>>>,
}

pub(crate) fn journal_units(layout: &Layout) -> Range<u64> {
    layout.units - delta_blocks(layout)..layout.units
}

/// Injects `DeviceStatus::Kernel(-5)` into at most one pending write whose first unit lies in `units`. The function
/// returns `true` exactly when a write receives the fault.
pub(crate) fn end_second_use(control: &SimControl, units: &Range<u64>) -> bool {
    end_use(control, units, DeviceStatus::Kernel(-5))
}

pub(crate) fn end_use(control: &SimControl, units: &Range<u64>, status: DeviceStatus) -> bool {
    let ready = control.ready(Ready::Execute);
    let candidates = control.candidates(Ready::Execute);
    for (token, candidate) in ready.into_iter().zip(candidates) {
        let [.., write, _, _, high, mid, low] = candidate.0;
        let unit = u64::from(u32::from_be_bytes([0, high, mid, low]));
        let failure = Fault::Status(status);
        if write == 1 && units.contains(&unit) && control.try_fault(token, failure).is_ok() {
            return true;
        }
    }
    false
}

/// The `u64` argument is the round number.
pub(crate) type RoundObserver = Box<dyn FnMut(u64, &SimControl)>;

thread_local! {
    pub(crate) static ROUND_START: RefCell<Option<RoundObserver>> = const { RefCell::new(None) };
    pub(crate) static CAPTURES: Cell<bool> = const { Cell::new(false) };
    /// WINDOW-WAIT: whether the stages that [`staged_on`] builds play the window wait. Clear by default, so the
    /// harness leaves the wait out; a case of the rule sets it for its own stages.
    pub(crate) static WAITS: Cell<bool> = const { Cell::new(false) };
}

/// What a test plants to see a bring-up that ended short of `Live`, with the checkpoint the tenure's warm source named.
pub(crate) type RefusedObserver = Box<
    dyn for<'s, 'a, 'm> FnMut(
        &mut Unbrought<'s, 'a, 'm, TestPlatform, Reserving, Mux<'a>>,
        Option<crate::failover::records::NamedCheckpoint>,
    ),
>;

thread_local! {
    pub(crate) static REFUSED: RefCell<Option<RefusedObserver>> = const { RefCell::new(None) };
}

/// How the record sink answers a write.
#[derive(Clone, Copy)]
enum Answer {
    Accept,
    Refuse,
    /// Answers `Interrupted`, which `write_all` retries with no bound.
    Interrupt,
    /// Takes the first byte alone, which `write_all` follows with the rest.
    Short,
    Unwind,
    /// Unwinds with a [`Bomb`] payload.
    Bomb,
}

/// The stage's record sink, which a script reads between turns.
struct Sink<'r, 'w>(&'r Rounds<'w>);

impl std::io::Write for Sink<'_, '_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.writes.set(self.0.writes.get() + 1);
        // A write that is offered again with no bound ends here, as an unwind of the turn.
        assert!(
            self.0.writes.get() <= 100,
            "the sink was offered its line past a hundred times"
        );
        match self.0.sink.get() {
            Answer::Accept => self.0.record.borrow_mut().extend_from_slice(bytes),
            Answer::Refuse => return Err(std::io::ErrorKind::BrokenPipe.into()),
            Answer::Interrupt => return Err(std::io::ErrorKind::Interrupted.into()),
            Answer::Short => {
                let taken = bytes.len().min(1);
                (self.0.record.borrow_mut()).extend_from_slice(&bytes[..taken]);
                return Ok(taken);
            }
            Answer::Unwind => panic!("a sink that unwinds"),
            Answer::Bomb => std::panic::panic_any(Bomb(self.0.dropped.clone())),
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Rounds<'_> {
    /// Runs one round and returns its time, the owner's next poll time.
    pub(crate) fn round(&self) -> u64 {
        let turn = self.turn.get();
        let capped = turn >= ROUND_CAP.with(Cell::get);
        self.capped.set(self.capped.get() || capped);
        assert!(!capped, "the tenure never ended");
        ROUND_START.with(|observer| {
            if let Some(observer) = observer.borrow_mut().as_mut() {
                observer(turn, &self.control);
            }
        });
        let now = turn * ROUND_US + self.skip.get();
        self.now.set(now);
        self.net.borrow_mut().advance(turn);
        self.client.borrow_mut().poll(now);
        let planted =
            (self.once.borrow().as_ref()).is_some_and(|units| end_second_use(&self.control, units));
        if planted {
            self.once.replace(None);
        }
        if !self.frozen.get() {
            self.control.tick(64);
        }
        self.turn.set(turn + 1);
        now
    }

    /// `write_once` targets writes to `layout`'s checkpoint slots and delta blocks for fault injection.
    pub(crate) fn write_once(&self, layout: &Layout) {
        self.once.replace(Some(FIRST_SLOT_UNIT..layout.units));
    }

    /// `write_journal_once` targets writes to `layout`'s delta blocks for fault injection.
    pub(crate) fn write_journal_once(&self, layout: &Layout) {
        self.once.replace(Some(journal_units(layout)));
    }

    /// Replaces the faults of the link's direction toward the client.
    pub(crate) fn fault_toward_client(&self, faults: Faults) {
        self.net.borrow_mut().set_faults(CLIENT_END, faults);
    }

    /// Replacing the faults toward the owner ends any drawn burst in that direction and keeps its resend window.
    pub(crate) fn fault_toward_owner(&self, faults: Faults) {
        self.net.borrow_mut().set_faults(OWNER_END, faults);
    }

    pub(crate) fn inject_toward_owner(&self, bytes: &[u8]) {
        self.net.borrow_mut().inject(OWNER_END, bytes);
    }

    /// The carried ordinal the network gives its next datagram: a datagram sent after this call carries it or a
    /// later one.
    pub(crate) fn carried(&self) -> u64 {
        self.net.borrow().carried()
    }

    /// The datagrams that reached end `toward`, [`CLIENT_END`] or [`OWNER_END`], carrying an ordinal of `from` or
    /// later. Each was sent at or after the [`Rounds::carried`] call that returned `from`.
    pub(crate) fn delivered_since(&self, toward: usize, from: u64) -> usize {
        let net = self.net.borrow();
        let (deliveries, overflowed) = net.deliveries();
        assert!(!overflowed, "the delivery log holds every delivery");
        (deliveries.iter())
            .filter(|delivery| delivery.toward == toward && delivery.ordinal >= from)
            .count()
    }

    /// Whether the datagram carrying `ordinal` reached end `toward` whole.
    pub(crate) fn delivered(&self, toward: usize, ordinal: u64) -> bool {
        let net = self.net.borrow();
        let (deliveries, overflowed) = net.deliveries();
        assert!(!overflowed, "the delivery log holds every delivery");
        deliveries.iter().any(|delivery| {
            delivery.toward == toward
                && delivery.ordinal == ordinal
                && delivery.landed == Landed::Delivered
        })
    }

    /// The datagrams in flight toward end `toward`.
    pub(crate) fn in_flight(&self, toward: usize) -> usize {
        self.net.borrow().pending(toward)
    }

    pub(crate) fn get(&self, n: u8) -> RequestId {
        self.try_get(n).expect("an admitted GET")
    }

    /// A GET of object `n`, or the client's refusal of it.
    pub(crate) fn try_get(&self, n: u8) -> Result<RequestId, crate::net::GetRefused> {
        let now = self.turn.get() * ROUND_US + self.skip.get();
        (self.client.borrow_mut()).get(object_key(n), 1 << 16, 1 << 20, now, 30_000_000)
    }

    /// The lines `serve` wrote to its record sink so far.
    pub(crate) fn lines(&self) -> Vec<String> {
        let record = String::from_utf8(self.record.borrow().clone()).unwrap();
        record.lines().map(str::to_owned).collect()
    }

    /// The outcome of GET `id` once the client has it, with the bytes it surfaced.
    pub(crate) fn fetched(&self, id: RequestId, bytes: &mut Vec<u8>) -> Option<Fetched> {
        let mut client = self.client.borrow_mut();
        collect(&mut client, id, bytes);
        let outcome = client.outcome(id)?;
        let _ = client.retire(id);
        Some(outcome)
    }

    /// During the round when [`Rounds::fetched_late`] first observes `Fetched::Complete` for `id`, each poll for `id`
    /// collects the bytes and returns `None`; the first poll in a later round retires the request and returns the
    /// outcome. For all other outcomes, `fetched_late` matches [`Rounds::fetched`].
    pub(crate) fn fetched_late(&self, id: RequestId, bytes: &mut Vec<u8>) -> Option<Fetched> {
        let round = self.turn.get();
        {
            let mut client = self.client.borrow_mut();
            collect(&mut client, id, bytes);
            if client.outcome(id)? == Fetched::Complete {
                let mut late = self.late.borrow_mut();
                match late.iter().position(|(held, _)| *held == id) {
                    None => {
                        late.push((id, round));
                        return None;
                    }
                    Some(at) if late[at].1 == round => return None,
                    Some(at) => _ = late.swap_remove(at),
                }
            }
        }
        self.fetched(id, bytes)
    }
}

/// A serving clock that counts its readings.
struct Counted(OwnerClock, Rc<Cell<u32>>);

impl crate::storage::ServingClock for Counted {
    fn now_us(&self) -> Option<u64> {
        self.1.set(self.1.get() + 1);
        self.0.now_us()
    }
}

/// Runs `body` over a [`Stage`].
pub(crate) fn staged<R>(body: impl for<'w> FnOnce(Stage<'w>) -> R) -> R {
    staged_over(warm_volume(), body)
}

/// [`staged`] under a serving clock that reads `ahead_us` above the turn clock.
pub(crate) fn staged_ahead<R>(ahead_us: u64, body: impl for<'w> FnOnce(Stage<'w>) -> R) -> R {
    staged_clocked(warm_volume(), ahead_us, body)
}

/// [`staged`] over the store and media of `volume`.
pub(crate) fn staged_over<R>(
    volume: (Shared, Media),
    body: impl for<'w> FnOnce(Stage<'w>) -> R,
) -> R {
    staged_clocked(volume, 0, body)
}

fn staged_clocked<R>(
    volume: (Shared, Media),
    ahead_us: u64,
    body: impl for<'w> FnOnce(Stage<'w>) -> R,
) -> R {
    staged_as(
        Role::Restart,
        own_holds(),
        volume,
        (|| storage(1), ahead_us, TRUSTED),
        |staged| live(staged, body),
    )
}

/// A same-host restart over the store and media of `volume` and the reservation table `registry`, as an earlier
/// stage left them, over the storage `make` builds.
pub(crate) fn staged_over_on<R>(
    volume: (Shared, Media),
    registry: Control,
    make: fn() -> Storage<TestPlatform>,
    body: impl for<'w> FnOnce(Stage<'w>) -> R,
) -> R {
    staged_short_on(volume, registry, make, |staged| live(staged, body))
}

pub(crate) fn staged_short_on<R>(
    volume: (Shared, Media),
    registry: Control,
    make: fn() -> Storage<TestPlatform>,
    body: impl for<'w> FnOnce(Result<Stage<'w>, Short>) -> R,
) -> R {
    staged_as(Role::Restart, registry, volume, (make, 0, TRUSTED), body)
}

/// [`staged`] over a fresh first acquisition of `store`'s shard on blank media, which formats the media and serves
/// an empty index.
pub(crate) fn staged_fresh<R>(store: Shared, body: impl for<'w> FnOnce(Stage<'w>) -> R) -> R {
    staged_fresh_on(store, || storage(1), body)
}

/// [`staged_fresh`] over the storage `make` builds.
pub(crate) fn staged_fresh_on<R>(
    store: Shared,
    make: fn() -> Storage<TestPlatform>,
    body: impl for<'w> FnOnce(Stage<'w>) -> R,
) -> R {
    staged_fresh_reading(store, (make, TRUSTED), body)
}

/// [`staged_fresh_on`] whose volume clock supplies `reading` from bring-up on.
pub(crate) fn staged_fresh_reading<R>(
    store: Shared,
    (make, reading): (fn() -> Storage<TestPlatform>, Reading),
    body: impl for<'w> FnOnce(Stage<'w>) -> R,
) -> R {
    let media = crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
    staged_as(
        Role::Fresh,
        shared_table(Vec::new()),
        (store, media),
        (make, 0, reading),
        |staged| live(staged, body),
    )
}

/// The serving clock reads `ahead_us` above the turn clock, and the volume clock starts at `reading`; `body` takes the
/// `Live` stage or the [`Short`] pair.
fn staged_as<R>(
    role: Role,
    registry: Control,
    (store, media): (Shared, Media),
    (make, ahead_us, reading): (fn() -> Storage<TestPlatform>, u64, Reading),
    body: impl for<'w> FnOnce(Result<Stage<'w>, Short>) -> R,
) -> R {
    let recovered = store.clone();
    let pair = crate::host::recover_tests::role_pair(role, &store);
    staged_reading_by(
        (registry, pair, role == Role::Fresh),
        (store, media),
        (make, ahead_us, reading),
        move |disk, arena, fencing_clock, serving| {
            let mut attempts = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
            tenure(recovered_on(
                role,
                &recovered,
                disk,
                arena,
                fencing_clock,
                serving,
                (&mut attempts, 0),
            ))
        },
        body,
    )
}

/// A same-host restart of `identity` over the store and media of `volume` and the reservation table `registry`.
pub(crate) fn staged_restart_as<R>(
    identity: crate::host::recover_tests::Identity,
    (volume, registry): ((Shared, Media), Control),
    body: impl for<'w> FnOnce(Stage<'w>) -> R,
) -> R {
    staged_restart_as_on(identity, (volume, registry), || storage(1), body)
}

/// [`staged_restart_as`] over the storage `make` builds.
pub(crate) fn staged_restart_as_on<R>(
    identity: crate::host::recover_tests::Identity,
    (volume, registry): ((Shared, Media), Control),
    make: fn() -> Storage<TestPlatform>,
    body: impl for<'w> FnOnce(Stage<'w>) -> R,
) -> R {
    let recovered = volume.0.clone();
    staged_by(
        (registry, identity.pair, false),
        volume,
        (make, 0),
        move |disk, arena, fencing_clock, serving| {
            tenure(crate::host::recover_tests::restarted_as(
                identity,
                &recovered,
                (disk, arena, fencing_clock),
                serving,
            ))
        },
        body,
    )
}

/// The serving clock of a [`Stage`]'s owner, which reads the rounds' time.
pub(crate) type ServingClock = Box<dyn crate::storage::ServingClock>;

/// [`staged_by`] queues `TRUSTED` as the volume clock reading.
pub(crate) const TRUSTED: Reading = Reading {
    earliest: TEST_EARLIEST,
    latest: TEST_EARLIEST + 2_000_000,
    trust: Trust::Trusted,
};

/// When bring-up ends short of `Live`, `Short` pairs the exit with the metadata outcome sampled from custody before
/// teardown, `None` for a bare driver.
pub(crate) type Short = (Exit, Option<MetadataOutcome>);

/// A same-host restart over the store and media of `volume` and the reservation table `registry`, on `storage(1)`,
/// whose volume clock supplies `reading` from bring-up on. `body` takes the `Live` stage, or, for a bring-up short of
/// `Live`, the [`Short`] pair after the custody's own teardown, so the owner and the volume are gone when it runs.
pub(crate) fn staged_reading_on<R>(
    volume: (Shared, Media),
    registry: Control,
    reading: Reading,
    body: impl for<'w> FnOnce(Result<Stage<'w>, Short>) -> R,
) -> R {
    staged_as(
        Role::Restart,
        registry,
        volume,
        (|| storage(1), 0, reading),
        body,
    )
}

fn live<'w, R>(staged: Result<Stage<'w>, Short>, body: impl FnOnce(Stage<'w>) -> R) -> R {
    match staged {
        Ok(stage) => body(stage),
        Err((exit, outcome)) => panic!("the bring-up ended {exit:?} with {outcome:?}"),
    }
}

/// A [`Stage`] over the storage `make` builds, whose tenure `recover` acquires for the host issuing as `own` on
/// `registry`, over its driver, an arena, a fencing clock and the owner's serving clock, which reads `ahead_us` above
/// the turn clock. With `driving`, the fencing clock ticks the device, as a fresh acquisition's Register and Acquire
/// need.
pub(crate) fn staged_by<R>(
    (registry, own, driving): (Control, crate::failover::evidence::Pair, bool),
    (store, media): (Shared, Media),
    (make, ahead_us): (fn() -> Storage<TestPlatform>, u64),
    recover: impl for<'a> FnOnce(
        Reserving,
        &'a BufferArena<TestPlatform>,
        &'a dyn crate::storage::ServingClock,
        ServingClock,
    ) -> crate::host::Tenure<'a, TestPlatform, Reserving>,
    body: impl for<'w> FnOnce(Stage<'w>) -> R,
) -> R {
    staged_reading_by(
        (registry, own, driving),
        (store, media),
        (make, ahead_us, TRUSTED),
        recover,
        |staged| live(staged, body),
    )
}

/// [`staged_by`] whose volume clock repeats `reading` from bring-up until a test queues another reading. `body`
/// receives the `Live` stage if bring-up reaches `Live`; otherwise it receives the [`Short`] pair.
pub(crate) fn staged_reading_by<R>(
    ids: (Control, crate::failover::evidence::Pair, bool),
    volume: (Shared, Media),
    make: (fn() -> Storage<TestPlatform>, u64, Reading),
    recover: impl for<'a> FnOnce(
        Reserving,
        &'a BufferArena<TestPlatform>,
        &'a dyn crate::storage::ServingClock,
        ServingClock,
    ) -> crate::host::Tenure<'a, TestPlatform, Reserving>,
    body: impl for<'w> FnOnce(Result<Stage<'w>, Short>) -> R,
) -> R {
    let link = crate::host::link::Link::default();
    let handover = super::tests::unread(&link);
    staged_unsettled_by(
        ids,
        volume,
        make,
        recover,
        handover,
        |staged| match staged {
            Ok(stage) => body(Ok(stage)),
            Err(mut shorted) => {
                REFUSED.with(|observer| {
                    if let Some(observer) = observer.borrow_mut().as_mut() {
                        observer(&mut shorted.unbrought, shorted.given);
                    }
                });
                body(Err(settled(shorted)))
            }
        },
    )
}

/// `settled` reads the custody's metadata outcome, releases the custody and returns `(exit, outcome)`.
fn settled<D: crate::storage::Disk>(shorted: Shorted<'_, D>) -> Short {
    let Unbrought { exit, custody, .. } = *shorted.unbrought;
    let (_, outcome) = custody_reading(&custody);
    eprintln!("the bring-up ended {exit:?} with {outcome:?}");
    drop(release_from(custody, || shorted.rounds.round()));
    assert!(!shorted.rounds.capped.get(), "the tenure never ended");
    (exit, outcome)
}

pub(crate) fn staged_single_reach<R>(
    (store, media): (Shared, Media),
    make: fn() -> Storage<TestPlatform>,
    recover: impl for<'a> FnOnce(
        &Shared,
        &Media,
        &'a BufferArena<TestPlatform>,
        ServingClock,
    ) -> (crate::host::Tenure<'a, TestPlatform, SimDisk>, SimControl),
    body: impl for<'w> FnOnce(Result<Stage<'w, SimDisk>, Short>) -> R,
) -> R {
    let link = crate::host::link::Link::default();
    let records = store_client(&store);
    let volume = (store.clone(), media.clone());
    staged_on(
        (store, media, shared_table(Vec::new())),
        (make, 0, TRUSTED),
        (volume, |arena, (store, media), serving| {
            recover(store, media, arena, serving)
        }),
        (Some(records), super::tests::unread(&link)),
        |staged| body(staged.map_err(settled)),
    )
}

/// The return of a [`bring_up`] that ended short of `Live`, with the rounds that drove it.
pub(crate) struct Shorted<'w, D: crate::storage::Disk = Reserving> {
    pub(crate) unbrought: Box<Unbrought<'w, 'w, 'w, TestPlatform, D, Mux<'w>>>,
    pub(crate) rounds: Rounds<'w>,
    /// `given` identifies the checkpoint supplied to the bring-up's load, or is `None` if the load received none.
    pub(crate) given: Option<crate::failover::records::NamedCheckpoint>,
    pub(crate) arena: &'w BufferArena<TestPlatform>,
}

impl<'w, D: crate::storage::Disk> Shorted<'w, D> {
    /// Hands the bring-up to [`settle`](crate::host::incarnation::settle) under a qualified gate, with a client of
    /// `store` of its own and the checkpoint that the load was given. It panics where the settlement holds anything but the
    /// driver, and where the bound of rounds was spent.
    pub(crate) fn settled(
        self,
        link: &crate::host::link::Link,
        store: &Shared,
    ) -> crate::host::incarnation::Settled<'w, 'w, 'w, TestPlatform, D, Mux<'w>> {
        let mut recovery = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
        let settled = crate::host::incarnation::settle(
            &HostGate::qualified(),
            self.unbrought,
            &mut store_client(store),
            self.given,
            &mut recovery,
            (&link.status, std::num::NonZeroU32::MIN),
            (|| self.rounds.round(), 1_000_000),
        );
        assert!(!self.rounds.capped.get(), "the tenure never ended");
        assert!(
            matches!(settled.held, crate::host::incarnation::Held::Driver { .. }),
            "the settled start releases its custody down to the driver"
        );
        settled
    }
}

/// A same-host restart of `identity` over the store and media of `volume` and the reservation table `registry`.
/// Bring-up uses `link` for handover and `holder_of(identity.host)` as the holder. `body` takes the `Live` stage or
/// the [`Shorted`] bring-up.
pub(crate) fn staged_unsettled_as<R>(
    identity: crate::host::recover_tests::Identity,
    (volume, registry): ((Shared, Media), Control),
    link: &crate::host::link::Link,
    body: impl for<'w> FnOnce(Result<Stage<'w>, Shorted<'w>>) -> R,
) -> R {
    let recovered = volume.0.clone();
    let handover = crate::host::serve::Handover {
        holder: crate::failover::takeover::tests::holder_of(identity.host),
        ..super::tests::unread(link)
    };
    staged_unsettled_by(
        (registry, identity.pair, false),
        volume,
        (stage_storage, 0, TRUSTED),
        move |disk, arena, fencing_clock, serving| {
            tenure(crate::host::recover_tests::restarted_as(
                identity,
                &recovered,
                (disk, arena, fencing_clock),
                serving,
            ))
        },
        handover,
        body,
    )
}

/// [`staged_by`] whose volume clock repeats `reading` from bring-up until a test queues another reading and whose
/// bring-up takes `handover`. `body` receives the `Live` stage if bring-up reaches `Live`; otherwise it receives
/// the [`Shorted`] bring-up.
fn staged_unsettled_by<R>(
    (registry, own, driving): (Control, crate::failover::evidence::Pair, bool),
    (store, media): (Shared, Media),
    (make, ahead_us, reading): (fn() -> Storage<TestPlatform>, u64, Reading),
    recover: impl for<'a> FnOnce(
        Reserving,
        &'a BufferArena<TestPlatform>,
        &'a dyn crate::storage::ServingClock,
        ServingClock,
    ) -> crate::host::Tenure<'a, TestPlatform, Reserving>,
    handover: crate::host::serve::Handover<'_>,
    body: impl for<'w> FnOnce(Result<Stage<'w>, Shorted<'w>>) -> R,
) -> R {
    let (disk, control) = host_over(&registry, &media, own);
    // A fresh acquisition's Register and Acquire complete only while the fencer's clock ticks the device.
    let fencing_clock: Box<dyn crate::storage::ServingClock> = if driving {
        Box::new(Driving::new(&control, []))
    } else {
        Box::new(Ticking::default())
    };
    staged_on(
        (store, media, registry),
        (make, ahead_us, reading),
        (fencing_clock, move |arena, clock, serving| {
            (recover(disk, arena, &**clock, serving), control)
        }),
        (None, handover),
        body,
    )
}

fn staged_on<D: crate::storage::Disk, C, R>(
    (store, media, registry): (Shared, Media, Control),
    (make, ahead_us, reading): (fn() -> Storage<TestPlatform>, u64, Reading),
    (lent, recover): (
        C,
        impl for<'a> FnOnce(
            &'a BufferArena<TestPlatform>,
            &'a C,
            ServingClock,
        ) -> (crate::host::Tenure<'a, TestPlatform, D>, SimControl),
    ),
    (mut records, handover): (
        Option<crate::storage::store::Client<Shared, MemLog>>,
        crate::host::serve::Handover<'_>,
    ),
    body: impl for<'w> FnOnce(Result<Stage<'w, D>, Shorted<'w, D>>) -> R,
) -> R {
    let arena = arena_with(16, 9);
    let now = Rc::new(Cell::new(0));
    let serving = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: ahead_us,
            error_us: 0,
        },
        now: Rc::clone(&now),
    };
    let clock_reads = Rc::new(Cell::new(0));
    let serving = Counted(serving, Rc::clone(&clock_reads));
    let (mut tenure, control) = recover(&arena, &lent, Box::new(serving));
    tenure.capturing(CAPTURES.get().then_some(u64::MAX));
    let mut renewal = records.as_mut().map(crate::host::renewal::Renewal::new);
    let given = tenure.warm().map(crate::storage::WarmSource::named);
    let storage = make();
    let (clock, script) = ScriptedClock::with_script();
    script.queue(&[reading]);
    let wire = Wire::new();
    let receive = wire.pool();
    let client_wire = Wire::new();
    let client_pool = client_wire.pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8400, 21, [Faults::default(); 2]);
    let client = sourced_client(
        0,
        &client_pool,
        &releases,
        client_end,
        Box::default(),
        |nonce: &mut [u8; 16]| {
            nonce[0] = 2;
            Ok(())
        },
    );
    let rounds = Rounds {
        client: RefCell::new(client),
        net,
        control,
        now,
        turn: Cell::new(0),
        capped: Cell::new(false),
        frozen: Cell::new(false),
        record: Rc::default(),
        sink: Cell::new(Answer::Accept),
        writes: Cell::new(0),
        dropped: Dropped::default(),
        clock_reads,
        skip: Cell::new(0),
        late: RefCell::default(),
        once: RefCell::new(None),
    };
    let endpoint = endpoint_on(&wire, &receive, owner_end);
    let mut budget = EngineBudget::new(1 << 26);
    // WINDOW-WAIT: a stage scripts its tenure from the first serving turn and speaks of something else, so the
    // harness leaves the wait out where the gate is crossed, in this bring-up. No case behind a stage holds
    // anything of the wait unless it sets `WAITS`.
    let unwaited = (!WAITS.get()).then(crate::storage::window_wait_left_out);
    let owner = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            tenure,
            Attachment {
                clock,
                ..attachment(&storage)
            },
            endpoint,
            &mut budget,
            renewal.as_mut(),
            || rounds.round(),
            handover,
        )
    });
    drop(unwaited);
    let owner = match owner {
        Ok(owner) => owner,
        Err(unbrought) => {
            return body(Err(Shorted {
                unbrought,
                rounds,
                given,
                arena: &arena,
            }));
        }
    };
    rounds
        .client
        .borrow_mut()
        .session(rounds.turn.get() * ROUND_US);
    body(Ok(Stage {
        owner: Some(owner),
        rounds,
        store,
        storage: &storage,
        arena: &arena,
        media,
        registry,
        clock: script,
        patience: u64::MAX,
    }))
}

type TestTeardown<'w, D = Reserving> = Teardown<'w, 'w, 'w, TestPlatform, D, Mux<'w>>;

/// What `serve` returned: the exit, with the shut-down owner's parts for [`Served::Ended`] or the kept owner and
/// its blockers for [`Served::Kept`].
pub(crate) struct TestServed<'w, D: crate::storage::Disk = Reserving> {
    pub(crate) exit: Exit,
    pub(crate) teardown: TestTeardown<'w, D>,
}

impl<'w, D: crate::storage::Disk> Stage<'w, D> {
    /// `serve` over the stage's owner: `script` runs before each round with the round number and may set `stop`.
    pub(crate) fn serve(
        &mut self,
        script: impl FnMut(&Rounds<'w>, u64, &AtomicBool),
        mut duties: impl FnMut(&mut TestOwner<'w, D>, u64),
    ) -> TestServed<'w, D> {
        self.serve_until(script, |owner, now| {
            duties(owner, now);
            None
        })
        .0
    }

    /// [`Stage::serve`] over `duties` that may end the tenure with an exit, with the record the tenure wrote.
    pub(crate) fn serve_until(
        &mut self,
        mut script: impl FnMut(&Rounds<'w>, u64, &AtomicBool),
        duties: impl FnMut(&mut TestOwner<'w, D>, u64) -> Option<Exit>,
    ) -> (TestServed<'w, D>, String) {
        let stop = AtomicBool::new(false);
        let rounds = &self.rounds;
        let served = serve(
            &HostGate::qualified(),
            self.owner.take().expect("one tenure a stage"),
            &stop,
            || {
                script(rounds, rounds.turn.get(), &stop);
                rounds.round()
            },
            duties,
            &mut Sink(rounds),
            self.patience,
        );
        assert!(!rounds.capped.get(), "the tenure never ended");
        let served = match served {
            Served::Ended { exit, shutdown } => TestServed {
                exit,
                teardown: Ok(*shutdown),
            },
            Served::Kept { ending, kept } => TestServed {
                exit: ending,
                teardown: Err(kept),
            },
        };
        (served, rounds.lines().join("\n"))
    }

    /// [`Stage::serve_until`] for a caller that steps [`turn`] itself and tears the owner down behind the first exit.
    pub(crate) fn step_until(
        &mut self,
        mut script: impl FnMut(&Rounds<'w>, u64, &AtomicBool),
        mut duties: impl FnMut(&mut TestOwner<'w, D>, u64) -> Option<Exit>,
    ) -> (TestServed<'w, D>, String) {
        let (gate, stop) = (HostGate::qualified(), AtomicBool::new(false));
        let mut owner = self.owner.take().expect("one tenure a stage");
        let (rounds, mut recorded) = (&self.rounds, false);
        let exit = loop {
            script(rounds, rounds.turn.get(), &stop);
            let at = rounds.round();
            let mut sink = Sink(rounds);
            let line = (&mut recorded, &mut sink as &mut dyn std::io::Write);
            if let Some(exit) = turn(&gate, &mut owner, &stop, at, &mut duties, line) {
                break exit;
            }
        };
        let teardown = self.teardown(owner);
        (
            TestServed { exit, teardown },
            self.rounds.lines().join("\n"),
        )
    }

    /// `teardown` of `owner` over the stage's rounds.
    fn teardown(&self, owner: TestOwner<'w, D>) -> TestTeardown<'w, D> {
        let torn = teardown(
            &HostGate::qualified(),
            owner,
            || self.rounds.round(),
            self.patience,
        );
        assert!(!self.rounds.capped.get(), "the tenure never ended");
        torn
    }
}

/// C's takeover of the volume on `media` through a fencer on the shared reservation table `registry`: it commits
/// in `store` and preempts.
pub(crate) fn take_over(registry: &Control, media: &Media, store: &Shared) {
    fence_owner(store);
    take_over_as_marked(registry, media, store);
}

pub(crate) fn take_over_unfenced(registry: &Control, media: &Media, store: &Shared) {
    let _unfenced = Unfenced::set();
    take_over_as_marked(registry, media, store);
}

fn take_over_as_marked(registry: &Control, media: &Media, store: &Shared) {
    let (disk, _control) = host_over(registry, media, c_pair());
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
    takeover_of(store, c_host())
        .run(&mut store_client(store), &stored_c(), &mut fencer)
        .expect("C's takeover");
}

fn idle(_: &mut TestOwner<'_>, _: u64) {}

/// The shard view an owner's record duty observes: the volume record, then the shard record, read from `store`.
/// The simulated store answers inside the call, which stands in for the result a store lane holds.
pub(crate) fn observe(store: &Shared, owner: &mut TestOwner<'_>, now: u64) {
    let mut reader = store_client(store);
    let volume = reader.read::<VolumeRecord>(Key::Volume(volume_id())).ok();
    let record = reader.read::<ShardRecord>(Key::Shard(shard())).ok();
    owner.observe_shard_view(volume_id(), record.as_ref(), volume.as_ref(), None, now);
}

/// The tick at which `owner`'s report closed its first-safe-hit span.
fn first_hit(owner: &TestOwner<'_>) -> Option<u64> {
    owner
        .recovery_report()
        .phase(RecoveryPhase::FirstSafeHit)
        .end
}

/// The recovery record line is written once per tenure, on the turn whose poll closed the first-safe-hit span: no
/// line precedes that turn, a second completed GET adds none, and a stop request then ends the tenure `Stopped`
/// with the driver returned. The line names the tenure, each phase in order with the hit's tick, and the warm
/// load's counts; each GET returns the recovered object's bytes.
#[test]
fn the_recovery_line_is_written_once_after_the_first_safe_hit() {
    staged(|mut stage| {
        let mut gets: Vec<(RequestId, Vec<u8>)> = Vec::new();
        let mut done = 0;
        let lines = Rc::clone(&stage.rounds.record);
        let written = move || lines.borrow().iter().filter(|byte| **byte == b'\n').count();
        let mut hit = None;
        let mut tenure = None;
        let mut report: Option<RecoveryReport> = None;
        let mut held = None;
        let served = stage.serve(
            |rounds, _, stop| {
                let active = rounds.client.borrow().state() == SessionState::Active;
                if active && gets.len() == done && done < 2 {
                    gets.push((rounds.get(1 + done as u8), Vec::new()));
                }
                if let Some((id, bytes)) = gets.get_mut(done)
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    assert_eq!(outcome, Fetched::Complete);
                    done += 1;
                }
                if done == 2 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                // A duty runs after its turn's poll and before its turn's write.
                assert_eq!(
                    written(),
                    usize::from(hit.is_some()),
                    "one line, from the turn that closed the span"
                );
                if hit.is_none() && first_hit(owner).is_some() {
                    hit = Some(now);
                    report = Some(owner.recovery_report());
                    held = owner.fills_held();
                }
                tenure = Some(owner.authority_report().tenure);
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(served.teardown.is_ok(), "the owner shut down");
        assert_eq!(gets[0].1, content(1, 1));
        assert_eq!(gets[1].1, content(2, 0xee), "the suffix's replacement");
        let lines = stage.rounds.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        // The accepting sink was offered the line in one write: the whole line with its newline.
        assert_eq!(stage.rounds.writes.get(), 1, "one write for the tenure");
        assert_eq!(
            *stage.rounds.record.borrow(),
            format!("{}\n", lines[0]).into_bytes(),
            "the one write held the whole line and its newline"
        );
        // The head, then six fields a phase, then a label and a value for each warm count.
        const HEAD: usize = 5;
        const PHASE: usize = 6;
        let fields: Vec<_> = lines[0].split(' ').collect();
        let (generation, epoch) = tenure.expect("a serving turn");
        assert_eq!(
            fields[..HEAD],
            [
                "recovery",
                "g",
                &generation.get().to_string(),
                "a",
                &epoch.get().to_string()
            ]
        );
        let report = report.expect("the report of the turn that closed the span");
        let tick = |tick: Option<u64>| tick.map_or("-".to_owned(), |tick| tick.to_string());
        let phases = [
            ("initialization", RecoveryPhase::Initialization),
            ("adoption", RecoveryPhase::Adoption),
            ("replay", RecoveryPhase::Replay),
            ("first-safe-hit", RecoveryPhase::FirstSafeHit),
            ("retained-readiness", RecoveryPhase::RetainedReadiness),
            ("fill-readiness", RecoveryPhase::FillReadiness),
        ];
        for (at, (name, phase)) in phases.into_iter().enumerate() {
            let span = report.phase(phase);
            assert_eq!(
                fields[HEAD + PHASE * at..HEAD + PHASE * (at + 1)],
                [
                    name,
                    &format!("{}..{}", tick(span.start), tick(span.end)),
                    "operations",
                    &span.operations.to_string(),
                    "rows",
                    &span.rows.to_string()
                ],
                "{lines:?}"
            );
        }
        let hit_span = report.phase(RecoveryPhase::FirstSafeHit);
        assert_eq!(hit_span.end, hit, "the tick that closed the span");
        assert!(hit_span.start.is_some());
        let fill = report.phase(RecoveryPhase::FillReadiness);
        assert_eq!(
            (fill.start, fill.end),
            (None, None),
            "no fill was submitted by the first hit"
        );
        let warm = report.warm;
        let counts: [(&str, u64); 12] = [
            ("installed", warm.installed),
            ("omitted", warm.omitted),
            ("expired", warm.expired),
            ("failed-units", warm.failed_units.into()),
            ("unread-units", warm.unread_units.into()),
            ("suffix-damage", warm.suffix_damage.into()),
            ("suffix-tails", warm.suffix_tails.into()),
            ("suffix-dropped", warm.suffix_dropped),
            ("suffix-unread", warm.suffix_unread),
            ("slot-superseded", warm.slot_superseded),
            ("slot-withheld", warm.slot_withheld),
            ("omitted-places", warm.omitted_places),
        ];
        let failed = ["failed-reads", "0", "failed-read-units", "-"].map(str::to_owned);
        let held = held.expect("a warm tenure whose log is closed holds its fills");
        assert!(
            held.cause == crate::storage::HeldCause::Tail && held.units > 0,
            "{held:?}"
        );
        let waits = [
            "fills-held",
            &held.units.to_string(),
            "until-log-opens",
            "fills-waiting",
            "0",
            "silent-asks",
            "-",
            "slow-store-calls",
            "-",
            "longest-store-call-us",
            "-",
            "volume",
            "vol-0123456789abcdef0",
        ]
        .map(str::to_owned);
        let ends = ["suffix-ends", "-"].map(str::to_owned);
        let pair = |(label, count): &(&str, u64)| [(*label).to_owned(), count.to_string()];
        let expected: Vec<String> = (counts[..7].iter().flat_map(pair))
            .chain(ends)
            .chain(counts[7..].iter().flat_map(pair))
            .chain(failed)
            .chain(waits)
            .collect();
        assert_eq!(fields[HEAD + PHASE * phases.len()..], expected[..]);
        assert_eq!((warm.installed, warm.omitted), (4, 0));
    });
}

/// `suffix-ends` prints one word for each tail hole: what its block held. An unwritten block and a written block
/// that was zeroed both print `blank`.
#[test]
fn the_recovery_line_names_what_the_block_held_where_each_log_ended() {
    let start = region();
    let volume = |damaged: bool| {
        let (store, media, _) = warm_volume_holding((0, 2), damaged, |replace, _| vec![replace]);
        (store, media)
    };
    let zeroed = volume(false);
    let at = block_unit(start) as usize * IO_UNIT;
    zeroed.1.borrow_mut()[at..at + IO_UNIT].fill(0);
    let rows = [
        (volume(false), "blank"),
        (volume(true), "header"),
        (zeroed, "blank"),
    ];
    for (volume, ends) in rows {
        let lines = staged_over(volume, |mut stage| {
            let mut get: Option<(RequestId, Vec<u8>)> = None;
            let served = stage.serve(
                |rounds, _, stop| {
                    let active = rounds.client.borrow().state() == SessionState::Active;
                    let (id, bytes) = match &mut get {
                        Some(get) => get,
                        None if active => get.insert((rounds.get(1), Vec::new())),
                        None => return,
                    };
                    if let Some(outcome) = rounds.fetched(*id, bytes) {
                        assert_eq!(outcome, Fetched::Complete);
                        stop.store(true, Ordering::Release);
                    }
                },
                |_, _| {},
            );
            assert_eq!(served.exit, Exit::Stopped, "{ends}");
            stage.rounds.lines()
        });
        let [line] = &lines[..] else {
            panic!("{ends}: one line a tenure: {lines:?}");
        };
        let fields: Vec<&str> = line.split(' ').collect();
        let tails = fields.iter().position(|field| *field == "suffix-tails");
        let tails = tails.expect("the count of tails");
        assert_eq!(
            fields[tails..tails + 4],
            ["suffix-tails", "1", "suffix-ends", ends],
            "{line}"
        );
    }
}

#[test]
fn what_the_fills_wait_for_reads_as_one_line_for_each_cause() {
    use crate::storage::{FillHold, HeldCause};
    let line = |cause: Option<HeldCause>, held_since, waiting, awaits_certified| {
        let wait = super::FillsWait {
            held: cause.map(|cause| FillHold {
                cause,
                units: 4_096,
            }),
            held_since,
            waiting,
            awaits_certified,
        };
        wait.to_string()
    };
    assert_eq!(
        line(Some(HeldCause::Tail), Some(77), None, false),
        "fills: 4096 units held until the log opens, since the load ended at tick 77"
    );
    assert_eq!(
        line(Some(HeldCause::Unit), None, None, false),
        "fills: 4096 units held until the first Publish, behind a checkpoint unit that failed its check, since \
         the load"
    );
    assert_eq!(
        line(
            Some(HeldCause::LeftOut),
            Some(9),
            Some((3, 1_250_000)),
            true
        ),
        "fills: 4096 units held until the first Publish, as units the load left out, since the load ended at \
         tick 9; 3 uploads wait for room behind a removal that waits for the certified end, the first since \
         1250000 us"
    );
    assert_eq!(
        line(None, None, Some((1, 40)), false),
        "fills: 1 uploads wait for room, the first since 40 us"
    );
}

/// A duty that unwinds on the turn whose poll closed the first-safe-hit span ends the tenure `Rerun(Unwound)`, and
/// that turn still writes the line: an accepting sink holds it, whole, after one write. A sink that answers
/// `Interrupted` is offered the line in that one write too and holds nothing; the exit and the teardown are the
/// same.
#[test]
fn a_turn_that_unwinds_after_closing_the_first_safe_hit_still_writes_the_line() {
    for (answer, held) in [(Answer::Accept, 1), (Answer::Interrupt, 0)] {
        staged(|mut stage| {
            stage.rounds.sink.set(answer);
            let mut sent = false;
            let served = stage.serve(
                |rounds, _, _| {
                    if !sent && rounds.client.borrow().state() == SessionState::Active {
                        rounds.get(1);
                        sent = true;
                    }
                },
                |owner, _| assert!(first_hit(owner).is_none(), "a duty that unwinds"),
            );
            assert_eq!(served.exit, Exit::Rerun(Rerun::Unwound));
            assert!(served.teardown.is_ok());
            assert_eq!(stage.rounds.writes.get(), 1, "one write, with no retry");
            assert_eq!(stage.rounds.lines().len(), held);
            let record = stage.rounds.record.borrow();
            assert_eq!(record.ends_with(b"\n"), held == 1, "a whole line or none");
        });
    }
}

/// NoPredecessorEffectAfterFB: a stop request while a GET's read is outstanding at the device ends the serving
/// turns at the turn that read it, with the read still at the device. The close keeps a blocker until the device
/// returns the read; the teardown polls through it and `shutdown` returns the driver only then.
#[test]
fn a_stop_with_a_request_in_flight_shuts_down_only_after_the_blockers_clear() {
    staged(|mut stage| {
        let mut sent = None;
        let mut stopped_at = None;
        let last_duty = Cell::new((0, 0));
        let control = stage.rounds.control.clone();
        let served = stage.serve(
            |rounds, turn, stop| {
                if read_held(rounds, &mut sent) && stopped_at.is_none() {
                    stop.store(true, Ordering::Release);
                    stopped_at = Some(turn);
                }
                // The device answers again three rounds after the stop, during the teardown.
                if stopped_at.is_some_and(|at| turn >= at + 3) {
                    rounds.frozen.set(false);
                }
            },
            |_, now| last_duty.set((now, control.pending())),
        );
        assert_eq!(served.exit, Exit::Stopped);
        let stopped_at = stopped_at.expect("the read was outstanding at the stop");
        let (last, pending) = last_duty.get();
        assert_eq!(
            last,
            stopped_at * ROUND_US,
            "no serving turn followed the stop"
        );
        assert!(
            pending > 0,
            "the read was at the device in the last serving turn"
        );
        if let Err(kept) = served.teardown {
            panic!("shutdown ran with custody outstanding: {:?}", kept.1);
        }
        assert!(
            stage.rounds.turn.get() > stopped_at + 3,
            "the teardown polled while the read blocked it"
        );
        assert_eq!(stage.rounds.control.pending(), 0);
        for _ in 0..8 {
            stage.rounds.round();
        }
        let completed = stage.rounds.fetched(sent.unwrap(), &mut Vec::new());
        assert_ne!(
            completed,
            Some(Fetched::Complete),
            "the owner closed before the device returned the read"
        );
    });
}

/// Sends GET 1 once the session is active, with the device frozen, and reports whether its read is at the device.
pub(crate) fn read_held(rounds: &Rounds<'_>, sent: &mut Option<RequestId>) -> bool {
    if sent.is_none() && rounds.client.borrow().state() == SessionState::Active {
        rounds.frozen.set(true);
        *sent = Some(rounds.get(1));
    }
    sent.is_some() && rounds.control.pending() > 0
}

/// Runs a stop with a GET's read held at the device, as `script` extends it, and returns the kept owner's
/// teardown. `script` takes the rounds and the turns since the stop.
fn stopped_with_a_held_read<'w>(
    stage: &mut Stage<'w>,
    mut script: impl FnMut(&Rounds<'w>, u64),
) -> TestServed<'w> {
    let mut sent = None;
    let mut stopped_at = None;
    let served = stage.serve(
        |rounds, turn, stop| {
            if read_held(rounds, &mut sent) && stopped_at.is_none() {
                stop.store(true, Ordering::Release);
                stopped_at = Some(turn);
            }
            if let Some(at) = stopped_at {
                script(rounds, turn - at);
            }
        },
        idle,
    );
    assert_eq!(served.exit, Exit::Stopped);
    served
}

/// The owner a refused teardown kept, after checking that a live request blocks it.
fn kept<'w>(teardown: TestTeardown<'w>) -> TestOwner<'w> {
    let (owner, blockers) = *teardown.err().expect("the owner kept its custody");
    assert!(blockers.census.live() > 0, "{blockers:?}");
    assert!(!blockers.open, "the owner closed before it drained");
    owner
}

/// A device that never returns the read: the teardown polls for the caller's patience and no longer, `shutdown`
/// refuses with the live request in its blockers, and the owner comes back whole. Once the device answers, a
/// second teardown of that owner drains it and returns the driver.
#[test]
fn a_drain_past_the_callers_patience_returns_the_owner_with_its_blockers() {
    staged(|mut stage| {
        stage.patience = 5 * ROUND_US;
        let last = Cell::new(0);
        let served = stopped_with_a_held_read(&mut stage, |_, since| last.set(since));
        // The close reads the clock at 1, so the polls run at 2 to 6 and the reading at 7 ends them.
        assert_eq!(
            last.get(),
            7,
            "the drain lasted its patience from the close"
        );
        let owner = kept(served.teardown);
        assert_eq!(
            stage.rounds.control.pending(),
            1,
            "the read kept its custody"
        );
        stage.rounds.frozen.set(false);
        stage.patience = u64::MAX;
        assert!(stage.teardown(owner).is_ok());
    });
}

#[test]
fn a_round_cap_that_fires_inside_a_teardown_fails_its_case() {
    ROUND_CAP.set(200);
    let case = crate::sim::unwind::caught(|| {
        staged(|mut stage| {
            let served = stopped_with_a_held_read(&mut stage, |_, _| {});
            kept(served.teardown);
        });
    });
    ROUND_CAP.set(20_000);
    let failure =
        case.expect_err("the wrong form passes: the teardown contains the panic of the cap");
    assert!(failure.ends_with("the tenure never ended"), "{failure}");
}

/// A device that returns the read on the last poll the caller's patience admits: the teardown drains and returns
/// the driver.
#[test]
fn a_drain_that_ends_inside_the_callers_patience_returns_the_driver() {
    staged(|mut stage| {
        stage.patience = 5 * ROUND_US;
        let served = stopped_with_a_held_read(&mut stage, |rounds, since| {
            if since == 6 {
                rounds.frozen.set(false);
            }
        });
        assert!(served.teardown.is_ok());
        assert_eq!(stage.rounds.control.pending(), 0);
    });
}

/// A teardown clock read that unwinds while the read still blocks ends the polls, and the owner comes back with
/// the live request.
#[test]
fn a_teardown_clock_that_unwinds_under_a_blocker_returns_the_owner() {
    staged(|mut stage| {
        let served = stopped_with_a_held_read(&mut stage, |_, since| {
            assert!(since < 3, "a clock that unwinds");
        });
        let owner = kept(served.teardown);
        stage.rounds.frozen.set(false);
        assert!(stage.teardown(owner).is_ok());
    });
}

/// A teardown clock read whose unwind payload panics as it drops, the close's read or a poll's, ends the polls
/// with that payload dropped once, and the owner comes back with the live request. An owner whose close never ran
/// comes back open.
#[test]
fn a_teardown_clock_whose_unwind_payload_panics_on_drop_returns_the_owner() {
    // The stop turn is 0, the close's clock call is 1 and the first poll's is 2.
    for unwinds in [1, 2] {
        staged(|mut stage| {
            let dropped = Dropped::default();
            let served = stopped_with_a_held_read(&mut stage, |_, since| {
                if since == unwinds {
                    std::panic::panic_any(Bomb(dropped.clone()));
                }
            });
            let (owner, blockers) = *served.teardown.err().expect("the owner kept its custody");
            assert!(blockers.census.live() > 0, "{blockers:?}");
            assert_eq!(blockers.open, unwinds == 1, "{blockers:?}");
            assert_eq!(*dropped.lock().unwrap(), ["bomb"]);
            stage.rounds.frozen.set(false);
            assert!(stage.teardown(owner).is_ok());
        });
    }
}

/// A teardown poll that unwinds while the read still blocks ends the polls: `shutdown` refuses and returns the
/// owner with the live request. A second teardown drains it once the device answers.
#[test]
fn a_teardown_poll_that_unwinds_under_a_blocker_returns_the_owner() {
    staged(|mut stage| {
        // The stop turn is 0 and the close's clock call is 1, so the driver call armed at 2 is a teardown poll's.
        let served = stopped_with_a_held_read(&mut stage, |rounds, since| {
            if since == 2 {
                rounds.control.unwind_next(Some(Unwind::Pick));
            }
        });
        let owner = kept(served.teardown);
        assert!(owner.poisoned());
        stage.rounds.frozen.set(false);
        assert!(stage.teardown(owner).is_ok());
    });
}

/// A close whose driver call unwinds runs no teardown poll: `shutdown` refuses and returns the owner with the live
/// request. A second teardown drains it once the device answers.
#[test]
fn a_close_that_unwinds_returns_the_owner_without_a_poll() {
    staged(|mut stage| {
        let last = Cell::new(0);
        // The stop turn is 0 and the close's clock call is 1, so the driver call armed at 1 is the close's.
        let served = stopped_with_a_held_read(&mut stage, |rounds, since| {
            last.set(since);
            if since == 1 {
                rounds.control.unwind_next(Some(Unwind::Pick));
            }
        });
        assert_eq!(last.get(), 1, "no poll followed the close");
        let owner = kept(served.teardown);
        stage.rounds.frozen.set(false);
        assert!(stage.teardown(owner).is_ok());
    });
}

/// A serving poll whose driver call unwinds, with a GET's read at the device, ends the tenure `Rerun(Unwound)`.
/// The teardown keeps the read's custody until the device returns it and then returns the driver.
#[test]
fn a_poll_that_unwinds_with_a_read_in_flight_reruns_and_drains() {
    staged(|mut stage| {
        let mut sent = None;
        let mut armed_at = None;
        let served = stage.serve(
            |rounds, turn, _| {
                if read_held(rounds, &mut sent) && armed_at.is_none() {
                    rounds.control.unwind_next(Some(Unwind::Pick));
                    armed_at = Some(turn);
                }
                if armed_at.is_some_and(|at| turn >= at + 3) {
                    rounds.frozen.set(false);
                }
            },
            idle,
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Unwound));
        let armed_at = armed_at.expect("the read was outstanding at the unwind");
        if let Err(kept) = served.teardown {
            panic!("shutdown refused: {:?}", kept.1);
        }
        assert!(stage.rounds.turn.get() > armed_at + 3);
        assert_eq!(stage.rounds.control.pending(), 0);
    });
}

/// ROLE-BOUND: C, the record's standby, takes the volume over and preempts this tenure. The tenure's record view
/// reads C as owner at `E + 1`, the tenure withdraws and ends `Deposed` with no retirement request, and this host's
/// next role read is `Unnamed`.
#[test]
fn a_deposed_tenure_withdraws_closes_and_requests_no_retirement() {
    staged(|mut stage| {
        let store = stage.store.clone();
        let start = stage.rounds.turn.get() * ROUND_US;
        let taken = Cell::new(false);
        let (registry, media) = (stage.registry.clone(), stage.media.clone());
        let served = stage.serve(
            |_, _, _| {},
            |owner, now| {
                if !taken.get() && now >= start + 20 * ROUND_US {
                    take_over(&registry, &media, &store);
                    taken.set(true);
                }
                observe(&store, owner, now);
            },
        );
        assert_eq!(served.exit, Exit::Deposed);
        assert!(stage.rounds.lines().is_empty(), "no GET completed");
        let shutdown = served
            .teardown
            .unwrap_or_else(|kept| panic!("{:?}", kept.1));
        drop(shutdown);
        let record = shard_now(&stage.store);
        assert_eq!((record.owner, record.attempts), (c_host(), 6));
        let holder = crate::failover::fresh::tests::holder();
        let next = crate::host::role(&mut store_client(&stage.store), shard(), &holder);
        assert_eq!(next, Ok(Role::Unnamed));
    });
}

/// A Report that precedes the record view: C's takeover commits and preempts, and the tenure's own Report shows
/// C's recorded pair holding before any view read C as owner. The tenure keeps polling withdrawn until its next
/// view reads C's later tenure and ends `Deposed` with no retirement request. The next incarnation reads the role
/// `Unnamed`, and its recovery waits with no device command.
#[test]
fn a_takeover_the_report_shows_first_ends_deposed_at_the_next_view_and_the_next_role_read_is_unnamed()
 {
    staged(|mut stage| {
        let store = stage.store.clone();
        let (registry, media) = (stage.registry.clone(), stage.media.clone());
        let start = stage.rounds.turn.get() * ROUND_US;
        let taken = Cell::new(false);
        let flip = Cell::new(None);
        let served = stage.serve(
            |_, _, _| {},
            |owner, now| {
                if taken.get() {
                    flip.set(owner.authority_report().flip);
                    if owner.authority_report().withdrawal == Some(Cause::RecordedHolder) {
                        observe(&store, owner, now);
                    }
                } else if now >= start + 20 * ROUND_US {
                    take_over(&registry, &media, &store);
                    taken.set(true);
                } else {
                    observe(&store, owner, now);
                }
            },
        );
        assert_eq!(served.exit, Exit::Deposed);
        assert_eq!(flip.get(), None);
        assert!(served.teardown.is_ok());
        let holder = crate::failover::fresh::tests::holder();
        let next = crate::host::role(&mut store_client(&stage.store), shard(), &holder)
            .expect("the next incarnation's role read");
        assert_eq!(next, Role::Unnamed);
        let before = commands(&stage.registry).len();
        let (disk, control) = host_over(&stage.registry, &stage.media, own());
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let recovery = recovered(next, &stage.store, disk, &arena, &clock);
        assert!(matches!(recovery, Recovery::Waits));
        assert_eq!(commands(&stage.registry).len(), before);
        assert_eq!(control.driver_calls(), 0);
    });
}

/// The rounds of a store cut of 600 seconds, the least time between a nomination's witness and its fence's mark.
/// Two rounds of a cut count two milliseconds, the first of them [`ROUND_US`] and the second the rest.
const CUT_ROUNDS: u64 = 600_000;
/// The rounds of a cut of two seconds, for the runs that read the order of two completions and no length of a cut.
const SHORT_CUT_ROUNDS: u64 = 2_000;
/// The rounds ahead of a cut, in each of which the tenure's duty reads a view.
const VIEWED: u64 = 20;
/// The rounds a GET's read may take behind a cut to reach the device.
const READ_ROUNDS: u64 = 100;

/// What a cut-off tenure holds at the device when its standby preempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flight {
    /// No command.
    Nothing,
    /// A GET's read, which the script ends with Reservation Conflict in the round of the takeover: its terminal and
    /// the first Report that shows the standby holding complete in one pick, in which this double delivers the
    /// Report behind the read's completion.
    Beside,
    /// A GET's read, which the script ends with Reservation Conflict in the round of the takeover too, one poll ahead
    /// of that Report: the registry holds the tenure's Report back through the poll that reads the status.
    Ahead,
}

/// What a run of [`cut_off_from_its_store`] read.
struct CutOff {
    /// The medium commands at the device just ahead of the takeover, those pending and those ready to execute;
    /// `None` where the wait for a GET's read ended at its bound, with no takeover.
    waiting: Option<(usize, usize)>,
    /// The read gate's refusal at the cut's last round.
    gate: Option<Option<AuthorityRefusal>>,
    /// The first cause the tenure's authority recorded, and whether the takeover had run by then.
    first: Option<(Cause, bool)>,
    exit: Exit,
}

/// One tenure that is given no view, no failed-read mark and no peer read behind its first [`VIEWED`] rounds, in
/// each of which its duty reads a view. The cut's `cut` rounds follow the last view. Of each two rounds of the cut
/// the first counts [`ROUND_US`] and the second the rest of two milliseconds, so the Report that the second round's
/// poll sends is judged one round later, inside its deadline, and the window is held through the cut. Behind them
/// the client sends a GET, unless `flight` holds nothing, and the device holds its read; a read that is not at the
/// device [`READ_ROUNDS`] rounds behind the cut ends the run there, at a stop and with no takeover. C, the record's
/// standby, then takes the volume over and preempts with the read still held, and the script ends the read with
/// Reservation Conflict in that round; `flight` places the first Report that shows the standby holding. 2,000
/// rounds behind the takeover, 200 ms, the tenure is asked to stop. Behind `serve` the helper asserts that the
/// teardown returned the driver, that eight rounds later the client's GET is not complete, and that the tenure
/// wrote no recovery line, so closed no first safe hit.
fn cut_off_from_its_store(flight: Flight, cut: u64) -> CutOff {
    staged(|mut stage| {
        ROUND_CAP.set(cut + 20_000);
        stage.registry.borrow_mut().leaves_reports = true;
        let store = stage.store.clone();
        let (registry, media) = (stage.registry.clone(), stage.media.clone());
        let start = stage.rounds.turn.get();
        let since = Cell::new(0);
        let (mut sent, taken) = (None, Cell::new(None));
        let (waiting, first, gate) = (Cell::new(None), Cell::new(None), Cell::new(None));
        let served = stage.serve(
            |rounds, turn, stop| {
                since.set(turn - start);
                // The second round of each two of the cut carries the time the two skip. The rounds of the GET and
                // of the takeover behind the cut count a round each.
                if since.get() < VIEWED + cut {
                    if since.get() >= VIEWED && since.get() % 2 == 1 {
                        rounds.skip.set(rounds.skip.get() + 2 * (1_000 - ROUND_US));
                    }
                    return;
                }
                if let Some(at) = taken.get() {
                    // The Report that waited through the poll of the status goes out ahead of the teardown's drain.
                    registry.borrow_mut().budget = None;
                    if turn >= at + 2_000 {
                        stop.store(true, Ordering::Release);
                    }
                    return;
                }
                if flight != Flight::Nothing && !read_held(rounds, &mut sent) {
                    // A read that never reaches the device ends the run at its bound, with no takeover.
                    if since.get() >= VIEWED + cut + READ_ROUNDS {
                        stop.store(true, Ordering::Release);
                    }
                    return;
                }
                let ready = rounds.control.ready(Ready::Execute);
                waiting.set(Some((rounds.control.pending(), ready.len())));
                let conflict = Fault::Status(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1));
                for token in ready {
                    let scripted = rounds.control.try_fault(token, conflict);
                    scripted.expect("the held read takes the conflict");
                }
                rounds.frozen.set(false);
                take_over(&registry, &media, &store);
                taken.set(Some(turn));
                // The tenure's Report waits at the registry through the next poll, which so reads the status alone.
                registry.borrow_mut().budget = (flight == Flight::Ahead).then_some(0);
            },
            |owner, now| {
                if since.get() < VIEWED {
                    observe(&store, owner, now);
                }
                if since.get() + 1 == VIEWED + cut {
                    gate.set(Some(owner.authority_report().refusal));
                }
                if first.get().is_none() {
                    let cause = owner.authority_report().withdrawal;
                    first.set(cause.map(|cause| (cause, taken.get().is_some())));
                }
            },
        );
        if let Err(kept) = &served.teardown {
            panic!("the teardown kept the owner: {:?}", kept.1);
        }
        for _ in 0..8 {
            stage.rounds.round();
        }
        let fetched = sent.and_then(|id| stage.rounds.fetched(id, &mut Vec::new()));
        assert_ne!(
            fetched,
            Some(Fetched::Complete),
            "the GET is not complete at the client"
        );
        let lines = stage.rounds.lines();
        assert!(
            lines.is_empty(),
            "no recovery line, so no first safe hit: {lines:?}"
        );
        ROUND_CAP.set(20_000);
        CutOff {
            waiting: waiting.get(),
            gate: gate.get(),
            first: first.get(),
            exit: served.exit,
        }
    })
}

/// A tenure that is given no view, no failed-read mark and no peer read for 600 seconds still issues a medium
/// command: one Report of each two of the cut is judged inside its deadline and holds its serving window, so the
/// read gate admits at the cut's last round, and a GET's read reaches the device. What it withdraws on when its
/// recorded standby preempts follows the order in which it reads two completions. A held read whose Reservation
/// Conflict its poll reads ahead of every Report that shows the standby holding withdraws the tenure on the
/// command's status, and the tenure ends as a rerun: the runs behind the cuts of 600 seconds and of two. Where that
/// status and the first such Report complete in one pick, in which this double delivers the Report behind the
/// read's completion, and where no command is in flight, the first cause is the Report's: the recorded holder's
/// hold, under which the tenure keeps polling and ends only at its stop; those two runs follow a cut of two
/// seconds, so that the run of the status and the run of the two completions differ in the place of the Report
/// alone. In each of the four the takeover had run when the first cause was recorded, and just ahead of it the
/// device held the GET's read alone, or nothing where no GET was sent. The GET is complete at the client in none
/// of the four, and none writes a recovery line. A tenure whose window needed a view would hold no read at the
/// device behind the cut, and one whose window lapsed in the cut and opened again behind it would refuse a read at
/// the cut's last round; one that applied a command's terminal ahead of the Report of its pick would record the
/// status in the third run, and one that let a later status replace a recorded holder would too.
#[test]
fn a_tenure_cut_off_from_its_store_withdraws_on_a_held_read_s_status_also_behind_600_seconds_or_on_its_report()
 {
    let runs = [
        (Flight::Ahead, CUT_ROUNDS),
        (Flight::Ahead, SHORT_CUT_ROUNDS),
        (Flight::Beside, SHORT_CUT_ROUNDS),
        (Flight::Nothing, SHORT_CUT_ROUNDS),
    ];
    for (flight, cut) in runs {
        let ran = cut_off_from_its_store(flight, cut);
        let name = format!("{flight:?} behind {cut} rounds");
        let read = usize::from(flight != Flight::Nothing);
        assert_eq!(
            ran.waiting,
            Some((read, read)),
            "{name}: just ahead of the takeover the device holds the GET's read alone, or nothing with no GET sent"
        );
        assert_eq!(
            ran.gate,
            Some(None),
            "{name}: the read gate admits at the cut's last round"
        );
        let (cause, exit) = match flight {
            Flight::Ahead => (
                Cause::Status(Deposing::Conflict),
                Exit::Rerun(Rerun::Withdrawn),
            ),
            Flight::Beside | Flight::Nothing => (Cause::RecordedHolder, Exit::Stopped),
        };
        assert_eq!(
            ran.first,
            Some((cause, true)),
            "{name}: the first cause, and that the takeover had run by then"
        );
        assert_eq!(ran.exit, exit, "{name}");
    }
}

/// The stage's driver routes statistics requests through `ScriptedAdmin`.
fn plant_admin(stage: &Stage<'_>, address: &str, page: Option<[u8; 4096]>) {
    stage.registry.borrow_mut().admin = Some(ScriptedAdmin::attached(address, page));
}

fn admin_calls() -> [usize; 3] {
    let calls = calls();
    [Call::LogPage, Call::ChangedList, Call::Admin]
        .map(|wanted| calls.iter().filter(|&&call| call == wanted).count())
}

fn exceeded_of(step: u64) -> Exceeded {
    Exceeded {
        volume_iops_us: 7 * step,
        volume_throughput_us: 8 * step,
        instance_iops_us: 9 * step,
        instance_throughput_us: 10 * step,
    }
}

fn device_part(
    store: &Shared,
    owner: &mut TestOwner<'_>,
    now: u64,
) -> (Option<Exceeded>, Option<u64>) {
    observe(store, owner, now);
    let entry = owner.report_entry(now, &Observed::UNAVAILABLE);
    let entry = entry.expect("an owner that observed its records states an entry");
    (entry.exceeded, entry.grown_bytes)
}

fn a_millisecond_a_round(rounds: &Rounds<'_>) {
    rounds.skip.set(rounds.skip.get() + 1_000 - ROUND_US);
}

#[test]
fn a_namespace_that_shrinks_under_a_serving_owner_ends_the_tenure_and_one_that_grows_serves_on() {
    type Row = (&'static str, fn(u64) -> u64, Exit);
    let rows: [Row; 2] = [
        (
            "shrinks",
            |sectors| sectors - 8,
            Exit::Rerun(Rerun::ControllerEvent),
        ),
        ("grows", |sectors| 2 * sectors, Exit::Stopped),
    ];
    for (name, resized, exit) in rows {
        staged(|mut stage| {
            let page = Some(statistics_page(3, &[]));
            plant_admin(&stage, &format!("scripted:serve-{name}"), page);
            let start = stage.rounds.turn.get();
            let (changed, last) = (Cell::new(None), Cell::new(0));
            let notes = Cell::new(DeviceNotes::default());
            let (store, stated) = (stage.store.clone(), Cell::new(None));
            let served = stage.serve(
                |rounds, turn, stop| {
                    a_millisecond_a_round(rounds);
                    if turn == start + 1_500 {
                        ScriptedAdmin::resize_namespace_at_next_admin_poll(resized);
                        changed.set(Some(last.get()));
                    }
                    if turn == start + 6_000 {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    last.set(now);
                    notes.set(owner.volume_report().notes);
                    if now % 100_000 < 1_000 {
                        stated.set(device_part(&store, owner, now).1);
                    }
                },
            );
            assert_eq!(served.exit, exit, "{name}");
            assert!(served.teardown.is_ok(), "{name}");
            let waited = last.get() - changed.get().expect("the namespace changed");
            let bound = 1 << 30;
            let grown = (exit == Exit::Stopped).then_some(Grown {
                bound,
                now: 2 * bound,
            });
            assert_eq!(notes.get().grown, grown, "{name}");
            assert_eq!(stated.get(), grown.map(|grown| grown.now), "{name}");
            if grown.is_none() {
                assert!(
                    waited <= 1_010_000,
                    "{name}: ended {waited} us behind the change"
                );
            }
        });
    }
}

#[test]
fn a_statistics_page_that_fails_or_never_comes_leaves_the_tenure_serving() {
    let answered = Some(statistics_page(3, &[]));
    let mut instance = statistics_page(3, &[]);
    instance[..4].copy_from_slice(&0xEC2C_0D7E_u32.to_le_bytes());
    type Case = (&'static str, Option<[u8; 4096]>, fn());
    let cases: [Case; 7] = [
        ("never", None, || {}),
        ("failed", answered, || ScriptedAdmin::fail_next_page(0x0004)),
        ("failed-behind-a-good-one", answered, || {}),
        ("refused", answered, || {
            ScriptedAdmin::refuse_next_page(-libc::ENOMEM)
        }),
        ("unparsed", Some([0; 4096]), || {}),
        ("instance", Some(instance), || {}),
        ("listless", answered, || {
            ScriptedAdmin::refuse_changed_list((1 << 9) | (0x09 << 1))
        }),
    ];
    for (name, page, plant) in cases {
        staged(|mut stage| {
            plant_admin(&stage, &format!("scripted:serve-page-{name}"), page);
            plant();
            let start = stage.rounds.turn.get();
            let (mut get, mut outcome) = (None, None);
            let (store, stated) = (stage.store.clone(), RefCell::new(Vec::new()));
            let served = stage.serve(
                |rounds, turn, stop| {
                    a_millisecond_a_round(rounds);
                    if name == "failed-behind-a-good-one" && turn == start + 1_500 {
                        ScriptedAdmin::fail_next_page(0x0004);
                    }
                    if turn == start + 4_500 {
                        get = Some((rounds.get(1), Vec::new()));
                    }
                    if let Some((id, bytes)) = &mut get
                        && let Some(fetched) = rounds.fetched(*id, bytes)
                    {
                        outcome = Some(fetched);
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    if now % 100_000 < 1_000 {
                        stated.borrow_mut().push(device_part(&store, owner, now).0);
                    }
                },
            );
            let mut stated = stated.into_inner();
            stated.dedup();
            let page = Some(exceeded_of(3));
            let expected = match name {
                "failed" | "refused" | "listless" => vec![None, page],
                "failed-behind-a-good-one" => vec![None, page, None, page],
                _ => vec![None],
            };
            assert_eq!(stated, expected, "{name}");
            assert_eq!(served.exit, Exit::Stopped, "{name}");
            assert!(served.teardown.is_ok(), "{name}");
            assert_eq!(outcome, Some(Fetched::Complete), "{name}");
            assert_eq!(get.expect("a GET").1, content(1, 1), "{name}");
            let [pages, lists, _] = admin_calls();
            let expected = match name {
                "never" | "instance" => 1..=1,
                _ => 4..=5,
            };
            assert!(expected.contains(&pages), "{name}: {pages} page commands");
            match name {
                "listless" => assert_eq!(lists, 1, "{name}"),
                "instance" => assert!((4..=5).contains(&lists), "{name}: {lists} lists"),
                _ => {}
            }
        });
    }
}

#[test]
fn a_serving_owner_reads_its_device_s_statistics_once_a_second_and_none_behind_its_withdrawal() {
    staged(|mut stage| {
        let page = Some(statistics_page(3, &[]));
        plant_admin(&stage, "scripted:serve-cadence", page);
        let registry = stage.registry.clone();
        let services = || registry.borrow().services;
        let before = services();
        let start = stage.rounds.turn.get();
        let turn_of = Cell::new(0);
        let serving = Cell::new(None);
        let store = stage.store.clone();
        let mut asked: Vec<u64> = Vec::new();
        let served = stage.serve(
            |rounds, turn, stop| {
                a_millisecond_a_round(rounds);
                turn_of.set(turn - start);
                if turn == start + 8_000 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if admin_calls()[0] > asked.len() {
                    asked.push(now);
                }
                if turn_of.get() == 5_000 {
                    let counters = owner.volume_report().statistics;
                    let stated = device_part(&store, owner, now);
                    assert_eq!(stated, (Some(exceeded_of(3)), None));
                    serving.set(Some((admin_calls(), services() - before, counters)));
                    owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                }
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let ([pages, lists, polls], calls, counters) =
            serving.get().expect("five seconds of serving");
        assert!((4..=5).contains(&pages), "{pages} pages in five seconds");
        for pair in asked.windows(2) {
            let gap = pair[1] - pair[0];
            assert!(
                (1_006_000..=1_010_000).contains(&gap),
                "{gap} us between two asks"
            );
        }
        assert_eq!((lists, polls), (pages, 2 * pages));
        assert!(
            calls <= 3 * pages,
            "{calls} service calls for {pages} pages"
        );
        assert_eq!(
            services() - before,
            calls,
            "a withdrawn owner services nothing"
        );
        let counters = counters.expect("a reading behind the last page");
        assert_eq!(counters.sequence, pages as u64);
        assert_eq!(
            [
                counters.read_ops,
                counters.write_ops,
                counters.read_bytes,
                counters.write_bytes,
                counters.read_time_us,
                counters.write_time_us,
                counters.volume_exceeded_iops_us,
                counters.volume_exceeded_throughput_us,
                counters.instance_exceeded_iops_us,
                counters.instance_exceeded_throughput_us,
                counters.queue_length,
            ],
            [3, 6, 9, 12, 15, 18, 21, 24, 27, 30, 33]
        );
    });
}

#[test]
fn the_first_statistics_page_is_asked_ahead_of_the_live_owner() {
    let registry = own_holds();
    let page = Some(statistics_page(3, &[]));
    registry.borrow_mut().admin = Some(ScriptedAdmin::attached("scripted:bring-up", page));
    staged_over_on(
        warm_volume(),
        registry,
        || storage(1),
        |stage| {
            assert_eq!(admin_calls()[0], 1);
            let owner = stage.owner.as_ref().expect("a live owner");
            assert_eq!(owner.volume_report().notes, DeviceNotes::default());
        },
    );
}

#[test]
fn a_namespace_that_changed_ahead_of_the_live_owner_ends_the_bring_up_short() {
    let registry = own_holds();
    let page = Some(statistics_page(3, &[]));
    registry.borrow_mut().admin = Some(ScriptedAdmin::attached("scripted:bring-up-lost", page));
    ScriptedAdmin::resize_namespace_at_next_admin_poll(|sectors| sectors - 8);
    let ended = staged_short_on(
        warm_volume(),
        registry,
        || storage(1),
        |staged| staged.err().map(|(exit, _)| exit),
    );
    assert!(
        matches!(ended, Some(Exit::Held { .. })),
        "the exit of a device lost ahead of `Live`: {ended:?}"
    );
}

/// NoEpochReuse: a controller event leaves the driver refusing every submit, so the volume loses its device at
/// the tenure's next Report and the tenure ends `Rerun(ControllerEvent)`. The next incarnation runs the restart
/// from its step 1 and bumps to the next `E`.
#[test]
fn a_controller_event_reruns_and_the_next_incarnation_restarts_from_step_one() {
    staged(|mut stage| {
        let registry = stage.registry.clone();
        let start = stage.rounds.turn.get();
        let served = stage.serve(
            |rounds, turn, _| {
                if turn == start + 20 {
                    rounds.control.set_gone();
                    registry.borrow_mut().refuse = Some(crate::storage::RefusalReason::DeviceGone);
                }
            },
            idle,
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::ControllerEvent));
        assert!(served.teardown.is_ok(), "the lost volume still tears down");
        stage.registry.borrow_mut().refuse = None;
        let before = commands(&stage.registry).len();
        let (disk, _control) = host_over(&stage.registry, &stage.media, own());
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let next = tenure(recovered(Role::Restart, &stage.store, disk, &arena, &clock));
        assert_eq!(next.authority.session().target().attempts, 6);
        assert_eq!(
            commands(&stage.registry)[before..],
            ["report", "preempt", "report"]
        );
    });
}

/// C's recorded pair takes the reservation while this host stays registered and the shard record still names this host
/// owner at its tenure: the already-registered branch of the lineage arm. The tenure withdraws under the recorded
/// holder and ends `Rerun(RecordedHolder)`, and the next incarnation's restart runs from step 1, meets the holder at
/// its Report #1, bumps `E` and preempts C's key through its lineage arm, and holds a tenure at the next `E` with the
/// own pair as the one holder.
#[test]
fn a_tenure_withdrawn_under_a_recorded_holder_reruns_through_the_restart() {
    staged(|mut stage| {
        let registry = stage.registry.clone();
        let store = stage.store.clone();
        let start = stage.rounds.turn.get() * ROUND_US;
        let mut landed = false;
        let lane = crate::host::Lane::inline(store_client(&store), stage.storage);
        let mut duties = crate::host::Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            lane,
            crate::host::duties::tests::records(),
            None,
            crate::host::lane::tests::bounds(),
            crate::host::duties::tests::periods(),
        );
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if !landed && now >= start + 20 * ROUND_US {
                    registry.borrow_mut().entries =
                        vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)];
                    landed = true;
                }
                duties.turn(owner, now)
            },
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::RecordedHolder));
        assert!(served.teardown.is_ok());
        assert_eq!(
            shard_now(&stage.store).attempts,
            5,
            "the record names this tenure"
        );
        let before = commands(&stage.registry).len();
        let (disk, _control) = host_over(&stage.registry, &stage.media, own());
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let next = tenure(recovered(Role::Restart, &stage.store, disk, &arena, &clock));
        assert_eq!(next.authority.session().target().attempts, 6);
        assert_eq!(
            commands(&stage.registry)[before..],
            ["report", "lineage", "report"]
        );
        let holders: Vec<_> = (stage.registry.borrow().entries.iter())
            .filter(|entry| entry.holder)
            .map(|entry| entry.pair)
            .collect();
        assert_eq!(holders, [own()]);
    });
}

/// Composed over the production restart, fencer, duties and owner: a stale Preempt-and-Abort naming this host's key
/// leaves C's recorded pair the one holder and this host unregistered, while the record still names this host owner
/// at `E = 5`. The serving tenure withdraws for the recorded holder, the process ends `Rerun(RecordedHolder)`, and the
/// next incarnation's same-host restart bumps to `E = 6`, registers its own pair, preempts C's key through its lineage
/// arm, comes up `Live` over the same volume and serves every object
/// of the retained set with its retained bytes.
#[test]
fn a_stale_preempt_on_a_serving_tenure_reruns_through_the_lineage_arm_and_serves_the_retained_set()
{
    let (volume, registry) = staged(|mut stage| {
        let registry = stage.registry.clone();
        let store = stage.store.clone();
        let start = stage.rounds.turn.get() * ROUND_US;
        let mut landed = false;
        let lane = crate::host::Lane::inline(store_client(&store), stage.storage);
        let mut duties = crate::host::Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            lane,
            crate::host::duties::tests::records(),
            None,
            crate::host::lane::tests::bounds(),
            crate::host::duties::tests::periods(),
        );
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if !landed && now >= start + 20 * ROUND_US {
                    registry.borrow_mut().entries = vec![registrant(c_pair(), 2, true)];
                    landed = true;
                }
                duties.turn(owner, now)
            },
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::RecordedHolder));
        assert!(served.teardown.is_ok());
        (
            (stage.store.clone(), stage.media.clone()),
            stage.registry.clone(),
        )
    });
    let before = commands(&registry).len();
    let keys = [1, 2, 3, 4];
    let (exit, done, attempts) = staged_over_on(
        volume,
        registry.clone(),
        || storage(1),
        |mut stage| {
            let attempts = shard_now(&stage.store).attempts;
            let mut gets: Vec<(u8, RequestId, Vec<u8>)> = Vec::new();
            let mut done = Vec::new();
            let served = stage.serve(
                |rounds, _, stop| {
                    let active = rounds.client.borrow().state() == SessionState::Active;
                    if active && gets.len() == done.len() && done.len() < keys.len() {
                        let n = keys[done.len()];
                        gets.push((n, rounds.get(n), Vec::new()));
                    }
                    if let Some((n, id, bytes)) = gets.get_mut(done.len())
                        && let Some(outcome) = rounds.fetched(*id, bytes)
                    {
                        done.push((*n, outcome, std::mem::take(bytes)));
                    }
                    if done.len() == keys.len() {
                        stop.store(true, Ordering::Release);
                    }
                },
                idle,
            );
            (served.exit, done, attempts)
        },
    );
    assert_eq!(attempts, 6, "the arm's own bump activated the tenure");
    assert_eq!(
        commands(&registry)[before..before + 4],
        ["report", "register", "lineage", "report"]
    );
    assert_eq!(exit, Exit::Stopped);
    let expected: Vec<_> = (keys.iter())
        .map(|&n| {
            (
                n,
                Fetched::Complete,
                crate::host::duties::capture_tests::replaced(n),
            )
        })
        .collect();
    assert_eq!(done, expected);
}

/// Clears every holder bit on `registry` at round `at`, and records in `cause` the withdrawal a duty sees.
fn unheld_at<'c>(
    registry: &'c Control,
    at: u64,
    cause: &'c Cell<Option<Cause>>,
) -> (impl FnMut(u64) + 'c, impl FnMut(&mut TestOwner<'_>) + 'c) {
    (
        move |turn| {
            if turn == at {
                for entry in &mut registry.borrow_mut().entries {
                    entry.holder = false;
                }
            }
        },
        move |owner| {
            let authority = owner.authority_report();
            if authority.state == State::Withdrawn {
                cause.set(authority.withdrawal);
            }
        },
    )
}

/// NO-HOLDER-HOLD: a Report with nobody holding withdraws the tenure with `Cause::Unheld`, and the tenure stays
/// withdrawn and polling, with no exit, until a stop request ends it.
#[test]
fn a_tenure_withdrawn_with_nobody_holding_keeps_polling() {
    staged(|mut stage| {
        let registry = stage.registry.clone();
        let cause = Cell::new(None);
        let (mut clear, mut watch) = unheld_at(&registry, stage.rounds.turn.get() + 20, &cause);
        let mut withdrawn_at = None;
        let served = stage.serve(
            |_, turn, stop| {
                clear(turn);
                if cause.get().is_some() && withdrawn_at.is_none() {
                    withdrawn_at = Some(turn);
                }
                if withdrawn_at.is_some_and(|at| turn >= at + 50) {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, _| watch(owner),
        );
        assert_eq!(cause.get(), Some(Cause::Unheld));
        assert_eq!(
            served.exit,
            Exit::Stopped,
            "50 withdrawn rounds raised no exit"
        );
        assert!(served.teardown.is_ok());
    });
}

/// ROLE-BOUND: a tenure already withdrawn with nobody holding keeps `Cause::Unheld` as its cause. Once its record
/// view reads a successor's takeover write, it ends `Deposed` with no retirement request and no stop.
#[test]
fn a_tenure_withdrawn_with_nobody_holding_ends_deposed_once_it_reads_a_successor() {
    staged(|mut stage| {
        let registry = stage.registry.clone();
        let store = stage.store.clone();
        let cause = Cell::new(None);
        let (mut clear, mut watch) = unheld_at(&registry, stage.rounds.turn.get() + 20, &cause);
        let mut withdrawn_at = None;
        let flip = Cell::new(None);
        let served = stage.serve(
            |_, turn, _| {
                clear(turn);
                if cause.get().is_some() && withdrawn_at.is_none() {
                    withdrawn_at = Some(turn);
                }
                if withdrawn_at.is_some_and(|at| turn == at + 10) {
                    rewrite(&store, |record| ShardRecord {
                        owner: c_host(),
                        attempts: record.attempts + 1,
                        standby: None,
                        ..record
                    });
                }
            },
            |owner, now| {
                observe(&store, owner, now);
                watch(owner);
                flip.set(owner.authority_report().flip);
            },
        );
        assert_eq!(
            cause.get(),
            Some(Cause::Unheld),
            "the machine keeps its first cause"
        );
        assert_eq!(served.exit, Exit::Deposed);
        assert_eq!(flip.get(), None);
        assert!(served.teardown.is_ok());
    });
}

/// A duty that unwinds ends the tenure `Rerun(Unwound)`, and the teardown still closes the owner and returns its
/// driver.
#[test]
fn a_duty_that_unwinds_reruns_and_still_tears_down() {
    staged(|mut stage| {
        let start = stage.rounds.turn.get() * ROUND_US;
        let served = stage.serve(
            |_, _, _| {},
            |_, now| assert!(now < start + 5 * ROUND_US, "a duty that unwinds"),
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Unwound));
        assert!(served.teardown.is_ok());
    });
}

/// A duty whose unwind payload panics as it drops ends the tenure `Rerun(Unwound)` with that payload dropped once,
/// and the teardown still closes the owner and returns its driver.
#[test]
fn a_duty_whose_unwind_payload_panics_on_drop_reruns_and_still_tears_down() {
    staged(|mut stage| {
        let dropped = Dropped::default();
        let start = stage.rounds.turn.get() * ROUND_US;
        let served = stage.serve(
            |_, _, _| {},
            |_, now| {
                if now >= start + 5 * ROUND_US {
                    std::panic::panic_any(Bomb(dropped.clone()));
                }
            },
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Unwound));
        assert!(served.teardown.is_ok());
        assert_eq!(*dropped.lock().unwrap(), ["bomb"]);
    });
}

/// A duty unwinds on the turn whose poll closed the first-safe-hit span, and the line's write then unwinds with a
/// payload that panics as it drops: the tenure ends `Rerun(Unwound)` after that one attempt, and the teardown
/// still returns the driver.
#[test]
fn a_reading_whose_unwind_payload_panics_on_drop_reruns_and_still_tears_down() {
    staged(|mut stage| {
        stage.rounds.sink.set(Answer::Bomb);
        let mut sent = false;
        let served = stage.serve(
            |rounds, _, _| {
                if !sent && rounds.client.borrow().state() == SessionState::Active {
                    rounds.get(1);
                    sent = true;
                }
            },
            |owner, _| assert!(first_hit(owner).is_none(), "a duty that unwinds"),
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Unwound));
        assert!(served.teardown.is_ok());
        assert_eq!(stage.rounds.writes.get(), 1);
        assert_eq!(*stage.rounds.dropped.lock().unwrap(), ["bomb"]);
    });
}

/// ONE-EXIT: a turn that shows an exit ends the tenure with that exit when the same turn reads the stop flag set,
/// so a withdrawal's rerun is not lost behind `Stopped`.
#[test]
fn a_turn_that_shows_an_exit_ends_with_it_when_the_stop_flag_is_set() {
    staged(|mut stage| {
        let withdraws = stage.rounds.turn.get() + 5;
        let served = stage.serve(
            |_, turn, stop| {
                if turn == withdraws {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if now == withdraws * ROUND_US {
                    owner.authority_event(Event::Withdraw(Cause::Regression), now);
                }
            },
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn));
        assert!(served.teardown.is_ok());
    });
}

/// The exit `ended` names for a `Live` owner after `events` reached its authority, with the owner torn down.
fn mapped(events: &[Event]) -> Option<Exit> {
    staged(|mut stage| {
        let mut owner = stage.owner.take().unwrap();
        let now = stage.rounds.round();
        for event in events {
            owner.authority_event(*event, now);
        }
        let exit = super::ended(&owner);
        assert!(stage.teardown(owner).is_ok());
        exit
    })
}

/// The exit mapping of `ended`, one row per withdrawal cause class and per closed authority. The retirement rows
/// carry the tenure's own `(g, owner, E)`.
#[test]
fn each_withdrawal_maps_to_its_exit() {
    use Event::{Close, Withdraw};
    let target = staged(|stage| Target::of(&shard_now(&stage.store)));
    let retire = Some(Exit::Retire(target));
    let rerun = Some(Exit::Rerun(Rerun::Withdrawn));
    let planned = Some(Exit::Rerun(Rerun::Planned));
    let deposed = Some(Exit::Deposed);
    let fenced = |fence| Cause::NewerFence { page: 0, fence };
    // A page fence names a later tenure only when it is an activated session: a generation that is nonzero and
    // below `u32::MAX`, with an even, nonzero epoch of at most `ActivatedEpoch::MAX`. Odd epochs identify
    // candidates; epoch zero identifies an unactivated tenure.
    let newer = fenced(session_of(9, 2));
    let candidate = fenced(u64::MAX);
    let unactivated = fenced(session_of(9, 0));
    let held = Some(Exit::Rerun(Rerun::RecordedHolder));
    let rows: [(&[Event], Option<Exit>); 47] = [
        (&[], None),
        // A planned exit requests no flip, so its tenure reruns `Planned` and the next tenure takes over the same
        // volume.
        (&[Withdraw(Cause::Planned)], planned.clone()),
        (&[Withdraw(Cause::ForceDetach)], retire.clone()),
        (&[Withdraw(Cause::Flipped)], deposed.clone()),
        (&[Withdraw(newer)], deposed.clone()),
        (&[Withdraw(candidate)], rerun.clone()),
        (&[Withdraw(unactivated)], rerun.clone()),
        (&[Withdraw(fenced(session_of(9, 3)))], rerun.clone()),
        (&[Withdraw(fenced(session_of(0, 2)))], rerun.clone()),
        (&[Withdraw(fenced(session_of(u32::MAX, 2)))], rerun.clone()),
        (
            &[Withdraw(fenced(session_of(9, ActivatedEpoch::MAX + 2)))],
            rerun.clone(),
        ),
        (&[Withdraw(candidate), Close], rerun.clone()),
        // A fence that is no activated session hides no later tenure a second cause names, on either side of a
        // close.
        (
            &[Withdraw(candidate), Withdraw(Cause::Flipped)],
            deposed.clone(),
        ),
        (
            &[Withdraw(candidate), Withdraw(Cause::LaterTenure)],
            deposed.clone(),
        ),
        (&[Withdraw(unactivated), Withdraw(newer)], deposed.clone()),
        (
            &[Withdraw(candidate), Close, Withdraw(Cause::Flipped)],
            deposed.clone(),
        ),
        (
            &[Withdraw(Cause::Flipped), Withdraw(candidate)],
            deposed.clone(),
        ),
        // Such a fence after another cause names no tenure either: the first cause keeps its row, and a flip
        // request it made stands.
        (
            &[Withdraw(Cause::ForceDetach), Withdraw(candidate)],
            retire.clone(),
        ),
        (
            &[Withdraw(Cause::ForceDetach), Withdraw(unactivated)],
            retire.clone(),
        ),
        (
            &[Withdraw(Cause::Planned), Withdraw(candidate)],
            planned.clone(),
        ),
        (
            &[Withdraw(Cause::ForceDetach), Withdraw(candidate), Close],
            retire.clone(),
        ),
        (
            &[Withdraw(Cause::ForceDetach), Withdraw(newer)],
            deposed.clone(),
        ),
        (
            &[Withdraw(Cause::RecordedHolder), Withdraw(candidate)],
            None,
        ),
        (&[Withdraw(Cause::Unheld), Withdraw(candidate)], None),
        (&[Close, Withdraw(candidate)], rerun.clone()),
        (&[Close, Withdraw(newer)], deposed.clone()),
        // The machine closes its flip on every fence above its session, so a trigger after one requests nothing.
        (
            &[Withdraw(candidate), Withdraw(Cause::ForceDetach)],
            rerun.clone(),
        ),
        (&[Withdraw(Cause::LaterTenure)], deposed.clone()),
        (
            &[Withdraw(Cause::Status(Deposing::Conflict))],
            rerun.clone(),
        ),
        (
            &[Withdraw(Cause::Status(Deposing::PreemptAborted))],
            rerun.clone(),
        ),
        (&[Withdraw(Cause::RecordedHolder)], None),
        (&[Withdraw(Cause::Unheld)], None),
        (&[Withdraw(Cause::Regression)], rerun.clone()),
        (&[Withdraw(Cause::ActivationRecord)], rerun.clone()),
        // A successor read after a flip request or a recorded holder ends `Deposed`: the tenure requests nothing.
        (
            &[Withdraw(Cause::ForceDetach), Withdraw(Cause::Flipped)],
            deposed.clone(),
        ),
        (
            &[Withdraw(Cause::Planned), Withdraw(Cause::Flipped)],
            deposed.clone(),
        ),
        (
            &[Withdraw(Cause::RecordedHolder), Withdraw(Cause::Flipped)],
            deposed.clone(),
        ),
        // A closed authority keeps its cause; closed with none, or with nobody holding, it reruns.
        (&[Withdraw(Cause::ForceDetach), Close], retire),
        (&[Withdraw(Cause::Planned), Close], planned),
        (&[Withdraw(Cause::Unheld), Close], rerun.clone()),
        // LAPSE-UNVERIFIED: open and unverified it keeps polling, closed it reruns, and a successor deposes it.
        (&[Withdraw(Cause::Unverified)], None),
        (&[Withdraw(Cause::Unverified), Close], rerun.clone()),
        (
            &[Withdraw(Cause::Unverified), Withdraw(Cause::Flipped)],
            deposed.clone(),
        ),
        (&[Withdraw(Cause::RecordedHolder), Close], held),
        // A closed authority latches a successor on either side of its close, ahead of the flip it holds.
        (
            &[
                Withdraw(Cause::ForceDetach),
                Withdraw(Cause::Flipped),
                Close,
            ],
            deposed.clone(),
        ),
        (
            &[
                Withdraw(Cause::ForceDetach),
                Close,
                Withdraw(Cause::Flipped),
            ],
            deposed.clone(),
        ),
        (&[Close, Withdraw(Cause::LaterTenure)], deposed),
    ];
    for (events, exit) in rows {
        assert_eq!(mapped(events), exit, "{events:?}");
    }
    assert_eq!(mapped(&[Close]), rerun);
}

/// An owner whose earlier poll unwound outside `serve` enters its serving turn poisoned and ends
/// `Rerun(Poisoned)`.
#[test]
fn an_owner_poisoned_before_its_serving_turn_reruns() {
    staged(|mut stage| {
        let mut owner = stage.owner.take().unwrap();
        stage.rounds.control.unwind_next(Some(Unwind::Pick));
        let now = stage.rounds.round();
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| owner.poll(now)));
        assert!(unwound.is_err());
        assert_eq!(super::ended(&owner), Some(Exit::Rerun(Rerun::Poisoned)));
        assert!(stage.teardown(owner).is_ok());
    });
}

/// A turn whose poll unwinds ahead of the volume's tick, over a device that was lost since the turn before,
/// leaves the owner poisoned with the loss unread: the storage's readiness still reads `Live`. The readings
/// behind the unwound turn read the loss all the same and withdraw that readiness ahead of the teardown, where
/// the exit reading of a completed turn returns for the poisoned owner ahead of the loss. The rows with a sink
/// serve one GET first, so the line stands unwritten at the unwound turn: the line is attempted, and a sink
/// that unwinds under it keeps the loss's reading, which has an unwind boundary of its own.
#[test]
fn a_poll_that_unwinds_ahead_of_the_volume_s_tick_still_reads_a_lost_device() {
    use crate::net::owner_tests::RECLAIM_UNWINDS;
    use crate::storage::Readiness;
    for (sink, written) in [
        (None, 0),
        (Some(Answer::Accept), 1),
        (Some(Answer::Unwind), 0),
    ] {
        staged(|mut stage| {
            let mut owner = stage.owner.take().unwrap();
            let now = stage.rounds.round();
            owner.poll(now);
            if let Some(answer) = sink {
                stage.rounds.sink.set(answer);
                let mut get = None;
                while get.is_none_or(|id| stage.rounds.fetched(id, &mut Vec::new()).is_none()) {
                    let now = stage.rounds.round();
                    owner.poll(now);
                    let active = stage.rounds.client.borrow().state() == SessionState::Active;
                    if active && get.is_none() {
                        get = Some(stage.rounds.get(1));
                    }
                }
            }
            assert_eq!(super::recovery_line(&owner).is_some(), sink.is_some());
            assert_eq!(owner.readiness(), Readiness::Live);
            stage.rounds.control.set_gone();
            RECLAIM_UNWINDS.set(true);
            let now = stage.rounds.round();
            let unwound =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| owner.poll(now)));
            assert!(unwound.is_err());
            assert_eq!(super::ended(&owner), Some(Exit::Rerun(Rerun::Poisoned)));
            assert_eq!(
                owner.readiness(),
                Readiness::Live,
                "the poll unwound ahead of the volume's tick, so nothing read the loss"
            );
            let mut recorded = false;
            let exit = super::unwound(&owner, (&mut recorded, &mut Sink(&stage.rounds)));
            assert_eq!(exit, Exit::Rerun(Rerun::Unwound));
            assert_eq!(recorded, sink.is_some(), "the line's one attempt");
            assert_eq!(stage.rounds.writes.get(), u32::from(sink.is_some()));
            assert_eq!(stage.rounds.lines().len(), written);
            assert_ne!(
                owner.readiness(),
                Readiness::Live,
                "the loss reading withdrew the storage's readiness"
            );
        });
    }
}

/// A record sink that refuses the line takes one write attempt for the tenure: a second completed GET adds none,
/// and the refusal changes neither the exit nor the teardown. A sink that answers `Interrupted`, and one that
/// takes a part of the line, are offered the line once too: the write is one `write` call, where `write_all`
/// would offer the line again for as long as the sink answers so. The write's outcome changes no serving
/// decision: the tenure serves the second GET whole and ends on its stop request. The sink of this stage fails
/// the tenure's rounds where a write goes on past a hundred calls.
#[test]
fn a_refused_recovery_line_is_attempted_once() {
    for answer in [Answer::Refuse, Answer::Interrupt, Answer::Short] {
        attempted_once(answer);
    }
}

fn attempted_once(answer: Answer) {
    staged(|mut stage| {
        stage.rounds.sink.set(answer);
        let mut gets: Vec<RequestId> = Vec::new();
        let mut done = 0;
        let served = stage.serve(
            |rounds, _, stop| {
                let active = rounds.client.borrow().state() == SessionState::Active;
                if active && gets.len() == done && done < 2 {
                    gets.push(rounds.get(1 + done as u8));
                }
                if let Some(id) = gets.get(done)
                    && let Some(outcome) = rounds.fetched(*id, &mut Vec::new())
                {
                    assert_eq!(
                        outcome,
                        Fetched::Complete,
                        "the tenure served on behind the write"
                    );
                    done += 1;
                }
                if done == 2 {
                    stop.store(true, Ordering::Release);
                }
            },
            idle,
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            done, 2,
            "the stop request ended the tenure, behind both GETs"
        );
        assert!(served.teardown.is_ok());
        assert_eq!(stage.rounds.writes.get(), 1, "one attempt, with no retry");
        let whole = stage.rounds.lines().iter().any(|line| line.len() > 1);
        assert!(!whole, "the sink took no whole line");
    });
}

/// The client cancels GETs 1 and 2 while the frozen device holds their reads, so the owner keeps both records and
/// refuses the two GETs the client sends into the freed slots. Behind both refusals the device runs, and the script
/// sets `stop` once `ends` returns true.
pub(crate) fn refusing_two_gets<'w>(
    mut ends: impl FnMut() -> bool,
) -> impl FnMut(&Rounds<'w>, u64, &AtomicBool) {
    let mut held: Vec<RequestId> = Vec::new();
    let mut asked: Vec<RequestId> = Vec::new();
    let mut step = 0;
    move |rounds, _, stop| match step {
        0 if rounds.client.borrow().state() == SessionState::Active => {
            rounds.frozen.set(true);
            held = vec![rounds.get(1), rounds.get(2)];
            step = 1;
        }
        1 if rounds.control.pending() >= 2 => {
            for id in &held {
                rounds.client.borrow_mut().cancel(*id);
            }
            step = 2;
        }
        2 => {
            held.retain(|id| !rounds.client.borrow_mut().retire(*id));
            if held.is_empty() {
                asked = vec![rounds.get(1), rounds.get(2)];
                step = 3;
            }
        }
        3 => {
            asked.retain(|id| match rounds.fetched(*id, &mut Vec::new()) {
                Some(outcome) => {
                    assert_eq!(outcome, Fetched::Pressure(Status::RequestPressure));
                    false
                }
                None => true,
            });
            if asked.is_empty() {
                rounds.frozen.set(false);
                step = 4;
            }
        }
        4 if ends() => stop.store(true, Ordering::Release),
        _ => {}
    }
}

#[test]
fn a_tenure_that_refused_gets_writes_their_counts_by_cause_once_at_its_end() {
    staged(|mut stage| {
        let tenure = Cell::new(None);
        let served = stage.serve(refusing_two_gets(|| true), |owner, _| {
            let volume = owner.tenure().active();
            tenure.set(Some((owner.authority_report().tenure, volume)));
        });
        assert_eq!(served.exit, Exit::Stopped);
        assert!(served.teardown.is_ok(), "the owner shut down");
        let ((generation, epoch), volume) = tenure.get().expect("a serving turn ran the duties");
        assert_eq!(
            stage.rounds.lines(),
            [format!(
                "get-refusals g {} a {} busy 0 peer 2 table 0 reads 0 deadline 0 followers 0 volume {}",
                generation.get(),
                epoch.get(),
                volume.as_str()
            )],
            "one line, with both refusals under the cause of a peer that holds its two GET places"
        );
        assert_eq!(stage.rounds.writes.get(), 1, "one write for the tenure");
    });
}

/// A record sink that unwinds on the turn that closed the first-safe-hit span ends the tenure `Rerun(Unwound)`,
/// and the teardown still returns the driver.
#[test]
fn a_record_sink_that_unwinds_reruns_and_still_tears_down() {
    staged(|mut stage| {
        stage.rounds.sink.set(Answer::Unwind);
        let mut sent = false;
        let served = stage.serve(
            |rounds, _, _| {
                if !sent && rounds.client.borrow().state() == SessionState::Active {
                    rounds.get(1);
                    sent = true;
                }
            },
            idle,
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Unwound));
        assert!(served.teardown.is_ok());
        assert_eq!(stage.rounds.writes.get(), 1);
    });
}

/// STATUS-IS-DEPOSITION: a GET's read that completes with a deposing status withdraws the tenure before any Report
/// judges the holder. The tenure ends `Rerun(Withdrawn)` with no flip request and no completed GET, and the
/// teardown returns the driver.
#[test]
fn a_deposing_status_on_a_read_reruns_before_any_report_judges_the_holder() {
    for status in [0x83_u16, 0x1b] {
        staged(|mut stage| {
            let mut sent = None;
            let mut faulted = false;
            let seen = Cell::new((None, None));
            let served = stage.serve(
                |rounds, _, _| {
                    if read_held(rounds, &mut sent) && !faulted {
                        let held = rounds.control.held()[0].token;
                        rounds
                            .control
                            .fault(held, Fault::Status(DeviceStatus::Nvme(status << 1)));
                        rounds.frozen.set(false);
                        faulted = true;
                    }
                },
                |owner, _| {
                    let authority = owner.authority_report();
                    seen.set((authority.withdrawal, authority.flip));
                },
            );
            assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn), "{status:#x}");
            let (cause, flip) = seen.get();
            assert!(matches!(cause, Some(Cause::Status(_))), "{cause:?}");
            assert_eq!(flip, None);
            assert!(served.teardown.is_ok());
            for _ in 0..8 {
                stage.rounds.round();
            }
            let completed = stage.rounds.fetched(sent.unwrap(), &mut Vec::new());
            assert_ne!(completed, Some(Fetched::Complete));
        });
    }
}

/// On a healthy serving turn `ended` reads the authority's state and takes no reading of the serving clock.
#[test]
fn the_exit_reading_of_a_serving_turn_takes_no_clock_reading() {
    staged(|mut stage| {
        let mut owner = stage.owner.take().unwrap();
        owner.poll(stage.rounds.round());
        let before = stage.rounds.clock_reads.get();
        assert_eq!(super::ended(&owner), None);
        assert_eq!(stage.rounds.clock_reads.get(), before);
        assert!(stage.teardown(owner).is_ok());
    });
}

#[test]
fn an_owner_exit_outranks_a_duty_exit_on_the_same_turn() {
    staged(|mut stage| {
        let start = stage.rounds.turn.get() * ROUND_US;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if now < start + 5 * ROUND_US {
                    return None;
                }
                owner.authority_event(Event::Withdraw(Cause::Flipped), now);
                Some(Exit::Rerun(Rerun::Unwound))
            },
        );
        assert_eq!(served.exit, Exit::Deposed);
        assert!(served.teardown.is_ok());
    });
}

#[test]
fn a_duty_exit_on_the_first_safe_hit_still_writes_the_recovery_line() {
    staged(|mut stage| {
        let mut get: Option<(RequestId, Vec<u8>)> = None;
        let (served, record) = stage.serve_until(
            |rounds, _, _| {
                let active = rounds.client.borrow().state() == SessionState::Active;
                if active && get.is_none() {
                    get = Some((rounds.get(1), Vec::new()));
                }
                if let Some((id, bytes)) = get.as_mut() {
                    rounds.fetched(*id, bytes);
                }
            },
            |owner, _| recovery_line(owner).map(|_| Exit::Stopped),
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(served.teardown.is_ok());
        assert_eq!(record.lines().count(), 1, "{record}");
    });
}

#[test]
fn the_exit_reading_of_a_withdrawn_tenure_takes_no_clock_reading() {
    let target = staged(|stage| Target::of(&shard_now(&stage.store)));
    let rows = [
        (Cause::Unheld, None),
        (Cause::ForceDetach, Some(Exit::Retire(target))),
        (Cause::Planned, Some(Exit::Rerun(Rerun::Planned))),
        (Cause::RecordedHolder, None),
        (Cause::Unverified, None),
        (Cause::Regression, Some(Exit::Rerun(Rerun::Withdrawn))),
    ];
    for (cause, exit) in rows {
        staged(|mut stage| {
            let mut owner = stage.owner.take().unwrap();
            let now = stage.rounds.round();
            owner.authority_event(Event::Withdraw(cause), now);
            let before = stage.rounds.clock_reads.get();
            assert_eq!(super::ended(&owner), exit, "{cause:?}");
            assert_eq!(stage.rounds.clock_reads.get(), before, "{cause:?}");
            assert!(stage.teardown(owner).is_ok());
        });
    }
}

fn stage_storage() -> Storage<TestPlatform> {
    let room = crate::storage::volume_fixture::RECOVERY_ROOM.with(Cell::get);
    crate::storage::warm_sim::storage_changed(move |config| {
        config.volume.recovery.input_bytes *= room;
        config.volume.recovery.output_bytes *= room;
    })
}
