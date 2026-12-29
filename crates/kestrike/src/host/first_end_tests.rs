//! The host starts again after the first process exits inside a fresh acquisition: in its activation write, behind
//! which the restart completes its sequence, and between its bump and its Acquire, behind which the restart
//! refuses `unheld` and parks (NO-HOLDER-HOLD in `failover::restart`).

use std::cell::{Cell, RefCell};
use std::num::NonZeroU32;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::cause::Cause;
use super::duties::STATUS_US;
use super::duties::step_tests::fill;
use super::duties::tests::{Filling, periods};
use super::fencer::Release;
use super::fencer_tests::{
    Driving, LOOK_READS, SLOT_READS, behind_the_look, commands, connected, fencer_of, shared_table,
    stop,
};
use super::incarnation::{
    Announce, Composition, Device, Held, Opening, Serving, Stopped, incarnate,
};
use super::link::tests::run;
use super::link::{Link, Run, Status};
use super::recover::{Role, Sources, recover, role};
use super::recover_tests::{inputs, reached_over};
use super::serve::loop_tests::{ROUND_START, Short, Stage, TRUSTED, staged_reading_by};
use super::serve::tests::{Wire, attachment, content, endpoint, host_over, inline, turns};
use super::time_namespace::Source;
use super::{Exit, HostGate, Lane, Refusal};
use crate::bind::authority_tests::{Setup, marker_path, owner_records, owner_setup};
use crate::failover::evidence::Pair;
use crate::failover::fresh::tests::{self as fresh_tests, registrant};
use crate::failover::fresh::{self, Refusals};
use crate::failover::identity::Exhid;
use crate::failover::poll::Holder;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{ACTIVATION_UNIT, EXECUTION, Execution, VolumeRecord};
use crate::failover::report::{RecoveryStatus, VolumeEntry};
use crate::failover::restart::{self, Failed, LocalSource};
use crate::failover::retire::Target;
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::activation::RECORD_LEN;
use crate::storage::device::Operation;
use crate::storage::device::sim::{Captured, Fault, Media, media};
use crate::storage::gate_fixture::{Control, ZeroClock, arena_with, registry};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::MEDIA;
use crate::storage::warm_sim::storage;
use crate::storage::{
    DeviceStatus, EngineBudget, Fenced, FillPublishError, IO_UNIT, MetadataOutcome, WorkBudget,
};

#[path = "first_bump_tests.rs"]
mod bump;
#[path = "first_end_resume_tests.rs"]
mod resume;

/// The unwind payload of a process exit.
struct Exited;

/// `Exiting` unwinds with [`Exited`] ahead of the Register or the Acquire that `exits` names, which the wrapped
/// device then never receives, and when the wrapped device's activation write fails.
struct Exiting<'f, F> {
    device: &'f mut F,
    activation: &'f Cell<Option<(u64, [u8; RECORD_LEN])>>,
    exits: Exits,
}

impl<F: fresh::Device> fresh::Device for Exiting<'_, F> {
    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.device.set_host_id(exhid)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        if self.exits == Exits::AheadOfRegister {
            resume_unwind(Box::new(Exited));
        }
        self.device.register(own)
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        if self.exits == Exits::AheadOfAcquire {
            resume_unwind(Box::new(Exited));
        }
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

/// Where the first process exits. Each exit follows the commit of the fresh path's bump.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exits {
    /// Ahead of the Register, so the device received no reservation command.
    AheadOfRegister,
    /// Behind the Register and ahead of the Acquire, so the own pair is registered and holds nothing.
    AheadOfAcquire,
    /// In the activation write, behind the Acquire and the fresh Report.
    Writing(Written),
}

