use super::{Account, Fallback, Held, PLANT, Plant, Verdict, decide, fall_back, identity};
use crate::failover::records::{Ancestry, Label, LabelState, NamedCheckpoint, Reach, ShardRecord};
use crate::failover::restart::tests::shard_now;
use crate::failover::serving::State;
use crate::host::recover_tests::{Identity, own_holds, reached_over, restarted_through, tenure};
use crate::host::serve::tests::{
    Wire, attachment, host_over, inline, release, turns, warm_volume, warm_volume_holding,
    warm_volume_with,
};
use crate::host::serve::{BringUp, Custody, bring_up};
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate};
use crate::net::owner_tests::Mux;
use crate::storage::device::sim::{Fault, Media, ScriptReason, Stage};
use crate::storage::gate_fixture::{Control, Reserving, Ticking, ZeroClock, arena_with};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key, Read, Refusal, Store, StoreError};
use crate::storage::store_tests::client;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::storage;
use crate::storage::{
    CacheVersion, DeviceStatus, EngineBudget, FormatId, IO_UNIT, LoadCause, LoadRefusal,
    MetadataOutcome, PhysicalClock, Readiness, Storage, WarmSource,
};
use std::cell::RefCell;

const UNLOADABLE: MetadataOutcome = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);

thread_local! {
    static BUDGET: std::cell::Cell<usize> = const { std::cell::Cell::new(1 << 26) };
}

#[path = "fallback_envelope_tests.rs"]
mod envelope;

fn under<R>(budget: usize, case: impl FnOnce() -> R) -> R {
    let before = BUDGET.replace(budget);
    let result = case();
    BUDGET.set(before);
    result
}

fn dropping() -> Account {
    Account {
        outcome: UNLOADABLE,
        cause: Some(LoadCause::Saved),
        unread_units: 0,
        failed_read: false,
        unread_blocks: 0,
        authority: State::Recovering,
        identity: true,
        covered: true,
        cold_root: true,
        spent: false,
    }
}

const REFUSALS: [LoadRefusal; 12] = [
    LoadRefusal::Limits,
    LoadRefusal::Memory,
    LoadRefusal::Bounds,
    LoadRefusal::Key,
    LoadRefusal::Slot,
    LoadRefusal::Overlap,
    LoadRefusal::Units,
    LoadRefusal::Entries,
    LoadRefusal::StaleWrite,
    LoadRefusal::Unreadable,
    LoadRefusal::Unrestorable,
    LoadRefusal::OtherEncoding,
];

fn table() -> Result<usize, String> {
    let outcomes = (REFUSALS.into_iter().map(MetadataOutcome::Unloadable))
        .chain([MetadataOutcome::Open, MetadataOutcome::MetadataFailed]);
    let causes = [
        Some(LoadCause::Saved),
        Some(LoadCause::Limit),
        Some(LoadCause::Clock),
        None,
    ];
    let states = [
        State::PreBoundary,
        State::Recovering,
        State::Serving,
        State::Withdrawn,
        State::Closed,
    ];
    let mut drops = 0;
    for outcome in outcomes {
        for cause in causes {
            for (unread_units, failed_read, unread_blocks) in [
                (0, false, 0),
                (1, false, 0),
                (0, true, 0),
                (0, false, 1),
                (1, true, 1),
            ] {
                for authority in states {
                    for bits in 0..16_u8 {
                        let account = Account {
                            outcome,
                            cause,
                            unread_units,
                            failed_read,
                            unread_blocks,
                            authority,
                            identity: bits & 1 != 0,
                            covered: bits & 2 != 0,
                            cold_root: bits & 4 != 0,
                            spent: bits & 8 != 0,
                        };
                        let expected = if !matches!(outcome, MetadataOutcome::Unloadable(_)) {
                            Verdict::Hold(Held::Outcome)
                        } else if !matches!(cause, Some(LoadCause::Saved | LoadCause::Limit)) {
                            Verdict::Hold(Held::Cause)
                        } else if (unread_units, failed_read, unread_blocks) != (0, false, 0) {
                            Verdict::Hold(Held::Unread)
                        } else if matches!(authority, State::Withdrawn | State::Closed) {
                            Verdict::Hold(Held::Authority)
                        } else if !account.identity {
                            Verdict::Hold(Held::Identity)
                        } else if !account.covered {
                            Verdict::Hold(Held::Coverage)
                        } else if !account.cold_root {
                            Verdict::Hold(Held::Root)
                        } else if account.spent {
                            Verdict::Hold(Held::Spent)
                        } else {
                            Verdict::Drop
                        };
                        let decided = decide(&account);
                        if decided != expected {
                            return Err(format!("{account:?}: {decided:?}, expected {expected:?}"));
                        }
                        drops += usize::from(decided == Verdict::Drop);
                    }
                }
            }
        }
    }
    Ok(drops)
}

#[test]
fn the_decision_drops_exactly_when_every_condition_holds() {
    assert_eq!(decide(&dropping()), Verdict::Drop);
    assert_eq!(
        table(),
        Ok(REFUSALS.len() * 2 * 3),
        "each refusal code, two causes and three standing authority states drop, over a record that is not spent"
    );
}

pub(super) struct Planted;

impl Planted {
    pub(super) fn new(plant: Plant) -> Self {
        PLANT.with(|cell| cell.set(Some(plant)));
        Self
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        PLANT.with(|cell| cell.set(None));
    }
}

#[test]
fn negative_control_each_planted_decision_fails_the_table_on_its_row() {
    let rows = [
        (
            Plant::ReadsVariant,
            Account {
                cause: Some(LoadCause::Clock),
                ..dropping()
            },
        ),
        (
            Plant::IgnoresUnread,
            Account {
                unread_blocks: 1,
                ..dropping()
            },
        ),
        (
            Plant::RootIsWarmGate,
            Account {
                cold_root: false,
                ..dropping()
            },
        ),
    ];
    for (plant, account) in rows {
        assert!(matches!(decide(&account), Verdict::Hold(_)), "{plant:?}");
        let _planted = Planted::new(plant);
        assert_eq!(decide(&account), Verdict::Drop, "{plant:?}");
        assert!(table().is_err(), "{plant:?}: the table fails");
    }
}

#[test]
fn the_identity_stands_on_a_shared_record_and_under_a_committed_label_the_roots_carry() {
    let id = FormatId([7; 16]);
    let other = Some(FormatId([8; 16]));
    let shared = crate::storage::store_tests::record();
    assert!(identity(&shared, None));
    for reach in [Reach::Instance, Reach::Attached] {
        let labeled = |state| ShardRecord {
            reach,
            label: Some(Label { state, id }),
            ..shared
        };
        let unlabeled = ShardRecord {
            reach,
            label: None,
            ..shared
        };
        let committed = labeled(LabelState::Committed);
        assert!(identity(&committed, Some(id)), "{reach:?}");
        assert!(!identity(&committed, None), "{reach:?}");
        assert!(!identity(&committed, other), "{reach:?}");
        assert!(
            !identity(&labeled(LabelState::Pending), Some(id)),
            "{reach:?}"
        );
        assert!(!identity(&unlabeled, Some(id)), "{reach:?}");
    }
}

type Volume = fn() -> (Shared, Media);

pub(super) type Brought<'s, 'a, 'm> = BringUp<'s, 'a, 'm, TestPlatform, Reserving, Mux<'a>>;

/// One restart of the fixtures' first host over `world` and its bring-up. `then` takes the bring-up's result, the
/// read the tenure named, the bring-up's storage, and the checkpoint the tenure's warm source named, which the
/// fixture reads ahead of the bring-up as `incarnate` does: the value a caller hands the fallback.
pub(super) fn incarnation<R>(
    world: (&Shared, &Control, &Media),
    then: impl FnOnce(
        &mut Brought<'_, '_, '_>,
        Option<&Read<ShardRecord>>,
        &Storage<TestPlatform>,
        Option<NamedCheckpoint>,
    ) -> R,
) -> R {
    incarnation_failing(world, None, then)
}

pub(super) fn incarnation_failing<R>(
    world: (&Shared, &Control, &Media),
    failing: Option<u32>,
    then: impl FnOnce(
        &mut Brought<'_, '_, '_>,
        Option<&Read<ShardRecord>>,
        &Storage<TestPlatform>,
        Option<NamedCheckpoint>,
    ) -> R,
) -> R {
    incarnation_clocked(world, failing, ScriptedClock::trusted(), then)
}

const STATUS: Fault = Fault::Status(DeviceStatus::Nvme(0x02 << 1));

pub(super) fn incarnation_clocked<R>(
    world: (&Shared, &Control, &Media),
    failing: Option<u32>,
    physical: Box<dyn PhysicalClock>,
    then: impl FnOnce(
        &mut Brought<'_, '_, '_>,
        Option<&Read<ShardRecord>>,
        &Storage<TestPlatform>,
        Option<NamedCheckpoint>,
    ) -> R,
) -> R {
    let faults = failing.map(|unit| (unit, STATUS));
    let run = Run {
        faults: faults.as_slice(),
        physical,
        ..Run::owner()
    };
    incarnation_through(
        world,
        &mut client(world.0),
        run,
        |brought, read, cold, _, given| then(brought, read, cold, given),
    )
}

type Faults<'f> = &'f [(u32, Fault)];

struct Run<'f> {
    identity: Identity,
    faults: Faults<'f>,
    physical: Box<dyn PhysicalClock>,
    /// The link whose status cell the bring-up hands over to; `None` for a link of the incarnation's own.
    link: Option<&'f crate::host::link::Link>,
    cut: Option<(u32, usize, Cut)>,
    root_reads: Option<&'f std::cell::Cell<usize>>,
    gone_behind: Option<Behind>,
    latch: Option<(usize, &'f std::rc::Rc<std::cell::Cell<usize>>)>,
    health_at_reading: Option<(usize, &'f std::sync::Arc<std::sync::atomic::AtomicUsize>)>,
    /// Ahead of the bring-up another writer moves the record to name the checkpoint this edit gives, and the
    /// tenure's read is replaced by a read of the moved record, taken by a client that first observes the record
    /// there. The tenure's warm source stays as its restart built it.
    renamed: Option<fn(NamedCheckpoint) -> NamedCheckpoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    Met,
    Polled,
    Serviced,
    Unpolled,
    ClosedDelivers,
    ClosedFails,
    Closed,
    ClosedUnwinds,
    PollUnwinds,
    TickUnwinds,
    ServiceUnwinds,
    ReclaimUnwinds,
    DrainUnwinds,
    ResumeUnwinds,
    LostUnwinds,
    MutationOpenUnwinds,
    PollReturns,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    Gone,
    Health,
    Clock,
}

struct Stalling(std::rc::Rc<std::cell::Cell<bool>>);

impl crate::storage::ServingClock for Stalling {
    fn now_us(&self) -> Option<u64> {
        (!self.0.get()).then_some(0)
    }
}

struct Unwinding(Ticking, std::rc::Rc<std::cell::Cell<bool>>);

impl crate::storage::ServingClock for Unwinding {
    fn now_us(&self) -> Option<u64> {
        if self.1.take() {
            std::panic::resume_unwind(Box::new("the serving clock unwinds"));
        }
        self.0.now_us()
    }
}

impl Run<'_> {
    fn owner() -> Self {
        Self {
            identity: Identity::owner(),
            faults: &[],
            physical: ScriptedClock::trusted(),
            link: None,
            cut: None,
            root_reads: None,
            gone_behind: None,
            latch: None,
            health_at_reading: None,
            renamed: None,
        }
    }
}

/// [`incarnation`] whose bring-up hands over to `link`'s status cell.
pub(super) fn incarnation_linked<R>(
    world: (&Shared, &Control, &Media),
    link: &crate::host::link::Link,
    client: &mut Client<Shared, MemLog>,
    then: impl FnOnce(
        &mut Brought<'_, '_, '_>,
        &mut Client<Shared, MemLog>,
        Option<NamedCheckpoint>,
    ) -> R,
) -> R {
    let run = Run {
        link: Some(link),
        ..Run::owner()
    };
    incarnation_through(world, client, run, |brought, _, _, client, given| {
        then(brought, client, given)
    })
}

