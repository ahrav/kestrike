use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::tests::{Wire, attachment, endpoint, inline};
use super::{Rising, start_up, turn_up};
use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::records::{Namespace, Record, ShardRecord, VolumeId};
use crate::failover::serving::{Cause, Denial, Machine, State};
use crate::host::recover::Tenure;
use crate::host::renewal::{Renewal, plant};
use crate::host::{Exit, HostGate};
use crate::net::Owner;
use crate::net::owner_tests::Mux;
use crate::storage::device::sim::{SimControl, SimDisk};
use crate::storage::gate_fixture::{OwnerClock, Strategy, arena_with};
use crate::storage::page_coverage::{Fencing, Progress};
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome, Store, StoreError, Unavailable, Version, Write,
};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, device_with};
use crate::storage::warm_sim::storage;
use crate::storage::{
    AuthorityRefusal, BufferArena, EngineBudget, MetadataOutcome, Readiness, ServingAuthority,
    Session,
};

const DELTA: u64 = 1_000;
const PERIOD: u64 = 100;
const DEADLINE: u64 = 50;
const STEP: u64 = 10;
const OFFSET: u64 = 10 * DELTA;

/// Reads that start during `outage` return `Err(Unavailable)`; each read advances the serving clock by `latency`.
#[derive(Clone)]
struct Timed {
    inner: Shared,
    clock: Rc<Cell<u64>>,
    outage: Rc<Cell<(u64, u64)>>,
    latency: Rc<Cell<u64>>,
    write_latency: Rc<Cell<u64>>,
    reads: Rc<RefCell<Vec<(u64, bool)>>>,
    writes: Rc<Cell<usize>>,
    fail: Rc<RefCell<std::collections::VecDeque<Option<Outcome>>>>,
}

impl Store for Timed {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let at = self.clock.get();
        let (from, until) = self.outage.get();
        self.clock.set(at + self.latency.get());
        let read = if (from..until).contains(&at) {
            Err(Unavailable)
        } else {
            self.inner.read(key)
        };
        self.reads.borrow_mut().push((at, read.is_ok()));
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.writes.set(self.writes.get() + 1);
        self.clock.set(self.clock.get() + self.write_latency.get());
        match self.fail.borrow_mut().pop_front().flatten() {
            Some(outcome) => outcome,
            None => self.inner.write(key, write),
        }
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

struct World {
    store: Shared,
    media: Option<crate::storage::device::sim::Media>,
    timed: Timed,
    clock: Rc<Cell<u64>>,
    faults: Rc<Cell<u32>>,
    samples: Rc<Cell<u64>>,
    jump: Rc<Cell<Option<(u64, u64)>>>,
}

/// `samples` counts `now_us` calls, including calls that return `None`. When `jump` holds `(reading, by)`, the call
/// numbered `reading` first advances the shared clock cell by `by` microseconds and then clears `jump`.
struct Faulting {
    inner: OwnerClock,
    faults: Rc<Cell<u32>>,
    samples: Rc<Cell<u64>>,
    jump: Rc<Cell<Option<(u64, u64)>>>,
}

impl crate::storage::ServingClock for Faulting {
    fn now_us(&self) -> Option<u64> {
        let reading = self.samples.get() + 1;
        self.samples.set(reading);
        if let Some((_, by)) = self.jump.get().filter(|(at, _)| *at == reading) {
            self.inner.now.set(self.inner.now.get() + by);
            self.jump.set(None);
        }
        match self.faults.get() {
            0 => self.inner.now_us(),
            left => {
                self.faults.set(left - 1);
                None
            }
        }
    }
}

impl World {
    fn new() -> Self {
        Self::over(fresh_tests::store(
            fresh_tests::shard_record(0),
            fresh_tests::volume_record(),
        ))
    }

    fn first_generation() -> Self {
        let record =
            crate::failover::single_reach::tests::first_generation(fresh_tests::shard_record(0));
        Self::over(fresh_tests::store(record, fresh_tests::volume_record()))
    }

    fn over(store: Shared) -> Self {
        if shard_now(&store).1.reach == crate::failover::records::Reach::Shared {
            rewrite(&store, |record| {
                *record = crate::storage::store_tests::instance_reach(*record)
            });
        }
        let clock = Rc::new(Cell::new(0));
        let timed = Timed {
            inner: store.clone(),
            clock: Rc::clone(&clock),
            outage: Rc::new(Cell::new((0, 0))),
            latency: Rc::new(Cell::new(0)),
            write_latency: Rc::new(Cell::new(0)),
            reads: Rc::default(),
            writes: Rc::default(),
            fail: Rc::default(),
        };
        Self {
            store,
            media: None,
            timed,
            clock,
            faults: Rc::default(),
            samples: Rc::default(),
            jump: Rc::default(),
        }
    }

    fn client(&self) -> Client<Timed, MemLog> {
        Client::open(self.timed.clone(), MemLog::default()).expect("a client")
    }

    fn now(&self) -> u64 {
        self.clock.get()
    }

    fn serving(&self) -> u64 {
        OFFSET + self.clock.get()
    }
}

fn own() -> Pair {
    fresh_tests::own()
}

fn volume() -> VolumeId {
    fresh_tests::holder().volume
}

fn key() -> Key {
    Key::Shard(crate::storage::store_tests::shard())
}

fn shard_now(store: &Shared) -> (Version, ShardRecord) {
    let item = (store.0.borrow().current(&key()).cloned()).expect("the shard record");
    let record = ShardRecord::decode(&item.value).expect("a shard record");
    (item.version, record)
}

/// `rewrite` injects test state through a direct `Write::Exact` against the shard version it read.
fn rewrite(store: &Shared, edit: impl FnOnce(&mut ShardRecord)) {
    let (version, mut record) = shard_now(store);
    edit(&mut record);
    let write = Write::Exact {
        expect: version,
        value: record.encode(),
    };
    let outcome = store.clone().write(&key(), &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
}

fn tenure<'a>(
    world: &World,
    arena: &'a BufferArena<TestPlatform>,
) -> (Tenure<'a, TestPlatform, SimDisk>, SimControl) {
    let (disk, control) = device_with(7, BUFFER);
    (
        tenure_over(world, arena, disk, &control, own(), false),
        control,
    )
}

/// `tenure_over` activates the session from the bumped shard record and configures single reach for `own` through
/// `control`. With `warm`, the authority carries a `WarmSource` built from the bumped record, the layout of the
/// volume record it names and the fencing's coverage.
fn tenure_over<'a>(
    world: &World,
    arena: &'a BufferArena<TestPlatform>,
    disk: SimDisk,
    control: &SimControl,
    own: Pair,
    warm: bool,
) -> Tenure<'a, TestPlatform, SimDisk> {
    let mut client = crate::storage::store_tests::client(&world.store);
    let read = client.read::<ShardRecord>(key()).expect("the shard record");
    let session = Session::activate(client.bump(&read).expect("the bump")).expect("a session");
    let (_, record) = shard_now(&world.store);
    let mut fencing = Fencing::new(&record, &session, 4).expect("a fencing");
    for page in 0..record.pages.get() {
        assert_eq!(fencing.fence(&mut client, page), Ok(Progress::Done));
    }
    control.state_single_reach(own, crate::failover::records::Reach::Instance);
    let bounds = Bounds::new(8, 1, DELTA, DEADLINE, PERIOD, 0).expect("bounds");
    let serving = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: OFFSET,
            error_us: 0,
        },
        now: Rc::clone(&world.clock),
    };
    let machine = Machine::gated(bounds, &session, own);
    let serving = Faulting {
        inner: serving,
        faults: Rc::clone(&world.faults),
        samples: Rc::clone(&world.samples),
        jump: Rc::clone(&world.jump),
    };
    let source = warm.then(|| {
        let volume = client
            .read::<crate::failover::records::VolumeRecord>(Key::Volume(record.active))
            .expect("the volume record");
        let coverage = fencing.shared().expect("a complete fencing");
        crate::storage::WarmSource::new(&record, volume.value().layout, &session, coverage)
            .expect("the record names a checkpoint")
    });
    let authority = ServingAuthority::new(bounds, machine, Box::new(serving), session);
    let authority = match source {
        Some(source) => crate::storage::warm_sim::carrying(authority, source),
        None => authority,
    };
    Tenure {
        authority,
        fencing,
        disk,
        arena,
        lineage: false,
        enrolled: None,
        named: None,
    }
}

macro_rules! started {
    ($world:expr, $owner:ident, $control:ident, $gate:ident) => {
        started!($world, $owner, $control, $gate, tenure);
    };
    ($world:expr, $owner:ident, $control:ident, $gate:ident, $tenure:ident) => {
        let arena = arena_with(16, 9);
        let (tenure, $control) = $tenure(&$world, &arena);
        let storage = storage(1);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let $gate = HostGate::qualified();
        let started = start_up(
            &$gate,
            tenure,
            attachment(&storage),
            endpoint(&wire, &receive),
            &mut budget,
            None,
        );
        let mut $owner =
            started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    };
}

type Serving<'s, 'a, 'm> = Owner<'s, 'a, 'm, TestPlatform, SimDisk, Mux<'a>>;

type PollCase<'r> = (
    Option<&'r ShardRecord>,
    &'r crate::failover::records::VolumeRecord,
    &'r [String],
    fn(&crate::failover::poll::Verdict) -> bool,
    &'static str,
);

fn turn(
    owner: &mut Serving<'_, '_, '_>,
    control: &SimControl,
    gate: &HostGate,
    records: Option<&mut Renewal<'_>>,
    world: &World,
) -> Rising {
    world.clock.set(world.now() + STEP);
    control.tick(64);
    turn_up(gate, owner, records, || world.now())
}

fn rise(
    owner: &mut Serving<'_, '_, '_>,
    control: &SimControl,
    gate: &HostGate,
    renewal: &mut Renewal<'_>,
    world: &World,
) {
    for _ in 0..4_000 {
        match turn(owner, control, gate, Some(&mut *renewal), world) {
            Rising::Initializing => {}
            Rising::Live => return,
            Rising::Short(exit) => panic!("the bring-up ended {exit:?}"),
        }
    }
    panic!("the bring-up never reached Live");
}

fn cross(owner: &mut Serving<'_, '_, '_>, control: &SimControl, gate: &HostGate, world: &World) {
    for _ in 0..64 {
        if owner.authority_state() == State::Recovering {
            return;
        }
        assert_eq!(
            turn(owner, control, gate, None, world),
            Rising::Initializing
        );
    }
    panic!("the gate never passed");
}

fn window_start(owner: &Serving<'_, '_, '_>) -> Option<u64> {
    owner.serving_window().0
}

fn expired() -> Option<AuthorityRefusal> {
    Some(AuthorityRefusal::Admission(Denial::WindowExpired))
}

/// During the `3 * DELTA` outage from the crossing, the owner stays `Recovering` and defers medium commands.
/// Successive reads are at least `PERIOD` apart; the first naming read opens the window from its own `sent_at`.
#[test]
fn an_outage_from_the_crossing_holds_the_bring_up_until_a_naming_read_opens_the_window_at_its_send_time()
 {
    let world = World::new();
    let outage = 3 * DELTA;
    world.timed.outage.set((0, outage));
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        while world.now() + STEP < outage {
            let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
            assert_eq!(rising, Rising::Initializing, "at {}", world.now());
        }
        assert_eq!(owner.authority_state(), State::Recovering);
        assert_eq!(
            owner.volume_metadata_outcome(),
            MetadataOutcome::Bootstrapping
        );
        assert_ne!(owner.readiness(), Readiness::Live);
        assert_eq!(
            crate::storage::gate_fixture::medium(&control),
            0,
            "no medium command while no read names the tenure"
        );
        let reads = world.timed.reads.borrow().clone();
        assert!(reads.iter().all(|(_, answered)| !answered), "{reads:?}");
        let count = reads.len() as u64;
        assert!(
            (outage / (PERIOD + STEP) - 1..=outage / PERIOD + 1).contains(&count),
            "{reads:?}"
        );
        for pair in reads.windows(2) {
            assert_eq!(
                pair[1].0 - pair[0].0,
                PERIOD,
                "a retry is sent on the turn whose serving sample reaches the last sent_at plus the period: {reads:?}"
            );
        }
        while world
            .timed
            .reads
            .borrow()
            .last()
            .is_some_and(|(_, answered)| !answered)
        {
            let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
            assert_eq!(rising, Rising::Initializing);
        }
        let sent_at = renewal.sent_at().expect("the naming read");
        assert!(sent_at >= OFFSET + outage);
        assert_eq!(
            window_start(&owner),
            Some(sent_at),
            "the window opens from the naming read's own sent_at"
        );
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        assert_eq!(owner.authority_state(), State::Serving);
    });
}

