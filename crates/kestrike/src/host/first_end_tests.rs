//! The host restarts after the first process exits during the activation write of a fresh acquisition.

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::duties::step_tests::fill;
use super::duties::tests::Filling;
use super::fencer::Release;
use super::fencer_tests::{
    Driving, LOOK_READS, SLOT_READS, behind_the_look, commands, fencer_of, shared_table, stop,
};
use super::recover::{Role, Sources, recover, role};
use super::recover_tests::{inputs, reached_over};
use super::serve::loop_tests::{ROUND_START, Short, Stage, TRUSTED, staged_reading_by};
use super::serve::tests::{content, host_over};
use super::time_namespace::Source;
use super::{Exit, HostGate};
use crate::bind::authority_tests::{Setup, marker_path, owner_records, owner_setup};
use crate::failover::evidence::Pair;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::{self, Refusals};
use crate::failover::identity::Exhid;
use crate::failover::records::ACTIVATION_UNIT;
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::{Failed, LocalSource};
use crate::failover::retire::Target;
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::activation::RECORD_LEN;
use crate::storage::device::Operation;
use crate::storage::device::sim::{Captured, Fault, Media, media};
use crate::storage::gate_fixture::{Control, arena_with};
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::MEDIA;
use crate::storage::warm_sim::storage;
use crate::storage::{
    DeviceStatus, Fenced, FillPublishError, IO_UNIT, MetadataOutcome, WorkBudget,
};

#[path = "first_end_resume_tests.rs"]
mod resume;

/// The unwind payload of a process exit.
struct Exited;

/// `Exiting` unwinds with [`Exited`] when the wrapped device's activation write fails.
struct Exiting<'f, F> {
    device: &'f mut F,
    activation: &'f Cell<Option<(u64, [u8; RECORD_LEN])>>,
}

impl<F: fresh::Device> fresh::Device for Exiting<'_, F> {
    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.device.set_host_id(exhid)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.device.register(own)
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.device.acquire(own)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.device.report()
    }

    fn look(
        &mut self,
        fenced: &Fenced,
        units: u64,
        session: &crate::storage::Session,
    ) -> Result<Option<crate::storage::Unwritten>, Failed> {
        self.device.look(fenced, units, session)
    }

    fn write(
        &mut self,
        fenced: &Fenced,
        unit: u64,
        bytes: &[u8; RECORD_LEN],
    ) -> Result<(), Failed> {
        self.activation.set(Some((unit, *bytes)));
        match self.device.write(fenced, unit, bytes) {
            Ok(()) => Ok(()),
            Err(_) => resume_unwind(Box::new(Exited)),
        }
    }

    fn read(&mut self, fenced: &Fenced, unit: u64) -> Result<Vec<u8>, Failed> {
        self.device.read(fenced, unit)
    }
}

/// An activation write that completes with `FAILING` requests the flip.
const FAILING: DeviceStatus = DeviceStatus::Nvme(0x02 << 1);

/// The fresh owner's state directory, records, reservation table and medium.
struct Volume {
    setup: Setup,
    store: Shared,
    registry: Control,
    media: Media,
    activation: [u8; RECORD_LEN],
}

/// `Written` is the state of the activation write when the first process exits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Written {
    /// The device completed the write with [`FAILING`] and zero bytes transferred.
    Failed,
    /// The accepted write remains pending with zero bytes transferred.
    Outstanding,
}