fn incarnation_through<S: Store, R>(
    (store, registry, media): (&Shared, &Control, &Media),
    client: &mut Client<S, MemLog>,
    run: Run<'_>,
    then: impl FnOnce(
        &mut Brought<'_, '_, '_>,
        Option<&Read<ShardRecord>>,
        &Storage<TestPlatform>,
        &mut Client<S, MemLog>,
        Option<NamedCheckpoint>,
    ) -> R,
) -> R {
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let Run {
        identity,
        faults,
        physical,
        link,
        cut,
        root_reads,
        gone_behind,
        latch,
        health_at_reading,
        renamed,
    } = run;
    let own = crate::host::link::Link::default();
    let link = link.unwrap_or(&own);
    let stalled = std::rc::Rc::new(std::cell::Cell::new(false));
    let clock_unwinds = std::rc::Rc::new(std::cell::Cell::new(false));
    let armed = std::rc::Rc::new(std::cell::Cell::new(None));
    let (disk, control) = host_over(registry, media, identity.pair);
    let mut tenure = tenure(restarted_through(
        identity,
        (&mut *client, reached_over(store)),
        (disk, &arena, &clock),
        match (gone_behind, cut, latch) {
            (Some(_), _, _) => Box::new(Unwinding(
                Ticking::default(),
                std::rc::Rc::clone(&clock_unwinds),
            )),
            (None, Some((_, _, Cut::Clock)), _) => Box::new(Stalling(std::rc::Rc::clone(&stalled))),
            (None, _, Some((_, readings))) => Box::new(crate::storage::gate_fixture::Latching {
                inner: Box::new(ZeroClock),
                control: control.clone(),
                armed: std::rc::Rc::clone(&armed),
                readings: std::rc::Rc::clone(readings),
            }),
            (None, _, None) => Box::new(ZeroClock),
        },
        &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT },
    ));
    armed.set(latch.map(|(at, _)| (0, at)));
    if let Some(edit) = renamed {
        crate::failover::takeover::tests::rewrite(store, |record| ShardRecord {
            checkpoint: record.checkpoint.map(edit),
            ..record
        });
        let key = Key::Shard(crate::storage::store_tests::shard());
        // A client of its own: one that adopted the restart's checkpoint refuses that checkpoint under another
        // slot or unit count on its read.
        let moved = crate::storage::store_tests::client(store).read::<ShardRecord>(key);
        tenure.named = Some(moved.expect("the moved record"));
    }
    let named = tenure.named().cloned();
    let given = tenure.warm().map(WarmSource::named);
    let volume_storage = storage(1);
    let physical = match health_at_reading {
        None => physical,
        Some((at, readings)) => {
            use crate::storage::portable::scripted::TEST_EARLIEST;
            use std::sync::atomic::Ordering;
            let (clock, script) = ScriptedClock::with_script();
            script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
            let address = std::ptr::from_ref(&volume_storage) as usize;
            let readings = std::sync::Arc::clone(readings);
            script.observe(move || {
                let reading = readings.fetch_add(1, Ordering::SeqCst) + 1;
                if reading == at {
                    // SAFETY: the observer runs inside the bring-up below, while `volume_storage` is live.
                    let storage = unsafe { &*(address as *const Storage<TestPlatform>) };
                    let _ = storage.withdraw();
                }
                reading
            });
            clock
        }
    };
    let wire = Wire::new();
    let receive = wire.pool();
    let faults_of_link = [crate::net::link::Faults::default(); 2];
    let (_far, owner_end, net) = crate::net::link::network(64, 8400, 21, faults_of_link);
    let mut budget = EngineBudget::new(BUDGET.get());
    let mut ticks = turns(&control);
    let applied = RefCell::new(vec![0_u32; faults.len()]);
    let seen = std::cell::Cell::new(0_usize);
    let now_us = || {
        let ready = control.ready(Stage::Execute);
        let candidates = control.candidates(Stage::Execute);
        for (token, candidate) in ready.into_iter().zip(candidates) {
            let [.., op, long, short, high, mid, low] = candidate.0;
            let start = u32::from_be_bytes([0, high, mid, low]);
            if let Some((unit, nth, cut)) = cut
                && op == 0
                && unit == start
            {
                seen.set(seen.get() + 1);
                match cut {
                    Cut::Gone if seen.get() == nth => control.set_gone(),
                    Cut::Health if seen.get() == nth => _ = volume_storage.withdraw(),
                    Cut::Clock if seen.get() == nth => stalled.set(true),
                    Cut::Gone | Cut::Health | Cut::Clock => {}
                }
            }
            let planned = (faults.iter()).position(|(unit, _)| op == 0 && *unit == start);
            let Some(at) = planned else { continue };
            let sectors = usize::from(u16::from_be_bytes([long, short]));
            assert_eq!(
                sectors * 512,
                IO_UNIT,
                "the read at unit {start} is one block"
            );
            match control.try_fault(token, faults[at].1) {
                Ok(()) => applied.borrow_mut()[at] += 1,
                Err(refusal) => assert!(
                    matches!(refusal.reason, ScriptReason::Faulted(_)),
                    "unit {start}: {refusal:?}"
                ),
            }
        }
        ticks()
    };
    let mut brought = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
            tenure,
            crate::host::Attachment {
                clock: physical,
                ..attachment(&volume_storage)
            },
            crate::host::serve::tests::endpoint_on(&wire, &receive, owner_end),
            &mut budget,
            None,
            now_us,
            crate::host::serve::tests::unread(link),
        )
    });
    for ((unit, fault), applied) in faults.iter().zip(applied.into_inner()) {
        assert!(applied > 0, "no read at unit {unit} took {fault:?}");
    }
    if let Some((unit, nth, cut)) = cut {
        assert!(seen.get() >= nth, "{cut:?}: no read {nth} at unit {unit}");
    }
    if let Some(root_reads) = root_reads {
        use crate::storage::device::Operation;
        use crate::storage::device::sim::Captured;
        let root = crate::failover::records::ROOT_UNITS * IO_UNIT as u64;
        let events = control.capture().events;
        let read = |event: &Captured| match event {
            Captured::Submitted {
                operation: Operation::Read,
                device,
                ..
            } => device.start() < root,
            _ => false,
        };
        root_reads.set(events.iter().filter(|event| read(event)).count());
    }
    if let Some(behind) = gone_behind {
        let Err(unbrought) = &mut brought else {
            panic!("the load reached Live");
        };
        let Custody::Owner(owner) = &mut unbrought.custody else {
            panic!("the bring-up returns its owner");
        };
        let mut at = 400_000;
        assert!(!owner.lost(), "premise: {behind:?}: no loss before the arm");
        let reports = registry.borrow().log.len();
        match behind {
            Behind::Met => {
                registry.borrow_mut().refuse = Some(crate::storage::RefusalReason::DeviceGone);
                while !owner.lost() {
                    assert!(at < 900_000, "no command of the owner met the loss");
                    control.tick(64);
                    at += 100;
                    owner.poll(at);
                }
                assert!(
                    at > 400_000 && registry.borrow().log.len() == reports,
                    "premise: a submit of the owner was refused for the loss"
                );
            }
            Behind::Polled => {
                control.set_gone();
                let submits = |control: &crate::storage::device::sim::SimControl| {
                    let data = control.accepted(crate::storage::device::Operation::Read)
                        + control.accepted(crate::storage::device::Operation::Write);
                    let refused = control.refused(crate::storage::device::sim::Origin::Model);
                    (data, refused, registry.borrow().log.len())
                };
                let before = submits(&control);
                control.tick(64);
                owner.poll(at);
                assert_eq!(
                    submits(&control),
                    before,
                    "premise: the poll submits nothing"
                );
            }
            Behind::Serviced => {
                let services = registry.borrow().services;
                registry.borrow_mut().gone_at_service = Some(control.clone());
                owner.service_disk();
                let registry = registry.borrow();
                assert!(
                    registry.services == services + 1 && registry.gone_at_service.is_none(),
                    "premise: the driver's service ran once and latched the loss"
                );
                assert!(
                    !owner.recovery_report().warm.cold_root,
                    "the loss read behind the driver's service clears the stored answer"
                );
            }
            Behind::Unpolled => control.set_gone(),
            Behind::ClosedDelivers | Behind::ClosedFails => {
                while registry.borrow().log.len() == reports {
                    assert!(at < 900_000, "no Report came due");
                    control.tick(64);
                    at += 100;
                    owner.poll(at);
                }
                assert!(
                    !owner.lost(),
                    "premise: the Report is pending on a live device"
                );
                let fails = behind == Behind::ClosedFails;
                registry.borrow_mut().gone_at_pick = Some((control.clone(), fails));
                let progress = owner.close(at);
                assert!(
                    registry.borrow().gone_at_pick.is_none(),
                    "premise: the teardown's pick latched the loss"
                );
                use crate::storage::{QuiesceProgress, Quiesced};
                let returned = progress == QuiesceProgress::Quiesced(Quiesced::AllReturned);
                assert_eq!(
                    (returned, registry.borrow().held),
                    (!fails, usize::from(fails)),
                    "premise: {behind:?}: a pick that delivers the Report returns every command, and a pick that fails leaves the driver holding it: {progress:?}"
                );
                assert!(
                    owner.lost(),
                    "{behind:?}: the loss read at the teardown's pick outlives the closed table"
                );
                assert!(
                    !owner.recovery_report().warm.cold_root,
                    "{behind:?}: the close clears the stored answer"
                );
            }
            Behind::Closed => {
                let _ = owner.close(at);
                assert!(
                    !owner.lost() && owner.recovery_report().warm.cold_root,
                    "premise: {behind:?}: a close with no loss keeps the stored answer"
                );
            }
            Behind::PollUnwinds | Behind::PollReturns => {
                use crate::storage::device::sim::Unwind;
                let unwinds = behind == Behind::PollUnwinds;
                control.unwind_next(unwinds.then_some(Unwind::Pick));
                control.tick(64);
                let poll = std::panic::AssertUnwindSafe(|| owner.poll(at));
                let unwound = std::panic::catch_unwind(poll).is_err();
                assert_eq!(
                    unwound, unwinds,
                    "premise: {behind:?}: the poll's pick unwound exactly where it was scripted to"
                );
                assert_eq!(
                    (owner.poisoned(), owner.closing()),
                    (unwinds, false),
                    "premise: {behind:?}: an unwound turn poisons the owner, and no close began"
                );
                assert!(
                    !control.gone() && owner.recovery_report().warm.cold_root,
                    "premise: {behind:?}: the driver latched no loss and the stored answer stands"
                );
            }
            Behind::TickUnwinds => {
                clock_unwinds.set(true);
                let poll = std::panic::AssertUnwindSafe(|| owner.poll(at));
                let unwound = std::panic::catch_unwind(poll).is_err();
                assert!(
                    unwound && !clock_unwinds.get(),
                    "premise: {behind:?}: the turn unwound at the volume's reading of its serving clock"
                );
                assert_eq!(
                    (owner.poisoned(), owner.closing()),
                    (true, false),
                    "premise: {behind:?}: an unwound turn poisons the owner, and no close began"
                );
                assert!(
                    !control.gone() && owner.recovery_report().warm.cold_root,
                    "premise: {behind:?}: the driver latched no loss and the stored answer stands"
                );
            }
            Behind::ServiceUnwinds => {
                let services = registry.borrow().services;
                registry.borrow_mut().lost_unwinds = true;
                let service = std::panic::AssertUnwindSafe(|| owner.service_disk());
                let unwound = std::panic::catch_unwind(service).is_err();
                assert!(
                    unwound
                        && !registry.borrow().lost_unwinds
                        && registry.borrow().services == services + 1,
                    "premise: {behind:?}: the driver's service ran once and the loss query behind it unwound"
                );
                assert_eq!(
                    (control.gone(), owner.poisoned(), owner.closing()),
                    (false, false, false),
                    "premise: {behind:?}: the driver latched no loss, no turn of the owner unwound and no close began"
                );
                assert!(
                    owner.recovery_report().warm.cold_root,
                    "premise: {behind:?}: the stored answer stands"
                );
            }
            Behind::DrainUnwinds | Behind::ResumeUnwinds => {
                registry.borrow_mut().lost_unwinds = true;
                let call = std::panic::AssertUnwindSafe(|| match behind {
                    Behind::DrainUnwinds => owner.drain(crate::net::DrainStage::Fills, at),
                    _ => _ = owner.resume(crate::failover::report::Resume::Deadline),
                });
                let unwound = std::panic::catch_unwind(call).is_err();
                assert!(
                    unwound && !registry.borrow().lost_unwinds,
                    "premise: {behind:?}: the call unwound in its driver's loss query"
                );
                assert_eq!(
                    (owner.poisoned(), owner.closing(), owner.lost()),
                    (true, false, true),
                    "premise: {behind:?}: the owner is poisoned, no close began, and the volume reads the unwound query as a loss"
                );
                assert!(
                    !control.gone() && owner.recovery_report().warm.cold_root,
                    "premise: {behind:?}: the driver latched no loss and the stored answer stands"
                );
            }
            Behind::LostUnwinds | Behind::MutationOpenUnwinds => {
                registry.borrow_mut().lost_unwinds = true;
                let call = std::panic::AssertUnwindSafe(|| match behind {
                    Behind::LostUnwinds => _ = owner.lost(),
                    _ => _ = owner.cover_open(),
                });
                let unwound = std::panic::catch_unwind(call).is_err();
                assert!(
                    unwound && !registry.borrow().lost_unwinds,
                    "premise: {behind:?}: the call unwound in its driver's loss query"
                );
                assert_eq!(
                    (control.gone(), owner.poisoned(), owner.closing()),
                    (false, false, false),
                    "premise: {behind:?}: the driver latched no loss, no turn of the owner unwound and no close began"
                );
                assert!(
                    owner.recovery_report().warm.cold_root,
                    "premise: {behind:?}: the stored answer stands"
                );
                assert!(
                    owner.lost(),
                    "{behind:?}: a shared loss query that unwound leaves the volume lost"
                );
            }
            Behind::ReclaimUnwinds => {
                let held = net.borrow();
                let poll = std::panic::AssertUnwindSafe(|| owner.poll(at));
                let unwound = std::panic::catch_unwind(poll).is_err();
                drop(held);
                assert!(
                    unwound,
                    "premise: {behind:?}: the turn unwound in the transport's reclaim"
                );
                assert_eq!(
                    (owner.poisoned(), owner.closing(), owner.lost()),
                    (true, false, false),
                    "premise: {behind:?}: the owner is poisoned, no close began and the volume is not lost"
                );
                assert!(
                    !control.gone() && owner.recovery_report().warm.cold_root,
                    "premise: {behind:?}: the driver latched no loss and the stored answer stands"
                );
            }
            Behind::ClosedUnwinds => {
                registry.borrow_mut().lost_unwinds = true;
                let close = std::panic::AssertUnwindSafe(|| owner.close(at));
                let unwound = std::panic::catch_unwind(close).is_err();
                assert!(
                    unwound && !registry.borrow().lost_unwinds,
                    "premise: {behind:?}: the close unwound in its driver's loss query"
                );
                assert!(
                    !control.gone() && owner.recovery_report().warm.cold_root,
                    "premise: {behind:?}: the device is live and the answer stands"
                );
                assert!(
                    owner.lost(),
                    "{behind:?}: a close whose loss query unwound leaves the volume lost"
                );
            }
        }
    }
    let result = then(&mut brought, named.as_ref(), &volume_storage, client, given);
    let custody = match brought {
        Ok(owner) => Custody::Owner(Box::new(owner)),
        Err(unbrought) => unbrought.custody,
    };
    drop(release(custody, &control));
    result
}

/// The owner a bring-up that ended short of `Live` returned in its custody; panics for a custody with no owner.
pub(crate) fn owner<'u, 's, 'a, 'm>(
    unbrought: &'u crate::host::Unbrought<'s, 'a, 'm, TestPlatform, Reserving, Mux<'a>>,
) -> &'u crate::net::Owner<'s, 'a, 'm, TestPlatform, Reserving, Mux<'a>> {
    let Custody::Owner(owner) = &unbrought.custody else {
        panic!("the bring-up returns its owner");
    };
    owner
}

/// The commits `store` holds for the test shard's record.
pub(crate) fn commits(store: &Shared) -> usize {
    let key = Key::Shard(crate::storage::store_tests::shard());
    store.0.borrow().commit_count(&key)
}

fn cleared(named: ShardRecord, attempts: u32) -> ShardRecord {
    ShardRecord {
        attempts,
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..named
    }
}

fn the_next_incarnation_opens_cold(world: (&Shared, &Control, &Media), row: &str) -> ShardRecord {
    incarnation(world, |brought, read, cold, _| {
        let read = read.expect("a restart returns its committed read");
        let Ok(owner) = brought else {
            panic!("{row}: the cold incarnation ended short of Live");
        };
        assert_eq!(
            (owner.readiness(), owner.volume_metadata_outcome()),
            (Readiness::Live, MetadataOutcome::Open),
            "{row}"
        );
        assert_eq!(owner.recovery_report().warm.installed, 0, "{row}");
        assert_eq!(crate::storage::owner_fixture::residents(cold), 0, "{row}");
        *read.value()
    })
}

fn no_version_behind_the_first_clear_names_a_checkpoint(store: &Shared, row: &str) {
    use crate::failover::records::Record;
    let key = Key::Shard(crate::storage::store_tests::shard());
    let store = store.0.borrow();
    let names: Vec<_> = (store.versions(&key).iter())
        .map(|item| ShardRecord::decode(&item.value).unwrap().checkpoint)
        .collect();
    let first_clear = (names.iter()).position(Option::is_none).expect("a clear");
    assert!(
        names[first_clear..].iter().all(Option::is_none),
        "{row}: {names:?}"
    );
}