/// Runs the fresh first acquisition over a volume that awaits it and exits the process where `exits` names.
/// The returned volume holds `E = 1` and no retention marker. Behind an exit in the activation write it holds the
/// own pair's reservation and one activation write at the device; behind an exit ahead of the Acquire nobody holds
/// its reservation and the device received no medium command.
fn first_start(exits: Exits) -> Volume {
    let mut volume = Volume {
        setup: owner_setup(),
        store: fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record()),
        registry: registry(),
        media: media(MEDIA),
        activation: [0; RECORD_LEN],
    };
    let submitted = Cell::new(None);
    let own = fresh_tests::own();
    let (disk, control) = host_over(&volume.registry, &volume.media, own);
    let arena = arena_with(16, 9);
    // The fault of the activation write, the reservation commands the device receives ahead of the exit and the
    // count of its medium commands.
    let (fault, sent, medium): (_, &[&str], _) = match exits {
        Exits::AheadOfRegister => (None, &[], 0),
        Exits::AheadOfAcquire => (None, &["register"], 0),
        Exits::Writing(written) => {
            let fault = match written {
                Written::Failed => Fault::Status(FAILING),
                Written::Outstanding => Fault::DropCommand,
            };
            (
                Some(fault),
                &["register", "acquire", "report"],
                LOOK_READS + 1,
            )
        }
    };
    let clock = Driving::new(&control, behind_the_look([fault]));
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
                    exits,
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
        Release::Driver(_) => assert_ne!(exits, Exits::Writing(Written::Outstanding)),
        Release::Outstanding(table) => {
            assert_eq!(exits, Exits::Writing(Written::Outstanding));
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
        (1, sent.to_vec(), medium),
        "{exits:?}: the bump, the reservation commands and the medium commands that precede the exit"
    );
    assert!(
        volume.media.borrow().iter().all(|byte| *byte == 0),
        "{exits:?}: no write moved a byte"
    );
    let record = fresh_tests::local_record();
    assert_eq!(
        (
            marker_path(&volume.setup, &record).exists(),
            owner_records(&volume.setup).local(),
        ),
        (false, Ok(record)),
        "{exits:?}: the state directory holds the local record and no marker"
    );
    let submitted = submitted.get();
    assert_eq!(
        submitted.is_some(),
        medium == LOOK_READS + 1,
        "{exits:?}: the activation write is the one medium command behind the look's reads"
    );
    if let Some((unit, bytes)) = submitted {
        assert_eq!(unit, ACTIVATION_UNIT, "{exits:?}");
        volume.activation = bytes;
    }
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
        let volume = first_start(Exits::Writing(Written::Failed));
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
    let volume = first_start(Exits::Writing(Written::Failed));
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
    let volume = first_start(Exits::Writing(Written::Failed));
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
    let volume = first_start(Exits::Writing(Written::Failed));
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
        let volume = first_start(Exits::Writing(Written::Outstanding));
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

/// The view periods a later start's park passes ahead of its stop request.
const PARK_PERIODS: usize = 3;

/// What one later start of the host left.
struct Later {
    exit: Exit,
    /// How the park behind `exit` ended, and `None` where no park ran.
    left: Option<Exit>,
    open: Opening,
    /// The reservation commands the start sent.
    sent: Vec<&'static str>,
    /// What the link's cell held at each call of the park.
    took: Vec<Option<Status>>,
}