/// Runs the fresh first acquisition to its activation write and exits the process there.
/// The returned volume holds `E = 1`, the own pair's reservation and one activation write at the device.
fn first_start(written: Written) -> Volume {
    let mut volume = Volume {
        setup: owner_setup(),
        store: fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record()),
        registry: shared_table(Vec::new()),
        media: media(MEDIA),
        activation: [0; RECORD_LEN],
    };
    let submitted = Cell::new(None);
    let own = fresh_tests::own();
    let (disk, control) = host_over(&volume.registry, &volume.media, own);
    let arena = arena_with(16, 9);
    let fault = match written {
        Written::Failed => Fault::Status(FAILING),
        Written::Outstanding => Fault::DropCommand,
    };
    let clock = Driving::new(&control, behind_the_look([Some(fault)]));
    let mut fencer = fencer_of(disk, own, &arena, &clock);
    let run = catch_unwind(AssertUnwindSafe(|| {
        fresh_tests::fresh_of(shard(), fresh_tests::holder())
            .run(
                &mut client(&volume.store),
                &mut fresh_tests::plane(),
                &mut owner_records(&volume.setup),
                &mut Exiting {
                    device: &mut fencer,
                    activation: &submitted,
                },
                &mut Refusals::default(),
            )
            .map(drop)
    }));
    match run {
        Err(payload) if payload.is::<Exited>() => {}
        Err(payload) => resume_unwind(payload),
        Ok(returned) => panic!("the first start returned {returned:?}"),
    }
    match fencer.release() {
        Release::Driver(_) => assert_eq!(written, Written::Failed),
        Release::Outstanding(table) => {
            assert_eq!(written, Written::Outstanding);
            drop(stop(table, &control));
        }
        Release::Unconnected => panic!("the first start connected"),
    }
    assert_eq!(
        (
            fresh_tests::shard_now(&volume.store).attempts,
            commands(&volume.registry),
            volume.registry.borrow().medium,
        ),
        (1, vec!["register", "acquire", "report"], LOOK_READS + 1),
        "{written:?}: the bump, the fresh Report and one activation write precede the exit"
    );
    assert!(
        volume.media.borrow().iter().all(|byte| *byte == 0),
        "{written:?}: the activation write moved no byte"
    );
    let record = fresh_tests::local_record();
    assert_eq!(
        (
            marker_path(&volume.setup, &record).exists(),
            owner_records(&volume.setup).local(),
        ),
        (false, Ok(record)),
        "{written:?}: the state directory holds the local record and no marker"
    );
    let (unit, bytes) = submitted.get().expect("the activation write");
    assert_eq!(unit, ACTIVATION_UNIT, "{written:?}");
    volume.activation = bytes;
    volume
}

/// The writes of the second start that complete with [`FAILING`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Faulting {
    Nothing,
    /// Each write whose range covers the activation unit.
    ActivationUnit,
    FillUnit,
    EveryWrite,
}

/// The restart's first fill writes one device unit at `FILL_UNIT`.
const FILL_UNIT: u64 = 40;

/// The medium commands a tenure submitted.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Census {
    pub(crate) commands: u64,
    pub(crate) writes: u64,
    /// Commands whose range covers the activation unit.
    pub(crate) at_activation_unit: u64,
    faulted: u64,
    overflowed: bool,
}

/// Counts the medium commands of each serving round until [`counted`], completing the writes `faulting` names
/// with [`FAILING`].
pub(crate) fn counting(faulting: Faulting) -> Rc<RefCell<Census>> {
    let census = Rc::new(RefCell::new(Census::default()));
    let counted = Rc::clone(&census);
    ROUND_START.with(|observer| {
        observer.replace(Some(Box::new(move |_, control| {
            let unit = IO_UNIT as u64;
            let mut census = counted.borrow_mut();
            let capture = control.capture();
            census.overflowed |= capture.overflow;
            for event in capture.events {
                let Captured::Submitted {
                    token,
                    operation,
                    device,
                    ..
                } = event
                else {
                    continue;
                };
                let covers = |at: u64| device.start() < (at + 1) * unit && device.end() > at * unit;
                let at_unit = covers(ACTIVATION_UNIT);
                let write = operation == Operation::Write;
                census.commands += 1;
                census.writes += u64::from(write);
                census.at_activation_unit += u64::from(at_unit);
                let faulted = write
                    && match faulting {
                        Faulting::Nothing => false,
                        Faulting::ActivationUnit => at_unit,
                        Faulting::FillUnit => covers(FILL_UNIT),
                        Faulting::EveryWrite => true,
                    };
                if faulted && control.try_fault(token, Fault::Status(FAILING)).is_ok() {
                    census.faulted += 1;
                }
            }
            control.clear_capture();
        })))
    });
    census
}

/// Ends the count [`counting`] began, and panics when a capture of that count overflowed.
pub(crate) fn counted(census: &RefCell<Census>) {
    ROUND_START.with(|observer| observer.replace(None));
    assert!(
        !census.borrow().overflowed,
        "a capture overflowed, so the census misses commands"
    );
}