#[test]
fn a_shared_restart_over_a_damaged_suffix_drops_once_and_the_next_incarnation_opens_cold() {
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let before = shard_now(&store);
    let named = before.checkpoint.expect("the record names a checkpoint");
    let gate = HostGate::qualified();
    let (refused, dropped) = incarnation((&store, &registry, &media), |brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let read = read.expect("a restart returns its committed read");
        assert_eq!(read.value().checkpoint, Some(named));
        assert_eq!(read.value().attempts, before.attempts + 1);
        let target = crate::failover::retire::Target::of(read.value());
        assert_eq!(unbrought.exit, Exit::Held { recovery: target });
        let owner = owner(unbrought);
        assert_eq!(
            owner.open_reason().to_string(),
            "LoadRefusal::StaleWrite cause=Saved"
        );
        let at = commits(&store);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert_eq!(commits(&store), at + 1, "the drop is one write");
        let Fallback::Dropped(dropped) = fallen else {
            panic!("the fallback ended {fallen:?}");
        };
        assert_eq!(unbrought.exit, Exit::Held { recovery: target });
        (*read.value(), *dropped.value())
    });
    assert_eq!(shard_now(&store), dropped);
    let ahead = page_commits(&store);
    let reason = incarnation((&store, &registry, &media), |brought, read, cold, _| {
        let Ok(owner) = brought else {
            panic!("the cold incarnation ended short of Live");
        };
        assert_eq!(
            owner.recovery_report().warm.installed,
            0,
            "the incarnation behind the drop opens cold, with no saved entry installed"
        );
        let read = read.expect("a restart returns its committed read");
        assert_eq!(read.value().checkpoint, None);
        assert_eq!(
            (read.value().generation, read.value().attempts),
            (before.generation, before.attempts + 2)
        );
        assert_eq!(
            (owner.readiness(), owner.volume_metadata_outcome()),
            (Readiness::Live, MetadataOutcome::Open)
        );
        assert_eq!(crate::storage::owner_fixture::residents(cold), 0);
        let session = owner.tenure().get();
        let fencing = owner.coverage_mut().expect("the installed fencing");
        assert_eq!(
            each_page_holds_the_tenures_own_acknowledged_fence(fencing, session, (&store, &ahead)),
            Ok(())
        );
        assert!(
            owner.covered(),
            "the cold tenure fenced before its first fill"
        );
        owner.open_reason().to_string()
    });
    assert_eq!(reason, "MetadataOutcome::Open");
    assert_eq!(
        dropped,
        ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..refused
        }
    );
    let after = shard_now(&store);
    assert_eq!(
        (after.checkpoint, after.cut, after.ancestry),
        (None, 0, Ancestry::default())
    );
}

#[test]
fn a_load_that_opens_and_a_record_moved_since_the_read_leave_the_checkpoint_named() {
    let (store, media) = warm_volume();
    let registry = own_holds();
    let gate = HostGate::qualified();
    let before = shard_now(&store);
    assert!(before.checkpoint.is_some());
    let at = commits(&store);
    incarnation((&store, &registry, &media), |brought, read, _, _| {
        assert!(brought.is_ok(), "the intact volume loads");
        assert!(read.is_some_and(|read| read.value().checkpoint.is_some()));
    });
    assert_eq!(commits(&store), at + 1, "the bump is the one shard write");
    let bumped = ShardRecord {
        attempts: before.attempts + 1,
        ..before
    };
    assert_eq!(shard_now(&store), bumped);
    let (store, media, _) = warm_volume_with(true);
    incarnation((&store, &registry, &media), |brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let read = read.expect("a restart returns its committed read");
        let mut reconciler = client(&store);
        let current = reconciler
            .read::<ShardRecord>(Key::Shard(read.value().shard))
            .expect("the record");
        let moved = ShardRecord {
            standby: None,
            ..*current.value()
        };
        crate::failover::takeover::tests::rewrite(&store, |_| moved);
        let at = commits(&store);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert_eq!(
            fallen,
            Fallback::Refused(StoreError::Refused(Refusal::Condition))
        );
        assert_eq!(commits(&store), at, "a moved record refuses the drop");
        assert_eq!(shard_now(&store), moved);
        let newer = reconciler
            .read::<ShardRecord>(Key::Shard(read.value().shard))
            .expect("the moved record");
        assert_eq!(
            (newer.value().checkpoint, newer.version() > read.version()),
            (read.value().checkpoint, true),
            "a newer read names the same checkpoint at the same tenure"
        );
        let key = Key::Shard(read.value().shard);
        let requests = store.0.borrow().requests(&key);
        assert_eq!(
            fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            }),
            Fallback::Kept,
            "the bring-up's read serves one call"
        );
        assert_eq!(store.0.borrow().requests(&key), requests);
        assert_eq!(shard_now(&store), moved);
        let owner = owner(unbrought);
        assert_eq!(owner.recovery_report().warm.unread_units, 0);
        assert_eq!(
            owner.volume_metadata_outcome(),
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite)
        );
    });
    let world = (&store, &registry, &media);
    let (moved, at) = (shard_now(&store), commits(&store));
    let fallen = incarnation(world, |brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let read = read.expect("a restart returns its committed read");
        assert_eq!(read.value().checkpoint, moved.checkpoint);
        fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        })
    });
    assert!(
        matches!(fallen, Fallback::Dropped(_)),
        "the next incarnation drops: {fallen:?}"
    );
    assert_eq!(commits(&store), at + 2, "its bump and its one drop");
    let cold = the_next_incarnation_opens_cold(world, "behind the moved record");
    assert_eq!(cold, cleared(moved, moved.attempts + 2));
}

#[test]
fn negative_control_a_drop_that_conditions_on_a_fresh_read_clears_a_record_moved_in_between() {
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let gate = HostGate::qualified();
    incarnation((&store, &registry, &media), |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        crate::failover::takeover::tests::rewrite(&store, |record| record);
        let _planted = Planted::new(Plant::FreshRead);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert!(
            matches!(fallen, Fallback::Dropped(_)),
            "a record moved since the read is cleared: {fallen:?}"
        );
    });
}

/// The fallback clears the checkpoint its caller hands it and no other, here on a record of Shared reach. Over a
/// load refused with cause `Saved` and a verdict of drop, a caller with no value, and one whose value differs from
/// the checkpoint the read names in its slot, its session, its capture or its unit count, ends
/// `Refused(Stale(Target))`: the store receives no request, the record stands as it stood, the recovery status
/// records no cold fallback and the held final status comes back for the supervisor's hand-over. The caller that
/// hands the checkpoint its tenure's warm source named clears it with one request, which records the load's
/// refusal and cause, and stands in the table as a row beside the refusals. Behind either end a
/// client reopened from the restart's log still refuses, on its first read, a record that names an older
/// checkpoint.
#[test]
fn the_fallback_clears_the_callers_checkpoint_alone_and_refuses_another_before_any_request() {
    use crate::failover::retire::Stale;
    use crate::storage::store::Regression;
    // What the caller hands, as an edit of the checkpoint its tenure's warm source named, and whether the
    // fallback clears it.
    type Handed = fn(NamedCheckpoint) -> Option<NamedCheckpoint>;
    let rows: [(&str, Handed, bool); 6] = [
        ("no value", |_| None, false),
        (
            "another slot",
            |named| {
                let slot = named.slot + 1;
                Some(NamedCheckpoint { slot, ..named })
            },
            false,
        ),
        (
            "another session",
            |named| {
                let session = named.session + 2;
                Some(NamedCheckpoint { session, ..named })
            },
            false,
        ),
        (
            "another capture",
            |named| {
                let capture = named.capture + 1;
                Some(NamedCheckpoint { capture, ..named })
            },
            false,
        ),
        (
            "another unit count",
            |named| {
                let units = named.units + 1;
                Some(NamedCheckpoint { units, ..named })
            },
            false,
        ),
        ("the warm source's checkpoint", Some, true),
    ];
    let shard = crate::storage::store_tests::shard();
    let asked = |store: &Shared| {
        let store = store.0.borrow();
        (store.asked(), store.received())
    };
    let floor = Err(StoreError::Regression(Regression::Checkpoint(shard)));
    // The refusal and the cause of the load over the damaged suffix block, which a committed clear records.
    let damaged = crate::failover::report::FellBack {
        refusal: LoadRefusal::StaleWrite,
        cause: LoadCause::Saved,
    };
    for (row, handed, clears) in rows {
        let (store, media, _) = warm_volume_with(true);
        let registry = own_holds();
        let gate = HostGate::qualified();
        let seeded = shard_now(&store);
        assert_eq!(
            seeded.reach,
            Reach::Shared,
            "premise: a record of Shared reach"
        );
        let named = seeded.checkpoint.expect("a named checkpoint");
        let log = MemLog::default();
        let mut restarting = reopened(&store, &log);
        let world = (&store, &registry, &media);
        let falling = Run::owner();
        incarnation_through(
            world,
            &mut restarting,
            falling,
            |brought, _, _, logged, given| {
                let Err(unbrought) = brought else {
                    panic!("the damaged load reached Live");
                };
                assert_eq!(
                    given,
                    Some(named),
                    "the load was given the named checkpoint"
                );
                assert_eq!(unbrought.verdict(), Some(Verdict::Drop));
                let record = shard_now(&store);
                let status = &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT };
                let at = asked(&store);
                let fallen = fall_back(&gate, unbrought, logged, given.and_then(handed), status);
                if clears {
                    assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
                    assert_eq!(
                        asked(&store),
                        (at.0 + 1, at.1 + 1),
                        "the clear is one write"
                    );
                    assert_eq!(shard_now(&store).checkpoint, None);
                    assert_eq!(
                        status.fallen_back(),
                        Some(damaged),
                        "the clear records the refused load"
                    );
                    assert!(
                        unbrought.unpublished.is_none(),
                        "a clear releases no status"
                    );
                    return;
                }
                let refused = Fallback::Refused(StoreError::Stale(Stale::Target));
                assert_eq!(fallen, refused, "{row}");
                assert_eq!(asked(&store), at, "{row}: the store received no request");
                assert_eq!(shard_now(&store), record, "{row}: the record as it stood");
                assert_eq!(status.fallen_back(), None, "{row}: no cold fallback");
                let released = unbrought.unpublished.is_some();
                assert!(released, "{row}: the held status comes back");
            },
        );
        drop(restarting);
        let floored = an_older_checkpoint_at_the_next_version_reads(&store, &log, named);
        assert_eq!(floored, floor, "{row}: the reopened log keeps the floor");
    }
}

/// What [`a_renamed_read_falls_back`] saw of its one fallback.
struct Renamed {
    fallen: Fallback,
    /// The requests the store received in the call, including requests on keys with no version.
    asked: u64,
    /// The checkpoint the tenure's written read named.
    renamed: Option<NamedCheckpoint>,
    /// The shard record ahead of the call and behind it.
    records: [ShardRecord; 2],
    /// Whether the held final status stood on the unbrought result behind the call.
    released: bool,
}

/// One restart over the damaged suffix whose read is written ahead of its bring-up, on a record of Shared reach:
/// another writer names the checkpoint `renamed` gives under the tenure's `(g, owner, E)`, and the tenure's read
/// is replaced by a read of that record. The load is given the checkpoint its warm source named, refuses it with
/// cause `Saved`, and the verdict, taken on the read, drops. The caller hands the fallback the checkpoint its read
/// names where `from_read`, and the one its warm source named otherwise.
fn a_renamed_read_falls_back(
    renamed: fn(NamedCheckpoint) -> NamedCheckpoint,
    from_read: bool,
) -> Renamed {
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let gate = HostGate::qualified();
    let seeded = shard_now(&store);
    assert_eq!(
        seeded.reach,
        Reach::Shared,
        "premise: a record of Shared reach"
    );
    let run = Run {
        renamed: Some(renamed),
        ..Run::owner()
    };
    let world = (&store, &registry, &media);
    let restarting = &mut client(&store);
    incarnation_through(world, restarting, run, |brought, read, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let renamed = read.and_then(|read| read.value().checkpoint);
        let before = shard_now(&store);
        assert_eq!(
            given, seeded.checkpoint,
            "premise: the load was given the restart's"
        );
        assert!(
            renamed.is_some() && renamed != given,
            "premise: the read names another checkpoint"
        );
        assert_eq!(before.checkpoint, renamed, "premise: the record names it");
        let reason = owner(unbrought).open_reason().to_string();
        assert_eq!(reason, "LoadRefusal::StaleWrite cause=Saved");
        assert_eq!(unbrought.verdict(), Some(Verdict::Drop));
        let handed = if from_read { renamed } else { given };
        let status = &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT };
        let falling = &mut client(&store);
        let at = store.0.borrow().asked();
        let fallen = fall_back(&gate, unbrought, falling, handed, status);
        let asked = store.0.borrow().asked() - at;
        Renamed {
            fallen,
            asked,
            renamed,
            records: [before, shard_now(&store)],
            released: unbrought.unpublished.is_some(),
        }
    })
}

/// The later capture two cases below write into the tenure's read: the other slot and the next capture.
fn a_later_capture(named: NamedCheckpoint) -> NamedCheckpoint {
    NamedCheckpoint {
        slot: named.slot ^ 1,
        capture: named.capture + 1,
        ..named
    }
}

/// The two sources a caller could take the refused checkpoint from differ where the tenure's read is written ahead
/// of its bring-up ([`a_renamed_read_falls_back`]). The caller that hands the checkpoint its warm source named is
/// refused before any store request: the record stands as it stood, with the later capture named, and the held
/// final status stays on the unbrought result for the supervisor's hand-over.
#[test]
fn a_read_written_ahead_of_the_bring_up_names_another_checkpoint_than_the_load_was_given() {
    use crate::failover::retire::Stale;
    let seen = a_renamed_read_falls_back(a_later_capture, false);
    let refused = Fallback::Refused(StoreError::Stale(Stale::Target));
    assert_eq!(seen.fallen, refused);
    assert_eq!(seen.asked, 0, "the store received no request");
    let [before, after] = seen.records;
    assert_eq!(after, before, "the record as it stood");
    assert_eq!(
        after.checkpoint, seen.renamed,
        "the later capture stays named"
    );
    assert!(seen.released, "the held status comes back");
}

/// Negative control: over the same read, a caller that takes the refused checkpoint from the read commits the
/// clear of the later capture, which no load was given and none refused.
#[test]
fn negative_control_a_caller_that_hands_its_reads_checkpoint_clears_a_capture_no_load_refused() {
    let seen = a_renamed_read_falls_back(a_later_capture, true);
    assert!(
        matches!(seen.fallen, Fallback::Dropped(_)),
        "{:?}",
        seen.fallen
    );
    let [_, after] = seen.records;
    assert_eq!(
        (seen.asked, after.checkpoint),
        (1, None),
        "the read's own checkpoint clears a capture no load refused"
    );
}

/// The refusal holds where the caller's value stands below the read's as it holds above it. The tenure's read is
/// written ahead of the bring-up to name one slot above the checkpoint the load was given, the next activated
/// session, the next capture or one unit more, in that member alone, so the caller that hands its warm source's
/// checkpoint hands a value below the read's in that member. Each is refused before any store request: the
/// record keeps the checkpoint it names and the held final status comes back. On each row the caller that hands
/// the read's own checkpoint commits the clear, so the row's read is one a drop clears and the refusal is of the
/// value. A comparison that admits a value at or below the read's in one member clears the record on that
/// member's row.
#[test]
fn a_callers_value_below_the_reads_in_one_member_is_refused_before_any_request() {
    use crate::failover::retire::Stale;
    type Above = fn(NamedCheckpoint) -> NamedCheckpoint;
    let rows: [(&str, Above); 4] = [
        ("slot", |named| {
            let slot = named.slot + 1;
            NamedCheckpoint { slot, ..named }
        }),
        ("session", |named| {
            let session = named.session + 2;
            NamedCheckpoint { session, ..named }
        }),
        ("capture", |named| {
            let capture = named.capture + 1;
            NamedCheckpoint { capture, ..named }
        }),
        ("units", |named| {
            let units = named.units + 1;
            NamedCheckpoint { units, ..named }
        }),
    ];
    for (row, above) in rows {
        let seen = a_renamed_read_falls_back(above, false);
        let refused = Fallback::Refused(StoreError::Stale(Stale::Target));
        assert_eq!(seen.fallen, refused, "{row}");
        assert_eq!(seen.asked, 0, "{row}: the store received no request");
        let [before, after] = seen.records;
        assert_eq!(after, before, "{row}: the record as it stood");
        assert!(seen.released, "{row}: the held status comes back");
        let cleared = a_renamed_read_falls_back(above, true);
        assert!(
            matches!(cleared.fallen, Fallback::Dropped(_)),
            "{row}: {:?}",
            cleared.fallen
        );
        let [_, after] = cleared.records;
        assert_eq!(
            (cleared.asked, after.checkpoint),
            (1, None),
            "{row}: the read's own checkpoint clears"
        );
    }
}