/// One incarnation of the host over `volume` through [`incarnate`], as the start of a process behind the first
/// one's exit. The caller's stop takes a fencer's driver as stopped and refuses every other custody. Each call of
/// the park takes the status the link's cell holds and ends a view period, and the stop request stands from the
/// end of period [`PARK_PERIODS`]. A serving turn ends the incarnation with a fault.
fn later_start(volume: &Volume) -> Later {
    let own = fresh_tests::own();
    let first = commands(&volume.registry).len();
    let (disk, control) = host_over(&volume.registry, &volume.media, own);
    let arena = arena_with(16, 9);
    // The fencer's clock ticks the device, so a Register and an Acquire of this start would complete.
    let steps = Driving::new(&control, []);
    let (link, fixed, storage) = (Link::default(), inputs(), storage(1));
    let wire = Wire::new();
    let receive = wire.pool();
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    let stop = AtomicBool::new(false);
    let took = RefCell::new(Vec::new());
    let ending = inline(|| {
        incarnate(
            (&HostGate::qualified(), StandbyGate::qualified()),
            Composition {
                announce: Announce {
                    link: &link,
                    run: run(2),
                    ended: None,
                    unsettled: false,
                    tries: NonZeroU32::MIN,
                    taken_us: 0,
                },
                inputs: &fixed,
                instance: &|_| None,
                execution: Execution::new([0; EXECUTION]),
                client: client(&volume.store),
                local: &mut owner_records(&volume.setup),
                plane: &mut fresh_tests::plane(),
                refusals: &mut Refusals::default(),
                device: Device {
                    connect: connected(disk, own),
                    arena: &arena,
                    clock: &steps,
                    single: None,
                },
                clock: Box::new(ZeroClock),
                recovery: &mut recovery,
                attachment: attachment(&storage),
                endpoint: endpoint(&wire, &receive),
                budget: &mut EngineBudget::new(1 << 26),
                serving: Serving {
                    plane: None,
                    bounds: super::lane::tests::bounds(),
                    periods: periods(),
                    capture: None,
                    roll: None,
                    spaced: false,
                    requests: None,
                    status_us: Some(STATUS_US),
                    next_start: None,
                },
                stop: &stop,
                witness_us: &mut || 0,
                window_us: 2 * STATUS_US,
                persist: &mut |_| panic!("a restart role persists no local record"),
                attached: &mut || panic!("a restart role asks for no device reading"),
                record: &mut std::io::sink(),
                sink: &mut std::io::sink(),
                opens: &mut std::io::sink(),
                patience_us: u64::MAX,
                time: &Source::INITIAL,
            },
            turns(&control),
            (
                |_, _, _, _| Ok(()),
                |client| Ok(Lane::inline(client.take().expect("the client"), &storage)),
                |_| {},
            ),
            |_, _, _| Some(Exit::Fault("the later start served".to_owned())),
            |held| match held {
                Held::Driver { .. } => Ok(()),
                _ => Err(()),
            },
            |_| {
                let mut took = took.borrow_mut();
                took.push(link.status.take());
                stop.store(took.len() == PARK_PERIODS, Ordering::Release);
                true
            },
        )
    });
    assert!(
        matches!(ending.stopped, Stopped::Custody(Ok(()))),
        "the caller's stop takes the driver the later start connected"
    );
    Later {
        exit: ending.exit,
        left: ending.left,
        open: ending.open,
        sent: commands(&volume.registry).split_off(first),
        took: took.into_inner(),
    }
}

/// The parked status the agent's cases write out for a restart that refused `unheld`
/// ([`unheld_parked`](super::agent::tests::unheld_parked)), for `holder`'s volume and the run `run`.
fn unheld_parked(holder: &Holder, run: Run) -> Status {
    let written = super::agent::tests::unheld_parked(shard().get());
    let entry = written.entry.map(|entry| VolumeEntry {
        volume: holder.volume,
        ..entry
    });
    Status {
        volume: holder.volume,
        pid: run.0,
        incarnation: run.1,
        entry,
        ..written
    }
}