/// Runs the role read, the restart through `recover` and the bring-up over `volume`, then passes `body` the
/// stage and the census.
fn second_start<R>(
    volume: &Volume,
    faulting: Faulting,
    body: impl for<'w> FnOnce(Result<Stage<'w>, Short>, &RefCell<Census>) -> R,
) -> R {
    let holder = fresh_tests::holder();
    assert_eq!(
        role(&mut client(&volume.store), shard(), &holder),
        Ok(Role::Restart)
    );
    let census = counting(faulting);
    let (store, setup, registry) = (volume.store.clone(), &volume.setup, volume.registry.clone());
    let result = staged_reading_by(
        (volume.registry.clone(), fresh_tests::own(), false),
        (volume.store.clone(), Rc::clone(&volume.media)),
        (|| storage(1), 0, TRUSTED),
        move |disk, arena, fencing_clock, serving| {
            let mut attempts = RecoveryStatus::NO_ATTEMPT;
            let recovery = recover(
                (&HostGate::qualified(), &Source::INITIAL),
                (Role::Restart, reached_over(&store)),
                (&inputs(), &[]),
                Sources {
                    client: &mut client(&store),
                    local: &mut owner_records(setup),
                    plane: &mut fresh_tests::plane(),
                    refusals: &mut Refusals::default(),
                },
                fencer_of(disk, fresh_tests::own(), arena, fencing_clock),
                serving,
                (&mut attempts, 0),
            );
            let tenure = super::recover_tests::tenure(recovery);
            assert_eq!(
                commands(&registry)[3..],
                ["report", "preempt", "report"],
                "the restart's Report, self preempt and Report follow the first start's commands"
            );
            tenure
        },
        |staged| body(staged, &census),
    );
    counted(&census);
    result
}

#[derive(Debug, PartialEq, Eq)]
struct Served {
    exit: Exit,
    /// The fill's publication result and the volume's failed-write count at that publication.
    fill: (Result<(), FillPublishError>, u64),
    filled: Option<Fetched>,
    bytes: Vec<u8>,
    unfilled: Option<Fetched>,
}