fn reopened(store: &Shared, log: &MemLog) -> Client<Shared, MemLog> {
    Client::open(store.clone(), log.clone()).unwrap()
}

fn copy_of(store: &Shared) -> Shared {
    Shared(std::rc::Rc::new(RefCell::new(store.0.borrow().clone())))
}

fn an_older_checkpoint_at_the_next_version_reads(
    store: &Shared,
    log: &MemLog,
    named: crate::failover::records::NamedCheckpoint,
) -> Result<(), StoreError> {
    use crate::failover::records::NamedCheckpoint;
    use crate::storage::store::WatermarkLog;
    let rolled = copy_of(store);
    let older = NamedCheckpoint {
        capture: named.capture.checked_sub(1).expect("an older capture"),
        ..named
    };
    crate::failover::takeover::tests::rewrite(&rolled, |record| ShardRecord {
        checkpoint: Some(older),
        ..record
    });
    let mut held = MemLog::default();
    held.record(&log.held()).expect("the log's copy");
    let key = Key::Shard(crate::storage::store_tests::shard());
    reopened(&rolled, &held).read::<ShardRecord>(key).map(drop)
}

#[test]
fn each_arm_of_an_interrupted_drop_ends_cold_and_no_later_record_names_the_old_checkpoint() {
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Alarm, Regression};
    let arms = [
        ("stop before the write", None),
        (
            "unanswered, not committed",
            Some(Arm::Timeout { commit: false }),
        ),
        ("unanswered, committed", Some(Arm::Timeout { commit: true })),
        ("stop after the acknowledged write", Some(Arm::Pass)),
    ];
    let volumes: [(&str, Volume); 2] = [
        ("a damaged suffix block", || {
            let (store, media, _) = warm_volume_with(true);
            (store, media)
        }),
        ("an insert past the limits", limit_volume),
    ];
    let rows = volumes
        .iter()
        .flat_map(|volume| arms.iter().map(move |arm| (volume, arm)));
    let key = Key::Shard(crate::storage::store_tests::shard());
    let floor = Err(StoreError::Regression(Regression::Checkpoint(
        crate::storage::store_tests::shard(),
    )));
    for ((class, volume), (arm_name, arm)) in rows {
        let (row, arm) = (format!("{class}, {arm_name}"), *arm);
        let (store, media) = volume();
        let registry = own_holds();
        let world = (&store, &registry, &media);
        let named = shard_now(&store).checkpoint.expect("a named checkpoint");
        let gate = HostGate::qualified();
        let log = MemLog::default();
        let floored = || an_older_checkpoint_at_the_next_version_reads(&store, &log, named);
        assert_eq!(floored(), Ok(()), "{row}: an empty log holds no floor");
        let mut refusing = reopened(&store, &log);
        let bumped = incarnation_through(
            world,
            &mut refusing,
            Run::owner(),
            |brought, read, _, logged, given| {
                let Err(unbrought) = brought else {
                    panic!("{row}: the damaged load reached Live");
                };
                let read = read.expect("a restart returns its committed read");
                assert_eq!(floored(), floor, "{row}: the bump adopted the checkpoint");
                let Some(arm) = arm else {
                    return read.version();
                };
                store.schedule(arm);
                let fallen = fall_back(&gate, unbrought, logged, given, &mut {
                    crate::failover::report::RecoveryStatus::NO_ATTEMPT
                });
                match arm {
                    Arm::Pass => {
                        assert!(matches!(fallen, Fallback::Dropped(_)), "{row}: {fallen:?}")
                    }
                    _ => assert_eq!(fallen, Fallback::Refused(StoreError::Unknown), "{row}"),
                }
                read.version()
            },
        );
        drop(refusing);
        let committed = matches!(arm, Some(Arm::Timeout { commit: true } | Arm::Pass));
        let mut next = reopened(&store, &log);
        let first = next.read::<ShardRecord>(key);
        let first = first.unwrap_or_else(|error| panic!("{row}: the reopened read {error:?}"));
        let (after, clear) = match committed {
            true => (None, bumped.next().expect("the clear's version")),
            false => (Some(named), bumped),
        };
        assert_eq!(
            (first.value().checkpoint, first.version(), next.alarm()),
            (after, clear, Alarm::Clear),
            "{row}: the first read of the client reopened from the log"
        );
        assert_eq!(floored(), floor, "{row}: the reopened log keeps the floor");
        if !committed {
            incarnation_through(
                world,
                &mut next,
                Run::owner(),
                |brought, read, _, logged, given| {
                    let Err(unbrought) = brought else {
                        panic!("{row}: an incarnation opened under the named checkpoint");
                    };
                    let named = Some(named);
                    assert_eq!(read.and_then(|read| read.value().checkpoint), named);
                    let fallen = fall_back(&gate, unbrought, logged, given, &mut {
                        crate::failover::report::RecoveryStatus::NO_ATTEMPT
                    });
                    assert!(matches!(fallen, Fallback::Dropped(_)), "{row}: {fallen:?}");
                },
            );
            next = reopened(&store, &log);
            let first = next
                .read::<ShardRecord>(key)
                .map(|read| read.value().checkpoint);
            assert_eq!((first, next.alarm()), (Ok(None), Alarm::Clear), "{row}");
        }
        let at = commits(&store);
        incarnation_through(world, &mut next, Run::owner(), |brought, read, _, _, _| {
            assert_eq!(read.and_then(|read| read.value().checkpoint), None, "{row}");
            let Ok(owner) = brought else {
                panic!("{row}: the cold incarnation ended short of Live");
            };
            assert_eq!(owner.readiness(), Readiness::Live, "{row}");
            assert_eq!(owner.recovery_report().warm.installed, 0, "{row}");
        });
        assert_eq!(
            commits(&store),
            at + 2,
            "{row}: the cold bump and the close behind its page fences"
        );
        assert_eq!(next.alarm(), Alarm::Clear, "{row}");
        assert_eq!(
            floored(),
            floor,
            "{row}: the cold tenure's log keeps the floor"
        );
        no_version_behind_the_first_clear_names_a_checkpoint(&store, &row);
    }
}

#[test]
fn a_clear_parked_at_the_store_lands_on_either_side_of_the_next_bump_and_the_run_ends_cold() {
    use crate::host::recover_tests::ended;
    use crate::storage::store::Outcome;
    use crate::storage::store::sim::{Arm, Point, hooked};
    let gate = HostGate::qualified();
    for (row, point) in [
        ("before the bump", Point::BeforeWrite),
        ("after the bump", Point::AfterWrite),
    ] {
        let (store, media, _) = warm_volume_with(true);
        let registry = own_holds();
        let world = (&store, &registry, &media);
        let before = shard_now(&store);
        let key = Key::Shard(before.shard);
        incarnation(world, |brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("{row}: the damaged load reached Live");
            };
            store.schedule(Arm::Hold);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            assert_eq!(fallen, Fallback::Refused(StoreError::Unknown), "{row}");
        });
        let named = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        let cleared = cleared(named, named.attempts);
        let parked = store.0.borrow().parked().len();
        assert_eq!((shard_now(&store), parked), (named, 1), "{row}");
        let released = std::rc::Rc::new(RefCell::new(Vec::new()));
        let release = {
            let (store, released) = (store.clone(), released.clone());
            move || *released.borrow_mut() = store.release()
        };
        let releasing = hooked(&store, key, point, release);
        let mut next = Client::open(releasing, MemLog::default()).unwrap();
        let at = commits(&store);
        if point == Point::BeforeWrite {
            let (arena, clock) = (arena_with(16, 9), Ticking::default());
            let owner = Identity::owner();
            let (disk, _control) = host_over(&registry, &media, owner.pair);
            let (exit, _device) = ended(restarted_through(
                owner,
                (&mut next, reached_over(&store)),
                (disk, &arena, &clock),
                Box::new(ZeroClock),
                &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT },
            ));
            assert!(
                matches!(released.borrow()[..], [Outcome::Committed(_)]),
                "{row}: {:?}",
                released.borrow()
            );
            assert!(matches!(exit, Exit::Held { .. }), "{row}: {exit:?}");
            assert_eq!(
                (shard_now(&store), commits(&store)),
                (cleared, at + 1),
                "{row}: the refused bump leaves the clear the newest version"
            );
        } else {
            incarnation_through(
                world,
                &mut next,
                Run::owner(),
                |brought, read, _, next, given| {
                    assert!(
                        matches!(
                            released.borrow()[..],
                            [Outcome::NotCommitted(Refusal::Condition)]
                        ),
                        "{row}: {:?}",
                        released.borrow()
                    );
                    let Err(unbrought) = brought else {
                        panic!("{row}: an incarnation opened under the named checkpoint");
                    };
                    let read = read.expect("a restart returns its committed read");
                    assert_eq!(read.value().checkpoint, before.checkpoint, "{row}");
                    let fallen = fall_back(&gate, unbrought, next, given, &mut {
                        crate::failover::report::RecoveryStatus::NO_ATTEMPT
                    });
                    assert!(matches!(fallen, Fallback::Dropped(_)), "{row}: {fallen:?}");
                },
            );
            assert_eq!(commits(&store), at + 2, "{row}: the bump and one drop");
        }
        assert_eq!(store.0.borrow().parked().len(), 0, "{row}");
        let cold = the_next_incarnation_opens_cold(world, row);
        assert_eq!(cold.checkpoint, None, "{row}");
        no_version_behind_the_first_clear_names_a_checkpoint(&store, row);
    }
}

#[test]
fn a_read_of_another_shard_at_the_same_tenure_drops_nothing() {
    use crate::failover::records::Record;
    use crate::storage::store::{Outcome, Store, Write};
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let gate = HostGate::qualified();
    let own = crate::storage::store_tests::shard();
    let other = crate::net::ownership::Shard::new(own.get() + 1).unwrap();
    let key = Key::Shard(other);
    let seed = ShardRecord {
        shard: other,
        ..crate::storage::store_tests::record()
    };
    client(&store).create_shard(seed).expect("the second shard");
    incarnation((&store, &registry, &media), |brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let read = read.expect("a restart returns its committed read");
        let twin = ShardRecord {
            shard: other,
            ..*read.value()
        };
        let expect = store.0.borrow().current(&key).unwrap().version;
        let write = Write::Exact {
            expect,
            value: twin.encode(),
        };
        let outcome = store.clone().write(&key, &write);
        assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
        let foreign = client(&store)
            .read::<ShardRecord>(key)
            .expect("the second shard's read");
        assert_eq!(*foreign.value(), twin);
        let at = (commits(&store), store.0.borrow().commit_count(&key));
        let decided = unbrought.decided().expect("the bring-up's verdict");
        unbrought.name(foreign.clone());
        assert_eq!(
            super::verdict(unbrought).map(|decided| decided.verdict()),
            None,
            "no verdict is taken over another shard's read"
        );
        unbrought.decide(super::Decided {
            verdict: Verdict::Drop,
            read: foreign,
        });
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert_eq!(
            fallen,
            Fallback::Kept,
            "a verdict of drop bound to the other shard's read reaches the shard comparison"
        );
        let after = (commits(&store), store.0.borrow().commit_count(&key));
        assert_eq!(after, at);
        let after = client(&store).read::<ShardRecord>(key).unwrap();
        assert_eq!(*after.value(), twin, "the other shard keeps its checkpoint");
        unbrought.name(read.clone());
        unbrought.decide(decided);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    });
}

/// A store that holds what the store it stands over holds, under the same namespace, and reports another
/// instance, as two store directories of one namespace do.
struct Apart(Shared);

impl Store for Apart {
    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.0.read(key)
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        self.0.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn instance(&self) -> crate::storage::store::Instance {
        crate::storage::store::Instance::directory(1, 7)
    }

    fn limit(&self, key: &Key) -> usize {
        self.0.limit(key)
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

/// A saved verdict counts beside the read it was taken over alone. `Unbrought::custody` is public, so an owner
/// whose stored read comes from another store can stand beside the verdict the bring-up saved. Two stores hold
/// the shard's record at one version and value, and the reads of the two compare equal. The verdict `Drop` was
/// saved over the first store's read; beside the second store's read the fallback answers `Kept`, sends no
/// request to either store, and the second store's record keeps its bytes, though the fallback's client stands
/// over the second store and would commit the drop. The first store's own read beside the same verdict then
/// drops.
#[test]
fn a_verdict_saved_over_one_store_s_read_drops_nothing_beside_an_equal_read_of_another_store() {
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let gate = HostGate::qualified();
    let key = Key::Shard(crate::storage::store_tests::shard());
    let none = || crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    incarnation((&store, &registry, &media), |brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let read = read.expect("a restart returns its committed read");
        let decided = unbrought.decided().expect("the bring-up's verdict");
        assert_eq!(
            decided.verdict(),
            Verdict::Drop,
            "premise: the saved verdict drops"
        );
        let second = copy_of(&store);
        let mut other = Client::open(Apart(second.clone()), MemLog::default()).unwrap();
        let foreign = other
            .read::<ShardRecord>(key)
            .expect("the second store's read");
        assert!(
            foreign == *read && !foreign.of_one_store(read),
            "premise: the two stores' reads are equal in key, version and value, and of two instances"
        );
        let stood = second.0.borrow().current(&key).cloned();
        let asked = (store.0.borrow().asked(), second.0.borrow().asked());
        unbrought.name(foreign);
        let fallen = fall_back(&gate, unbrought, &mut other, given, &mut none());
        let sent = (store.0.borrow().asked(), second.0.borrow().asked());
        let kept = second.0.borrow().current(&key).cloned() == stood;
        assert_eq!(
            (fallen, sent, kept, other.alarm()),
            (
                Fallback::Kept,
                asked,
                true,
                crate::storage::store::Alarm::Clear
            ),
            "the verdict of the first store's read beside the second store's equal read: the fallback's answer, \
             the requests each store has received, whether the second store's record keeps its bytes, and the \
             alarm of the second store's client"
        );
        unbrought.name(read.clone());
        unbrought.decide(decided);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut none());
        assert!(
            matches!(fallen, Fallback::Dropped(_)),
            "the first store's own read beside its verdict: {fallen:?}"
        );
    });
}

pub(super) fn overlong_volume() -> (Shared, Media) {
    let end = crate::storage::warm_sim::region() + 1;
    let (store, media, _) = warm_volume_holding((1, end), false, |replace, _| vec![replace]);
    (store, media)
}