/// `owner.poll` samples the authority deadline at the updated time.
fn advance(owner: &mut Serving<'_, '_, '_>, world: &World, by: u64) {
    world.clock.set(world.now() + by);
    owner.poll(world.now());
}

#[test]
fn from_live_a_read_gap_past_the_window_or_a_failed_read_stops_admission_and_a_naming_read_resumes_it()
 {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let last = renewal.sent_at().expect("a naming read");
        assert_eq!(owner.authority_report().refusal, None);
        advance(&mut owner, &world, last + DELTA - 1 - world.serving());
        assert_eq!(owner.authority_report().refusal, None, "inside the window");
        advance(&mut owner, &world, 1);
        assert_eq!(
            owner.authority_report().refusal,
            expired(),
            "no read names the tenure for longer than the window"
        );
        assert_eq!(owner.authority_state(), State::Serving, "the state stays");
        world.timed.outage.set((world.now(), u64::MAX));
        for _ in 0..3 {
            advance(&mut owner, &world, PERIOD);
            assert_eq!(
                renewal.read(&mut owner, world.now()),
                Err(StoreError::Unavailable)
            );
            assert_eq!(owner.authority_report().refusal, expired());
        }
        world.timed.outage.set((0, 0));
        advance(&mut owner, &world, PERIOD);
        assert_eq!(renewal.read(&mut owner, world.now()), Ok(()));
        let sent_at = renewal.sent_at().expect("the naming read");
        assert_eq!(window_start(&owner), Some(sent_at));
        assert_eq!(owner.authority_report().refusal, None, "admission resumes");
        world.clock.set(world.now() + STEP);
        world.timed.outage.set((world.now(), u64::MAX));
        world.timed.latency.set(STEP);
        let before = world.serving();
        assert_eq!(
            renewal.read(&mut owner, world.now()),
            Err(StoreError::Unavailable)
        );
        assert_eq!(
            world.serving(),
            before + STEP,
            "premise: the failed read took time"
        );
        let failed = renewal.sent_at().expect("the failed read");
        assert!(
            failed > sent_at,
            "premise: the failed read takes its own sample"
        );
        assert_eq!(failed, before, "the send time is a fresh serving sample");
        assert_eq!(
            owner.serving_window(),
            (Some(sent_at), Some(failed), Some(failed)),
            "a failed read closes the window at its own sent_at"
        );
        assert_eq!(owner.authority_report().refusal, expired());
        assert_eq!(owner.authority_state(), State::Serving);
    });
}

#[derive(Debug, PartialEq)]
struct Judged {
    read: Result<(), StoreError>,
    state: State,
    cause: Option<Cause>,
    flip: bool,
    admitted: bool,
    after: State,
}

/// Each read uses a fresh client so the tenure's response to the shard record is independent of earlier client
/// watermarks. The reread tests whether withdrawal persists after the record names the tenure again.
fn judged(edit: impl FnOnce(&mut ShardRecord)) -> Judged {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let (_, original) = shard_now(&world.store);
        assert_eq!(
            owner.tenure().active(),
            original.active,
            "the tenure holds the active volume its bump committed"
        );
        let window = owner.serving_window();
        rewrite(&world.store, edit);
        advance(&mut owner, &world, STEP);
        let mut fresh = world.client();
        let read = Renewal::new(&mut fresh).read(&mut owner, world.now());
        let judged = (
            owner.authority_state(),
            owner.authority_withdrawal(),
            owner.authority_flip().is_some(),
            owner.authority_report().refusal.is_none(),
        );
        if judged.0 == State::Withdrawn {
            assert_eq!(
                (owner.serving_window().0, owner.serving_window().1),
                (None, None),
                "a withdrawal renews nothing from {window:?}"
            );
        }
        rewrite(&world.store, |record| *record = original);
        advance(&mut owner, &world, STEP);
        let mut again = world.client();
        let reread = Renewal::new(&mut again).read(&mut owner, world.now());
        assert_eq!(reread, Ok(()), "the naming record reads");
        Judged {
            read,
            state: judged.0,
            cause: judged.1,
            flip: judged.2,
            admitted: judged.3,
            after: owner.authority_state(),
        }
    })
}

fn withdrawn(cause: Cause) -> Judged {
    Judged {
        read: Ok(()),
        state: State::Withdrawn,
        cause: Some(cause),
        flip: false,
        admitted: false,
        after: State::Withdrawn,
    }
}

#[test]
fn a_read_steps_refresh_only_on_a_record_that_names_all_four_fields_and_withdraws_on_each_alone() {
    use crate::failover::records::Host;
    use crate::net::ownership::ShardGeneration;
    let generation = |by: i64| {
        move |record: &mut ShardRecord| {
            let next = record.generation.get().checked_add_signed(by).unwrap();
            record.generation = ShardGeneration::new(next).unwrap();
        }
    };
    let attempts = |by: i32| {
        move |record: &mut ShardRecord| {
            record.attempts = record.attempts.checked_add_signed(by).unwrap();
        }
    };
    let naming = Judged {
        read: Ok(()),
        state: State::Serving,
        cause: None,
        flip: false,
        admitted: true,
        after: State::Serving,
    };
    assert_eq!(
        judged(|_| {}),
        naming,
        "a record naming all four fields renews"
    );
    assert_eq!(
        judged(generation(1)),
        withdrawn(Cause::Flipped),
        "a later generation"
    );
    assert_eq!(
        judged(generation(-1)),
        withdrawn(Cause::Regression),
        "an earlier generation"
    );
    assert_eq!(
        judged(attempts(1)),
        withdrawn(Cause::Flipped),
        "a later attempt"
    );
    assert_eq!(
        judged(attempts(-1)),
        withdrawn(Cause::Regression),
        "an earlier attempt"
    );
    let mixed = |g: i64, a: i32| {
        move |record: &mut ShardRecord| {
            generation(g)(record);
            attempts(a)(record);
        }
    };
    assert_eq!(
        judged(mixed(1, -1)),
        withdrawn(Cause::Flipped),
        "a later generation at an earlier attempt is above the tenure"
    );
    assert_eq!(
        judged(mixed(-1, 1)),
        withdrawn(Cause::Regression),
        "an earlier generation at a later attempt is below the tenure"
    );
    assert_eq!(
        judged(|record| record.active = VolumeId::new("vol-0f").unwrap()),
        withdrawn(Cause::Flipped),
        "another active volume"
    );
    deposed_owner(Host::new(99).unwrap());
}

fn deposed_owner(other: crate::failover::records::Host) {
    assert_eq!(
        judged(|record| record.owner = other),
        withdrawn(Cause::Flipped),
        "an owner the record no longer names admits nothing"
    );
}

/// `Planted` resets `NAMES_ANY` and `AT_ANSWER` even when a test unwinds.
struct Planted;

impl Drop for Planted {
    fn drop(&mut self) {
        crate::storage::store::plant::NAMES_ANY.set(false);
        plant::AT_ANSWER.set(false);
    }
}

#[test]
#[should_panic(expected = "an owner the record no longer names admits nothing")]
fn control_a_comparison_that_names_every_record_keeps_a_deposed_owner_admitting() {
    let _planted = Planted;
    crate::storage::store::plant::NAMES_ANY.set(true);
    deposed_owner(crate::failover::records::Host::new(99).unwrap());
}

/// In `State::Recovering` a bare `Event::Refresh` records the serving sample in `withhold().refreshed_at()` and keeps
/// all three window bounds: before a naming read, while the window that read opened is open, and after it closed.
/// The open-window refresh samples after `sent_at` and the closed-window refresh samples after `closed_at`, so a bare
/// refresh that renewed would move a bound. When a `Naming` identifies a later tenure of the shard,
/// `owner.authority_renewal` rejects it and keeps the window.
#[test]
fn a_bare_refresh_on_a_record_basis_tenure_updates_the_withhold_alone_and_a_naming_read_opens_the_window()
 {
    use crate::failover::serving::{Event, Outcome, Reason, Rejection};
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        cross(&mut owner, &control, &gate, &world);
        let withheld = Outcome::Stayed(Reason::Availability);
        let none = owner.serving_window();
        assert_eq!(
            none,
            (None, None, None),
            "premise: no window at the crossing"
        );
        let at = world.serving();
        assert_eq!(
            owner.authority_event(Event::Refresh { at }, world.now()),
            withheld
        );
        assert_eq!(owner.withhold().refreshed_at(), Some(at));
        assert_eq!(
            owner.serving_window(),
            none,
            "a bare refresh opens no window"
        );
        advance(&mut owner, &world, STEP);
        assert_eq!(renewal.read(&mut owner, world.now()), Ok(()));
        let sent_at = renewal.sent_at().expect("the naming read");
        let open = owner.serving_window();
        assert_eq!(
            (open.0, open.1),
            (Some(sent_at), Some(sent_at + DELTA)),
            "the naming read opens the window"
        );
        advance(&mut owner, &world, STEP);
        let later = world.serving();
        assert!(
            later > sent_at,
            "premise: the clock moved past the naming read"
        );
        assert_eq!(
            owner.authority_event(Event::Refresh { at: later }, world.now()),
            withheld,
            "a bare refresh extends no open window"
        );
        assert_eq!(owner.withhold().refreshed_at(), Some(later));
        assert_eq!(owner.serving_window(), open, "the open bounds stay");
        advance(&mut owner, &world, sent_at + DELTA - world.serving());
        let closed = owner.serving_window();
        let closed_at = closed.2.or(closed.1).expect("premise: the window closed");
        assert!(closed_at <= world.serving(), "premise: the window closed");
        assert_eq!(owner.authority_state(), State::Recovering);
        advance(&mut owner, &world, STEP);
        let after = world.serving();
        assert!(after > closed_at, "premise: sent after the last close");
        assert_eq!(
            owner.authority_event(Event::Refresh { at: after }, world.now()),
            withheld,
        );
        assert_eq!(
            owner.serving_window(),
            closed,
            "a closed window stays closed"
        );
        assert!(!owner.record_window_open(world.now()), "no admission");
        let other = World::new();
        let mut writer = crate::storage::store_tests::client(&other.store);
        let read = writer.read::<ShardRecord>(key()).expect("the shard record");
        writer.bump(&read).expect("the first bump");
        let read = writer
            .read::<ShardRecord>(key())
            .expect("the bumped record");
        let session = Session::activate(writer.bump(&read).expect("the second bump"));
        let session = session.expect("a later session");
        let fetched =
            (other.client().read_sent::<ShardRecord>(key(), after)).expect("the later record");
        let naming = fetched.naming(&session).expect("names the later tenure");
        assert_eq!(
            owner.authority_renewal(naming, world.now()),
            Outcome::Rejected(Rejection::Unsupported {
                state: State::Recovering
            }),
            "a read of another tenure renews nothing"
        );
        assert_eq!(owner.serving_window(), closed);
    });
}
/// Returns the `Naming` of a read, sent at `at`, of a store of its own whose bump committed `record`. The `Naming`
/// names the shard, `(g, owner, E)` and active volume of `record`.
fn naming_of(record: ShardRecord, at: u64) -> crate::storage::store::Naming {
    let before = ShardRecord {
        attempts: record.attempts - 1,
        ..record
    };
    let store = crate::storage::store_tests::planted(&before);
    let mut writer = crate::storage::store_tests::client(&store);
    let key = Key::Shard(record.shard);
    let read = writer.read::<ShardRecord>(key).expect("the record");
    let session = Session::activate(writer.bump(&read).expect("the bump")).expect("a session");
    let mut reader = crate::storage::store_tests::client(&store);
    let fetched = reader.read_sent::<ShardRecord>(Key::Shard(record.shard), at);
    let naming = fetched.expect("the bumped record").naming(&session);
    naming.expect("the read names the session of its own store")
}