fn serve_one_fill(mut stage: Stage<'_>, landing: Option<&dyn Fn()>) -> Served {
    let storage = stage.storage;
    let payload = content(1, 0x5c);
    let mut filling: Filling<'_> = None;
    let ended = std::cell::Cell::new(None);
    let mut gets: Vec<(RequestId, Vec<u8>, Option<Fetched>)> = Vec::new();
    let mut landed = false;
    let served = stage.serve(
        |rounds, _, stop| {
            let active = rounds.client.borrow().state() == SessionState::Active;
            if !active || ended.get().is_none() {
                return;
            }
            if !landed && let Some(landing) = landing {
                landing();
                landed = true;
            }
            if gets.is_empty() {
                gets.push((rounds.get(1), Vec::new(), None));
                gets.push((rounds.get(2), Vec::new(), None));
            }
            for (id, bytes, outcome) in &mut gets {
                if outcome.is_none() {
                    *outcome = rounds.fetched(*id, bytes);
                }
            }
            if gets.iter().all(|(_, _, outcome)| outcome.is_some()) {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, _| {
            if ended.get().is_some() {
                return;
            }
            let failed =
                (filling.as_ref()).is_some_and(|(pending, _)| owner.fill_progress(pending).failed);
            let result = match filling.take_if(|_| failed) {
                // `fill` waits for readiness, so a failed write set stays pending until `owner.publish_fill`
                // reports the error.
                Some((pending, _)) => {
                    let mut budget = WorkBudget::new(1024);
                    Some(
                        owner
                            .publish_fill(pending, u64::MAX, 2, &mut budget)
                            .map(drop),
                    )
                }
                None => fill(owner, storage, &mut filling, (1, &payload)),
            };
            if let Some(result) = result {
                ended.set(Some((result, owner.volume_report().writes_failed)));
            }
        },
    );
    let mut gets = gets.into_iter();
    let (_, bytes, filled) = gets.next().expect("the GET of the filled object");
    let (_, _, unfilled) = gets.next().expect("the GET of an object no fill wrote");
    Served {
        exit: served.exit,
        fill: ended.get().expect("the fill ended"),
        filled,
        bytes,
        unfilled,
    }
}

#[test]
fn a_restart_completes_and_serves_after_a_failed_activation_write_whose_process_exited() {
    for faulting in [Faulting::Nothing, Faulting::ActivationUnit] {
        let volume = first_start(Written::Failed);
        let (served, census) = second_start(&volume, faulting, |staged, census| {
            let stage = staged.unwrap_or_else(|short| panic!("{faulting:?}: {short:?}"));
            (serve_one_fill(stage, None), census.borrow().clone())
        });
        assert_eq!(
            served,
            Served {
                exit: Exit::Stopped,
                fill: (Ok(()), 0),
                filled: Some(Fetched::Complete),
                bytes: content(1, 0x5c),
                unfilled: Some(Fetched::Missing),
            },
            "{faulting:?}"
        );
        assert_eq!(
            (
                fresh_tests::shard_now(&volume.store).attempts,
                census.at_activation_unit,
                census.faulted
            ),
            (2, 0, 0),
            "{faulting:?}: the restart bumps to E = 2 and no command names the activation unit"
        );
        assert!(census.writes > 0, "{faulting:?}: the tenure wrote");
    }
}

#[test]
#[should_panic(expected = "a capture overflowed, so the census misses commands")]
fn a_census_whose_capture_overflowed_in_one_round_is_refused_behind_later_whole_rounds() {
    let volume = first_start(Written::Failed);
    second_start(&volume, Faulting::Nothing, |staged, _| {
        let stage = staged.unwrap_or_else(|short| panic!("{short:?}"));
        let control = stage.rounds.control.clone();
        control.set_capture_bound(0);
        let whole = || control.set_capture_bound(usize::MAX);
        serve_one_fill(stage, Some(&whole));
    });
}

#[test]
fn a_restart_s_first_write_meets_a_fault_of_every_write() {
    let volume = first_start(Written::Failed);
    let (short, census) = second_start(&volume, Faulting::EveryWrite, |staged, census| {
        (staged.err(), census.borrow().clone())
    });
    let restarted = Target::of(&fresh_tests::shard_now(&volume.store));
    assert_eq!(restarted.attempts, 2);
    assert_eq!(
        short,
        Some((
            Exit::Held {
                recovery: restarted
            },
            Some(MetadataOutcome::MetadataFailed)
        ))
    );
    assert_eq!(
        (census.faulted, census.at_activation_unit),
        (census.writes, 0)
    );
    assert!(census.writes > 0);
    assert!(volume.media.borrow().iter().all(|byte| *byte == 0));
}

/// The fill is the tenure's first write to [`FILL_UNIT`].
#[test]
fn a_fill_of_the_restart_s_tenure_meets_a_fault_of_its_unit_and_publishes_nothing() {
    let volume = first_start(Written::Failed);
    let (served, census) = second_start(&volume, Faulting::FillUnit, |staged, census| {
        let stage = staged.unwrap_or_else(|short| panic!("{short:?}"));
        (serve_one_fill(stage, None), census.borrow().clone())
    });
    assert_eq!(
        served,
        Served {
            exit: Exit::Stopped,
            fill: (Err(FillPublishError::Incomplete), 1),
            filled: Some(Fetched::Missing),
            bytes: Vec::new(),
            unfilled: Some(Fetched::Missing),
        }
    );
    assert_eq!(
        (
            fresh_tests::shard_now(&volume.store).attempts,
            census.writes,
            census.faulted,
            census.at_activation_unit
        ),
        (2, 3, 1, 0),
        "the restart bumps to E = 2, and of its tenure's three writes the fill's alone meets the fault"
    );
    let at = FILL_UNIT as usize * IO_UNIT;
    assert!(
        volume.media.borrow()[at..at + IO_UNIT]
            .iter()
            .all(|byte| *byte == 0),
        "the fill's write moved no byte"
    );
}

#[test]
fn a_late_landing_of_an_outstanding_activation_write_changes_nothing_the_restart_reads() {
    for ahead_of_the_restart in [true, false] {
        let volume = first_start(Written::Outstanding);
        let record = volume.activation;
        let at = ACTIVATION_UNIT as usize * IO_UNIT;
        let media = Rc::clone(&volume.media);
        let landing = move || media.borrow_mut()[at..at + RECORD_LEN].copy_from_slice(&record);
        if ahead_of_the_restart {
            landing();
        }
        let serving: Option<&dyn Fn()> = match ahead_of_the_restart {
            true => None,
            false => Some(&landing),
        };
        let (served, census) = second_start(&volume, Faulting::Nothing, |staged, census| {
            let stage = staged.unwrap_or_else(|short| panic!("{short:?}"));
            (serve_one_fill(stage, serving), census.borrow().clone())
        });
        assert_eq!(
            served,
            Served {
                exit: Exit::Stopped,
                fill: (Ok(()), 0),
                filled: Some(Fetched::Complete),
                bytes: content(1, 0x5c),
                unfilled: Some(Fetched::Missing),
            },
            "ahead of the restart: {ahead_of_the_restart}"
        );
        assert!(record.iter().any(|byte| *byte != 0));
        assert_eq!(volume.media.borrow()[at..at + RECORD_LEN], record);
        assert!(
            census.writes > 0,
            "ahead of the restart: {ahead_of_the_restart}: the census counted the tenure's writes"
        );
        assert_eq!(census.at_activation_unit, 0);
    }
}