#[test]
fn a_suffix_recorded_past_its_region_drops_when_every_read_passes_and_holds_behind_one_failed_read()
{
    use crate::storage::warm_sim::{block_unit, region, row_unit};
    const SHORT: Fault = Fault::Short { units: 0 };
    let gate = HostGate::qualified();
    let lap = region();
    assert!(
        lap > 2,
        "the region holds two blocks above the certified end"
    );
    let (inside, next) = (block_unit(lap + 1), block_unit(lap + 2));
    let named = shard_now(&overlong_volume().0).checkpoint;
    let row = row_unit(named.expect("the record names a checkpoint"), 0);
    let rows: [(&str, Faults<'_>, (u32, u64)); 6] = [
        ("every read passes", &[], (0, 0)),
        ("a status failure of one block", &[(inside, STATUS)], (0, 1)),
        ("a short read of one block", &[(inside, SHORT)], (0, 1)),
        (
            "a status failure and a short read of two blocks",
            &[(inside, STATUS), (next, SHORT)],
            (0, 2),
        ),
        (
            "a status failure of a checkpoint unit",
            &[(row, STATUS)],
            (1, 0),
        ),
        (
            "a status failure of a checkpoint unit and of one block",
            &[(row, STATUS), (inside, STATUS)],
            (1, 1),
        ),
    ];
    for (name, faults, unread) in rows {
        let (store, media) = overlong_volume();
        let registry = own_holds();
        let before = shard_now(&store);
        let (written, at) = (media.borrow().clone(), commits(&store));
        let world = (&store, &registry, &media);
        let run = Run {
            faults,
            ..Run::owner()
        };
        let restarting = &mut client(&store);
        let fallen = incarnation_through(world, restarting, run, |brought, _, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("{name}: the overlong suffix loaded");
            };
            let owner = owner(unbrought);
            let warm = owner.recovery_report().warm;
            assert_eq!(warm.suffix_overlong, 1, "{name}");
            assert_eq!((warm.unread_units, warm.suffix_missed), unread, "{name}");
            let first = |count: u64, at: u64| match count {
                0 => "-".to_owned(),
                _ => at.to_string(),
            };
            let account = match unread {
                (0, 0) => String::new(),
                (units, blocks) => format!(
                    " unread_units={units} first_unread_unit={} unread_blocks={blocks} first_unread_lsn={} \
                     disputed_units=0 disputed_blocks=0",
                    first(u64::from(units), 1),
                    first(blocks, lap + 1)
                ),
            };
            assert_eq!(
                (owner.open_reason().to_string())
                    .split(" second_reads=")
                    .next(),
                Some(&format!("LoadRefusal::Unreadable cause=Saved{account}")[..]),
                "{name}"
            );
            assert_eq!(
                *media.borrow(),
                written,
                "{name}: the load wrote the device"
            );
            assert_eq!(commits(&store), at + 1, "{name}: the bump alone");
            fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            })
        });
        let after = shard_now(&store);
        if unread != (0, 0) {
            assert_eq!(fallen, Fallback::Held(Held::Unread), "{name}");
            let bumped = ShardRecord {
                attempts: before.attempts + 1,
                ..before
            };
            assert_eq!(
                (after, commits(&store)),
                (bumped, at + 1),
                "{name}: a failed read inside the region holds"
            );
            assert_eq!(
                *media.borrow(),
                written,
                "{name}: the hold wrote the device"
            );
            continue;
        }
        assert!(matches!(fallen, Fallback::Dropped(_)), "{name}: {fallen:?}");
        assert_eq!(commits(&store), at + 2, "{name}: the drop is one write");
        assert_eq!(after.checkpoint, None, "{name}");
        the_next_incarnation_opens_cold(world, name);
    }
}

fn page_commits(store: &Shared) -> Vec<usize> {
    let record = shard_now(store);
    let store = store.0.borrow();
    (0..record.pages.get())
        .map(|page| store.commit_count(&Key::Page(record.shard, page)))
        .collect()
}

fn each_page_holds_the_tenures_own_acknowledged_fence(
    fencing: &crate::storage::page_coverage::Fencing,
    session: u64,
    (store, ahead): (&Shared, &[usize]),
) -> Result<(), String> {
    use crate::failover::records::{CoveragePage, Record};
    let record = shard_now(store);
    let store = store.0.borrow();
    for (page, ahead) in (0..record.pages.get()).zip(ahead) {
        let key = Key::Page(record.shard, page);
        let commits = store.commit_count(&key);
        let stored = store.current(&key).expect("a stored page");
        let fence = CoveragePage::decode(&stored.value).unwrap().fence;
        let known = fencing
            .known(page)
            .map(|read| (read.version(), read.value().fence));
        let acknowledged = store.acknowledged(&key).last() == Some(&commits);
        let fenced = fence == session
            && commits == ahead + 1
            && acknowledged
            && known == Some((stored.version, fence));
        if !fenced {
            return Err(format!(
                "page {page}: no acknowledged fence of the tenure's own session: fence {fence}, \
                 {ahead} commits ahead of the tenure and {commits} behind its fencing, \
                 acknowledged {acknowledged}, known {known:?}"
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColdCoverage {
    Fenced,
    Empty,
    ReadAsFenced,
}

fn a_prior_invalidation_blocks_a_later_fill(
    (store, media): (Shared, Media),
    cold: ColdCoverage,
) -> Result<(), String> {
    use crate::storage::page_coverage::{Coverage, Fencing};
    use crate::storage::warm_sim::{acknowledged_invalidation, object_key};
    let registry = own_holds();
    let gate = HostGate::qualified();
    acknowledged_invalidation(&store, object_key(1));
    let pages = page_commits(&store);
    let fallen = incarnation((&store, &registry, &media), |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        })
    });
    if !matches!(fallen, Fallback::Dropped(_)) {
        return Err(format!("the fallback ended {fallen:?}"));
    }
    let record = shard_now(&store);
    let dropped = page_commits(&store);
    for (page, (before, commits)) in pages.iter().zip(&dropped).enumerate() {
        if *commits != before + 1 {
            return Err(format!(
                "page {page}: {before} commits before the tenure, {commits} after its drop"
            ));
        }
    }
    let unfenced = copy_of(&store);
    incarnation((&store, &registry, &media), |brought, read, _, _| {
        let Ok(owner) = brought else {
            panic!("the cold incarnation ended short of Live");
        };
        let session = owner.tenure().get();
        let mut adopted = None;
        if cold == ColdCoverage::ReadAsFenced {
            let read = read.expect("a restart returns its committed read");
            let mut unwritten = Fencing::new(read.value(), owner.tenure(), 4).expect("a fencing");
            for page in 0..record.pages.get() {
                unwritten.read_as_fenced(&mut client(&unfenced), page);
            }
            assert!(unwritten.coverage().is_some(), "every page reads as fenced");
            adopted = Some(unwritten);
        }
        let fencing = owner.coverage_mut().expect("the installed fencing");
        if cold == ColdCoverage::Empty {
            fencing.replace_coverage(Coverage::of_pages(record.pages, &[]));
        }
        let (fencing, pages) = match &adopted {
            Some(adopted) => (adopted, &unfenced),
            None => (&*fencing, &store),
        };
        each_page_holds_the_tenures_own_acknowledged_fence(fencing, session, (pages, &dropped))?;
        let version = CacheVersion(0);
        if fencing.admits(&object_key(1), version) {
            return Err("the cold incarnation admits a fill the invalidation covers".to_owned());
        }
        match fencing.admits(&object_key(3), version) {
            true => Ok(()),
            false => Err("the cold incarnation refuses an uncovered key".to_owned()),
        }
    })
}

#[test]
fn an_invalidation_acknowledged_before_the_fallback_blocks_a_later_fill_and_the_drop_writes_no_page()
 {
    let (store, media, _) = warm_volume_with(true);
    let volumes = [(store, media), limit_volume(), other_encoding_volume()];
    for (at, volume) in volumes.into_iter().enumerate() {
        assert_eq!(
            a_prior_invalidation_blocks_a_later_fill(volume, ColdCoverage::Fenced),
            Ok(()),
            "volume {at}"
        );
    }
}

#[test]
fn negative_control_a_cold_incarnation_over_an_empty_coverage_admits_a_covered_fill() {
    let (store, media, _) = warm_volume_with(true);
    assert_eq!(
        a_prior_invalidation_blocks_a_later_fill((store, media), ColdCoverage::Empty),
        Err("the cold incarnation admits a fill the invalidation covers".to_owned())
    );
}

#[test]
fn negative_control_a_cold_incarnation_that_reads_its_pages_as_fenced_fails_the_fence_check() {
    let (store, media, _) = warm_volume_with(true);
    let read_as_fenced =
        a_prior_invalidation_blocks_a_later_fill((store, media), ColdCoverage::ReadAsFenced);
    let refused = read_as_fenced.expect_err("pages read as fenced pass the fence check");
    assert!(
        refused.starts_with("page 0: no acknowledged fence of the tenure's own session"),
        "{refused}"
    );
}

pub(crate) fn limit_volume() -> (Shared, Media) {
    use crate::storage::warm_sim::past_limits;
    let (store, media, _) = warm_volume_holding((1, 1), false, |replace, captured| {
        vec![past_limits(replace, captured, false)]
    });
    (store, media)
}

/// The tenure checkpoints objects `1..=4` under a 16-byte metadata cap and a body cap of `3 * IO_UNIT` bytes.
pub(crate) fn capped_volume() -> (Shared, Media) {
    use crate::host::serve::tests::content;
    use crate::storage::warm_sim::{CAPS, object_key, shard_store, tenure_a_with};
    let large = [&object_key(2)[..4], &[0x5a; 5000][..]].concat();
    CAPS.set(Some((16, 3 * IO_UNIT)));
    let a = tenure_a_with(4, |n| match n {
        2 => large.clone(),
        n => content(n, n),
    });
    CAPS.set(None);
    let units = |entry: &crate::storage::CaptureEntry| {
        (entry.extents.iter())
            .map(|bits| crate::storage::ExtentLocator::from_bits(*bits).len_units())
            .collect::<Vec<_>>()
    };
    let held: Vec<_> = a.entries.iter().map(units).collect();
    let mut sorted = held.clone();
    sorted.sort();
    assert_eq!(sorted, [vec![1], vec![1], vec![1], vec![2]], "{held:?}");
    (shard_store(a.named, false), a.media)
}

pub(crate) const LIMIT_ROWS: [(Volume, &str); 2] = [
    (limit_volume, "LoadRefusal::StaleWrite cause=Limit"),
    (capped_volume, "LoadRefusal::Unrestorable cause=Limit"),
];

/// The suffix's REPLACE carries a new entry of two extents, and this storage's largest record takes one. The load
/// reaches `Live` with the checkpoint's other three objects and classifies the oversized INSERT as `suffix_wide`.
#[test]
fn a_suffix_insert_of_two_extents_stays_out_of_an_installed_load_and_the_recovery_report_counts_it()
{
    use crate::storage::warm_sim::past_limits;
    let (store, media, _) = warm_volume_holding((1, 1), false, |replace, captured| {
        vec![past_limits(replace, captured, true)]
    });
    let registry = own_holds();
    let warm = incarnation((&store, &registry, &media), |brought, _, _, _| {
        let Ok(owner) = brought else {
            panic!("the load ended short of Live");
        };
        owner.recovery_report().warm
    });
    assert_eq!(
        (warm.suffix_wide, warm.installed, warm.cause),
        (1, 3, None),
        "four objects in the checkpoint, one replaced, and the replacement left out: {warm:?}"
    );
    assert_eq!((warm.suffix_dropped, warm.suffix_damage), (0, 0));
}

#[test]
fn each_limit_class_prints_its_cause_drops_once_and_the_next_incarnation_opens_cold() {
    let gate = HostGate::qualified();
    for (at, (volume, reason)) in LIMIT_ROWS.into_iter().enumerate() {
        let reason = &format!("row {at}: {reason}")[..];
        let (store, media) = volume();
        assert_eq!(shard_now(&store).reach, Reach::Shared, "{reason}");
        let registry = own_holds();
        let before = shard_now(&store);
        let fallen = incarnation((&store, &registry, &media), |brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("{reason}: the load reached Live");
            };
            let owner = owner(unbrought);
            let opened = owner.open_reason().to_string();
            assert_eq!(format!("row {at}: {opened}"), reason);
            fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            })
        });
        assert!(
            matches!(fallen, Fallback::Dropped(_)),
            "{reason}: {fallen:?}"
        );
        let cold = the_next_incarnation_opens_cold((&store, &registry, &media), reason);
        assert_eq!(cold, cleared(before, before.attempts + 2), "{reason}");
    }
}

pub(super) fn other_encoding_volume() -> (Shared, Media) {
    other_encoding_block().0
}

pub(super) fn other_encoding_block() -> ((Shared, Media), u32) {
    removal_block(crate::storage::device::BlockWrite::Sealed)
}

fn removal_block(write: crate::storage::device::BlockWrite) -> ((Shared, Media), u32) {
    use crate::host::serve::tests::content;
    use crate::storage::warm_sim::{
        append_suffix_as, block_unit, object_key, removal_of, shard_store, tenure_a_with,
    };
    let a = tenure_a_with(4, |n| content(n, n));
    let records = shard_store(a.named, false);
    let entry = (a.entries.iter()).find(|entry| entry.key == object_key(2));
    let removal = removal_of(entry.expect("the checkpoint holds object 2"));
    let appended = append_suffix_as(&records, (0, write), &[removal], false);
    assert!(appended.unreserved.is_none(), "the suffix reserves");
    let [(lsn, bytes)] = &appended.blocks[..] else {
        panic!("one block");
    };
    let at = block_unit(*lsn) as usize * IO_UNIT;
    a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(bytes);
    ((records, a.media), block_unit(*lsn))
}

#[test]
fn a_suffix_block_of_the_other_encoding_drops_through_the_clear_and_the_next_incarnation_opens_cold()
 {
    let gate = HostGate::qualified();
    let (store, media) = other_encoding_volume();
    let registry = own_holds();
    let before = shard_now(&store);
    assert!(before.checkpoint.is_some(), "the record names a checkpoint");
    let fallen = incarnation((&store, &registry, &media), |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the load reached Live");
        };
        let owner = owner(unbrought);
        assert_eq!(
            owner.open_reason().to_string(),
            "LoadRefusal::OtherEncoding cause=Limit"
        );
        fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        })
    });
    assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    let cold = the_next_incarnation_opens_cold((&store, &registry, &media), "the other encoding");
    assert_eq!(cold, cleared(before, before.attempts + 2));
}

#[test]
fn over_a_block_of_the_other_encoding_an_unread_device_holds_and_a_stale_authority_clears_nothing()
{
    let gate = HostGate::qualified();
    let ((store, media), block) = other_encoding_block();
    let registry = own_holds();
    let before = shard_now(&store);
    let world = (&store, &registry, &media);
    let fallen = incarnation_failing(world, Some(block), |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the load reached Live");
        };
        let owner = owner(unbrought);
        assert_eq!(
            owner.volume_metadata_outcome(),
            MetadataOutcome::Unloadable(LoadRefusal::Unreadable)
        );
        let warm = owner.recovery_report().warm;
        assert_eq!(
            (warm.cause, warm.unread_units, warm.suffix_missed),
            (None, 0, 1),
            "the failed read is the one missed block and records no cause"
        );
        assert_eq!((warm.suffix_overlong, warm.cold_root), (0, true));
        fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        })
    });
    assert_eq!(fallen, Fallback::Held(Held::Cause));
    let unread = ShardRecord {
        attempts: before.attempts + 1,
        ..before
    };
    assert_eq!(shard_now(&store), unread, "an unread device holds");
    let reason = "LoadRefusal::OtherEncoding cause=Limit";
    a_takeover_and_the_drop_on_one_read_version_commit_one(other_encoding_volume(), reason, false);
}