/// The receiving authority compares a `Naming` with its own tenure field by field. A `Naming` whose shard,
/// generation, owner, attempt or active volume differs alone from the tenure's is rejected and opens no window, and
/// the `Naming` that agrees in all five opens the window at its own send sample.
#[test]
fn the_receiving_authority_rejects_a_naming_that_differs_in_one_field_and_takes_the_matching_one() {
    use crate::failover::records::Host;
    use crate::failover::serving::{Outcome, Rejection};
    use crate::net::ownership::{Shard, ShardGeneration};
    let world = World::new();
    started!(world, owner, control, gate);
    inline(|| {
        cross(&mut owner, &control, &gate, &world);
        let (_, named) = shard_now(&world.store);
        let tenure = owner.tenure();
        assert_eq!(
            (named.shard, named.active),
            (tenure.shard(), tenure.active())
        );
        assert_eq!(
            crate::failover::retire::Target::of(&named),
            tenure.target(),
            "premise: the store's record names the owner's tenure"
        );
        advance(&mut owner, &world, STEP);
        let at = world.serving();
        let others = [
            (
                "shard",
                ShardRecord {
                    shard: Shard::new(named.shard.get() + 1).unwrap(),
                    ..named
                },
            ),
            (
                "generation",
                ShardRecord {
                    generation: ShardGeneration::new(named.generation.get() + 1).unwrap(),
                    ..named
                },
            ),
            (
                "owner",
                ShardRecord {
                    owner: Host::new(99).unwrap(),
                    ..named
                },
            ),
            (
                "attempt",
                ShardRecord {
                    attempts: named.attempts + 1,
                    ..named
                },
            ),
            (
                "active volume",
                ShardRecord {
                    active: VolumeId::new("vol-0f").unwrap(),
                    ..named
                },
            ),
        ];
        for (field, record) in others {
            assert_eq!(
                owner.authority_renewal(naming_of(record, at), world.now()),
                Outcome::Rejected(Rejection::Unsupported {
                    state: State::Recovering
                }),
                "a Naming of another {field}"
            );
            assert_eq!(
                owner.serving_window(),
                (None, None, None),
                "a Naming of another {field} opens no window"
            );
        }
        owner.authority_renewal(naming_of(named, at), world.now());
        assert_eq!(
            owner.serving_window(),
            (Some(at), Some(at + DELTA), None),
            "the Naming that agrees in all five fields opens the window at its send sample"
        );
    });
}

/// The renewal's step samples the serving clock, and a `Naming` renews only where its send sample lies at or below
/// that sample. A `Naming` sent one microsecond above it is rejected and opens no window, and the `Naming` sent at
/// the sample opens the window there.
#[test]
fn a_naming_sent_above_the_sample_its_renewal_steps_at_is_rejected_and_one_at_that_sample_renews() {
    use crate::failover::serving::{Outcome, Rejection};
    let world = World::new();
    started!(world, owner, control, gate);
    inline(|| {
        cross(&mut owner, &control, &gate, &world);
        let (_, named) = shard_now(&world.store);
        advance(&mut owner, &world, STEP);
        let at = world.serving();
        assert_eq!(
            owner.authority_renewal(naming_of(named, at + 1), world.now()),
            Outcome::Rejected(Rejection::Unsupported {
                state: State::Recovering
            }),
            "a send sample above the step's sample"
        );
        assert_eq!(owner.serving_window(), (None, None, None));
        owner.authority_renewal(naming_of(named, at), world.now());
        assert_eq!(
            owner.serving_window(),
            (Some(at), Some(at + DELTA), None),
            "the control: a send sample equal to the step's sample renews"
        );
    });
}

/// Crosses the boundary, rewrites the stored shard record through `edit` and runs one read of the renewal. Returns
/// the read's result, the send sample of the read, the serving window, the authority's state and withdrawal cause
/// after it, and the withhold's last refresh.
type ReadAfterCrossing = (
    Result<(), StoreError>,
    u64,
    (Option<u64>, Option<u64>, Option<u64>),
    (State, Option<Cause>),
    Option<u64>,
);

fn read_after_crossing(edit: impl FnOnce(&mut ShardRecord)) -> ReadAfterCrossing {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        cross(&mut owner, &control, &gate, &world);
        let (_, named) = shard_now(&world.store);
        rewrite(&world.store, edit);
        let (_, read) = shard_now(&world.store);
        assert_eq!(
            (
                read.shard,
                read.generation,
                read.owner,
                read.attempts,
                read.active
            ),
            (
                named.shard,
                named.generation,
                named.owner,
                named.attempts,
                named.active
            ),
            "premise: the rewritten record names the tenure's own fields"
        );
        advance(&mut owner, &world, STEP);
        let result = renewal.read(&mut owner, world.now());
        (
            result,
            renewal.sent_at().expect("a read was sent"),
            owner.serving_window(),
            (owner.authority_state(), owner.authority_withdrawal()),
            owner.withhold().refreshed_at(),
        )
    })
}

/// A naming read of the tenure's own shard, `(g, owner, E)` and active volume on a record of shared reach renews no
/// record-basis window: the window stays absent and the tenure stays `Recovering` with no withdrawal.
#[test]
fn a_naming_read_of_a_record_of_shared_reach_renews_no_record_basis_window() {
    use crate::failover::records::Reach;
    let (result, _, window, authority, refreshed) = read_after_crossing(|record| {
        *record = ShardRecord {
            reach: Reach::Shared,
            label: None,
            binding: None,
            ..*record
        };
    });
    assert_eq!(result, Ok(()), "the read itself answers");
    assert_eq!(window, (None, None, None), "no window opens");
    assert_eq!(refreshed, None, "the refusal steps no refresh");
    assert_eq!(
        authority,
        (State::Recovering, None),
        "the refusal withdraws nothing"
    );
    let (result, _, window, authority, refreshed) = read_after_crossing(|record| {
        *record = ShardRecord {
            reach: Reach::Shared,
            label: None,
            binding: None,
            standby: Some(crate::failover::records::Host::new(99).unwrap()),
            ..*record
        };
    });
    assert_eq!(
        (result, window, authority, refreshed),
        (Ok(()), (None, None, None), (State::Recovering, None), None),
        "a shared record that names a standby"
    );
}

/// The authority answers a `Naming` of a shared-reach record that names the tenure with the unsupported rejection
/// and steps no refresh: the withhold's inputs and the absent window stay as they were.
#[test]
fn the_authority_rejects_a_naming_of_shared_reach_and_steps_no_refresh() {
    use crate::failover::records::Reach;
    use crate::failover::serving::{Outcome, Rejection};
    let world = World::new();
    started!(world, owner, control, gate);
    inline(|| {
        cross(&mut owner, &control, &gate, &world);
        let (_, named) = shard_now(&world.store);
        advance(&mut owner, &world, STEP);
        let at = world.serving();
        let shared = ShardRecord {
            reach: Reach::Shared,
            label: None,
            binding: None,
            ..named
        };
        let before = owner.withhold();
        assert_eq!(
            owner.authority_renewal(naming_of(shared, at), world.now()),
            Outcome::Rejected(Rejection::Unsupported {
                state: State::Recovering
            })
        );
        assert_eq!(owner.withhold(), before, "the refusal refreshes nothing");
        assert_eq!(owner.serving_window(), (None, None, None));
    });
}

/// The control of the shared-reach case: the same read on the single-reach record opens the window at its own send
/// sample.
#[test]
fn a_naming_read_of_a_record_of_single_reach_opens_the_record_basis_window() {
    let (result, sent_at, window, authority, refreshed) = read_after_crossing(|_| {});
    assert_eq!(result, Ok(()));
    assert_eq!(window, (Some(sent_at), Some(sent_at + DELTA), None));
    assert_eq!(authority, (State::Recovering, None));
    assert_eq!(
        refreshed,
        Some(sent_at),
        "the renewal refreshes the withhold"
    );
    let attached =
        |record: &mut ShardRecord| record.reach = crate::failover::records::Reach::Attached;
    let (result, sent_at, window, authority, _) = read_after_crossing(attached);
    assert_eq!(result, Ok(()), "a record of attached reach");
    assert_eq!(window, (Some(sent_at), Some(sent_at + DELTA), None));
    assert_eq!(authority, (State::Recovering, None));
}

/// In `State::Serving`, a bare `Event::Refresh` preserves `window_start`, `window_end` and `expired_at` while the
/// window is open and after it closed. The open-window refresh samples after the naming read's `sent_at` and the
/// closed-window refresh samples after `closed_at`, so a bare refresh that renewed would move a bound.
#[test]
fn a_bare_refresh_in_serving_keeps_the_window_bounds_open_or_closed() {
    use crate::failover::serving::Event;
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        assert_eq!(owner.authority_state(), State::Serving);
        let sent_at = renewal.sent_at().expect("the naming read");
        let open = owner.serving_window();
        assert_eq!(
            (open.0, open.1),
            (Some(sent_at), Some(sent_at + DELTA)),
            "premise: the naming read's window"
        );
        advance(&mut owner, &world, STEP);
        let at = world.serving();
        assert!(
            at > sent_at,
            "premise: the clock moved past the naming read"
        );
        owner.authority_event(Event::Refresh { at }, world.now());
        assert_eq!(
            owner.serving_window(),
            open,
            "an open window keeps its bounds"
        );
        advance(&mut owner, &world, 2 * DELTA);
        assert_eq!(
            owner.authority_report().refusal,
            expired(),
            "premise: closed"
        );
        let closed = owner.serving_window();
        let closed_at = closed.2.or(closed.1).expect("premise: the close");
        advance(&mut owner, &world, STEP);
        let at = world.serving();
        assert!(at > closed_at, "premise: sent after the last close");
        owner.authority_event(Event::Refresh { at }, world.now());
        assert_eq!(
            owner.serving_window(),
            closed,
            "a closed window stays closed"
        );
        assert_eq!(owner.authority_report().refusal, expired());
        assert_eq!(owner.authority_state(), State::Serving);
    });
}

/// A clock fault observed by `record_window_open` keeps the window closed through the next good sample.
#[test]
fn a_clock_fault_seen_by_the_live_gate_closes_the_record_window() {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        assert!(
            owner.record_window_open(world.now()),
            "premise: an open window"
        );
        world.faults.set(1);
        assert!(!owner.record_window_open(world.now()), "the faulted sample");
        assert_eq!(world.faults.get(), 0, "premise: one faulted reading");
        assert!(
            !owner.record_window_open(world.now()),
            "a good sample after the fault finds the window closed"
        );
        assert_eq!(
            owner.authority_report().refusal,
            Some(AuthorityRefusal::Clock)
        );
    });
}

/// For the shard record the tenure's own bump committed, `Naming` requires an acknowledged read of that record sent
/// with a serving sample, and the `Naming` carries that sample.
#[test]
fn the_bump_s_own_committed_record_is_no_naming_read_and_a_read_of_it_is() {
    let world = World::new();
    let mut client = crate::storage::store_tests::client(&world.store);
    let read = client.read::<ShardRecord>(key()).expect("the shard record");
    let bumped = client.bump(&read).expect("the bump");
    let committed = bumped.committed().clone();
    let session = Session::activate(bumped).expect("a session");
    let unsampled = (world.client().read::<ShardRecord>(key())).expect("the bumped record");
    let fetched = (world.client().read_sent::<ShardRecord>(key(), 7)).expect("the bumped record");
    assert_eq!(fetched, committed, "one record at one version");
    assert_eq!(committed.naming(&session), None, "an own commit");
    assert_eq!(
        unsampled.naming(&session),
        None,
        "a read with no serving sample"
    );
    assert_eq!(
        fetched.naming(&session).map(|naming| naming.sent_at()),
        Some(7),
        "an acknowledged read"
    );
}

/// A retained naming read anchors the serving window to its original send sample `kept_at`: its second `Naming`,
/// used for renewal on a later turn, preserves the window `[kept_at, kept_at + DELTA)`.
#[test]
fn a_read_kept_from_an_earlier_turn_renews_at_its_own_send_sample_and_no_later() {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let last = renewal.sent_at().expect("the naming read");
        advance(&mut owner, &world, STEP);
        let kept_at = world.serving();
        assert!(
            kept_at > last,
            "premise: the kept read follows the last renewal"
        );
        let kept =
            (world.client().read_sent::<ShardRecord>(key(), kept_at)).expect("the kept read");
        let naming = kept.naming(owner.tenure()).expect("names the tenure");
        owner.authority_renewal(naming, world.now());
        let renewed = (Some(kept_at), Some(kept_at + DELTA));
        let (start, end, _) = owner.serving_window();
        assert_eq!(
            (start, end),
            renewed,
            "premise: the kept read renews at its sample"
        );
        advance(&mut owner, &world, 3 * STEP);
        assert!(world.serving() > kept_at, "premise: a later turn");
        let naming = kept.naming(owner.tenure()).expect("names the tenure");
        assert_eq!(
            naming.sent_at(),
            kept_at,
            "the naming carries the read's sample"
        );
        owner.authority_renewal(naming, world.now());
        let (start, end, _) = owner.serving_window();
        assert_eq!(
            (start, end),
            renewed,
            "a kept read renews no later than its send sample"
        );
        advance(&mut owner, &world, kept_at + DELTA - world.serving());
        assert_eq!(owner.authority_report().refusal, expired());
    });
}