/// NO-HOLDER-HOLD at the host: a first start that exits behind the commit of its bump and ahead of its Acquire
/// leaves `E = 1`, no reservation and no retention marker, with the own pair registered behind an exit ahead of
/// the Acquire alone. A later start of the host reads the restart role, sends its first Report and no other
/// reservation command, refuses `unheld` and parks: the caller's stop takes its driver, the park publishes the
/// refusal's parked status ahead of each view period and stays until its stop request, and the shard record, the
/// volume record, the reservation, the medium and the local record stay as the first start left them.
#[test]
fn a_start_behind_a_first_start_that_exited_between_its_bump_and_its_acquire_parks_unheld_and_sends_no_register_or_acquire()
 {
    let (own, holder) = (fresh_tests::own(), fresh_tests::holder());
    for (exits, registered) in [
        (Exits::AheadOfRegister, Vec::new()),
        (Exits::AheadOfAcquire, vec![registrant(own, 1, false)]),
    ] {
        let volume = first_start(exits);
        let reservation = || {
            let table = volume.registry.borrow();
            (table.rtype, table.entries.clone(), table.medium)
        };
        let records = || {
            let volume_record = client(&volume.store)
                .read::<VolumeRecord>(Key::Volume(holder.volume))
                .expect("the volume record")
                .into_value();
            (fresh_tests::shard_now(&volume.store), volume_record)
        };
        let unheld = (0, registered, 0);
        assert_eq!(
            reservation(),
            unheld,
            "{exits:?}: the first start leaves no reservation and no medium command"
        );
        let left = records();
        assert_eq!(left.0, fresh_tests::shard_record(1), "{exits:?}");
        assert_eq!(
            role(&mut client(&volume.store), shard(), &holder),
            Ok(Role::Restart),
            "{exits:?}"
        );
        let later = later_start(&volume);
        assert_eq!(
            later.sent,
            ["report"],
            "{exits:?}: the later start sends its first Report and no Register, Acquire or preempt"
        );
        let check = restart::Check::Unheld;
        assert_eq!(
            (later.exit, later.left),
            (
                Exit::Refused(Refusal::Restart(check.clone())),
                Some(Exit::Stopped)
            ),
            "{exits:?}: the refusal parks, and the park stays until its stop request"
        );
        assert_eq!(
            later.open,
            Opening::Refused(Cause::Restart(check)),
            "{exits:?}"
        );
        assert_eq!(
            later.took,
            [Some(unheld_parked(&holder, run(2))); PARK_PERIODS],
            "{exits:?}: the park publishes the refusal's parked status ahead of each view period"
        );
        assert_eq!(
            (records(), reservation()),
            (left, unheld),
            "{exits:?}: no bump, no record write, no reservation change and no medium command"
        );
        assert!(
            volume.media.borrow().iter().all(|byte| *byte == 0),
            "{exits:?}: the medium stays blank"
        );
        let record = fresh_tests::local_record();
        assert_eq!(
            (
                marker_path(&volume.setup, &record).exists(),
                owner_records(&volume.setup).local(),
            ),
            (false, Ok(record)),
            "{exits:?}: the state directory holds the local record and no marker"
        );
    }
}

struct ClearFault;

impl Drop for ClearFault {
    fn drop(&mut self) {
        crate::storage::store::sim::WATERMARK_ERRNO.with(|errno| errno.set(None));
        crate::bind::record_step::SCRIPT.with(|script| *script.borrow_mut() = None);
    }
}

fn fill_records() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let steps = [
        RecordStep::Create,
        RecordStep::Write,
        RecordStep::FileSync,
        RecordStep::Link,
        RecordStep::Rename,
        RecordStep::Exchange,
        RecordStep::DirectorySync,
        RecordStep::Unlink,
    ];
    let mut outcomes = Vec::new();
    for step in steps {
        for _ in 0..40 {
            outcomes.push((step, Scripted::Errno(libc::ENOSPC)));
        }
    }
    SCRIPT.with(|script| {
        *script.borrow_mut() = Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        });
    });
}

fn exit_of<P, D>(recovery: super::recover::Recovery<'_, P, D>) -> String
where
    P: crate::storage::Platform,
    D: crate::storage::Disk,
{
    match recovery {
        super::recover::Recovery::Ended(ended) => {
            let cause = ended
                .cause
                .as_ref()
                .map(|cause| cause.to_string())
                .unwrap_or_default();
            format!(
                "{:?} parks={} cause={cause}",
                ended.exit,
                ended.exit.parks()
            )
        }
        super::recover::Recovery::Tenure(_) => "tenure".to_owned(),
        super::recover::Recovery::Waits => "waits".to_owned(),
    }
}

fn recover_fresh<R>(
    store: &crate::storage::store::sim::Shared,
    local: &mut R,
    full_log: bool,
    full_files: bool,
) -> String
where
    R: crate::failover::single_reach::HoldSource + crate::failover::single_reach::HoldRecords,
{
    use crate::storage::store::Client;
    use crate::storage::store::sim::MemLog;
    let _clear = ClearFault;
    let registry = registry();
    let kept = media(MEDIA);
    let own = fresh_tests::own();
    let (disk, control) = host_over(&registry, &kept, own);
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, []);
    let mut opened = Client::open(store.clone(), MemLog::default()).unwrap();
    if full_log {
        crate::storage::store::sim::WATERMARK_ERRNO.with(|errno| errno.set(Some(libc::ENOSPC)));
    }
    if full_files {
        fill_records();
    }
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let mut refusals = Refusals::default();
    let recovery = recover(
        (&HostGate::qualified(), &Source::INITIAL),
        (Role::Fresh, reached_over(store)),
        (&inputs(), &[]),
        Sources {
            client: &mut opened,
            local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut refusals,
        },
        fencer_of(disk, own, &arena, &clock),
        Box::new(crate::storage::gate_fixture::ZeroClock),
        (&mut attempts, 0),
    );
    exit_of(recovery)
}