fn a_takeover_and_the_drop_on_one_read_version_commit_one(
    (store, media): (Shared, Media),
    reason: &str,
    drop_first: bool,
) {
    let gate = HostGate::qualified();
    let registry = own_holds();
    let before = shard_now(&store);
    let successor = before.standby.expect("the named standby");
    let world = (&store, &registry, &media);
    let key = Key::Shard(before.shard);
    let lost = StoreError::Refused(Refusal::Condition);
    incarnation(world, |brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("{reason}: the load reached Live");
        };
        let owner = owner(unbrought);
        assert_eq!(owner.open_reason().to_string(), reason);
        let read = read.expect("a restart returns its committed read");
        let target = crate::failover::retire::Target::of(read.value());
        let mut standby = client(&store);
        let current = standby.read::<ShardRecord>(key).expect("the record");
        assert_eq!(
            current.version(),
            read.version(),
            "{reason}: the takeover and the drop hold one read version"
        );
        let at = commits(&store);
        let mut take_over = || standby.take_over(&current, target, successor).map(drop);
        let (taken, fallen) = if drop_first {
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            (take_over(), fallen)
        } else {
            (
                take_over(),
                fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                    crate::failover::report::RecoveryStatus::NO_ATTEMPT
                }),
            )
        };
        assert_eq!(commits(&store), at + 1, "{reason}: one of the two commits");
        if drop_first {
            assert!(
                matches!(fallen, Fallback::Dropped(_)),
                "{reason}: {fallen:?}"
            );
            assert_eq!(taken, Err(lost), "{reason}: the stale takeover");
        } else {
            assert_eq!(taken, Ok(()), "{reason}");
            assert_eq!(fallen, Fallback::Refused(lost), "{reason}");
        }
    });
    let after = shard_now(&store);
    if !drop_first {
        let taken = ShardRecord {
            owner: successor,
            standby: None,
            attempts: before.attempts + 2,
            ..before
        };
        assert_eq!(after, taken, "{reason}: a superseded tenure clears nothing");
        return;
    }
    let cleared = cleared(before, before.attempts + 1);
    assert_eq!(after, cleared, "{reason}: the drop committed");
    let mut standby = client(&store);
    let current = standby
        .read::<ShardRecord>(key)
        .expect("the cleared record");
    let target = crate::failover::retire::Target::of(current.value());
    let taken = standby.take_over(&current, target, successor);
    assert!(taken.is_ok(), "{reason}: a takeover on the cleared version");
    let taken = ShardRecord {
        owner: successor,
        standby: None,
        attempts: cleared.attempts + 1,
        ..cleared
    };
    assert_eq!(shard_now(&store), taken, "{reason}");
    let run = Run {
        identity: Identity::standby(),
        ..Run::owner()
    };
    let restarting = &mut client(&store);
    incarnation_through(world, restarting, run, |brought, read, cold, _, _| {
        let read = read.expect("a restart returns its committed read");
        let bumped = ShardRecord {
            attempts: taken.attempts + 1,
            ..taken
        };
        assert_eq!(*read.value(), bumped, "{reason}");
        let Ok(owner) = brought else {
            panic!("{reason}: the successor ended short of Live");
        };
        assert_eq!(
            (owner.readiness(), owner.volume_metadata_outcome()),
            (Readiness::Live, MetadataOutcome::Open),
            "{reason}"
        );
        assert_eq!(owner.recovery_report().warm.installed, 0, "{reason}");
        assert_eq!(crate::storage::owner_fixture::residents(cold), 0);
    });
}

#[test]
fn of_a_takeover_and_the_drop_of_each_limit_class_one_commits_and_a_takeover_behind_the_drop_opens_cold()
 {
    let rows: [(&str, Volume, &[bool]); 2] = [
        (
            "LoadRefusal::StaleWrite cause=Limit",
            limit_volume,
            &[false, true],
        ),
        (
            "LoadRefusal::OtherEncoding cause=Limit",
            other_encoding_volume,
            &[true],
        ),
    ];
    for (reason, volume, orders) in rows {
        for drop_first in orders {
            a_takeover_and_the_drop_on_one_read_version_commit_one(volume(), reason, *drop_first);
        }
    }
}

fn clock_and_limit_volume(clock_first: bool) -> (Shared, Media) {
    use crate::storage::warm_sim::clock_and_limit;
    let (store, media, _) = warm_volume_holding((1, 1), false, |replace, captured| {
        clock_and_limit(replace, captured, clock_first)
    });
    (store, media)
}

#[test]
fn a_load_with_one_entry_refused_for_the_clock_and_one_for_a_limit_holds_in_either_order() {
    let gate = HostGate::qualified();
    for clock_first in [true, false] {
        let (store, media) = clock_and_limit_volume(clock_first);
        let registry = own_holds();
        let before = shard_now(&store);
        let (reason, fallen) = incarnation((&store, &registry, &media), |brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("the load reached Live");
            };
            let owner = owner(unbrought);
            let reason = owner.open_reason().to_string();
            (
                reason,
                fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                    crate::failover::report::RecoveryStatus::NO_ATTEMPT
                }),
            )
        });
        assert_eq!(
            reason, "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=BackwardStep",
            "clock first {clock_first}: the entry the clock refuses decides the load's cause"
        );
        assert!(
            matches!(fallen, Fallback::Held(Held::Cause)),
            "clock first {clock_first}: the fallback holds on the cause: {fallen:?}"
        );
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        assert_eq!(
            shard_now(&store),
            bumped,
            "clock first {clock_first}: the hold leaves the record unchanged but for its bump"
        );
    }
}

#[test]
fn under_an_untrusted_recovery_clock_a_damaged_suffix_drops_and_the_cold_successor_reaches_live() {
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let gate = HostGate::qualified();
    let before = shard_now(&store);
    let world = (&store, &registry, &media);
    let untrusted = ScriptedClock::untrusted();
    let fallen = incarnation_clocked(world, None, untrusted, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let owner = owner(unbrought);
        assert_eq!(
            owner.open_reason().to_string(),
            "LoadRefusal::StaleWrite cause=Saved"
        );
        fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        })
    });
    assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    incarnation_clocked(
        world,
        None,
        ScriptedClock::untrusted(),
        |brought, _, cold, _| {
            let Ok(owner) = brought else {
                panic!("the cold incarnation ended short of Live");
            };
            assert_eq!(
                (owner.readiness(), owner.volume_metadata_outcome()),
                (Readiness::Live, MetadataOutcome::Open)
            );
            let report = owner.recovery_report();
            assert_eq!(report.warm.installed, 0);
            assert_eq!(crate::storage::owner_fixture::residents(cold), 0);
        },
    );
    assert_eq!(shard_now(&store), cleared(before, before.attempts + 2));
}

#[test]
fn under_an_untrusted_recovery_clock_an_intact_warm_load_refuses_for_the_clock_and_holds() {
    let (store, media) = warm_volume();
    let registry = own_holds();
    let gate = HostGate::qualified();
    let before = shard_now(&store);
    let world = (&store, &registry, &media);
    let untrusted = ScriptedClock::untrusted();
    let (reason, fallen) = incarnation_clocked(world, None, untrusted, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the load reached Live under an untrusted clock");
        };
        let owner = owner(unbrought);
        let reason = owner.open_reason().to_string();
        (
            reason,
            fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            }),
        )
    });
    assert_eq!(
        reason,
        "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=NoSnapshot"
    );
    assert_eq!(fallen, Fallback::Held(Held::Cause));
    assert_eq!(
        shard_now(&store),
        ShardRecord {
            attempts: before.attempts + 1,
            ..before
        }
    );
}

const CANDIDATE: usize = 2 * IO_UNIT;

fn a_whole_longer_root(media: &Media) {
    let whole = crate::storage::wide_root(CANDIDATE as u32, false, crate::storage::Slot::B);
    media.borrow_mut()[CANDIDATE..2 * CANDIDATE].copy_from_slice(&whole);
}

fn sealed_damaged_volume(wide: bool) -> (Shared, Media) {
    let (store, media, _) = warm_volume_with(true);
    if wide {
        a_whole_longer_root(&media);
    }
    (store, media)
}

#[test]
fn on_a_sealed_area_a_damaged_suffix_beside_a_whole_longer_root_keeps_the_checkpoint_named() {
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    let gate = HostGate::qualified();
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for wide in [true, false] {
        let (store, media) = sealed_damaged_volume(wide);
        let registry = own_holds();
        let before = shard_now(&store);
        let world = (&store, &registry, &media);
        let fallen = incarnation(world, |brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("a longer root {wide}: the load reached Live");
            };
            let owner = owner(unbrought);
            assert_eq!(
                owner.open_reason().to_string(),
                "LoadRefusal::StaleWrite cause=Saved",
                "a longer root {wide}"
            );
            assert_eq!(owner.recovery_report().warm.cold_root, !wide);
            fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            })
        });
        if wide {
            assert_eq!(fallen, Fallback::Held(Held::Root));
            let bumped = ShardRecord {
                attempts: before.attempts + 1,
                ..before
            };
            assert_eq!(shard_now(&store), bumped);
            continue;
        }
        assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
        the_next_incarnation_opens_cold(world, "a damaged suffix on a sealed area");
    }
}

#[test]
fn on_a_sealed_area_a_loss_or_a_withdrawal_with_a_cold_root_read_in_flight_keeps_the_checkpoint_named()
 {
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    let gate = HostGate::qualified();
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let last = (2 * CANDIDATE / IO_UNIT) as u32;
    for (cut, unit, nth) in [
        (Cut::Gone, last, 1),
        (Cut::Health, last, 1),
        (Cut::Gone, 0, 2),
        (Cut::Health, 0, 2),
        (Cut::Gone, 0, 3),
        (Cut::Health, 0, 3),
        (Cut::Clock, 0, 3),
    ] {
        let row = format!("{cut:?} with read {nth} of unit {unit} in flight");
        let (store, media) = sealed_damaged_volume(false);
        let registry = own_holds();
        let before = shard_now(&store);
        let world = (&store, &registry, &media);
        let run = Run {
            cut: Some((unit, nth, cut)),
            ..Run::owner()
        };
        let restarting = &mut client(&store);
        let (fallen, state) =
            incarnation_through(world, restarting, run, |brought, _, _, _, given| {
                let Err(unbrought) = brought else {
                    panic!("{row}: the load reached Live");
                };
                let owner = owner(unbrought);
                let (outcome, warm) = (
                    owner.volume_metadata_outcome(),
                    owner.recovery_report().warm,
                );
                assert!(
                    !matches!(outcome, MetadataOutcome::Unloadable(_)) && !warm.cold_root,
                    "{row}: no refusal as the outcome and no cold answer: {outcome:?} {warm:?}"
                );
                let state = owner.readiness();
                let at = commits(&store);
                let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                    crate::failover::report::RecoveryStatus::NO_ATTEMPT
                });
                assert_eq!(commits(&store), at, "{row}: no store commit");
                (fallen, state)
            });
        assert_eq!(fallen, Fallback::Held(Held::Outcome), "{row}");
        assert!(
            matches!(state, Readiness::Withheld | Readiness::Closed),
            "{row}: {state:?}"
        );
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        assert_eq!(
            shard_now(&store),
            bumped,
            "{row}: the checkpoint stays named"
        );
    }
}

#[test]
fn a_device_loss_the_owner_observes_behind_a_verdict_of_drop_keeps_the_checkpoint_named() {
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    let gate = HostGate::qualified();
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for behind in [
            Behind::Met,
            Behind::Polled,
            Behind::Serviced,
            Behind::Unpolled,
            Behind::ClosedDelivers,
            Behind::ClosedFails,
        ] {
            let row = format!("{area:?}, the device gone and {behind:?}");
            let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
            let (store, media, _) = warm_volume_with(true);
            let registry = own_holds();
            let before = shard_now(&store);
            let world = (&store, &registry, &media);
            let run = Run {
                gone_behind: Some(behind),
                ..Run::owner()
            };
            let fallen = incarnation_through(
                world,
                &mut client(&store),
                run,
                |brought, _, _, _, given| {
                    let Err(unbrought) = brought else {
                        panic!("{row}: the load reached Live");
                    };
                    assert_eq!(unbrought.verdict(), Some(Verdict::Drop), "{row}");
                    let at = commits(&store);
                    let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                        crate::failover::report::RecoveryStatus::NO_ATTEMPT
                    });
                    assert_eq!(commits(&store), at, "{row}: the store's commits");
                    assert!(
                        !owner(unbrought).recovery_report().warm.cold_root,
                        "{row}: the veto clears the stored answer"
                    );
                    fallen
                },
            );
            let closed = matches!(behind, Behind::ClosedDelivers | Behind::ClosedFails);
            let held = if closed { Held::Authority } else { Held::Root };
            assert_eq!(fallen, Fallback::Held(held), "{row}");
            let bumped = ShardRecord {
                attempts: before.attempts + 1,
                ..before
            };
            assert_eq!(
                shard_now(&store),
                bumped,
                "{row}: the checkpoint stays named"
            );
        }
    }
}

#[test]
fn a_close_with_no_loss_behind_a_verdict_of_drop_keeps_the_checkpoint_named_also_where_it_unwound()
{
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    let gate = HostGate::qualified();
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for behind in [Behind::Closed, Behind::ClosedUnwinds] {
            let row = format!("{area:?}, a live device and {behind:?}");
            let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
            let (store, media, _) = warm_volume_with(true);
            let registry = own_holds();
            let before = shard_now(&store);
            let world = (&store, &registry, &media);
            let run = Run {
                gone_behind: Some(behind),
                ..Run::owner()
            };
            let fallen = incarnation_through(
                world,
                &mut client(&store),
                run,
                |brought, _, _, _, given| {
                    let Err(unbrought) = brought else {
                        panic!("{row}: the load reached Live");
                    };
                    assert_eq!(unbrought.verdict(), Some(Verdict::Drop), "{row}");
                    let at = commits(&store);
                    let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                        crate::failover::report::RecoveryStatus::NO_ATTEMPT
                    });
                    assert_eq!(commits(&store), at, "{row}: the store's commits");
                    assert_eq!(
                        owner(unbrought).lost(),
                        behind == Behind::ClosedUnwinds,
                        "{row}: only the close whose loss query unwound reads a loss"
                    );
                    fallen
                },
            );
            assert_eq!(fallen, Fallback::Held(Held::Authority), "{row}");
            let bumped = ShardRecord {
                attempts: before.attempts + 1,
                ..before
            };
            assert_eq!(
                shard_now(&store),
                bumped,
                "{row}: the checkpoint stays named"
            );
        }
    }
}