fn slow_naming_answer() {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        advance(&mut owner, &world, STEP);
        world.timed.latency.set(DELTA + 1);
        assert_eq!(renewal.read(&mut owner, world.now()), Ok(()));
        let sent_at = renewal.sent_at().expect("the naming read");
        assert_eq!(
            world.serving(),
            sent_at + DELTA + 1,
            "premise: the answer outlived its window"
        );
        assert_eq!(
            owner.authority_report().refusal,
            expired(),
            "a confirmation older than the window admits nothing"
        );
        assert_eq!(
            window_start(&owner),
            Some(sent_at),
            "the late answer renews from its own send sample"
        );
        assert_eq!(owner.authority_state(), State::Serving);
    });
}

#[test]
fn a_naming_answer_that_outlives_its_window_renews_from_its_send_time_and_admits_nothing() {
    slow_naming_answer();
}

#[test]
#[should_panic(expected = "a confirmation older than the window admits nothing")]
fn control_a_renewal_from_the_answer_time_admits_a_confirmation_older_than_the_window() {
    let _planted = Planted;
    plant::AT_ANSWER.set(true);
    slow_naming_answer();
}

#[derive(Debug, PartialEq)]
struct Turned {
    rising: Rising,
    state: State,
    cause: Option<Cause>,
    window: (Option<u64>, Option<u64>, Option<u64>),
    failed: Option<u64>,
}

/// The naming read establishes an open serving window before the read under test.
fn turned<S: Store, L: crate::storage::store::WatermarkLog>(
    mut client: Client<S, L>,
) -> (Turned, u64, u64) {
    let world = World::new();
    started!(world, owner, control, gate);
    inline(|| {
        cross(&mut owner, &control, &gate, &world);
        let mut naming_client = world.client();
        let mut naming = Renewal::new(&mut naming_client);
        let rising = turn(&mut owner, &control, &gate, Some(&mut naming), &world);
        assert_eq!(rising, Rising::Initializing);
        let opened = naming.sent_at().expect("the naming read");
        assert_eq!(
            owner.serving_window(),
            (Some(opened), Some(opened + DELTA), None)
        );
        world.clock.set(world.now() + PERIOD);
        let mut renewal = Renewal::new(&mut client);
        let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
        let sent_at = renewal.sent_at().expect("the read under test");
        assert_eq!(owner.authority_flip(), None, "no read requests a flip");
        let turned = Turned {
            rising,
            state: owner.authority_state(),
            cause: owner.authority_withdrawal(),
            window: owner.serving_window(),
            failed: owner.withhold().failed_at(),
        };
        (turned, opened, sent_at)
    })
}

fn holding(record: &ShardRecord) -> Shared {
    crate::storage::store_tests::planted(record)
}

fn fault(name: &str) -> Rising {
    Rising::Short(Exit::Fault(name.to_owned()))
}

fn closed(rising: Rising, (opened, sent_at): (u64, u64), failed: bool) -> Turned {
    Turned {
        rising,
        state: State::Recovering,
        cause: None,
        window: (Some(opened), Some(sent_at), Some(sent_at)),
        failed: failed.then_some(sent_at),
    }
}

#[test]
fn each_read_error_at_the_bring_up_ends_as_its_ticket_states() {
    let (_, record) = shard_now(&World::new().store);
    let open = |store: Shared, log: MemLog| Client::open(store, log).expect("a client");
    let check = |client, rising: Rising, failed: bool, case: &str| {
        let (turned, opened, sent_at) = turned(client);
        assert!(
            sent_at > opened,
            "premise: the failing read follows the naming one"
        );
        assert_eq!(turned, closed(rising, (opened, sent_at), failed), "{case}");
    };
    let unavailable = holding(&record);
    unavailable.schedule(Arm::Unavailable);
    check(
        open(unavailable, MemLog::default()),
        Rising::Initializing,
        true,
        "an unavailable read keeps the state and the bring-up goes on",
    );
    check(
        open(Shared::new(), MemLog::default()),
        fault("Absent"),
        false,
        "absent",
    );
    let mut garbled = Shared::new();
    garbled.write(&key(), &Write::Create(vec![7; 9]));
    check(
        open(garbled, MemLog::default()),
        fault("Codec"),
        false,
        "codec",
    );
    let foreign = ShardRecord {
        namespace: Namespace::new(*b"another-store-01").unwrap(),
        ..record
    };
    check(
        open(holding(&foreign), MemLog::default()),
        fault("Namespace"),
        false,
        "namespace",
    );
    let mut withdrawn = open(holding(&foreign), MemLog::default());
    assert_eq!(
        withdrawn.read::<ShardRecord>(key()).err(),
        Some(StoreError::Namespace),
        "premise: a namespace error withdraws the client"
    );
    check(withdrawn, fault("Withdrawn"), false, "withdrawn");
    let failing = MemLog::default();
    let client = open(holding(&record), failing.clone());
    failing.fail.set(true);
    check(client, fault("Log"), false, "log");
    let marked = MemLog::default();
    let later = holding(&record);
    for _ in 0..2 {
        rewrite(&later, |_| {});
    }
    let read = open(later, marked.clone()).read::<ShardRecord>(key());
    assert!(
        read.is_ok(),
        "premise: the mark rises to the third version: {read:?}"
    );
    let (turned, _, _) = turned(open(holding(&record), marked));
    assert_eq!(
        turned,
        Turned {
            rising: fault("Regression"),
            state: State::Withdrawn,
            cause: Some(Cause::Regression),
            window: (None, None, None),
            failed: None,
        },
        "a client regression withdraws the machine first"
    );
}

#[test]
fn a_bring_up_read_that_names_a_later_tenure_withdraws_and_holds() {
    use crate::failover::records::Host;
    let (_, bumped) = shard_now(&World::new().store);
    let record = ShardRecord {
        attempts: bumped.attempts + 1,
        ..bumped
    };
    let held = Rising::Short(Exit::Held {
        recovery: crate::failover::retire::Target::of(&record),
    });
    let later = [
        ShardRecord {
            attempts: record.attempts + 1,
            ..record
        },
        ShardRecord {
            owner: Host::new(99).unwrap(),
            ..record
        },
    ];
    for superseding in later {
        let client = Client::open(holding(&superseding), MemLog::default()).expect("a client");
        let (turned, _, _) = turned(client);
        assert_eq!(
            turned,
            Turned {
                rising: held.clone(),
                state: State::Withdrawn,
                cause: Some(Cause::Flipped),
                window: (None, None, None),
                failed: None,
            },
            "{superseding:?}"
        );
    }
}

#[test]
fn a_record_basis_bring_up_with_no_store_handle_ends_short_of_live() {
    let world = World::new();
    started!(world, owner, control, gate);
    inline(|| {
        cross(&mut owner, &control, &gate, &world);
        assert_eq!(
            turn(&mut owner, &control, &gate, None, &world),
            fault("renewal: a record-basis tenure with no store handle")
        );
    });
}
#[test]
fn the_owner_poll_of_a_record_basis_tenure_answers_from_the_records_and_never_continue() {
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::records::VolumeRecord;
    use crate::storage::PolledReport;
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let holder = fresh_tests::holder();
        let (_, shard) = shard_now(&world.store);
        let mut reader = crate::storage::store_tests::client(&world.store);
        let record = reader
            .read::<VolumeRecord>(Key::Volume(volume()))
            .expect("the volume record");
        let listed = [holder.instance.as_str().to_owned()];
        let later = ShardRecord {
            attempts: shard.attempts + 1,
            ..shard
        };
        let retired = VolumeRecord {
            state: crate::failover::records::VolumeState::Retired,
            ..record.value().clone()
        };
        let none: [String; 0] = [];
        let mut ended = record.value().clone();
        ended.events[0].kind = crate::failover::records::EventKind::Ended;
        let cases: [PollCase<'_>; 6] = [
            (
                Some(&shard),
                record.value(),
                &listed,
                |verdict| *verdict == Verdict::Unobserved,
                "a naming record with no Report",
            ),
            (
                None,
                record.value(),
                &listed,
                |verdict| *verdict == Verdict::Unobserved,
                "an unread shard record",
            ),
            (
                Some(&later),
                record.value(),
                &listed,
                |verdict| *verdict == Verdict::Deposed,
                "a later tenure's record",
            ),
            (
                Some(&shard),
                record.value(),
                &none,
                |verdict| *verdict == Verdict::Unobserved,
                "a listing without the own attachment",
            ),
            (
                Some(&shard),
                &retired,
                &listed,
                |verdict| matches!(verdict, Verdict::Retire(_)),
                "a retired volume record",
            ),
            (
                Some(&shard),
                &ended,
                &listed,
                |verdict| *verdict == Verdict::Withdraw,
                "an ended own attach entry",
            ),
        ];
        for (shard, volume, listed, expected, case) in cases {
            let polled = owner.poll_report();
            assert!(
                polled.is_err(),
                "a record-basis tenure holds no Report: {case}"
            );
            let report = polled.as_ref().map(PolledReport::report);
            let report = report.as_ref().map_err(|refusal| **refusal);
            let reads = Reads {
                shard,
                volume: Some(volume),
                listed: Some(listed),
                peers: &[],
                led: None,
            };
            let sent_at = owner.serving_sample();
            let verdict = owner.owner_poll(&holder, report, &reads, sent_at, world.now());
            assert_ne!(verdict, Verdict::Continue, "{case}");
            assert!(expected(&verdict), "{case}: {verdict:?}");
        }
    });
}

#[test]
fn a_read_on_a_report_basis_volume_sends_nothing_and_keeps_its_window() {
    use crate::storage::gate_fixture::{arena, attach_reserving, ticks};
    let arena = arena();
    let storage = crate::storage::owner_fixture::storage(8);
    let (mut attached, control, _registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    ticks(&mut attached, &control, 64);
    assert_eq!(
        attached.window_basis(),
        Some(crate::storage::Basis::Report),
        "premise"
    );
    let before = attached.serving_window();
    assert!(
        before.0.is_some() && before.1.is_some(),
        "premise: an open Report-basis window {before:?}"
    );
    assert!(matches!(
        attached.authority_state(),
        State::Recovering | State::Serving
    ));
    let store = Shared::new();
    let mut client = Client::open(store.clone(), MemLog::default()).expect("a client");
    let mut renewal = Renewal::new(&mut client);
    assert_eq!(renewal.read(&mut attached, 0), Ok(()));
    assert!(
        !renewal.due(&mut attached, 0),
        "a Report-basis volume reads nothing"
    );
    assert_eq!(attached.serving_window(), before, "both bounds stay");
    assert_eq!(store.0.borrow().requests(&key()), 0, "no store request");
    assert_eq!(renewal.sent_at(), None);
}

/// Holding the second RESET lets the serving window expire before the load completes.
fn held_final_reset(degrade: impl Fn(&World), heal: impl Fn(&World), closes: bool) {
    use crate::storage::Operation;
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        let mut writes = Vec::new();
        for _ in 0..4_000 {
            let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
            assert_eq!(rising, Rising::Initializing, "premise: the format runs");
            for command in control.held() {
                if command.operation == Operation::Write && !writes.contains(&command.token) {
                    writes.push(command.token);
                }
            }
            if writes.len() == 2 {
                break;
            }
        }
        let last = *writes
            .get(1)
            .expect("premise: the second RESET was submitted");
        control.hold(last);
        degrade(&world);
        let closed_by = world.serving() + 2 * DELTA;
        while world.serving() < closed_by {
            let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
            assert_eq!(
                rising,
                Rising::Initializing,
                "the held RESET keeps the load open"
            );
        }
        let (_, end, _) = owner.serving_window();
        assert!(
            end.is_none_or(|end| end <= world.serving()),
            "premise: the window is closed, {end:?}"
        );
        control.release(last);
        for _ in 0..8 {
            let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
            assert_eq!(
                rising,
                Rising::Initializing,
                "a load that completes with the window closed stays short of Live"
            );
        }
        assert_eq!(
            owner.readiness(),
            Readiness::Loaded,
            "premise: the load completed"
        );
        if closes {
            let close = crate::failover::serving::Event::Close;
            owner.authority_event(close, world.now());
            let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
            let recovery = owner.tenure().target();
            assert_eq!(rising, Rising::Short(Exit::Held { recovery }));
            return;
        }
        heal(&world);
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let sent_at = renewal.sent_at().expect("the naming read");
        assert_eq!(
            window_start(&owner),
            Some(sent_at),
            "Live follows a naming read that opened the window at its own sent_at"
        );
    });
}

#[test]
fn a_load_that_completes_after_an_unavailable_read_stays_short_of_live_until_a_naming_read() {
    held_final_reset(
        |world| world.timed.outage.set((world.now(), u64::MAX)),
        |world| world.timed.outage.set((0, 0)),
        false,
    );
}