/// A fresh authority write maps `ENOSPC` to `AdmissionError::DurableWrite`; `state_file_cause` reports the failed operation in the state directory.
#[test]
fn a_full_disk_on_the_authority_write_names_the_state_directory() {
    use crate::failover::admission::AdmissionError;
    use crate::failover::fresh::LocalRecords;
    let _clear = ClearFault;
    let setup = owner_setup();
    let key = fresh_tests::local_record().pair().key;
    fill_records();
    let refused = owner_records(&setup).persist(&fresh_tests::holder(), 0, key);
    let text = crate::bind::state_file_cause(AdmissionError::DurableWrite);
    assert_eq!(refused, Err(AdmissionError::DurableWrite));
    assert_eq!(
        text,
        "authority could not be written and synced in the state directory"
    );
}

fn serve_one(full: bool) -> String {
    use crate::storage::store::sim::WATERMARK_ERRNO;
    use crate::storage::warm_sim::object_key;
    let serving = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    super::serve::loop_tests::staged_fresh(serving, |mut stage| {
        let put_id = Cell::new(None);
        let inv_id = Cell::new(None);
        let put_out = RefCell::new(String::new());
        let inv_out = RefCell::new(String::new());
        let sent = Cell::new(false);
        let served = stage.serve(
            |rounds, turn, stop| {
                let active = rounds.client.borrow().state() == SessionState::Active;
                if active && !sent.get() {
                    if full {
                        WATERMARK_ERRNO.with(|errno| errno.set(Some(libc::ENOSPC)));
                    }
                    let now = turn * super::serve::loop_tests::ROUND_US;
                    let key = object_key(1);
                    let put = rounds.client.borrow_mut().put(
                        key,
                        crate::storage::CacheVersion(1),
                        now,
                        30_000_000,
                    );
                    let inv = rounds.client.borrow_mut().invalidate(key, 1, 1);
                    put_id.set(put.ok());
                    inv_id.set(inv.ok());
                    sent.set(true);
                }
                if sent.get() {
                    if let Some(id) = put_id.get() {
                        if let Some(outcome) = rounds.client.borrow().put_outcome(id) {
                            *put_out.borrow_mut() = format!("{outcome:?}");
                        }
                    }
                    if inv_id.get().is_some() {
                        if let Some(done) = rounds.client.borrow_mut().take_invalidated() {
                            *inv_out.borrow_mut() = format!("{done:?}");
                        }
                    }
                }
                if turn > 400 {
                    stop.store(true, Ordering::Release);
                }
            },
            |_, _| {},
        );
        format!(
            "exit={:?} parks={} put={} inv={}",
            served.exit,
            served.exit.parks(),
            put_out.borrow(),
            inv_out.borrow()
        )
    })
}

#[test]
fn a_full_disk_through_the_start_and_a_serving_owner() {
    use crate::storage::store::sim::WATERMARK_ERRNO;
    use crate::storage::warm_sim::object_key;
    let _clear = ClearFault;
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let memory = fresh_tests::Log::default();
    let mut memory_records = fresh_tests::records(&memory);
    let log_start = recover_fresh(&store, &mut memory_records, true, false);
    let setup = owner_setup();
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let mut files = owner_records(&setup);
    let authority_start = recover_fresh(&store, &mut files, false, true);
    let served = serve_one(true);
    WATERMARK_ERRNO.with(|errno| errno.set(None));
    let clean = serve_one(false);
    let free = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let memory = fresh_tests::Log::default();
    let mut memory_records = fresh_tests::records(&memory);
    let next = recover_fresh(&free, &mut memory_records, false, false);
    let rows = format!(
        "log-start={log_start} authority-start={authority_start} serving={served} clean={clean} next-start={next}"
    );
    eprintln!("ROOTFULL {rows}");
    assert!(
        !rows.contains("Retire"),
        "a full disk asked for a flip: {rows}"
    );
}