#[test]
fn a_loss_the_serving_clock_latches_at_any_reading_of_a_bring_up_keeps_the_checkpoint_named() {
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    use std::cell::Cell;
    use std::rc::Rc;
    let gate = HostGate::qualified();
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let latched_at = |at: usize| {
            let (store, media, _) = warm_volume_with(true);
            let registry = own_holds();
            let before = shard_now(&store);
            let world = (&store, &registry, &media);
            let readings = Rc::new(Cell::new(0));
            let link = crate::host::link::Link::default();
            let run = Run {
                latch: Some((at, &readings)),
                link: Some(&link),
                ..Run::owner()
            };
            let restarting = &mut client(&store);
            let ended = incarnation_through(world, restarting, run, |brought, _, _, _, given| {
                let Err(unbrought) = brought else {
                    panic!("{area:?}, reading {at}: the load reached Live");
                };
                let taken = readings.get();
                let verdict = unbrought.verdict();
                let handed = (
                    unbrought.refused_load().is_some(),
                    link.status.take().is_some(),
                );
                let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                    crate::failover::report::RecoveryStatus::NO_ATTEMPT
                });
                let owner = owner(unbrought);
                let answer = owner.recovery_report().warm.cold_root;
                (taken, verdict, fallen, answer, handed)
            });
            (ended, before, shard_now(&store))
        };
        let ((total, verdict, fallen, _, handed), _, _) = latched_at(0);
        assert!(
            verdict == Some(Verdict::Drop) && matches!(fallen, Fallback::Dropped(_)),
            "control: {area:?}: a clock that latches nothing drops: {verdict:?} {fallen:?}"
        );
        assert_eq!(
            handed,
            (true, false),
            "control: {area:?}: a verdict of drop keeps the refused load's held status out of the cell"
        );
        assert!(total > 8, "premise: {area:?}: {total} readings");
        for at in 1..=total {
            let row = format!("{area:?}, the loss latched at reading {at} of {total}");
            let ((taken, verdict, fallen, answer, (refused, handed)), before, now) = latched_at(at);
            assert!(taken >= at, "premise: {row}: {taken} readings");
            assert!(
                matches!(fallen, Fallback::Held(_)) && !answer,
                "{row}: the fallback holds and no answer stands: {verdict:?} {fallen:?} {answer}"
            );
            let bumped = ShardRecord {
                attempts: before.attempts + 1,
                ..before
            };
            assert_eq!(now, bumped, "{row}: the checkpoint stays named");
            assert!(
                matches!(verdict, Some(Verdict::Hold(_))),
                "{row}: the verdict holds; it read {verdict:?} and the store call then gave {fallen:?}"
            );
            assert_eq!(
                handed, refused,
                "{row}: the held status of a refused load reaches the cell at the bring-up"
            );
            if at == total {
                assert_eq!(
                    (verdict, refused),
                    (Some(Verdict::Hold(Held::Root)), true),
                    "{row}: the bring-up's last reading, behind the refusal and its stored answer"
                );
            }
        }
    }
}

#[test]
fn on_a_sealed_area_a_load_refused_for_the_clock_or_with_a_read_failed_reads_no_cold_root() {
    use crate::failover::records::{Ancestry, Suffix};
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    use crate::storage::warm_sim::{block_unit, region, row_unit};
    let gate = HostGate::qualified();
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let lap = region();
    let inside = [(block_unit(2), STATUS)];
    let named = shard_now(&removal_block(BlockWrite::Sealed).0.0).checkpoint;
    let slot_unit = [(
        row_unit(named.expect("the record names a checkpoint"), 0),
        STATUS,
    )];
    type Row<'r> = (&'r str, bool, Faults<'r>, &'r str, usize, Option<Held>);
    let rows: [Row<'_>; 4] = [
        (
            "an untrusted recovery clock",
            true,
            &[],
            "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=NoSnapshot",
            2,
            Some(Held::Cause),
        ),
        (
            "an overlong suffix with one block unread",
            false,
            &inside,
            "LoadRefusal::Unreadable cause=Saved unread_units=0 first_unread_unit=- unread_blocks=1 \
             first_unread_lsn=2 disputed_units=0 disputed_blocks=0",
            2,
            Some(Held::Unread),
        ),
        (
            "an overlong suffix with one checkpoint unit unread",
            false,
            &slot_unit,
            "LoadRefusal::Unreadable cause=Saved unread_units=1 first_unread_unit=1 unread_blocks=0 \
             first_unread_lsn=- disputed_units=0 disputed_blocks=0",
            2,
            Some(Held::Unread),
        ),
        (
            "an overlong suffix with every read passing",
            false,
            &[],
            "LoadRefusal::Unreadable cause=Saved",
            11,
            None,
        ),
    ];
    for (row, untrusted, faults, reason, root_reads, held) in rows {
        let ((store, media), _) = removal_block(BlockWrite::Sealed);
        if !untrusted {
            crate::failover::takeover::tests::rewrite(&store, |record| {
                let [suffix] = record.ancestry.as_slice() else {
                    panic!("{row}: the record names one suffix");
                };
                let overlong = Suffix {
                    end: suffix.start + lap + 1,
                    ..*suffix
                };
                ShardRecord {
                    ancestry: Ancestry::new(&[overlong]).expect("one suffix"),
                    ..record
                }
            });
        }
        let registry = own_holds();
        let before = shard_now(&store);
        let world = (&store, &registry, &media);
        let counted = std::cell::Cell::new(0);
        let run = Run {
            faults,
            physical: match untrusted {
                true => ScriptedClock::untrusted(),
                false => ScriptedClock::trusted(),
            },
            root_reads: Some(&counted),
            ..Run::owner()
        };
        let restarting = &mut client(&store);
        let fallen = incarnation_through(world, restarting, run, |brought, _, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("{row}: the load reached Live");
            };
            let owner = owner(unbrought);
            let printed = owner.open_reason().to_string();
            assert_eq!(
                printed.split(" second_reads=").next(),
                Some(reason),
                "{row}"
            );
            let warm = owner.recovery_report().warm;
            assert_eq!(warm.cold_root, held.is_none(), "{row}: {warm:?}");
            let unread = match faults {
                [(unit, _)] if *unit == slot_unit[0].0 => (1, 0),
                faults => (0, faults.len() as u64),
            };
            assert_eq!((warm.unread_units, warm.suffix_missed), unread, "{row}");
            assert_eq!(owner.readiness(), Readiness::Withheld, "{row}");
            fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            })
        });
        assert_eq!(counted.get(), root_reads, "{row}: the root reads");
        let Some(held) = held else {
            assert!(matches!(fallen, Fallback::Dropped(_)), "{row}: {fallen:?}");
            continue;
        };
        assert_eq!(fallen, Fallback::Held(held), "{row}");
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        assert_eq!(
            shard_now(&store),
            bumped,
            "{row}: the checkpoint stays named"
        );
    }
}

#[test]
fn on_a_sealed_area_a_slot_a_only_a_cold_probe_reads_whole_drops_and_the_next_incarnation_opens_cold()
 {
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::{OneBlock, record_longer_unit};
    let gate = HostGate::qualified();
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, media) = sealed_damaged_volume(false);
    record_longer_unit(&media);
    let registry = own_holds();
    let before = shard_now(&store);
    let world = (&store, &registry, &media);
    let fallen = incarnation(world, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the load reached Live");
        };
        let owner = owner(unbrought);
        assert_eq!(
            owner.open_reason().to_string(),
            "LoadRefusal::StaleWrite cause=Saved"
        );
        let warm = owner.recovery_report().warm;
        assert_eq!((warm.unread_units, warm.suffix_missed), (0, 0));
        assert!(
            warm.cold_root,
            "a cold open reads slot A invalid and resets"
        );
        fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        })
    });
    assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    incarnation(world, |brought, read, _, _| {
        let read = read.expect("a restart returns its committed read");
        assert_eq!(read.value().checkpoint, None);
        assert_eq!(read.value().attempts, before.attempts + 2);
        let Ok(owner) = brought else {
            panic!("the cold incarnation ended short of Live");
        };
        assert_eq!(
            (owner.readiness(), owner.volume_metadata_outcome()),
            (Readiness::Live, MetadataOutcome::Open)
        );
        assert_eq!(owner.recovery_report().warm.installed, 0);
    });
}

#[test]
fn on_an_atomic_area_a_root_pair_of_two_format_ids_keeps_the_checkpoint_named() {
    let gate = HostGate::qualified();
    for refusing in [true, false] {
        let row = format!("two format IDs {refusing}");
        let (store, media, _) = warm_volume_with(true);
        if refusing {
            crate::storage::volume_fixture::place_second_format(&media);
        }
        let registry = own_holds();
        let before = shard_now(&store);
        let world = (&store, &registry, &media);
        let fallen = incarnation(world, |brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("{row}: the load reached Live");
            };
            let owner = owner(unbrought);
            assert_eq!(
                owner.open_reason().to_string(),
                "LoadRefusal::StaleWrite cause=Saved",
                "{row}"
            );
            let warm = owner.recovery_report().warm;
            assert_eq!((warm.unread_units, warm.suffix_missed), (0, 0), "{row}");
            assert_eq!(warm.cold_root, !refusing, "{row}");
            let at = commits(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            assert_eq!(commits(&store), at + usize::from(!refusing), "{row}");
            fallen
        });
        if refusing {
            assert_eq!(fallen, Fallback::Held(Held::Root), "{row}");
            let bumped = ShardRecord {
                attempts: before.attempts + 1,
                ..before
            };
            assert_eq!(shard_now(&store), bumped, "{row}");
            continue;
        }
        assert!(matches!(fallen, Fallback::Dropped(_)), "{row}: {fallen:?}");
    }
}

#[test]
fn a_refused_warm_load_over_a_lower_root_of_another_id_drops_once_and_the_shared_restart_opens_cold_under_the_higher_root_s_id()
 {
    use crate::host::serve::tests::bound_unit;
    use crate::storage::Slot;
    use crate::storage::volume_fixture::root_formats;
    use crate::storage::warm_sim::object_key;
    const LOWER: FormatId = FormatId([0x5c; 16]);
    let gate = HostGate::qualified();
    let (clean_store, clean_media, _) = warm_volume_with(false);
    let clean = (&clean_store, &own_holds(), &clean_media);
    incarnation(clean, |brought, _, warm, _| {
        assert!(brought.is_ok(), "premise: the undamaged volume opens warm");
        for n in 1..=4 {
            assert!(
                bound_unit(warm, &object_key(n)).is_some(),
                "premise: a warm open binds object {n}"
            );
        }
    });
    for stale in [Slot::A, Slot::B] {
        let (store, media, _) = warm_volume_with(true);
        let before = shard_now(&store);
        assert_eq!(before.reach, Reach::Shared, "premise: shared reach");
        let [Some(id), Some(in_b)] = root_formats(&media, 4096) else {
            panic!("premise: both nominal slots hold a root");
        };
        assert!(in_b == id && id != LOWER, "premise: one format ID");
        crate::storage::place_lower_root(&media, LOWER, stale);
        let planted = media.borrow().clone();
        let in_a = if stale == Slot::A { LOWER } else { id };
        let registry = own_holds();
        let world = (&store, &registry, &media);
        let fallen = incarnation(world, |brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("{stale:?}: the damaged load reached Live");
            };
            let owner = owner(unbrought);
            assert_eq!(
                owner.open_reason().to_string(),
                "LoadRefusal::StaleWrite cause=Saved",
                "{stale:?}"
            );
            assert_eq!(
                owner.volume_format_id(),
                Some(in_a),
                "{stale:?}: the warm open reports slot A's ID"
            );
            assert!(
                owner.recovery_report().warm.cold_root,
                "{stale:?}: the cold decision over the pair resets"
            );
            let at = commits(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            assert_eq!(commits(&store), at + 1, "{stale:?}: the drop is one write");
            fallen
        });
        assert!(
            matches!(fallen, Fallback::Dropped(_)),
            "{stale:?}: {fallen:?}"
        );
        assert_eq!(
            shard_now(&store),
            cleared(before, before.attempts + 1),
            "{stale:?}: the drop clears the checkpoint, the cut and the ancestry alone"
        );
        assert!(
            *media.borrow() == planted,
            "{stale:?}: the refused load and its drop leave the media as they stood"
        );
        let cold = incarnation(world, |brought, read, cold, _| {
            let read = read.expect("a restart returns its committed read");
            let Ok(owner) = brought else {
                panic!("{stale:?}: the cold incarnation ended short of Live");
            };
            assert_eq!(
                (owner.readiness(), owner.volume_metadata_outcome()),
                (Readiness::Live, MetadataOutcome::Open),
                "{stale:?}"
            );
            assert_eq!(owner.volume_format_id(), Some(id), "{stale:?}");
            assert_eq!(owner.recovery_report().warm.installed, 0, "{stale:?}");
            assert_eq!(
                crate::storage::owner_fixture::residents(cold),
                0,
                "{stale:?}"
            );
            for n in 1..=4 {
                assert_eq!(
                    bound_unit(cold, &object_key(n)),
                    None,
                    "{stale:?}: object {n} of the dropped checkpoint is bound"
                );
            }
            *read.value()
        });
        assert_eq!(cold, cleared(before, before.attempts + 2), "{stale:?}");
        assert_eq!(
            root_formats(&media, 4096),
            [Some(id); 2],
            "{stale:?}: both slots hold the higher root's ID"
        );
    }
}

#[test]
fn an_invalidation_acknowledged_ahead_of_a_cold_start_over_two_format_ids_blocks_its_fill() {
    use crate::storage::Slot;
    use crate::storage::volume_fixture::root_formats;
    const LOWER: FormatId = FormatId([0x5c; 16]);
    let (store, media, _) = warm_volume_with(true);
    let [Some(id), _] = root_formats(&media, 4096) else {
        panic!("premise: slot A holds a root");
    };
    crate::storage::place_lower_root(&media, LOWER, Slot::A);
    assert_eq!(
        root_formats(&media, 4096),
        [Some(LOWER), Some(id)],
        "premise: two format IDs"
    );
    let volume = (store.clone(), std::rc::Rc::clone(&media));
    assert_eq!(
        a_prior_invalidation_blocks_a_later_fill(volume, ColdCoverage::Fenced),
        Ok(())
    );
    assert_eq!(
        root_formats(&media, 4096),
        [Some(id); 2],
        "the cold start reset both slots under the higher root's ID"
    );
}

fn sealed_volume(wide: bool) -> ((Shared, Media), u32) {
    let (volume, _) = removal_block(crate::storage::device::BlockWrite::Atomic);
    if wide {
        a_whole_longer_root(&volume.1);
    }
    (volume, (CANDIDATE / IO_UNIT) as u32)
}

#[test]
fn on_a_sealed_area_a_whole_longer_root_or_a_failed_candidate_read_keeps_the_checkpoint_named() {
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    let gate = HostGate::qualified();
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for (wide, failed) in [(true, false), (false, true), (false, false)] {
        let row = format!("a longer root {wide}, a failed candidate read {failed}");
        let ((store, media), candidate) = sealed_volume(wide);
        let registry = own_holds();
        let before = shard_now(&store);
        let world = (&store, &registry, &media);
        let failing = failed.then_some(candidate);
        let fallen = incarnation_failing(world, failing, |brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("{row}: the load reached Live");
            };
            let owner = owner(unbrought);
            assert_eq!(
                owner.open_reason().to_string(),
                "LoadRefusal::OtherEncoding cause=Limit",
                "{row}"
            );
            let warm = owner.recovery_report().warm;
            assert_eq!((warm.unread_units, warm.suffix_missed), (0, 0), "{row}");
            assert_eq!(warm.cold_root, !wide && !failed, "{row}");
            fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            })
        });
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        if wide || failed {
            assert_eq!(fallen, Fallback::Held(Held::Root), "{row}");
            assert_eq!(shard_now(&store), bumped, "{row}");
            continue;
        }
        assert!(matches!(fallen, Fallback::Dropped(_)), "{row}: {fallen:?}");
        the_next_incarnation_opens_cold(world, &row);
    }
}