#[test]
fn a_loaded_record_basis_bring_up_whose_authority_closed_ends_short_of_live() {
    held_final_reset(
        |world| world.timed.outage.set((world.now(), u64::MAX)),
        |_| {},
        true,
    );
}

/// Crosses the boundary, steps `end` into the authority while the bootstrap is loading and runs one more turn with
/// a working store handle. With `probing`, the turns before `end` run until the bootstrap's first probe is
/// outstanding, and the device holds that probe across `end`. Returns the turn's result, the tenure's target and the
/// commands the owner retains and the readiness it reads after the turn.
fn ended_while_loading(
    end: crate::failover::serving::Event,
    probing: bool,
) -> (Rising, crate::failover::retire::Target, u32, Readiness) {
    use crate::storage::Operation;
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        cross(&mut owner, &control, &gate, &world);
        if probing {
            let probe = (0..64).find_map(|_| {
                let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
                assert_eq!(rising, Rising::Initializing);
                let held = control.held();
                (held
                    .iter()
                    .find(|command| command.operation == Operation::Read))
                .map(|read| read.token)
            });
            control.hold(probe.expect("premise: the bootstrap submitted a probe"));
        }
        assert!(owner.readiness().initializing(), "premise: loading");
        owner.authority_event(end, world.now());
        let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
        (
            rising,
            owner.tenure().target(),
            owner.report().retained.commands,
            owner.readiness(),
        )
    })
}

/// A record-basis authority that closes while the bootstrap is loading admits no further load command, so the next
/// turn ends the bring-up held at the tenure. The owner keeps a probe that is outstanding at that turn.
#[test]
fn a_record_basis_authority_that_ends_while_loading_ends_the_bring_up_at_the_next_turn() {
    use crate::failover::serving::Event;
    let (rising, target, commands, readiness) = ended_while_loading(Event::Close, false);
    assert_eq!(rising, Rising::Short(Exit::Held { recovery: target }));
    assert_eq!(
        readiness,
        Readiness::Withheld,
        "the volume holds the load of the closed authority on that turn"
    );
    assert_eq!(commands, 0, "premise: no naming read opened the window");
    let (rising, target, commands, readiness) = ended_while_loading(Event::Close, true);
    assert_eq!(rising, Rising::Short(Exit::Held { recovery: target }));
    assert_eq!(readiness, Readiness::Loading, "premise: the load is open");
    assert_eq!(commands, 1, "the owner keeps the outstanding probe");
}

#[test]
fn a_load_that_completes_after_its_last_naming_read_aged_past_the_window_stays_short_of_live() {
    held_final_reset(
        |world| world.timed.latency.set(DELTA + 1),
        |world| world.timed.latency.set(0),
        false,
    );
}

/// The Live view withdraws a record-basis tenure when the holder and the bump name different volumes, on a record
/// that names the bump's volume.
#[test]
fn the_live_view_withdraws_a_tenure_whose_holder_names_another_volume_than_its_bump() {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let other = VolumeId::new("vol-0f").unwrap();
        let read = (world.client().read::<ShardRecord>(key())).expect("the naming record");
        assert_eq!(read.value().active, owner.tenure().active(), "premise");
        advance(&mut owner, &world, STEP);
        let active = owner.tenure().active();
        owner.observe_shard_view(active, Some(&read), None, None, None, world.now());
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Serving, None),
            "the positive twin: a holder of the bump's volume keeps the tenure"
        );
        owner.observe_shard_view(other, Some(&read), None, None, None, world.now());
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Withdrawn, Some(Cause::HolderVolume)),
            "a read that names the tenure shows no successor"
        );
        assert!(!owner.has_successor());
        assert_eq!(
            owner.authority_flip(),
            None,
            "the mismatch requests no flip"
        );
        assert!(
            !owner.record_window_open(world.now()),
            "the withdrawn tenure admits nothing"
        );
        assert_eq!(
            super::ended(&owner),
            Some(Exit::Fault(crate::host::duties::MISBOUND.to_owned())),
            "the serving loop's exit rule ends the tenure as a fault"
        );
    });
}

#[test]
fn a_holder_volume_entry_carries_the_label_beside_absent_reservation_report_fields() {
    use crate::failover::report::{Hold, Observed, Refusal, VolumeEntry, Withdrawal};
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let other = VolumeId::new("vol-0f").unwrap();
        let read = (world.client().read::<ShardRecord>(key())).expect("the naming record");
        advance(&mut owner, &world, STEP);
        owner.observe_shard_view(other, Some(&read), None, None, None, world.now());
        assert_eq!(
            owner.authority_withdrawal(),
            Some(Cause::HolderVolume),
            "premise"
        );
        let entry = owner
            .report_entry(world.now(), &Observed::UNAVAILABLE)
            .expect("an entry over the recorded view");
        assert_eq!(
            (entry.withdrawal, entry.serving, entry.flip),
            (
                Some(Withdrawal::HolderVolume),
                Some(State::Withdrawn),
                false
            )
        );
        assert_eq!(
            (
                entry.report_age_us,
                entry.own_records,
                entry.registrants,
                entry.hold,
                entry.refusal,
            ),
            (
                None,
                None,
                None,
                Some(Hold::Clear),
                Some(Refusal::Admission)
            ),
            "the record basis evaluates no reservation Report"
        );
        assert_eq!(
            entry.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
            Ok(entry)
        );
    });
}

#[test]
fn a_holder_of_another_volume_with_no_read_answered_withdraws_with_a_cause_that_names_no_successor()
{
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let other = VolumeId::new("vol-0f").unwrap();
        advance(&mut owner, &world, STEP);
        owner.observe_shard_view(other, None, None, None, None, world.now());
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Withdrawn, Some(Cause::HolderVolume)),
        );
        assert!(!owner.has_successor(), "no read showed a successor");
        assert_eq!(owner.authority_flip(), None, "no read, no flip request");
    });
}

/// A holder of another volume observed on a tenure that an earlier cause withdrew with no flip request keeps that
/// cause and requests no flip.
#[test]
fn a_mismatched_holder_raises_no_flip_request_on_a_tenure_withdrawn_with_no_flip() {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        use crate::failover::serving::Event;
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let other = VolumeId::new("vol-0f").unwrap();
        advance(&mut owner, &world, STEP);
        owner.authority_event(Event::Withdraw(Cause::Unheld), world.now());
        assert_eq!(owner.authority_flip(), None, "premise: a no-flip cause");
        owner.observe_shard_view(other, None, None, None, None, world.now());
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Withdrawn, Some(Cause::Unheld)),
            "the earlier withdrawal keeps its cause"
        );
        assert_eq!(
            owner.authority_flip(),
            None,
            "the mismatch raises no flip request on a withdrawn tenure"
        );
        owner.authority_event(Event::Withdraw(Cause::Attachment), world.now());
        assert_eq!(
            owner.authority_flip(),
            Some(owner.tenure().target()),
            "control: a retirement trigger on the same machine requests the flip"
        );
    });
}

#[test]
fn a_future_expiry_before_the_record_fence_crosses_closes_at_the_authority_s_sample() {
    use crate::failover::serving::Event;
    let world = World::new();
    started!(world, owner, _control, _gate);
    inline(|| {
        assert_eq!(
            owner.authority_state(),
            State::PreBoundary,
            "premise: before the crossing"
        );
        owner.authority_event(Event::Expire { now: u64::MAX }, world.now());
        let (_, _, expired) = owner.serving_window();
        assert_eq!(
            expired,
            Some(world.serving()),
            "the close is recorded at the authority's sample"
        );
    });
}

/// `Stepped` captures the owner's state before and after an event whose sample exceeds the authority's.
struct Stepped {
    /// Whether the record window admits after the event.
    open: bool,
    refreshed_at: Option<u64>,
    failed_at: Option<u64>,
    /// The event's own sample.
    ahead: u64,
    /// The serving window as `(start, end, expired)`.
    before: (Option<u64>, Option<u64>, Option<u64>),
    after: (Option<u64>, Option<u64>, Option<u64>),
    /// The authority's serving sample after the event.
    sample: u64,
    /// The naming read's send sample.
    named_at: u64,
    outcome: crate::failover::serving::Outcome,
}

fn stepped_ahead(event: impl FnOnce(u64) -> crate::failover::serving::Event) -> Stepped {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        assert!(
            owner.record_window_open(world.now()),
            "premise: an open window"
        );
        let named_at = renewal.sent_at().expect("the naming read");
        world.clock.set(world.now() + 7);
        let before = owner.serving_window();
        let ahead = world.now() + (1 << 40);
        let outcome = owner.authority_event(event(ahead), world.now());
        let open = owner.record_window_open(world.now());
        let after = owner.serving_window();
        let withhold = owner.withhold();
        Stepped {
            open,
            refreshed_at: withhold.refreshed_at(),
            failed_at: withhold.failed_at(),
            ahead,
            before,
            after,
            sample: world.serving(),
            named_at,
            outcome,
        }
    })
}

#[test]
fn a_failed_read_sampled_past_the_authority_s_own_closes_the_window_at_that_sample() {
    use crate::failover::serving::Event;
    let Stepped {
        open,
        failed_at,
        ahead,
        before: (start, _, _),
        after,
        sample,
        outcome,
        ..
    } = stepped_ahead(|sent_at| Event::ReadFailed { sent_at });
    assert!(!open, "the failed read closes the window now");
    assert_eq!(
        outcome,
        crate::failover::serving::Outcome::Stayed(crate::failover::serving::Reason::WindowClosed),
        "the dispatch answers with the window's close, which the failed read's step and the expiry behind it \
         both give past the window's start"
    );
    assert_eq!(
        failed_at,
        Some(sample),
        "the withhold records the failure at the authority's sample, {ahead} being the read's own"
    );
    assert_eq!(
        after,
        (start, Some(sample), Some(sample)),
        "the window closes at the authority's sample"
    );
}

#[test]
fn an_expiry_sampled_past_the_authority_s_own_closes_the_window_at_that_sample() {
    use crate::failover::serving::Event;
    let Stepped {
        open,
        before: (start, _, _),
        after,
        sample,
        outcome,
        ..
    } = stepped_ahead(|now| Event::Expire { now });
    assert!(!open, "the expiry closes the window now");
    assert_eq!(
        outcome,
        crate::failover::serving::Outcome::Stayed(crate::failover::serving::Reason::WindowClosed),
        "the expiry at the authority's sample closes the window"
    );
    assert_eq!(
        after,
        (start, Some(sample), Some(sample)),
        "the window closes at the authority's sample"
    );
}

#[test]
fn a_bare_refresh_sampled_past_the_authority_s_own_refreshes_the_withhold_at_that_sample() {
    use crate::failover::serving::Event;
    let Stepped {
        open,
        refreshed_at,
        ahead,
        before,
        after,
        sample,
        named_at,
        ..
    } = stepped_ahead(|at| Event::Refresh { at });
    assert!(
        sample < ahead,
        "premise: the refresh's own sample {ahead} stands past the authority's {sample}"
    );
    assert_eq!(
        refreshed_at,
        Some(sample),
        "the withhold refreshes at the authority's sample, {ahead} being the refresh's own"
    );
    assert_eq!(after, before, "a bare refresh moves no window bound");
    assert_eq!(
        after,
        (Some(named_at), Some(named_at + DELTA), None),
        "a bare refresh leaves the window as the naming read set it"
    );
    assert!(open, "the window the naming read opened still admits");
}

/// A pre-crossing observation latches volume B. The first observation after the crossing, a holder of the bump's
/// volume and a record naming B, withdraws the tenure with `Cause::Flipped`.
#[test]
fn a_first_live_view_of_a_record_naming_the_latched_volume_withdraws_the_tenure() {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        let other = VolumeId::new("vol-0f").unwrap();
        owner.observe_shard_view(other, None, None, None, None, world.now());
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        assert!(
            owner.record_window_open(world.now()),
            "premise: an open window"
        );
        rewrite(&world.store, |record| record.active = other);
        let read = (world.client().read::<ShardRecord>(key())).expect("the rewritten record");
        let active = owner.tenure().active();
        owner.observe_shard_view(active, Some(&read), None, None, None, world.now());
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Withdrawn, Some(Cause::Flipped)),
        );
        assert_eq!(
            owner.authority_flip(),
            None,
            "a record of another volume requests no flip"
        );
        assert!(
            !owner.record_window_open(world.now()),
            "the withdrawal closes admission"
        );
    });
}