#[test]
fn a_record_naming_a_checkpoint_of_an_epoch_no_session_holds_refuses_its_load_and_its_drop() {
    use crate::failover::records::NamedCheckpoint;
    use crate::failover::retire::Stale;
    let (store, media) = warm_volume();
    let registry = own_holds();
    let gate = HostGate::qualified();
    crate::failover::takeover::tests::rewrite(&store, |record| {
        let named = record.checkpoint.expect("the record names a checkpoint");
        assert_eq!(named.session % 2, 0, "the fixture's capture is a session's");
        ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                session: named.session + 1,
                ..named
            }),
            ..record
        }
    });
    let before = shard_now(&store);
    let world = (&store, &registry, &media);
    let (reason, fallen) = incarnation(world, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the load reached Live");
        };
        let owner = owner(unbrought);
        let reason = owner.open_reason().to_string();
        let requests = store.0.borrow().requests(&Key::Shard(before.shard));
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert_eq!(
            store.0.borrow().requests(&Key::Shard(before.shard)),
            requests,
            "the drop refuses before any request"
        );
        (reason, fallen)
    });
    assert_eq!(reason, "LoadRefusal::StaleWrite cause=Saved");
    assert_eq!(fallen, Fallback::Refused(StoreError::Stale(Stale::Target)));
    assert_eq!(
        shard_now(&store),
        ShardRecord {
            attempts: before.attempts + 1,
            ..before
        },
        "the record keeps naming the checkpoint"
    );
}

fn the_read_stays_inside_serve([serve, owner]: &[String; 2]) -> Result<(), &'static str> {
    let lines: Vec<&str> = serve.lines().map(str::trim).collect();
    let owned: Vec<&str> = owner.lines().map(str::trim).collect();
    let count = |line: &str| lines.iter().filter(|held| **held == line).count();
    let field =
        "warm_read: Option<crate::storage::store::Read<crate::failover::records::ShardRecord>>,";
    let fields = owned.iter().filter(|line| line.ends_with(field));
    let slots = owned.iter().filter(|line| line.contains("self.warm_read"));
    let slot = [
        "pub(crate) fn warm_read(",
        "&mut self,",
        "_keeper: &crate::host::serve::Keeper,",
    ];
    let keyed = owned.windows(3).any(|held| held == slot);
    if fields.collect::<Vec<_>>() != [&field] || slots.count() != 1 || !keyed {
        return Err("the field's visibility");
    }
    let takers = lines.iter().filter(|line| line.contains("fn take_named"));
    let taker = "pub(super) fn take_named<'a, P: Platform, D: Disk, T: Datagrams<'a>>(";
    if takers.collect::<Vec<_>>() != [&taker] {
        return Err("the taker's visibility");
    }
    let from =
        (serve.find("pub(crate) fn start_up_with_nonce<")).ok_or("no start_up_with_nonce")?;
    let body = &serve[from..];
    let body = &body[..body.find("\n}\n").ok_or("no end of start_up_with_nonce")?];
    let install = "    }\n    *owner.warm_read(&Keeper(())) = named;\n    Ok(owner)";
    let behind = body.contains("owner.install_coverage(fencing)") && body.ends_with(install);
    let fills = lines.iter().filter(|line| line.ends_with("= named;"));
    if !behind || fills.count() != 1 || count("named,") != 1 {
        return Err("a read installed outside the end of start_up_with_nonce");
    }
    let setter = "pub(super) fn name(&mut self, read: Read<ShardRecord>) {";
    let gated = (lines.windows(2)).any(|held| held == ["#[cfg(test)]", setter]);
    let assigned =
        (lines.iter()).filter(|line| line.starts_with("*owner.warm_read(&Keeper(())) = "));
    if !gated || count(setter) != 1 || assigned.count() != 2 {
        return Err("a setter outside the test build");
    }
    let built = serve.matches("Keeper(").count() + owner.matches("Keeper(").count();
    if count("pub(crate) struct Keeper(());") != 1 || built != 5 {
        return Err("the keeper's construction");
    }
    Ok(())
}

#[test]
fn the_owners_read_is_private_to_serve_and_only_start_up_fills_it() {
    let sources = [include_str!("serve.rs"), include_str!("../net/owner.rs")].map(str::to_owned);
    assert_eq!(the_read_stays_inside_serve(&sources), Ok(()));
    let plants = [
        (
            "    warm_read: Option<crate::storage",
            "    pub(crate) warm_read: Option<crate::storage",
            "the field's visibility",
        ),
        (
            "pub(super) fn take_named<",
            "pub(crate) fn take_named<",
            "the taker's visibility",
        ),
        (
            "    *owner.warm_read(&Keeper(())) = named;\n    Ok(owner)",
            "    Ok(owner)",
            "a read installed outside the end of start_up_with_nonce",
        ),
        (
            "    #[cfg(test)]\n    pub(super) fn name(",
            "    pub(super) fn name(",
            "a setter outside the test build",
        ),
        (
            "    pub(super) fn name(",
            "    pub(crate) fn name(",
            "a setter outside the test build",
        ),
        (
            "pub(crate) struct Keeper(());",
            "pub(crate) struct Keeper(pub(crate) ());",
            "the keeper's construction",
        ),
    ];
    for (line, planted, refused) in plants {
        let found = sources.iter().map(|source| source.matches(line).count());
        assert_eq!(found.sum::<usize>(), 1, "{line}");
        let planted = sources.clone().map(|source| source.replace(line, planted));
        assert_eq!(the_read_stays_inside_serve(&planted), Err(refused));
    }
}

#[test]
fn a_verdict_whose_loss_query_unwinds_returns_the_owner_unwound_with_no_verdict_and_no_status() {
    use crate::host::exit::Rerun;
    let gate = HostGate::qualified();
    let brought_up = |unwinds_at: Option<usize>| {
        let (store, media, _) = warm_volume_with(true);
        let registry = own_holds();
        registry.borrow_mut().lost_unwinds_at = unwinds_at;
        let before = shard_now(&store);
        let link = crate::host::link::Link::default();
        let run = Run {
            link: Some(&link),
            ..Run::owner()
        };
        let world = (&store, &registry, &media);
        let restarting = &mut client(&store);
        let ended = incarnation_through(world, restarting, run, |brought, _, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("the damaged load reached Live");
            };
            let queries = registry.borrow().lost_queries;
            let armed = registry.borrow().lost_unwinds_at;
            let exit = unbrought.exit.clone();
            let verdict = unbrought.verdict();
            let reported = (
                unbrought.unpublished.is_some(),
                link.status.take().is_some(),
            );
            let owner = owner(unbrought);
            let state = (owner.poisoned(), owner.volume_metadata_outcome());
            let at = commits(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            let committed = commits(&store) - at;
            assert!(
                unbrought.unpublished.is_none() && link.status.take().is_none(),
                "the fallback releases no final status for the caller's hand-over: {fallen:?}"
            );
            (
                queries,
                armed,
                exit,
                verdict,
                reported,
                state,
                (fallen, committed),
            )
        });
        (ended, before, shard_now(&store))
    };
    let ((queries, _, exit, verdict, reported, _, fallen), before, now) = brought_up(None);
    assert!(
        matches!(exit, Exit::Held { .. }) && verdict == Some(Verdict::Drop),
        "control: the load is refused and the verdict drops: {exit:?} {verdict:?}"
    );
    assert_eq!(
        reported,
        (false, false),
        "control: a verdict of drop withholds the status"
    );
    assert!(
        matches!(fallen, (Fallback::Dropped(_), 1)),
        "control: {fallen:?}"
    );
    assert_eq!(
        (now.checkpoint, now.attempts),
        (None, before.attempts + 1),
        "control: the drop cleared the checkpoint"
    );
    assert!(queries > 1, "premise: {queries} loss queries");

    let ((taken, armed, exit, verdict, reported, state, fallen), before, now) =
        brought_up(Some(queries));
    assert_eq!(
        (taken, armed),
        (queries, None),
        "premise: the scripted unwind fired at the bring-up's last loss query"
    );
    assert_eq!(
        state,
        (false, UNLOADABLE),
        "premise: every turn returned and the refusal stands, so the unwind was the verdict's"
    );
    assert_eq!(exit, Exit::Rerun(Rerun::Unwound));
    assert_eq!(verdict, None, "an unwound verdict stores none");
    assert_eq!(
        reported,
        (false, false),
        "no final status is handed over or returned unpublished"
    );
    assert_eq!(
        fallen,
        (Fallback::Kept, 0),
        "the fallback finds no verdict and issues no write"
    );
    let bumped = ShardRecord {
        attempts: before.attempts + 1,
        ..before
    };
    assert_eq!(now, bumped, "the checkpoint stays named");
}

#[test]
fn a_poll_that_unwound_behind_a_verdict_of_drop_keeps_the_checkpoint_named() {
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    let gate = HostGate::qualified();
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for behind in [
            Behind::PollUnwinds,
            Behind::TickUnwinds,
            Behind::ServiceUnwinds,
            Behind::ReclaimUnwinds,
            Behind::DrainUnwinds,
            Behind::ResumeUnwinds,
            Behind::LostUnwinds,
            Behind::MutationOpenUnwinds,
            Behind::PollReturns,
        ] {
            let row = format!("{area:?}, a live device and {behind:?}");
            let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
            let (store, media, _) = warm_volume_with(true);
            let registry = own_holds();
            let before = shard_now(&store);
            let world = (&store, &registry, &media);
            let run = Run {
                gone_behind: Some(behind),
                ..Run::owner()
            };
            let restarting = &mut client(&store);
            let (fallen, answer, lost, fresh) =
                incarnation_through(world, restarting, run, |brought, _, _, _, given| {
                    let Err(unbrought) = brought else {
                        panic!("{row}: the load reached Live");
                    };
                    assert_eq!(unbrought.verdict(), Some(Verdict::Drop), "{row}");
                    let exit = unbrought.exit.clone();
                    let poisoned = matches!(
                        behind,
                        Behind::ReclaimUnwinds | Behind::DrainUnwinds | Behind::ResumeUnwinds
                    );
                    let fresh = poisoned.then(|| {
                        let Custody::Owner(owner) = &mut unbrought.custody else {
                            panic!("{row}: the bring-up returns its owner");
                        };
                        let decided = crate::host::fallback::decided(owner, &exit);
                        decided.map(|decided| decided.verdict())
                    });
                    let at = commits(&store);
                    let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                        crate::failover::report::RecoveryStatus::NO_ATTEMPT
                    });
                    let committed = commits(&store) - at;
                    let dropped = usize::from(matches!(fallen, Fallback::Dropped(_)));
                    assert_eq!(committed, dropped, "{row}: the store's commits");
                    let owner = owner(unbrought);
                    let answer = owner.recovery_report().warm.cold_root;
                    (fallen, answer, owner.lost(), fresh)
                });
            let bumped = ShardRecord {
                attempts: before.attempts + 1,
                ..before
            };
            if behind == Behind::ReclaimUnwinds {
                assert_eq!(
                    fresh,
                    Some(Some(Verdict::Hold(Held::Authority))),
                    "{row}: a verdict taken on the poisoned owner holds for the authority"
                );
                assert_eq!(fallen, Fallback::Held(Held::Authority), "{row}");
                assert!(
                    answer && !lost,
                    "{row}: the poison veto holds with the volume live and the stored answer standing"
                );
                assert_eq!(
                    shard_now(&store),
                    bumped,
                    "{row}: the checkpoint stays named"
                );
            } else if behind != Behind::PollReturns {
                if let Some(fresh) = fresh {
                    assert_eq!(
                        fresh,
                        Some(Verdict::Hold(Held::Root)),
                        "{row}: a verdict taken behind the unwound loss query holds for the loss, which answers ahead of the poison"
                    );
                }
                assert_eq!(fallen, Fallback::Held(Held::Root), "{row}");
                assert!(
                    !answer && lost,
                    "{row}: the veto reads the interrupted call as a loss and clears the stored answer"
                );
                assert_eq!(
                    shard_now(&store),
                    bumped,
                    "{row}: the checkpoint stays named"
                );
            } else {
                assert!(
                    matches!(fallen, Fallback::Dropped(_)),
                    "control: {row}: {fallen:?}"
                );
                assert_eq!(
                    shard_now(&store),
                    ShardRecord {
                        checkpoint: None,
                        cut: 0,
                        ancestry: Ancestry::default(),
                        ..bumped
                    },
                    "control: {row}: a poll that returned leaves the drop standing"
                );
            }
        }
    }
}

#[test]
fn on_an_atomic_area_a_withdrawal_that_wins_ahead_of_the_refusal_keeps_the_checkpoint_named() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let gate = HostGate::qualified();
    let withdrawn_at = |at: usize| {
        let (store, media, _) = warm_volume_with(true);
        let registry = own_holds();
        let before = shard_now(&store);
        let world = (&store, &registry, &media);
        let readings = Arc::new(AtomicUsize::new(0));
        let run = Run {
            health_at_reading: Some((at, &readings)),
            ..Run::owner()
        };
        let restarting = &mut client(&store);
        let ended = incarnation_through(world, restarting, run, |brought, _, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("reading {at}: the damaged load reached Live");
            };
            let verdict = unbrought.verdict();
            let at = commits(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            let committed = commits(&store) - at;
            let owner = owner(unbrought);
            let report = owner.recovery_report().warm;
            let outcome = owner.volume_metadata_outcome();
            (verdict, fallen, committed, report.cold_root, outcome)
        });
        (
            ended,
            readings.load(Ordering::SeqCst),
            before,
            shard_now(&store),
        )
    };
    let ((verdict, fallen, committed, _, outcome), total, _, _) = withdrawn_at(0);
    assert!(
        verdict == Some(Verdict::Drop) && matches!(fallen, Fallback::Dropped(_)) && committed == 1,
        "control: with no withdrawal the refusal drops once: {verdict:?} {fallen:?} {committed}"
    );
    assert_eq!(outcome, UNLOADABLE, "control");
    assert!(total > 0, "premise: the load reads the physical clock");
    let mut ahead_of_the_refusal = 0;
    for at in 1..=total {
        let row = format!("the readiness withdrawn inside reading {at} of {total}");
        let ((verdict, fallen, committed, answer, outcome), taken, before, now) = withdrawn_at(at);
        assert!(taken >= at, "premise: {row}: {taken} readings");
        let bumped = ShardRecord {
            attempts: before.attempts + 1,
            ..before
        };
        assert_eq!(
            (committed, now),
            (0, bumped),
            "{row}: no clear, and the checkpoint, cut and ancestry stay: {verdict:?} {fallen:?}"
        );
        assert!(
            matches!(verdict, Some(Verdict::Hold(_))) && matches!(fallen, Fallback::Held(_)),
            "{row}: the verdict and the fallback hold: {verdict:?} {fallen:?}"
        );
        if outcome != UNLOADABLE {
            assert!(!answer, "{row}: an attach that stopped stores no answer");
            ahead_of_the_refusal += 1;
        }
    }
    assert!(
        ahead_of_the_refusal > 0,
        "premise: a withdrawal landed ahead of the refusal's publication"
    );
}