/// A pre-crossing observation latches a volume different from the bump's. A holder and a record that both name the
/// bump's volume keep the tenure serving inside its window, and a later record naming the latched volume withdraws it.
#[test]
fn a_volume_latched_before_the_crossing_gives_way_to_the_bump_s_volume_at_the_live_view() {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        let other = VolumeId::new("vol-0f").unwrap();
        assert_eq!(owner.window_basis(), None, "premise: before the crossing");
        owner.observe_shard_view(other, None, None, None, None, world.now());
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let active = owner.tenure().active();
        assert_ne!(active, other, "premise: the bump committed another volume");
        let read = (world.client().read::<ShardRecord>(key())).expect("the naming record");
        assert_eq!(
            read.value().active,
            active,
            "premise: the record names the bump's volume"
        );
        advance(&mut owner, &world, STEP);
        owner.observe_shard_view(active, Some(&read), None, None, None, world.now());
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Serving, None),
            "a holder and a record of the bump's volume keep the tenure"
        );
        assert!(owner.record_window_open(world.now()), "inside its window");
        assert_eq!(owner.authority_report().refusal, None);
        rewrite(&world.store, |record| record.active = other);
        let read = (world.client().read::<ShardRecord>(key())).expect("the rewritten record");
        advance(&mut owner, &world, STEP);
        owner.observe_shard_view(active, Some(&read), None, None, None, world.now());
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Withdrawn, Some(Cause::Flipped)),
        );
    });
}

pub(crate) fn no_instance(
    _: crate::failover::records::Host,
) -> Option<crate::failover::attachments::InstanceId> {
    None
}

type DutyTurn = (
    Option<Exit>,
    Vec<(u64, bool)>,
    Option<Cause>,
    Option<crate::host::Status>,
    VolumeId,
);

/// With `latched`, an observation before the crossing binds the owner's view to that volume and the turn runs with
/// no view adopted since. Without it, the owner's view observes the naming record of the bump's volume before the
/// turn.
fn first_duty_turn(holder: fn(VolumeId) -> VolumeId, latched: Option<VolumeId>) -> DutyTurn {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        if let Some(other) = latched {
            assert_eq!(owner.window_basis(), None, "premise: before the crossing");
            owner.observe_shard_view(other, None, None, None, None, world.now());
        }
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let active = owner.tenure().active();
        if latched.is_none() {
            let read = (world.client().read::<ShardRecord>(key())).expect("the naming record");
            owner.observe_shard_view(active, Some(&read), None, None, None, world.now());
        }
        let volume = holder(active);
        rewrite(&world.store, |record| record.active = volume);
        let records = crate::host::duties::Records {
            holder: crate::failover::poll::Holder {
                volume,
                ..fresh_tests::holder()
            },
            instance: &no_instance,
        };
        let link: &'static crate::host::Link = Box::leak(Box::default());
        let lane = crate::host::Lane::inline(world.client(), owner.storage());
        let mut duties = crate::host::Duties::new(
            (&gate, crate::failover::reconcile::StandbyGate::qualified()),
            lane,
            records,
            None,
            crate::host::lane::tests::bounds(),
            crate::host::duties::tests::periods(),
        )
        .linked(crate::host::duties::Linked {
            link,
            run: crate::host::link::tests::run(42),
            status_us: crate::host::duties::tests::TEST_VIEW_US,
            recovery: None,
            ended: None,
        });
        let before = world.timed.reads.borrow().len();
        let exit = duties.turn(&mut owner, world.now());
        let reads = world.timed.reads.borrow()[before..].to_vec();
        (
            exit,
            reads,
            owner.authority_withdrawal(),
            link.status.take(),
            active,
        )
    })
}

#[test]
fn duties_whose_holder_names_another_volume_than_the_bump_end_at_the_first_turn_with_no_job() {
    use crate::failover::report::Phase;
    let other = || VolumeId::new("vol-0f").unwrap();
    let (exit, reads, withdrawn, status, _) =
        first_duty_turn(|_| VolumeId::new("vol-0f").unwrap(), None);
    assert_eq!(
        exit,
        Some(Exit::Fault(
            "duties: the holder names another volume than the bump committed".to_owned()
        ))
    );
    assert_eq!(reads, Vec::new(), "no duty job reached the store");
    assert_eq!(
        withdrawn, None,
        "the refusal precedes the view's withdrawal"
    );
    let status = status.expect("the ending turn publishes");
    assert_eq!(
        status,
        crate::host::Status::idle(
            crate::storage::store_tests::shard(),
            other(),
            crate::host::link::tests::run(42),
            Phase::Serving,
        ),
        "the idle form under the holder's header"
    );
    let (exit, reads, withdrawn, status, active) = first_duty_turn(|active| active, None);
    assert_eq!((exit, withdrawn), (None, None), "the twin keeps serving");
    assert_eq!(
        reads.len(),
        2,
        "the twin's view reads both records: {reads:?}"
    );
    let status = status.expect("the twin's first status");
    assert_eq!(status.volume, active);
    assert_eq!(
        status.entry.map(|entry| entry.volume),
        Some(active),
        "premise: the owner's entry names the bump's volume"
    );
}

/// A view that an observation before the crossing bound to volume B is anchored to the bump's volume A when the
/// owner observes the record-basis crossing. The first duties turn under a holder of A, with no view adopted since
/// the crossing, publishes its owner entry for A under the header of A.
#[test]
fn the_first_status_of_a_correct_holder_names_the_bump_s_volume_over_a_volume_latched_before_the_crossing()
 {
    let other = VolumeId::new("vol-0f").unwrap();
    let (exit, _, withdrawn, status, active) = first_duty_turn(|active| active, Some(other));
    assert_ne!(active, other, "premise: the bump committed another volume");
    assert_eq!((exit, withdrawn), (None, None), "the tenure keeps serving");
    let status = status.expect("the first status");
    assert_eq!(
        status.volume, active,
        "the header names the holder's volume"
    );
    assert_eq!(
        status.entry.map(|entry| entry.volume),
        Some(active),
        "the entry names the volume of its header"
    );
}

/// Before the crossing the owner's view judges volume B current from a shard record and a volume record that both
/// name B. The bump committed volume A, and the bring-up's naming reads open the record window. An ownership claim
/// built before the first Live view asserts neither `SERVING` nor `LIVE`. A view that no observation bound stays
/// unbound through the crossing and publishes no owner entry.
#[test]
fn a_claim_built_before_the_first_live_view_asserts_no_bit_for_a_volume_latched_before_the_crossing()
 {
    use crate::failover::records::VolumeRecord;
    use crate::failover::report::Observed;
    use crate::net::ownership::Validity;
    let other = VolumeId::new("vol-0f").unwrap();
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        let (_, bumped) = shard_now(&world.store);
        assert_ne!(bumped.active, other, "premise: the bump committed A");
        let mut seed = crate::storage::store_tests::client(&world.store);
        let first = (seed.read::<ShardRecord>(key())).expect("the bumped record");
        let latched = VolumeRecord {
            volume: other,
            ..fresh_tests::volume_record()
        };
        let volume = (seed.create(Key::Volume(other), latched)).expect("the record of B");
        rewrite(&world.store, |record| record.active = other);
        let shard = (seed.read::<ShardRecord>(key())).expect("the record naming B");
        assert_eq!(owner.window_basis(), None, "premise: before the crossing");
        owner.observe_shard_view(other, Some(&shard), None, Some(&volume), None, world.now());
        assert_eq!(owner.authority_withdrawal(), None, "premise: no withdrawal");
        rewrite(&world.store, |record| record.active = bumped.active);
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        assert!(
            owner.record_window_open(world.now()),
            "premise: an open window"
        );
        assert_eq!(
            owner.authority_state(),
            State::Serving,
            "premise: a Serving turn"
        );
        let claim = owner.ownership_claim().expect("a serving token");
        assert_eq!(
            claim.0 & (Validity::SERVING | Validity::LIVE),
            0,
            "the judgment of the latched volume grants the tenure's claim no bit"
        );
        let entry = owner.report_entry(world.now(), &Observed::UNAVAILABLE);
        assert_eq!(
            entry.map(|entry| entry.volume),
            Some(bumped.active),
            "the view is anchored to the bump's volume"
        );
        assert!(first.version() < shard.version(), "premise: an older read");
        assert_eq!(Some(first.value()), Some(&bumped), "premise: it names A");
        owner.observe_shard_view(bumped.active, Some(&first), None, None, None, world.now());
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Withdrawn, Some(Cause::Regression)),
            "the version of the record accepted before the crossing still bounds a later read"
        );
    });
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let entry = owner.report_entry(world.now(), &Observed::UNAVAILABLE);
        assert_eq!(entry.map(|entry| entry.volume), None);
    });
}

#[test]
fn the_live_view_withdraws_on_a_record_naming_the_holders_volume_when_the_bump_committed_another() {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let other = VolumeId::new("vol-0f").unwrap();
        assert_ne!(
            owner.tenure().active(),
            other,
            "premise: the bump committed another volume"
        );
        rewrite(&world.store, |record| record.active = other);
        let read = world
            .client()
            .read::<ShardRecord>(key())
            .expect("the rewritten record");
        advance(&mut owner, &world, STEP);
        let (start, end, _) = owner.serving_window();
        assert!(start.is_some() && end.is_some(), "premise: window bounds");
        assert!(
            owner.record_window_open(world.now()),
            "premise: an open window"
        );
        owner.observe_shard_view(other, Some(&read), None, None, None, world.now());
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Withdrawn, Some(Cause::Flipped)),
            "a holder that names the record's volume renews nothing for a tenure bound to another"
        );
        assert_eq!(owner.authority_flip(), None);
        let (after_start, after_end, _) = owner.serving_window();
        assert_eq!(
            (after_start, after_end),
            (None, None),
            "the withdrawal leaves no window"
        );
        let original = owner.tenure().active();
        rewrite(&world.store, |record| record.active = original);
        advance(&mut owner, &world, STEP);
        let mut later = world.client();
        assert_eq!(
            Renewal::new(&mut later).read(&mut owner, world.now()),
            Ok(())
        );
        assert_eq!(owner.authority_state(), State::Withdrawn);
        assert_ne!(
            owner.authority_report().refusal,
            None,
            "admission stays denied after a later naming read"
        );
    });
}

const VIEW: u64 = 200;

type ViewDuties<'l> = crate::host::Duties<'l, Timed, MemLog, TestPlatform>;

fn serve_turn(
    owner: &mut Serving<'_, '_, '_>,
    duties: &mut ViewDuties<'_>,
    control: &SimControl,
    world: &World,
) -> Option<Exit> {
    world.clock.set(world.now() + STEP);
    control.tick(64);
    owner.poll(world.now());
    let duty = duties.turn(owner, world.now());
    super::ended(owner).or(duty)
}

fn next_view(
    owner: &mut Serving<'_, '_, '_>,
    duties: &mut ViewDuties<'_>,
    control: &SimControl,
    world: &World,
) -> (u64, Option<Exit>) {
    let sent = world.timed.reads.borrow().len();
    for _ in 0..=2 * VIEW / STEP {
        let exit = serve_turn(owner, duties, control, world);
        if world.timed.reads.borrow().len() > sent {
            assert_eq!(exit, None, "the turn that sends the view");
            let sent_at = world.serving();
            return (sent_at, serve_turn(owner, duties, control, world));
        }
        assert_eq!(exit, None, "a turn between two views");
    }
    panic!("no view within two view periods");
}

fn live_with_duties(
    run: impl FnOnce(&World, &mut Serving<'_, '_, '_>, &mut ViewDuties<'_>, &SimControl, u64),
) {
    let world = World::new();
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate);
    inline(|| {
        rise(&mut owner, &control, &gate, &mut renewal, &world);
        let risen = renewal.sent_at().expect("the bring-up's naming read");
        let bounds = Bounds::new(8, 1, DELTA, DEADLINE, PERIOD, 0).expect("bounds");
        let periods = crate::host::duties::Periods::new(&bounds, VIEW, 2 * VIEW, (20, 30));
        let records = crate::host::duties::Records {
            holder: crate::failover::poll::Holder {
                volume: owner.tenure().active(),
                ..fresh_tests::holder()
            },
            instance: &no_instance,
        };
        let lane = crate::host::Lane::inline(world.client(), owner.storage());
        let mut duties = crate::host::Duties::new(
            (&gate, crate::failover::reconcile::StandbyGate::qualified()),
            lane,
            records,
            None,
            crate::host::lane::tests::bounds(),
            periods.expect("a view period the window admits"),
        );
        run(&world, &mut owner, &mut duties, &control, risen);
    });
}

pub(crate) fn entries_across_an_expiry(
    mut each: impl FnMut(u64, crate::failover::report::VolumeEntry),
) {
    use crate::failover::report::{Observed, Refusal};
    live_with_duties(|world, owner, duties, control, _| {
        let mut publish = |owner: &Serving<'_, '_, '_>, refused: bool| {
            let entry = owner.report_entry(world.now(), &Observed::UNAVAILABLE);
            let entry = entry.expect("an entry over the recorded view");
            let (_, record) = shard_now(&world.store);
            let epoch = crate::net::ownership::ActivatedEpoch::new(2 * record.attempts)
                .filter(|epoch| epoch.is_activated());
            let tenure = (record.generation, epoch.expect("an activated attempt"));
            assert_eq!(
                (entry.volume, entry.shard, entry.tenure),
                (record.active, record.shard, Some(tenure)),
                "the producer's entry names its own record's volume, shard and tenure"
            );
            let raw = expired().filter(|_| refused);
            assert_eq!(owner.authority_report().refusal, raw);
            let refusal = raw.map(Refusal::from);
            assert_eq!(
                (entry.serving, entry.refusal),
                (Some(State::Serving), refusal)
            );
            each(world.now(), entry);
        };
        let (sent_at, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        publish(owner, false);
        advance(owner, world, sent_at + DELTA - world.serving());
        publish(owner, true);
        advance(owner, world, DELTA);
        publish(owner, true);
        let (_, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        publish(owner, false);
    });
}

/// In `State::Serving` after `Readiness::Live`, each view whose shard read names the tenure renews the record window
/// to `[sent_at, sent_at + DELTA)`, where `sent_at` is the view's send sample, so `authority_report().refusal`
/// stays `None` for three windows after the bring-up's last read. A view whose reads return no value closes the
/// window at the view's send sample and the owner remains in `State::Serving`. The first answered view reopens
/// the window at its send sample.
#[test]
fn from_live_the_view_reads_renew_the_record_window_and_a_failed_view_closes_it_at_its_send_sample()
{
    live_with_duties(|world, owner, duties, control, risen| {
        world.timed.reads.borrow_mut().clear();
        let mut views = Vec::new();
        while world.serving() < risen + 3 * DELTA {
            let sent = world.timed.reads.borrow().len();
            assert_eq!(serve_turn(owner, duties, control, world), None);
            assert_eq!(
                owner.authority_report().refusal,
                None,
                "the view's naming reads keep the tenure admitting at {}",
                world.serving()
            );
            if world.timed.reads.borrow().len() > sent {
                views.push(world.serving());
            }
        }
        assert_eq!(owner.authority_state(), State::Serving);
        let reads = world.timed.reads.borrow().clone();
        assert_eq!(reads.len(), 2 * views.len(), "two reads a view: {reads:?}");
        assert!(reads.iter().all(|(_, answered)| *answered), "{reads:?}");
        for pair in views.windows(2) {
            assert!(
                (VIEW..=VIEW + STEP).contains(&(pair[1] - pair[0])),
                "one view a view period: {views:?}"
            );
        }
        let (sent_at, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        assert!(sent_at > risen + 3 * DELTA, "premise: past three windows");
        assert_eq!(
            owner.serving_window(),
            (Some(sent_at), Some(sent_at + DELTA), None),
            "a naming view read renews from its own send sample"
        );
        world.timed.outage.set((world.now(), u64::MAX));
        let (failed, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None, "a failed view keeps the tenure");
        assert!(failed < sent_at + DELTA, "premise: sent inside the window");
        assert_eq!(
            owner.serving_window(),
            (Some(sent_at), Some(failed), Some(failed)),
            "a failed view read closes the window at its own send sample"
        );
        assert_eq!(owner.withhold().failed_at(), Some(failed));
        assert_eq!(owner.authority_report().refusal, expired());
        assert_eq!(owner.authority_state(), State::Serving, "the state stays");
        let mut last = failed;
        while world.serving() < failed + DELTA + VIEW {
            let (sent_at, exit) = next_view(owner, duties, control, world);
            assert_eq!(exit, None);
            assert_eq!(owner.authority_report().refusal, expired());
            last = sent_at;
        }
        world.timed.outage.set((0, 0));
        let (resumed, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        assert_eq!(
            owner.serving_window(),
            (Some(resumed), Some(resumed + DELTA), Some(last)),
            "the first answered view reopens the window at its own send sample"
        );
        assert_eq!(owner.authority_report().refusal, None, "admission resumes");
    });
}

/// When the lane holds the answer to an in-window view past the window's end, admission stops at that end and the
/// tenure stays `Serving`. The answer renews the window to `[sent_at, sent_at + DELTA)`, where `sent_at` is the held
/// view's send sample.
#[test]
fn from_live_a_view_in_flight_to_the_window_s_end_extends_nothing_and_its_answer_renews_from_its_send_sample()
 {
    live_with_duties(|world, owner, duties, control, _| {
        let (opened, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        let end = opened + DELTA;
        assert_eq!(
            owner.serving_window(),
            (Some(opened), Some(end), None),
            "premise: the answered view opened the window at its send sample"
        );
        duties.inline_lane().hold();
        let sent = world.timed.reads.borrow().len();
        let mut in_flight = None;
        while world.serving() < end + 2 * STEP {
            assert_eq!(
                serve_turn(owner, duties, control, world),
                None,
                "a turn with the view in flight keeps the tenure"
            );
            if in_flight.is_none() && world.timed.reads.borrow().len() > sent {
                in_flight = Some(world.serving());
            }
            let at = world.serving();
            let (start, bound, _) = owner.serving_window();
            assert_eq!(
                (start, bound),
                (Some(opened), Some(end)),
                "at {at}: the view in flight moves neither bound"
            );
            assert_eq!(
                owner.record_window_open(world.now()),
                at < end,
                "at {at}: admission stops at the window's end"
            );
            let refusal = if at < end { None } else { expired() };
            assert_eq!(owner.authority_report().refusal, refusal, "at {at}");
        }
        let in_flight = in_flight.expect("premise: the duties sent a view");
        assert!(
            opened < in_flight && in_flight < end,
            "premise: the view was sent inside the window"
        );
        assert_eq!(
            (
                world.timed.reads.borrow().len() - sent,
                duties.inline_lane().held()
            ),
            (2, 1),
            "the lane holds the one view, of two reads, the duties sent"
        );
        assert_eq!(owner.authority_state(), State::Serving);
        assert!(duties.inline_lane().release(), "the view's answer lands");
        assert_eq!(serve_turn(owner, duties, control, world), None);
        let answered = world.serving();
        assert!(
            end < answered && answered < in_flight + DELTA,
            "premise: the answer lands past the old window's end and inside the view's own window"
        );
        let (start, bound, _) = owner.serving_window();
        assert_eq!(
            (start, bound),
            (Some(in_flight), Some(in_flight + DELTA)),
            "the answer renews from the view's send sample"
        );
        assert!(owner.record_window_open(world.now()), "admission resumes");
        assert_eq!(owner.authority_report().refusal, None);
        advance(owner, world, in_flight + DELTA - world.serving());
        assert_eq!(
            owner.authority_report().refusal,
            expired(),
            "admission stops at the end the send sample sets"
        );
    });
}

/// A view read whose shard record names attempt `E + 1` of the tenure's own host withdraws the owner to
/// `State::Withdrawn` with `Cause::Flipped` and `authority_flip() == None`. `record_window_open` returns `false`
/// from that view on, and `ended` returns `Exit::Deposed`.
#[test]
fn from_live_a_view_read_of_a_later_tenure_withdraws_the_record_basis_tenure_and_ends_it_deposed() {
    live_with_duties(|world, owner, duties, control, _| {
        let (sent_at, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        assert_eq!(
            owner.serving_window(),
            (Some(sent_at), Some(sent_at + DELTA), None),
            "premise: the view renewed the window"
        );
        rewrite(&world.store, |record| record.attempts += 1);
        let (later, exit) = next_view(owner, duties, control, world);
        assert!(later < sent_at + DELTA, "premise: sent inside the window");
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Withdrawn, Some(Cause::Flipped)),
            "a later attempt of the own host is another tenure"
        );
        assert_eq!(owner.authority_flip(), None, "no flip request");
        assert!(owner.has_successor());
        assert!(
            !owner.record_window_open(world.now()),
            "the tenure admits nothing after the view that shows its successor"
        );
        assert_eq!(exit, Some(Exit::Deposed));
    });
}

/// `amend` injects test state through a direct `Write::Exact` against the version of the own volume's record.
fn amend(store: &Shared, edit: impl FnOnce(&mut crate::failover::records::VolumeRecord)) {
    use crate::failover::records::VolumeRecord;
    let key = Key::Volume(volume());
    let item = (store.0.borrow().current(&key).cloned()).expect("the volume record");
    let mut record = VolumeRecord::decode(&item.value).expect("a volume record");
    edit(&mut record);
    let write = Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    let outcome = store.clone().write(&key, &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
}

/// A view whose volume record shows the own attach entry ended gives the owner poll's `Withdraw` verdict. A
/// record-basis tenure has no Report for a later poll to judge, so the turn that takes the verdict withdraws the
/// tenure with no flip request and ends the incarnation `Rerun::Withdrawn`.
#[test]
fn from_live_a_withdraw_verdict_ends_the_record_basis_incarnation_on_its_turn_with_no_flip() {
    use crate::host::Rerun;
    live_with_duties(|world, owner, duties, control, _| {
        let (_, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None, "premise: the tenure serves");
        amend(&world.store, |record| {
            record.events[0].kind = crate::failover::records::EventKind::Ended;
        });
        let (_, exit) = next_view(owner, duties, control, world);
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Withdrawn, Some(Cause::Unheld)),
            "the verdict withdraws the tenure"
        );
        assert_eq!(owner.authority_flip(), None, "no flip request");
        assert_eq!(exit, Some(Exit::Rerun(Rerun::Withdrawn)));
    });
}

/// A view that ends the turn on a fatal error of its volume leg renews no window, though its shard leg names the
/// tenure. With the window open, its bounds stay those of the last naming view; with the window closed by a failed
/// view, it stays closed.
#[test]
fn from_live_a_view_that_ends_the_turn_renews_nothing_though_its_shard_leg_names_the_tenure() {
    use crate::host::Rerun;
    for expired in [false, true] {
        live_with_duties(|world, owner, duties, control, _| {
            let (_, exit) = next_view(owner, duties, control, world);
            assert_eq!(exit, None, "premise: the tenure serves");
            if expired {
                world.timed.outage.set((world.now(), u64::MAX));
                let (_, exit) = next_view(owner, duties, control, world);
                assert_eq!(exit, None);
                world.timed.outage.set((0, 0));
            }
            let before = owner.serving_window();
            assert_eq!(
                before.2.is_some(),
                expired,
                "premise: the window is closed only in the expired case"
            );
            let key = Key::Volume(volume());
            let held = (world.store.0.borrow().current(&key).cloned()).expect("the volume record");
            let garbled = Write::Exact {
                expect: held.version,
                value: vec![7; 9],
            };
            let outcome = world.store.clone().write(&key, &garbled);
            assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
            let (_, exit) = next_view(owner, duties, control, world);
            assert_eq!(
                exit,
                Some(Exit::Rerun(Rerun::Withdrawn)),
                "premise: the volume leg's error ends the turn, expired {expired}"
            );
            assert_eq!(
                owner.serving_window(),
                before,
                "the ended view renews nothing, expired {expired}"
            );
        });
    }
}

/// From `Live`, a view whose shard record names the tenure's own fields on a record of shared reach extends no open
/// window: both bounds stay those of the last single-reach view, the tenure stays `Serving` with no withdrawal, and
/// admission stops at that window's end.
#[test]
fn from_live_a_view_of_a_record_of_shared_reach_extends_no_open_record_basis_window() {
    use crate::failover::records::Reach;
    live_with_duties(|world, owner, duties, control, _| {
        let (sent_at, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        let open = (Some(sent_at), Some(sent_at + DELTA), None);
        assert_eq!(
            owner.serving_window(),
            open,
            "premise: a single-reach view renewed the window"
        );
        rewrite(&world.store, |record| {
            *record = ShardRecord {
                reach: Reach::Shared,
                label: None,
                binding: None,
                ..*record
            };
        });
        let (shared_at, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None, "the refusal ends no incarnation");
        assert!(
            sent_at < shared_at && shared_at < sent_at + DELTA,
            "premise: the shared-reach view is sent inside the window"
        );
        assert_eq!(
            owner.serving_window(),
            open,
            "a view of shared reach extends no bound"
        );
        assert_eq!(
            (owner.authority_state(), owner.authority_withdrawal()),
            (State::Serving, None),
            "the refusal withdraws nothing"
        );
        advance(owner, world, sent_at + DELTA - world.serving());
        assert_eq!(
            owner.authority_report().refusal,
            expired(),
            "admission stops at the end of the last single-reach window"
        );
    });
}

#[test]
fn from_live_a_record_basis_owner_claims_serving_and_live_with_no_certified_report() {
    use crate::net::ownership::Validity;
    live_with_duties(|world, owner, duties, control, _| {
        let (sent_at, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        assert_eq!(
            owner.serving_window(),
            (Some(sent_at), Some(sent_at + DELTA), None),
            "premise: the view's naming read holds the window open"
        );
        let authority = owner.authority_report();
        assert_eq!(
            (authority.state, authority.refusal),
            (State::Serving, None),
            "premise: the tenure serves and admits reads"
        );
        assert_eq!(
            owner.ownership_claim(),
            Some((Validity::SERVING | Validity::LIVE, 0)),
            "inside its window the owner asserts SERVING and LIVE, and no certified Report"
        );
        world.timed.outage.set((world.now(), u64::MAX));
        let (failed, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        assert!(failed < sent_at + DELTA, "premise: sent inside the window");
        assert_eq!(
            owner.serving_window(),
            (Some(sent_at), Some(failed), Some(failed)),
            "premise: the failed view closed the window"
        );
        assert_eq!(
            owner.ownership_claim(),
            Some((0, 0)),
            "outside its window the owner asserts no validity bit"
        );
    });
}

#[test]
fn a_clock_fault_at_the_claim_builder_publishes_no_bit_and_closes_the_record_window() {
    use crate::net::ownership::Validity;
    live_with_duties(|world, owner, duties, control, _| {
        let (_, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        let serving = Some((Validity::SERVING | Validity::LIVE, 0));
        let read = world.samples.get();
        assert_eq!(
            owner.ownership_claim(),
            serving,
            "premise: inside its window the owner asserts SERVING and LIVE"
        );
        assert_eq!(
            world.samples.get() - read,
            1,
            "on a healthy clock the claim reads the serving clock once"
        );
        world.faults.set(1);
        assert_eq!(
            owner.ownership_claim(),
            Some((0, 0)),
            "a claim built on a faulted reading asserts no validity bit"
        );
        assert_eq!(world.faults.get(), 0, "premise: one faulted reading");
        assert_eq!(
            owner.ownership_claim(),
            Some((0, 0)),
            "a good reading after the fault finds the window closed"
        );
        assert_eq!(
            owner.authority_report().refusal,
            Some(AuthorityRefusal::Clock)
        );
        let (resumed, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        assert_eq!(
            owner.serving_window().0,
            Some(resumed),
            "premise: a naming view read sent after the fault reopened the window"
        );
        assert_eq!(owner.ownership_claim(), serving);
    });
}

/// A claim reads the serving clock itself. With no fault and no view in between, the claim whose sample lies one
/// microsecond inside the window asserts `SERVING` and `LIVE`, and the claim whose sample lies at the window's
/// exclusive end asserts no validity bit.
#[test]
fn a_claim_whose_own_sample_reaches_the_window_s_end_asserts_no_bit() {
    use crate::net::ownership::Validity;
    live_with_duties(|world, owner, duties, control, _| {
        let (sent_at, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        let end = sent_at + DELTA;
        assert_eq!(owner.serving_window(), (Some(sent_at), Some(end), None));
        world.clock.set(world.now() + (end - 1 - world.serving()));
        assert_eq!(
            owner.ownership_claim(),
            Some((Validity::SERVING | Validity::LIVE, 0)),
            "one microsecond inside the window"
        );
        world.clock.set(world.now() + 1);
        assert_eq!(world.serving(), end, "premise: the window's exclusive end");
        assert_eq!(owner.ownership_claim(), Some((0, 0)), "at the window's end");
        assert_eq!(world.faults.get(), 0, "premise: no clock fault");
        assert_eq!(owner.authority_report().refusal, expired());
    });
}

/// A claim whose deadline pass latches a clock fault carries the report of a failed reading: no Report age, no read
/// age and the clock's refusal.
#[test]
fn a_claim_whose_reading_faults_carries_the_report_of_a_failed_reading() {
    live_with_duties(|world, owner, duties, control, _| {
        let (_, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        let healthy = owner.claimed_report().expect("a serving token");
        assert!(
            healthy.freshness_age_us.is_some() && healthy.refusal.is_none(),
            "premise: a healthy claim's report carries a read age: {healthy:?}"
        );
        world.faults.set(1);
        let faulted = owner.claimed_report().expect("a serving token");
        assert_eq!(world.faults.get(), 0, "premise: one faulted reading");
        assert_eq!(
            (faulted.report_age_us, faulted.freshness_age_us),
            (None, None),
            "a failed reading dates no age"
        );
        assert_eq!(faulted.refusal, Some(AuthorityRefusal::Clock));
    });
}

#[test]
fn from_live_a_record_basis_authority_report_carries_a_read_age_and_no_report_age() {
    live_with_duties(|world, owner, duties, control, _| {
        let (sent_at, exit) = next_view(owner, duties, control, world);
        assert_eq!(exit, None);
        assert_eq!(
            owner.serving_window(),
            (Some(sent_at), Some(sent_at + DELTA), None),
            "premise: the view's naming read holds the window open"
        );
        let authority = owner.authority_report();
        assert_eq!(authority.refusal, None, "premise: reads are admitted");
        assert_eq!(
            authority.freshness_age_us,
            Some(world.serving() - sent_at),
            "the read age counts from the naming read's send sample"
        );
        assert_eq!(
            authority.report_age_us, None,
            "a tenure that takes no Report has no Report age"
        );
    });
}

fn warm_tenure<'a>(
    world: &World,
    arena: &'a BufferArena<TestPlatform>,
) -> (Tenure<'a, TestPlatform, SimDisk>, SimControl) {
    use crate::storage::volume_fixture::{config_for, facts};
    let media = world.media.as_ref().expect("a warm world");
    let (disk, control) =
        crate::storage::device::sim::sim_attached(config_for(7), Rc::clone(media), facts(BUFFER));
    let own =
        crate::host::recover_tests::role_pair(crate::host::recover::Role::Restart, &world.store);
    (
        tenure_over(world, arena, disk, &control, own, true),
        control,
    )
}

/// `warm_bring_up` drives a warm record-basis bring-up until a turn returns a result other than
/// `Rising::Initializing` or consumes `jump`. `then` receives that turn's result and the values of `World::samples`
/// before and after the turn.
fn warm_bring_up<R>(
    jump: Option<(u64, u64)>,
    then: impl FnOnce(
        &World,
        &mut Serving<'_, '_, '_>,
        &SimControl,
        (&HostGate, &mut Renewal<'_>),
        (Rising, u64, u64),
    ) -> R,
) -> R {
    let (store, media) = super::tests::warm_volume();
    let world = World {
        media: Some(media),
        ..World::over(store)
    };
    world.jump.set(jump);
    let mut client = world.client();
    let mut renewal = Renewal::new(&mut client);
    started!(world, owner, control, gate, warm_tenure);
    inline(|| {
        for _ in 0..4_000 {
            let before = world.samples.get();
            let rising = turn(&mut owner, &control, &gate, Some(&mut renewal), &world);
            let jumped = jump.is_some() && world.jump.get().is_none();
            if rising != Rising::Initializing || jumped {
                let turned = (rising, before, world.samples.get());
                return then(&world, &mut owner, &control, (&gate, &mut renewal), turned);
            }
        }
        panic!("the warm bring-up never ended");
    })
}

/// A warm record-basis bring-up reaches `Readiness::Live` with zero accepted device writes. For each serving-clock
/// reading `r` of the turn that reaches `Live`, a second bring-up advances the clock by `2 * DELTA` at `r`. Exactly
/// one `r` ends its turn at `Rising::Initializing` in `Readiness::Replaying` with `record_window_open` false. During
/// a store outage that owner stays in `Readiness::Replaying` and `turn_up` keeps sending reads. After the outage, a
/// naming read opens the window at its `sent_at` and the owner reaches `Readiness::Live`. In a third bring-up that
/// advances the clock at the same `r`, `Event::Close` in `Readiness::Replaying` makes the next turn return
/// `Rising::Short(Exit::Held)` at the tenure's target.
#[test]
fn a_warm_record_basis_bring_up_whose_window_closes_after_the_replay_begins_waits_in_replaying_for_a_naming_read()
 {
    use crate::storage::Operation;
    let (first, last) = warm_bring_up(None, |world, owner, control, _, (rising, before, after)| {
        assert_eq!(rising, Rising::Live, "the sibling with no jump");
        assert_eq!(
            control.accepted(Operation::Write),
            0,
            "a warm attach writes nothing"
        );
        assert!(
            owner.record_window_open(world.now()),
            "Live inside the window"
        );
        (before + 1, after)
    });
    let mut waits = Vec::new();
    for reading in first..=last {
        let jump = Some((reading, 2 * DELTA));
        warm_bring_up(
            jump,
            |world, owner, control, (gate, renewal), (rising, ..)| {
                if (rising, owner.readiness()) != (Rising::Initializing, Readiness::Replaying) {
                    return;
                }
                waits.push(reading);
                assert!(
                    !owner.record_window_open(world.now()),
                    "the window closed before the replay completed"
                );
                world.timed.outage.set((world.now(), u64::MAX));
                let sent = world.timed.reads.borrow().len();
                for _ in 0..2 * PERIOD / STEP {
                    let rising = turn(owner, control, gate, Some(&mut *renewal), world);
                    assert_eq!(
                        (rising, owner.readiness()),
                        (Rising::Initializing, Readiness::Replaying),
                        "a replay waits while the record window is closed"
                    );
                }
                assert!(
                    world.timed.reads.borrow().len() > sent,
                    "the waiting bring-up keeps reading"
                );
                world.timed.outage.set((0, 0));
                rise(owner, control, gate, renewal, world);
                let sent_at = renewal.sent_at().expect("the naming read");
                assert_eq!(
                    window_start(owner),
                    Some(sent_at),
                    "Live follows a naming read that opened the window at its own sent_at"
                );
                assert_eq!(control.accepted(Operation::Write), 0, "the load stays warm");
            },
        );
    }
    assert_eq!(
        waits.len(),
        1,
        "one reading of the last turn lies between the replay's begin and its completion"
    );
    let jump = Some((waits[0], 2 * DELTA));
    warm_bring_up(jump, |world, owner, control, (gate, renewal), _| {
        assert_eq!(owner.readiness(), Readiness::Replaying, "premise");
        let recovery = owner.tenure().target();
        owner.authority_event(crate::failover::serving::Event::Close, world.now());
        assert_eq!(
            turn(owner, control, gate, Some(&mut *renewal), world),
            Rising::Short(Exit::Held { recovery }),
            "a waiting replay whose authority closed ends short of Live"
        );
        assert_eq!(owner.readiness(), Readiness::Replaying);
    });
}

#[test]
fn a_naming_read_of_shared_reach_extends_no_window_a_single_reach_read_opened() {
    use crate::failover::records::Reach;
    use crate::failover::serving::{Outcome, Rejection};
    for shared in [true, false] {
        let world = World::new();
        let mut client = world.client();
        let mut renewal = Renewal::new(&mut client);
        started!(world, owner, control, gate);
        inline(|| {
            cross(&mut owner, &control, &gate, &world);
            advance(&mut owner, &world, STEP);
            assert_eq!(renewal.read(&mut owner, world.now()), Ok(()));
            let opened = owner.serving_window();
            assert!(
                opened.0.is_some(),
                "premise: the single-reach read opens the window"
            );
            if shared {
                rewrite(&world.store, |record| {
                    *record = ShardRecord {
                        reach: Reach::Shared,
                        label: None,
                        binding: None,
                        ..*record
                    };
                });
            }
            advance(&mut owner, &world, PERIOD);
            let (_, named) = shard_now(&world.store);
            let at = world.serving();
            let renewed = owner.authority_renewal(naming_of(named, at), world.now());
            match shared {
                true => {
                    assert_eq!(
                        renewed,
                        Outcome::Rejected(Rejection::Unsupported {
                            state: owner.authority_state()
                        })
                    );
                    assert_eq!(renewal.read(&mut owner, world.now()), Ok(()));
                    assert_eq!(
                        owner.serving_window(),
                        opened,
                        "the open window keeps its bounds"
                    );
                }
                false => {
                    assert!(!matches!(renewed, Outcome::Rejected(_)), "{renewed:?}");
                    assert!(
                        owner.serving_window().1 > opened.1,
                        "the single-reach control extends the window"
                    );
                }
            }
        });
    }
}

#[path = "serve_label_tests.rs"]
pub(crate) mod label_tests;

#[path = "serve_reach_fallback_tests.rs"]
mod reach_fallback_tests;

#[path = "serve_reach_spent_tests.rs"]
mod reach_spent_tests;

#[path = "serve_reach_roll_tests.rs"]
mod reach_roll_tests;
