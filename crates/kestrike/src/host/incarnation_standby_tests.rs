//! The standby branch of `begin` at its seams, over the doubles of the host test modules: each case observes
//! one branch of `begin` or of the driver that no fleet scenario isolates. The fleet steps a standby's wait one
//! view period a call, so it cuts `begin` at the first period and enters the branch for each later one; the
//! first case here drives one call of `begin` from its `Starting` status through several view periods to the
//! tenure of a takeover, which is the one place that path is held.

use super::*;
use crate::failover::detect::host::Revalidated;
use crate::failover::report::{
    RecordedRole, Recovery as Part, RecoveryCheck, RecoveryNext, RecoveryOutcome,
};
use crate::failover::restart::tests::{store, volume_id};
use crate::failover::takeover::tests::{
    d_host, designate, fence_owner, fence_page_zero, holder_on, shard_record, taken, volume_now,
    with_c,
};
use crate::host::Inbound;
use crate::host::fencer::Release;
use crate::host::fencer_tests::{host as driver_of, stop as stop_table};
use crate::host::incarnation::Period;
use crate::host::incarnation::{Early, Parking};
use crate::host::link::Arrival;
use crate::host::recover_tests::{class_of, two_reads};
use crate::host::standby_tests::{d_record, record_d};
use crate::host::time_namespace::Source;
use crate::host::wait_tests::keyed;
use crate::storage::HolderRefusal;
use crate::storage::gate_fixture::{GEOMETRY_UNWINDS, LIMITS_UNWIND_BEHIND, bounds_of};

/// C's local record, the named standby's.
fn c_record() -> LocalRecord {
    stored_c().0.expect("C's local record")
}

/// The witness of a nomination of the stored shard record's `(g, owner, E)`, valid until 1,000.
pub(super) fn witness_of(records: &Shared) -> Revalidated {
    Revalidated {
        shard: shard(),
        target: Target::of(&shard_now(records)),
        until_us: 1_000,
    }
}

/// The time past a call's last clock reading at which a case reads the volume's recovery part.
const AGE_US: u64 = 5;

/// One view period's script: the period's count from one, the link whose inbox holds the wait's nominations,
/// and the stop flag.
type Script<'s> = &'s mut dyn FnMut(u32, &Link, &AtomicBool);

/// One call of the period signal, scripted as a [`Script`] is, with the call's count from one in the period's
/// place. It answers whether the view period passed.
type Paced<'s> = &'s mut dyn FnMut(u32, &Link, &AtomicBool) -> bool;

/// The phase and run of the status a link's cell holds.
fn standing_on(link: &Link) -> Option<(Phase, Run)> {
    let held = link.status.hold();
    held.map(|status| (status.phase, status.run()))
}

/// The recorder of a call's store requests, which notes what the link's cell held when the call's first read
/// reached the store, and delivers the message a case left for a read to find ([`DELIVERS`]).
struct Noting<'n> {
    inner: Recorder,
    link: &'n Link,
    first: &'n Cell<Option<Option<(Phase, Run)>>>,
}

thread_local! {
    /// The message the harness's store delivers to the link's inbox at its next read, by the door of every
    /// other road: a delivery that stands between two steps of a wait which call nothing of the case's.
    static DELIVERS: Cell<Option<Inbound>> = const { Cell::new(None) };
}

/// The view period of [`paced`]: the case's script, and a note of each take the wait told it, with the
/// count of the period's calls ahead of that take.
struct Noted<'n, P> {
    period: P,
    calls: usize,
    took: &'n RefCell<Vec<(usize, Arrival)>>,
}

impl<P: FnMut(u64) -> bool> Period for Noted<'_, P> {
    fn pass(&mut self, bound_us: u64) -> bool {
        self.calls += 1;
        (self.period)(bound_us)
    }

    fn took(&mut self, arrival: Arrival) {
        self.took.borrow_mut().push((self.calls, arrival));
    }
}

impl Store for Noting<'_> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if self.first.get().is_none() {
            self.first.set(Some(standing_on(self.link)));
        }
        if let Some(message) = DELIVERS.take() {
            assert!(self.link.inbox.deliver(message), "the inbox takes it");
        }
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// What one call of [`begin`] left for a host of the takeover fixtures.
struct Left {
    /// The role of the call's tenure or end.
    role: Option<Role>,
    exit: Option<Exit>,
    /// The target of the tenure the call returned.
    tenure: Option<Target>,
    /// The cause of an end.
    cause: Option<Cause>,
    parking: Option<Parking>,
    /// What the fencer of the end released: `driver`, `outstanding`, `unconnected` or `refused`; none for a
    /// tenure.
    device: Option<&'static str>,
    /// Every store request, as `(write, key)`.
    calls: Vec<(bool, Key)>,
    /// The store requests issued when the connect ran.
    connected_at: Option<usize>,
    /// The phase and run of the status the link's cell held when the call's first read reached the store.
    first_read: Option<(Phase, Run)>,
    /// At each call of the period signal: the store requests issued, and the phase and run of the status the
    /// link's cell held.
    periods: Vec<(usize, Option<(Phase, Run)>)>,
    /// The key each call of the step that persists the local record was given.
    persists: Vec<ReservationKey>,
    /// The part the volume's recovery status reads [`AGE_US`] after the witness clock's reading.
    recovery: Part,
    /// Each nomination the wait told its view period it took, with the count of the period's calls ahead of
    /// the take.
    took: Vec<(usize, Arrival)>,
}

/// One call of [`begin`] for `host`, whose local record is `local`, over `records` and `registry`, announced on
/// `link` as run 7. `script` runs at each call of the period signal, which then answers that the view period
/// passed; the witness clock reads `now`. The fencer's connect and each call of the period signal note the
/// store requests issued so far.
fn begun(
    host: (Host, LocalRecord),
    world: (&Shared, &Control),
    link: &Link,
    now: &Cell<u64>,
    script: Script<'_>,
) -> Left {
    paced(host, world, link, now, &mut |period, link, stop| {
        script(period, link, stop);
        true
    })
}

thread_local! {
    static STARTS: Cell<bool> = const { Cell::new(false) };
}

/// [`begun`] under a script that answers each call of the period signal itself. The wait is told a window of
/// one status period, so each call of the signal is bounded by half of one, and the step that persists the
/// local record answers `local` as the record it made durable.
fn paced(
    (host, local): (Host, LocalRecord),
    (records, registry): (&Shared, &Control),
    link: &Link,
    now: &Cell<u64>,
    script: Paced<'_>,
) -> Left {
    let recorder = Recorder::new(records);
    let calls = RefCell::new(Vec::new());
    let issued = || {
        calls.borrow_mut().extend(keyed(&recorder));
        calls.borrow().len()
    };
    let first_read = Cell::new(None);
    let noting = Noting {
        inner: recorder.clone(),
        link,
        first: &first_read,
    };
    let mut client = Client::open(noting, MemLog::default()).unwrap();
    let pair = local.pair();
    let durable = local.clone();
    let (disk, control) = driver_of(registry, pair, 2);
    let connected_at = Cell::new(None);
    let connect = || {
        connected_at.set(Some(issued()));
        Ok((disk, pair))
    };
    let (arena, steps) = (arena_with(16, 9), Ticking::default());
    let mut local = fresh_tests::holding(&fresh_tests::Log::default(), local);
    let (mut refusals, mut status) = (Refusals::default(), RecoveryStatus::NO_ATTEMPT);
    let holder = holder_on(volume_id(), host, instance_of(host));
    if !STARTS.get()
        && let Some(recorded) = volume_now(records).enrolled(host)
    {
        status.settle(recorded, crate::failover::report::Barrier::Settled);
    }
    let mut plane = fresh_tests::plane_of(&holder);
    let inputs =
        Inputs::new(shard(), holder, bounds_of(limits()), limits(), 4).expect("the inputs");
    let announce = Announce {
        link,
        run: run(7),
        ended: None,
        unsettled: false,
        tries: NonZeroU32::MIN,
        taken_us: 0,
    };
    let stop = AtomicBool::new(false);
    let (periods, persists) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let took = RefCell::new(Vec::new());
    let waiting = Waiting {
        stop: &stop,
        period: Noted {
            period: |bound_us| {
                assert_eq!(bound_us, STATUS_US / 2, "half the window the wait was told");
                periods.borrow_mut().push((issued(), standing_on(link)));
                let period = periods.borrow().len() as u32;
                assert!(period < 100, "the wait never ended");
                script(period, link, &stop)
            },
            calls: 0,
            took: &took,
        },
        now: || now.get(),
        window_us: STATUS_US,
        persist: |key| {
            persists.borrow_mut().push(key);
            Ok(durable.clone())
        },
        attached: &mut || true,
    };
    let lookup = |peer| Some(instance_of(peer));
    let begun = begin(
        (
            &HostGate::qualified(),
            &StandbyGate::qualified(),
            &Source::INITIAL,
        ),
        &announce,
        (&inputs, &lookup, Execution::new([0; EXECUTION]), admitted),
        Sources {
            client: &mut client,
            local: &mut local,
            plane: &mut plane,
            refusals: &mut refusals,
        },
        Device {
            connect,
            arena: &arena,
            clock: &steps,
            single: None,
        },
        Box::new(ZeroClock),
        (&mut status, || 0),
        waiting,
    );
    let mut left = Left {
        role: None,
        exit: None,
        tenure: None,
        cause: None,
        parking: None,
        device: None,
        calls: Vec::new(),
        connected_at: connected_at.get(),
        first_read: first_read.get().flatten(),
        periods: periods.take(),
        persists: persists.take(),
        recovery: status.recovery(now.get() + AGE_US),
        took: took.take(),
    };
    match begun {
        Begun::Tenure { tenure, role } => {
            left.role = Some(role);
            left.tenure = Some(tenure.target());
        }
        Begun::Ended(ended) => {
            let ended = *ended;
            assert!(
                ended.unpublished.is_none(),
                "a wait's end hands no status over"
            );
            left.role = ended.role;
            left.exit = Some(ended.exit);
            left.cause = Some(ended.cause);
            left.parking = ended.parking;
            left.device = Some(match ended.device {
                Release::Unconnected => "unconnected",
                Release::Refused => "refused",
                Release::Driver(_) => "driver",
                Release::Outstanding(table) => {
                    stop_table(table, &control);
                    "outstanding"
                }
            });
        }
    }
    left.calls = calls.into_inner();
    left.calls.extend(keyed(&recorder));
    left
}

/// The status of run 7 in `phase`, as a cell held it at a call of the period signal.
fn held(phase: Phase) -> Option<(Phase, Run)> {
    Some((phase, run(7)))
}

/// One call of `begin` for C, the named standby, from its `Starting` status to the tenure of its takeover.
/// `begin` publishes `Starting` with its run and reads its role; the branch waits two view periods with one
/// role read each; and the nomination that names the record's `(g, owner, E)`, delivered to the link's inbox in
/// the third period, starts one takeover that commits. STARTING-ORDER holds for the standby role: the cell holds
/// the `Starting` status when the call's first read reaches the store, and still at the first view period,
/// where the store took the role read's two requests alone.
/// STANDBY-UNCONNECTED holds: the connect runs at no view period, and behind the takeover's compare-and-swap.
/// The record then names C owner at `E + 1` with no standby, and the tenure serves at that target.
#[test]
fn a_standby_s_begin_waits_out_its_view_periods_and_takes_over_at_a_nomination_of_its_target() {
    let records = store(shard_record(), with_c());
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(999));
    let witness = witness_of(&records);
    let left = begun(
        (c_host(), c_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |period, link, _| {
            if period == 3 {
                fence_owner(&records);
                assert!(link.inbox.deliver(Inbound::Nominate(witness)));
            }
        },
    );
    let named = Role::Standby {
        target: Target::of(&shard_record()),
    };
    assert_eq!((left.role, left.exit.as_ref()), (Some(named), None));
    assert_eq!(shard_now(&records), taken(&shard_record(), c_host()));
    assert_eq!(left.tenure, Some(Target::of(&shard_now(&records))));
    assert_eq!(
        left.first_read,
        held(Phase::Starting),
        "Starting stands ahead of the first store read"
    );
    assert_eq!(
        left.periods,
        [
            (2, held(Phase::Starting)),
            (4, held(Phase::Standby)),
            (6, held(Phase::Standby))
        ],
        "Starting stands at the first view period, behind the role read alone"
    );
    assert_eq!(
        left.calls[..6],
        [two_reads(), two_reads(), two_reads()].concat()
    );
    let cas = (left.calls.iter()).position(|call| *call == (true, Key::Shard(shard())));
    let cas = cas.expect("the takeover's compare-and-swap");
    assert!(
        left.connected_at.is_some_and(|at| at > cas),
        "the connect follows the takeover's write: {:?} against {cas}",
        left.connected_at
    );
    assert_eq!(commands(&registry), ["report", "lineage", "report"]);
    assert!(
        left.persists.is_empty(),
        "an enrolled standby persists nothing"
    );
    assert_eq!(
        (
            left.recovery.kind,
            left.recovery.outcome,
            left.recovery.attempts,
            left.recovery.age_us
        ),
        (
            Some(RecoveryKind::Takeover),
            Some(RecoveryOutcome::Completed),
            Some(1),
            Some(AGE_US)
        ),
        "the attempt is dated on the witness clock, which reads 999 where the turn clock reads 0"
    );
}

/// A nomination that names another target than the record's is refused: its takeover stops at its first step
/// with no write and no device command, the volume's recovery status reads the refusal with the next step
/// `stop`, and the wait goes on to its stop request. `begin` then ends `Exit::Stopped`, with no device connected
/// and no role for a park to wait in.
#[test]
fn a_nomination_of_another_target_is_refused_and_the_standby_s_wait_goes_on_to_its_stop() {
    let records = store(shard_record(), with_c());
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(0));
    let witness = witness_of(&records);
    let stale = Revalidated {
        target: Target {
            attempts: witness.target.attempts - 1,
            ..witness.target
        },
        ..witness
    };
    let left = begun(
        (c_host(), c_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |period, link, stop| match period {
            2 => assert!(link.inbox.deliver(Inbound::Nominate(stale))),
            4 => stop.store(true, Ordering::Release),
            _ => {}
        },
    );
    assert_eq!(left.exit, Some(Exit::Stopped));
    assert_eq!(left.cause, Some(Cause::Exit(Exit::Stopped)));
    assert_eq!(
        (left.device, left.connected_at, left.parking),
        (Some("unconnected"), None, None)
    );
    assert!(left.tenure.is_none());
    assert_eq!(left.periods.len(), 4, "the wait went on behind the refusal");
    assert!(
        left.calls.iter().all(|(write, _)| !write),
        "the refused takeover and the wait wrote nothing: {:?}",
        left.calls
    );
    assert!(commands(&registry).is_empty());
    assert_eq!(shard_now(&records), shard_record());
    let refused = Part {
        kind: Some(RecoveryKind::Takeover),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::Stale),
        next: Some(RecoveryNext::Stop),
        attempts: Some(1),
        age_us: Some(AGE_US),
        ..Part::UNAVAILABLE
    };
    assert_eq!(left.recovery, refused);
}

/// A nomination that the supervisor's side wrote to the inbox pipe reaches the waiting standby: the relay
/// of the owner's process reads the frame and puts the message into the link's inbox, the wait's next view
/// period takes it from there, and it starts one takeover. The records name the nominated target and hold
/// no fence mark of its owner, so that takeover stops at its fence check, with no write and no device
/// command, and the wait goes on to its stop. The wait tells its view period the take with the pipe's
/// road. The relay runs for the
/// length of the one view period that delivers, so no take of its thread stands beside a publication of the
/// wait. A relay that read no inbox pipe would leave the wait with no attempt, and an inbox that said the
/// road of `deliver` would say `other`.
#[test]
fn a_nomination_from_the_supervisor_s_pipe_reaches_a_waiting_standby_whose_takeover_stops_at_its_fence_check()
 {
    use crate::bind::supervise::frames::{Ends, Inlet, pipe, relay, send};
    use crate::host::link::{Road, VERSION};
    use crate::storage::{BootClock, ServingClock};
    let records = store(shard_record(), with_c());
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(0));
    // The relay reads the expiry against the boot clock, and the wait against its witness clock, which
    // reads 0 here.
    let boot_us = BootClock::default().now_us().expect("a reading");
    let witness = Revalidated {
        until_us: boot_us + 600_000_000,
        ..witness_of(&records)
    };
    let (_statuses, status) = pipe().expect("a status pipe");
    let (inbox, messages) = pipe().expect("an inbox pipe");
    let ends = Ends {
        statuses: std::fs::File::from(status),
        inlet: Some(Inlet::unchecked(inbox)),
    };
    let mut messages = std::fs::File::from(messages);
    let left = begun(
        (c_host(), c_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |period, link, stop| match period {
            2 => {
                send(&Inbound::Nominate(witness), VERSION, &mut messages)
                    .expect("the pipe takes the frame");
                let (publishing, published) = std::sync::mpsc::channel();
                std::thread::scope(|scope| {
                    let relaying = scope.spawn(|| {
                        let said =
                            &mut |refused| panic!("the relay turned nothing down: {refused}");
                        relay(link, &ends, published, said);
                    });
                    let bound = std::time::Instant::now() + std::time::Duration::from_secs(30);
                    while link.inbox.hold().is_empty() {
                        assert!(
                            std::time::Instant::now() < bound,
                            "the relay delivered nothing"
                        );
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    drop(publishing);
                    relaying.join().expect("the relay");
                });
            }
            4 => stop.store(true, Ordering::Release),
            _ => {}
        },
    );
    assert_eq!(left.exit, Some(Exit::Stopped));
    assert_eq!(left.periods.len(), 4, "the wait went on behind the refusal");
    assert!(
        left.calls.iter().all(|(write, _)| !write),
        "the refused takeover and the wait wrote nothing: {:?}",
        left.calls
    );
    assert!(commands(&registry).is_empty());
    assert_eq!(shard_now(&records), shard_record());
    let refused = Part {
        kind: Some(RecoveryKind::Takeover),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::Unfenced),
        attempts: Some(1),
        ..left.recovery
    };
    assert_eq!(left.recovery, refused);
    let by_pipe = Arrival {
        witness,
        road: Road::SupervisorPipe,
    };
    assert_eq!(
        left.took,
        [(2, by_pipe)],
        "one take, behind the period that delivered"
    );
}

/// `entry_on` samples the standing entry and leaves the published status available to `take`.
fn entry_on(link: &Link) -> Option<(Option<RecordedRole>, Option<bool>)> {
    let held = link.status.hold();
    let entry = held.as_ref().and_then(|status| status.entry.as_ref());
    entry.map(|entry| (entry.role, entry.named))
}

#[test]
fn an_unnamed_role_s_begin_waits_and_takes_over_in_the_same_call_once_the_record_names_it_standby()
{
    let records = store(shard_record(), with_c());
    designate(&records, None);
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(999));
    let mut entries = Vec::new();
    let left = begun(
        (c_host(), c_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |period, link, _| {
            entries.push(entry_on(link));
            match period {
                2 => designate(&records, Some(c_host())),
                3 => {
                    fence_owner(&records);
                    assert!(link.inbox.deliver(Inbound::Nominate(witness_of(&records))));
                }
                _ => {}
            }
        },
    );
    assert_eq!(
        (left.role, left.exit.as_ref()),
        (Some(Role::Unnamed), None),
        "the tenure returns under the role of begin's role read"
    );
    assert_eq!(shard_now(&records), taken(&shard_record(), c_host()));
    assert_eq!(left.tenure, Some(Target::of(&shard_now(&records))));
    assert_eq!(
        left.first_read,
        held(Phase::Starting),
        "Starting stands ahead of the first store read"
    );
    assert_eq!(
        left.periods,
        [
            (2, held(Phase::Starting)),
            (4, held(Phase::Standby)),
            (6, held(Phase::Standby))
        ],
        "one Starting status, then the wait's statuses under the same run, a role read a period"
    );
    let waiting = |named| Some((Some(RecordedRole::Standby), Some(named)));
    assert_eq!(
        entries,
        [None, waiting(false), waiting(true)],
        "the standing entry reads named once the record names the host standby"
    );
    let cas = (left.calls.iter()).position(|call| *call == (true, Key::Shard(shard())));
    let cas = cas.expect("the takeover's compare-and-swap");
    assert!(
        left.connected_at.is_some_and(|at| at > cas),
        "the connect follows the takeover's write: {:?} against {cas}",
        left.connected_at
    );
    assert_eq!(commands(&registry), ["report", "lineage", "report"]);
    assert!(
        left.persists.is_empty(),
        "an enrolled host persists nothing"
    );
    assert_eq!(
        (
            left.recovery.kind,
            left.recovery.outcome,
            left.recovery.attempts
        ),
        (
            Some(RecoveryKind::Takeover),
            Some(RecoveryOutcome::Completed),
            Some(1)
        )
    );
}

/// When `latest(d_host())` returns `None`, `begin` reads `Role::Unnamed`. Each of the two view periods reads
/// the role once and publishes an `Unrecorded` entry. The stop request ends the wait with `Exit::Stopped` and
/// `Release::Unconnected`.
#[test]
fn an_unnamed_host_with_no_attach_entry_waits_on_its_role_reads_alone_until_its_stop() {
    let records = store(shard_record(), with_c());
    fence_page_zero(&records);
    assert!(volume_now(&records).latest(d_host()).is_none(), "premise");
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(0));
    let mut entries = Vec::new();
    let left = begun(
        (d_host(), d_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |period, link, stop| {
            entries.push(entry_on(link));
            stop.store(period == 3, Ordering::Release);
        },
    );
    assert_eq!(
        (left.role, left.exit, left.cause),
        (
            Some(Role::Unnamed),
            Some(Exit::Stopped),
            Some(Cause::Exit(Exit::Stopped))
        )
    );
    assert_eq!(
        (left.device, left.connected_at, left.parking),
        (Some("unconnected"), None, None)
    );
    assert_eq!(
        left.calls,
        two_reads().repeat(3),
        "begin's role read and one role read in each of two view periods"
    );
    assert!(left.persists.is_empty() && commands(&registry).is_empty());
    let unrecorded = Some((Some(RecordedRole::Unrecorded), Some(false)));
    assert_eq!(entries, [None, unrecorded, unrecorded]);
}

fn close(records: &Shared, host: Host, kind: EventKind) {
    rewrite_volume(records, |volume| {
        let (seq, _) = volume.latest(host).expect("the host's entry");
        let entry = volume.events.iter_mut().find(|event| event.seq == seq);
        entry.expect("the entry").kind = kind;
    });
}

/// A wait enrolls only a live attach on an active volume. Once D's entry reads `Ended` or `Gone`, or its
/// volume reads `Retired`, each view period issues `two_reads()` alone and publishes `Unrecorded`.
#[test]
fn an_unnamed_host_whose_attach_ended_or_whose_volume_left_the_active_state_enrolls_nothing_again()
{
    type Change = fn(u32, &Shared);
    let rows: [(&str, Change); 3] = [
        ("an ended attach", |period, records| {
            if period == 3 {
                close(records, d_host(), EventKind::Ended);
            }
        }),
        ("a gone attach", |period, records| match period {
            3 => close(records, d_host(), EventKind::Ended),
            4 => rewrite_volume(records, |volume| {
                volume.pairs.retain(|pair| pair.host != d_host());
            }),
            5 => close(records, d_host(), EventKind::Gone),
            _ => {}
        }),
        ("a retired volume", |period, records| {
            if period == 3 {
                rewrite_volume(records, |volume| volume.state = VolumeState::Retired);
            }
        }),
    ];
    for (row, change) in rows {
        let records = store(shard_record(), with_c());
        fence_page_zero(&records);
        record_d(&records);
        let registry = own_holds();
        let (link, now) = (Link::default(), Cell::new(0));
        let mut entries = Vec::new();
        let left = begun(
            (d_host(), d_record()),
            (&records, &registry),
            &link,
            &now,
            &mut |period, link, stop| {
                entries.push(entry_on(link).map(|(role, _)| role));
                change(period, &records);
                stop.store(period == 7, Ordering::Release);
            },
        );
        assert_eq!(
            (left.role, left.exit),
            (Some(Role::Unnamed), Some(Exit::Stopped)),
            "{row}"
        );
        assert_eq!(
            left.persists,
            [d_record().pair().key],
            "{row}: the one persist of the first view period"
        );
        let writes: Vec<_> = (left.calls.iter()).filter(|(write, _)| *write).collect();
        assert_eq!(
            writes,
            [
                &(true, Key::Volume(volume_id())),
                &(true, Key::Shard(shard()))
            ],
            "{row}: the one enrollment of the first view period, with its write-back"
        );
        let changed = left.periods[2].0;
        assert_eq!(
            left.calls[changed..],
            two_reads().repeat(4),
            "{row}: one role read in each view period from the third on, and no other request"
        );
        let role = |role| Some(Some(role));
        let unrecorded = role(RecordedRole::Unrecorded);
        assert_eq!(
            entries,
            [
                None,
                unrecorded,
                role(RecordedRole::Standby),
                unrecorded,
                unrecorded,
                unrecorded,
                unrecorded,
            ],
            "{row}: Starting, the enrolling period's entry, the enrolled host's, then none of a wait"
        );
        assert_eq!(
            (left.device, left.connected_at, left.parking),
            (Some("unconnected"), None, None),
            "{row}"
        );
        assert!(commands(&registry).is_empty(), "{row}");
    }
}

/// A stop request while a standby waits ends its incarnation `Exit::Stopped` at the next view period: one role
/// read a period until then, no write, no attempt on the recovery status, no device connected and no role for a
/// park to wait in.
#[test]
fn a_stop_while_a_standby_waits_ends_its_begin_stopped_with_no_device() {
    let records = store(shard_record(), with_c());
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(0));
    let left = begun(
        (c_host(), c_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |period, _, stop| stop.store(period == 2, Ordering::Release),
    );
    assert_eq!(left.exit, Some(Exit::Stopped));
    assert_eq!(left.cause, Some(Cause::Exit(Exit::Stopped)));
    assert_eq!(
        (left.device, left.connected_at, left.parking),
        (Some("unconnected"), None, None)
    );
    assert_eq!(left.periods.len(), 2);
    assert_eq!(left.calls, [two_reads(), two_reads()].concat());
    assert!(commands(&registry).is_empty());
    let unmarked = RecoveryStatus::NO_ATTEMPT.recovery(now.get() + AGE_US);
    assert_eq!(
        left.recovery, unmarked,
        "a wait that runs no takeover marks none"
    );
}

#[test]
fn a_process_whose_begin_starts_over_its_enrolled_pair_writes_the_shard_record_back_in_its_first_view_period()
 {
    use crate::failover::takeover::tests::{b_host, stored_b, with_c_and_b};
    use crate::storage::store::Key;
    let b_record = || stored_b().0.expect("B's local record");
    for (role, host, local) in [
        ("standby", c_host(), c_record()),
        ("unnamed", b_host(), b_record()),
    ] {
        let records = store(shard_record(), with_c_and_b());
        let registry = own_holds();
        let (link, now) = (Link::default(), Cell::new(0));
        STARTS.set(true);
        let left = begun(
            (host, local),
            (&records, &registry),
            &link,
            &now,
            &mut |period, _, stop| stop.store(period == 3, Ordering::Release),
        );
        STARTS.set(false);
        assert_eq!(left.exit, Some(Exit::Stopped), "{role}");
        let written = [(false, Key::Shard(shard())), (true, Key::Shard(shard()))];
        let calls = [two_reads().as_slice(), &two_reads(), &written, &two_reads()].concat();
        assert_eq!(left.calls, calls, "{role}");
        assert!(left.persists.is_empty(), "{role}");
        assert_eq!(
            (left.device, left.connected_at),
            (Some("unconnected"), None)
        );
        assert!(commands(&registry).is_empty(), "{role}");
    }
}

/// A role read of the wait that names the host owner ends the incarnation `Rerun(RoleChanged)`. The standby's
/// `begin` runs no sequence for the role its wait read: it writes nothing and connects no device, and the next
/// incarnation reads its role anew.
#[test]
fn a_role_change_while_a_standby_waits_ends_its_begin_with_no_sequence_of_the_new_role() {
    let records = store(shard_record(), with_c());
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(0));
    let left = begun(
        (c_host(), c_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |period, _, _| {
            if period == 2 {
                rewrite(&records, |record| taken(&record, c_host()));
            }
        },
    );
    let changed = Exit::Rerun(Rerun::RoleChanged);
    assert_eq!(left.exit, Some(changed.clone()));
    assert_eq!(left.cause, Some(Cause::Exit(changed)));
    let named = Role::Standby {
        target: Target::of(&shard_record()),
    };
    assert_eq!(left.role, Some(named), "the role the incarnation began in");
    assert_eq!(
        (left.device, left.connected_at, left.parking),
        (Some("unconnected"), None, None)
    );
    assert_eq!(left.periods.len(), 2);
    assert_eq!(
        left.calls,
        [two_reads(), two_reads(), two_reads()].concat(),
        "three role reads and no write"
    );
    assert!(commands(&registry).is_empty());
}

/// A named standby whose live attach holds no enrolled pair enrolls through the branch. The step that persists
/// the local record, which `begin` was given, is asked once, with the key of that attach; the wait
/// enrolls the pair of the record that step answered; and the wait goes on to its stop with no device
/// connected.
#[test]
fn a_named_standby_attached_with_no_pair_enrolls_through_the_branch_and_waits_on() {
    enrolls_through_the_branch(Some(d_host()));
}

#[test]
fn an_unnamed_host_attached_with_no_pair_enrolls_through_the_branch_and_waits_on() {
    enrolls_through_the_branch(None);
}

fn enrolls_through_the_branch(standby: Option<Host>) {
    let records = store(shard_record(), with_c());
    fence_page_zero(&records);
    record_d(&records);
    designate(&records, standby);
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(0));
    let left = begun(
        (d_host(), d_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |period, _, stop| stop.store(period == 3, Ordering::Release),
    );
    assert_eq!(left.exit, Some(Exit::Stopped));
    assert_eq!(
        left.persists,
        [d_record().pair().key],
        "one call, with the key of D's live attach"
    );
    let writes: Vec<_> = (left.calls.iter()).filter(|(write, _)| *write).collect();
    assert_eq!(
        writes,
        [
            &(true, Key::Volume(volume_id())),
            &(true, Key::Shard(shard()))
        ],
        "the one enrollment, then the shard record's write-back"
    );
    assert_eq!(
        volume_now(&records).enrolled(d_host()),
        Some(d_record().pair())
    );
    assert_eq!(
        (left.device, left.connected_at),
        (Some("unconnected"), None)
    );
    assert_eq!(
        left.periods.len(),
        3,
        "the wait went on behind the enrollment"
    );
    assert!(commands(&registry).is_empty());
}

/// A witness that reaches the link's inbox inside a view period ends that period. The wait reads the inbox
/// behind each call of the period signal that answers that its period goes on, so the signal is not called a
/// second time: the role read and the takeover follow the one call, and the takeover commits.
#[test]
fn a_witness_delivered_inside_a_view_period_ends_the_period_and_starts_the_takeover() {
    let records = store(shard_record(), with_c());
    fence_owner(&records);
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(999));
    let witness = witness_of(&records);
    let left = paced(
        (c_host(), c_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |call, link, _| {
            assert_eq!(call, 1, "the witness ended its view period");
            assert!(link.inbox.deliver(Inbound::Nominate(witness)));
            false
        },
    );
    assert_eq!(left.periods.len(), 1);
    assert_eq!(shard_now(&records), taken(&shard_record(), c_host()));
    assert_eq!(left.tenure, Some(Target::of(&shard_now(&records))));
    assert_eq!(
        (left.recovery.kind, left.recovery.attempts),
        (Some(RecoveryKind::Takeover), Some(1))
    );
}

/// The control of STANDBY-UNCONNECTED. Under the plant that starts the branch's fencer ahead of the arm, the
/// connect runs behind the role read's two requests and ahead of every view period, and the arm refuses the
/// wait with the fault of a waiting role whose fencer had connected: the driver comes back with no view period
/// run, where the unplanted wait of the cases above connects nothing.
#[test]
fn control_a_fencer_started_ahead_of_the_arm_ends_a_standby_s_begin_before_any_view_period() {
    let records = store(shard_record(), with_c());
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(0));
    let _started = Early::set(true);
    let left = begun(
        (c_host(), c_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |_, _, _| panic!("a wait the arm refused runs no view period"),
    );
    let fault = "a waiting role took a fencer that had connected";
    assert_eq!(left.exit, Some(Exit::Fault(fault.to_owned())));
    assert_eq!(
        (left.device, left.connected_at),
        (Some("driver"), Some(2)),
        "the planted connect ran behind the role read and ahead of the wait"
    );
    assert!(left.periods.is_empty());
    assert_eq!(left.calls, two_reads());
    assert!(commands(&registry).is_empty());
}

/// C's holder on the warm volume, for an incarnation of the named standby through the driver.
pub(super) fn c_holder() -> Holder {
    Holder {
        host: c_host(),
        instance: instance_of(c_host()),
        ..*inputs().holder()
    }
}

/// Through the driver a standby role waits in the caller's `park`, its view period, and its stop request ends
/// the wait. The wait is told the caller's window: under a window of one status period each call of the `park`
/// is bounded by half of one, which the harness holds. The end is a refused open whose cause is that exit,
/// offered as one open line. No exit of the wait parks and no disk was connected, so no stop and no park run,
/// and the transport and the client return.
#[test]
fn a_standby_through_the_driver_waits_in_the_caller_s_park_and_ends_stopped_with_its_transport() {
    let (world, link) = (World::standby(), Link::default());
    let drive = Drive {
        holder: c_holder(),
        window_us: STATUS_US,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
    let ending = ran.ending.expect("a standby's wait ends");
    assert_eq!((ending.exit.clone(), ending.left), (Exit::Stopped, None));
    assert_eq!(ending.open, Opening::Refused(Cause::Exit(Exit::Stopped)));
    assert_eq!(ran.opened, Some(ending.open));
    assert_eq!(
        ran.events,
        ["park", "park", "told"],
        "two view periods, then the refused open's report, and no stop"
    );
    assert_eq!((ending.stopped, ran.custody), (Stopped::Nothing(()), None));
    assert!(ending.client.is_some() && ending.unpublished.is_none());
    assert_eq!(
        lines,
        ["open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Stopped"]
    );
    assert!(commands(&world.registry).is_empty());
    assert_eq!(shard_now(&world.store).attempts, 4, "no takeover ran");
}

/// Through the driver a role read of the wait that names the host owner ends the incarnation
/// `Rerun(RoleChanged)` as a stop request ends it: a refused open whose cause is that exit, offered as one open
/// line, with no stop, no park and no sequence of the new role, and the transport and the client returned.
#[test]
fn a_role_change_while_a_standby_waits_through_the_driver_ends_with_its_transport_and_no_stop() {
    for named in [true, false] {
        let (world, link) = (World::standby(), Link::default());
        if !named {
            designate(&world.store, None);
        }
        let mut owned = || rewrite(&world.store, |record| taken(&record, c_host()));
        let drive = Drive {
            holder: c_holder(),
            park: &mut owned,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
        let ending = ran.ending.expect("a wait ends");
        let changed = Exit::Rerun(Rerun::RoleChanged);
        assert_eq!(
            (ending.exit.clone(), ending.left),
            (changed.clone(), None),
            "named standby {named}"
        );
        assert_eq!(
            ending.role.map(|role| role == Role::Unnamed),
            Some(!named),
            "the role the incarnation read"
        );
        assert_eq!(ending.open, Opening::Refused(Cause::Exit(changed)));
        assert_eq!(ran.opened, Some(ending.open));
        assert_eq!(ran.events, ["park", "told"], "no stop and no park");
        assert_eq!((ending.stopped, ran.custody), (Stopped::Nothing(()), None));
        assert!(ending.client.is_some() && ending.unpublished.is_none());
        assert_eq!(
            lines,
            [
                "open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Rerun rerun=RoleChanged"
            ]
        );
        assert!(commands(&world.registry).is_empty());
        assert_eq!(
            shard_now(&world.store).attempts,
            5,
            "no bump of the new role"
        );
    }
}

/// The rule of a `park` that ends at once: behind it a standby's wait issued the two requests of one role
/// read, the one `begin` makes, and no more.
fn one_view_period(requests: &[(bool, Key)]) -> Result<(), &'static str> {
    match requests == two_reads() {
        true => Ok(()),
        false => Err("a park that ended at once paced no role read"),
    }
}

/// A caller whose `park` answers at once that its period passed holds no process parked, and such a `park`
/// paces no role read of a standby's wait. Where it stores the stop flag at every call, the wait ends
/// `Exit::Stopped` at its first view period: the store took the role read of `begin` alone, and the end is a
/// refused open with the transport returned and no stop. The wait did nothing of its own ahead of that end.
///
/// Over D, a named standby whose live attach holds no enrolled pair, which a wait that ran its period would
/// enroll: the store took the role read of `begin` and no other request, so no write, the step that
/// persists the local record was not asked, the connect was not called, and the volume record holds no
/// pair of D. Over C, the enrolled standby: the link's cell holds the incarnation's `Starting` status and
/// no status of the wait, the witness clock was never read, the nomination of the record's target that
/// stood in the inbox from ahead of the incarnation stands there unread, so no takeover began, and the
/// connect was never called.
#[test]
fn a_park_that_ends_at_once_and_stores_the_stop_ends_a_standby_s_wait_at_its_first_view_period() {
    let world = World {
        other: Some(d_record),
        ..World::standby()
    };
    fence_page_zero(&world.store);
    record_d(&world.store);
    designate(&world.store, Some(d_host()));
    let asked = Rc::new(Cell::new(0_u32));
    let asking = Rc::clone(&asked);
    let connected = Rc::new(Cell::new(false));
    let connecting = Rc::clone(&connected);
    let drive = Drive {
        holder: Holder {
            host: d_host(),
            instance: instance_of(d_host()),
            ..*inputs().holder()
        },
        halts_in_park: true,
        persist: Box::new(move |_| {
            asking.set(asking.get() + 1);
            Ok(d_record())
        }),
        connecting: Box::new(move || connecting.set(true)),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &Link::default(), drive);
    let requests = keyed(&ran.recorder);
    assert_eq!(one_view_period(&requests), Ok(()), "{requests:?}");
    let writes = requests.iter().filter(|(write, _)| *write).count();
    let did = (writes, asked.get(), connected.get());
    assert_eq!(did, (0, 0, false), "no enrollment and no connect");
    assert_eq!(volume_now(&world.store).enrolled(d_host()), None);
    let ending = ran.ending.expect("a standby's wait ends");
    assert_eq!(
        (ending.exit, ran.events),
        (Exit::Stopped, vec!["park", "told"])
    );

    let (world, link) = (World::standby(), Link::default());
    let nominated = Inbound::Nominate(witness_of(&world.store));
    assert!(link.inbox.deliver(nominated));
    let readings = Rc::new(Cell::new(0_u32));
    let read = Rc::clone(&readings);
    let connected = Rc::new(Cell::new(false));
    let connecting = Rc::clone(&connected);
    let drive = Drive {
        holder: c_holder(),
        halts_in_park: true,
        witness_us: Box::new(move || {
            read.set(read.get() + 1);
            999
        }),
        connecting: Box::new(move || connecting.set(true)),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let requests = keyed(&ran.recorder);
    assert_eq!(one_view_period(&requests), Ok(()), "{requests:?}");
    let ending = ran.ending.expect("a standby's wait ends");
    assert_eq!(ending.exit, Exit::Stopped);
    assert_eq!(ran.events, ["park", "told"]);
    assert_eq!((ending.stopped, ran.custody), (Stopped::Nothing(()), None));
    let published = standing_on(&link).map(|(phase, _)| phase);
    assert_eq!(published, Some(Phase::Starting), "no status of the wait");
    assert_eq!(readings.get(), 0, "no reading of the witness clock");
    assert_eq!(link.inbox.hold().len(), 1, "the nomination stays unread");
    assert!(!connected.get(), "the connect is uncalled");
}

/// The control of [`one_view_period`]. Behind a `park` that answers at once and stores no stop at its first
/// call, the wait reads its role again, and the rule fails on the store's count. The harness's `park` bounds
/// the run: it stores the stop at its second call.
#[test]
fn control_a_park_that_ends_at_once_and_stores_no_stop_fails_the_one_view_period_rule() {
    let (world, link) = (World::standby(), Link::default());
    let drive = Drive {
        holder: c_holder(),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let requests = keyed(&ran.recorder);
    assert_eq!(requests, [two_reads(), two_reads()].concat());
    assert_eq!(
        one_view_period(&requests),
        Err("a park that ended at once paced no role read")
    );
}

/// The driver lends the wait the caller's step that persists the local record. Through the driver a named
/// standby whose live attach holds no enrolled pair enrolls as it does through `begin`: the caller's step is
/// asked once, with the key of that attach, the wait enrolls the pair of the record the step
/// answered, and the wait goes on to its stop request with no device connected and no call of the caller's
/// stop. Where the driver lends a step of its own, the caller's is never asked and the pair stays out of the
/// volume record.
#[test]
fn a_named_standby_attached_with_no_pair_enrolls_through_the_driver_by_the_caller_s_persist_step() {
    let world = World {
        other: Some(d_record),
        ..World::standby()
    };
    fence_page_zero(&world.store);
    record_d(&world.store);
    designate(&world.store, Some(d_host()));
    let link = Link::default();
    let asked = Rc::new(RefCell::new(Vec::new()));
    let keys = Rc::clone(&asked);
    let drive = Drive {
        holder: Holder {
            host: d_host(),
            instance: instance_of(d_host()),
            ..*inputs().holder()
        },
        persist: Box::new(move |key| {
            keys.borrow_mut().push(key);
            Ok(d_record())
        }),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a standby's wait ends");
    assert_eq!(ending.exit, Exit::Stopped);
    assert_eq!(
        *asked.borrow(),
        [d_record().pair().key],
        "one call, with the key of D's live attach"
    );
    assert_eq!(
        volume_now(&world.store).enrolled(d_host()),
        Some(d_record().pair())
    );
    let requests = keyed(&ran.recorder);
    let writes: Vec<_> = requests.iter().filter(|(write, _)| *write).collect();
    assert_eq!(
        writes,
        [
            &(true, Key::Volume(volume_id())),
            &(true, Key::Shard(shard()))
        ],
        "the one enrollment, then the shard record's write-back"
    );
    assert_eq!(ran.events, ["park", "park", "told"]);
    assert_eq!((ending.stopped, ran.custody), (Stopped::Nothing(()), None));
    assert!(commands(&world.registry).is_empty());
}

/// A drive of C through the driver whose first view period delivers `witness` to the link's inbox, read at
/// 999 on the witness clock, one microsecond ahead of its expiry.
pub(super) fn nominated<'d>(deliver: &'d mut dyn FnMut()) -> Drive<'d> {
    Drive {
        holder: c_holder(),
        park: deliver,
        witness_us: Box::new(|| 999),
        ..Drive::plain()
    }
}

/// Through the driver a standby's takeover goes on as a restart does: the nomination its first view period
/// finds in the link's inbox starts the takeover, whose tenure the driver brings up warm, tells its caller of
/// ahead of the first serving turn, serves to the stop and hands to the caller's stop once. The record names C
/// owner at `E = 5`, and the open is at the epoch of that attempt.
#[test]
fn a_standby_s_takeover_through_the_driver_opens_warm_and_serves_to_the_stop() {
    let (world, link) = (World::fenced(), Link::default());
    let witness = witness_of(&world.store);
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let ran = incarnation(&world, &link, nominated(&mut deliver));
    let ending = ran.ending.expect("a takeover's tenure ends at the stop");
    let record = shard_now(&world.store);
    assert_eq!(
        (record.owner, record.standby, record.attempts),
        (c_host(), None, 5)
    );
    assert_eq!(
        commands(&world.registry)[..3],
        ["report", "lineage", "report"]
    );
    let Opening::Warm(generation, epoch) = ending.open else {
        panic!("the open ended {:?}", ending.open);
    };
    assert_eq!((generation, epoch.get()), (record.generation, 10));
    assert_eq!(ran.opened, Some(ending.open.clone()));
    assert_eq!(
        (ending.exit, ending.left, ending.fallback, ending.refusal),
        (Exit::Stopped, None, None, None)
    );
    assert_eq!(
        (&ran.events[..], ending.stopped),
        (
            &["park", "told", "turn", "stop", "lane"][..],
            Stopped::Custody(Ok(()))
        ),
        "one view period, then the open's report ahead of the first serving turn and one stop"
    );
    assert_eq!(ran.custody, Some(Handed::Driver));
    assert!(ending.unpublished.is_none() && ending.client.is_some());
    let recovery = ran.status.recovery(0);
    assert_eq!(
        (recovery.kind, recovery.attempts),
        (Some(RecoveryKind::Takeover), Some(1)),
        "{recovery:?}"
    );
}

const LEAKED: [u8; KEY_LEN] = [0x51; KEY_LEN];
const ISSUED: [u8; KEY_LEN] = [0x52; KEY_LEN];

/// The line the driver writes for a nomination that a wait of `run` over the holder C took by `road`, whole
/// and with its line feed, from the fixture's own values.
fn nomination_line(witness: &Revalidated, run: Run, road: &str) -> String {
    let (target, volume) = (witness.target, c_holder().volume);
    format!(
        "line=nomination shard={} volume={} pid={} incarnation={} generation={} owner={} attempts={} until_us={} road={road}\n",
        witness.shard.get(),
        volume.as_str(),
        run.0,
        run.1.get(),
        target.generation.get(),
        target.owner.get(),
        target.attempts,
        witness.until_us
    )
}

/// The lines of `sunk`, a sink's bytes, that say a nomination, each with its line feed.
fn nomination_lines(sunk: &[u8]) -> Vec<String> {
    let lines = std::str::from_utf8(sunk).expect("the sink's lines are text");
    let said = lines.split_inclusive('\n');
    said.filter(|line| line.starts_with("line=nomination "))
        .map(str::to_owned)
        .collect()
}

/// ROAD-SAID through the driver: for the nomination a standby's wait took, the driver writes one line to
/// the caller's sink, with the nomination's shard, its volume, the process and the incarnation of the run
/// that took it, the target, the expiry and the road it came by. The line is compared whole. A nomination
/// that the pipe's door queued is said as `supervisor-pipe`, and the same nomination through `deliver`,
/// the door of every other road, as `other`: no line gives the pipe's word for another road. A driver that
/// said nothing would leave no such line, one that said the pipe's road for every take would fail the
/// first row, and one that left the process or the incarnation out would fail both.
#[test]
fn the_driver_says_the_nomination_a_wait_took_in_one_line_with_its_expiry_and_the_road_it_came_by()
{
    for (piped, road) in [(false, "other"), (true, "supervisor-pipe")] {
        let (world, link) = (World::fenced(), Link::default());
        let witness = witness_of(&world.store);
        let mut deliver = || {
            let nominate = Inbound::Nominate(witness);
            let _ = match piped {
                true => link.inbox.piped(nominate),
                false => link.inbox.deliver(nominate),
            };
        };
        let drive = nominated(&mut deliver);
        let run = drive.run;
        let ran = incarnation(&world, &link, drive);
        assert!(
            ran.ending.is_some(),
            "{road}: the takeover's tenure ends at the stop"
        );
        assert_eq!(
            nomination_lines(&ran.lines.1),
            [nomination_line(&witness, run, road)],
            "{road}: one whole line for the one take"
        );
        assert_eq!(link.inbox.arrival(), None, "{road}: the link keeps no take");
    }
}

/// Two takes with no view period between them are each told, at their take. The first call of the view
/// period delivers a nomination and answers that the period goes on, so the wait takes that nomination and
/// ends its sleep; a second nomination of a later expiry arrives inside the role read that follows, and the
/// arm's own take finds it with no call of the view period between the two. The wait tells the period it
/// was lent both, in the order it took them, each behind the one call of the period. A wait that left its
/// last take for the next view period to say would tell of the second alone.
#[test]
fn two_takes_with_no_view_period_between_them_are_each_said_at_their_take() {
    let records = store(shard_record(), with_c());
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(0));
    let first = witness_of(&records);
    let second = Revalidated {
        until_us: first.until_us + 1,
        ..first
    };
    let left = paced(
        (c_host(), c_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |period, link, stop| match period {
            1 => {
                assert!(link.inbox.deliver(Inbound::Nominate(first)));
                DELIVERS.set(Some(Inbound::Nominate(second)));
                false
            }
            _ => {
                stop.store(true, Ordering::Release);
                true
            }
        },
    );
    assert_eq!(DELIVERS.take(), None, "the role read delivered the second");
    let other = |witness| Arrival {
        witness,
        road: crate::host::link::Road::Other,
    };
    assert_eq!(left.took, [(1, other(first)), (1, other(second))]);
    assert_eq!(link.inbox.arrival(), None, "the link keeps no take");
}

/// A take is said at the take, so an unwind directly behind it loses no line. The standby's wait takes the
/// nomination its view period delivered, and the next thing the arm calls unwinds: the witness clock, which
/// it reads for the takeover it kept, or the lookup of a peer's instance. The unwind leaves through the
/// driver as it is, and the sink holds the take's one whole line, of this run. A driver that said a take
/// behind the wait's return would have written nothing.
#[test]
fn a_take_is_said_ahead_of_an_unwind_directly_behind_it() {
    for (unwinding, text) in [
        ("lookup", "the lookup unwound"),
        ("witness clock", "the witness clock unwound"),
    ] {
        let (world, link) = (World::standby(), Link::default());
        let witness = witness_of(&world.store);
        let mut deliver = || {
            let _ = link.inbox.deliver(Inbound::Nominate(witness));
        };
        let drive = Drive {
            lookup_unwinds: unwinding == "lookup",
            ..nominated(&mut deliver)
        };
        let drive = match unwinding {
            "lookup" => drive,
            _ => Drive {
                witness_us: Box::new(move || std::panic::resume_unwind(Box::new(text))),
                ..drive
            },
        };
        let run = drive.run;
        SUNK.take();
        let ran = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
        let Err(payload) = std::panic::catch_unwind(ran) else {
            panic!("{unwinding}: the incarnation returned");
        };
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&text),
            "{unwinding}: the unwind leaves as it is"
        );
        assert_eq!(
            nomination_lines(&SUNK.take()),
            [nomination_line(&witness, run, "other")],
            "{unwinding}: the take's line stands ahead of the unwind"
        );
    }
}

/// A link keeps nothing of a take for a later run. A first call of `begin` over the link takes a nomination
/// and is told of it by the view period it lent, which writes no line. The same link is then lent to a run
/// of the driver under another process and incarnation, whose wait takes nothing and ends at its stop: its
/// sink holds no line of a nomination. A link that kept its last take for the next reader would have that
/// run say the first call's nomination as its own, under its own process and incarnation.
#[test]
fn a_link_lent_to_a_second_run_says_nothing_of_the_first_run_s_take() {
    let records = store(shard_record(), with_c());
    let registry = own_holds();
    let (link, now) = (Link::default(), Cell::new(0));
    let witness = witness_of(&records);
    let left = begun(
        (c_host(), c_record()),
        (&records, &registry),
        &link,
        &now,
        &mut |period, link, stop| match period {
            1 => assert!(link.inbox.deliver(Inbound::Nominate(witness))),
            _ => stop.store(true, Ordering::Release),
        },
    );
    let taken: Vec<Arrival> = left.took.iter().map(|(_, arrival)| *arrival).collect();
    assert_eq!(
        taken.len(),
        1,
        "premise: the first call took the nomination"
    );
    assert_eq!(taken[0].witness, witness);
    let world = World::standby();
    let mut nothing = || ();
    let drive = Drive {
        run: run(9),
        ..nominated(&mut nothing)
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a standby's wait ends");
    assert_eq!(
        (ending.exit.clone(), ending.left),
        (Exit::Stopped, None),
        "the second run's wait took nothing and ended at its stop"
    );
    assert_eq!(ending.open, Opening::Refused(Cause::Exit(Exit::Stopped)));
    assert_eq!(nomination_lines(&ran.lines.1), Vec::<String>::new());
}

fn keyed_end(waited: bool, held: [u8; KEY_LEN]) -> Option<(SessionState, Option<Fetched>)> {
    use crate::host::config::Config;
    use crate::host::config::tests::{Scratch, VALID, edited};
    use crate::host::keys::PrincipalKeys;
    use crate::net::owner_tests::PRINCIPALS;
    let principal = PRINCIPALS[0].to_string();
    let scratch = Scratch::new("standby-keys");
    let conf = scratch.path("owner.conf");
    let publish = |name: &str, key: [u8; KEY_LEN]| {
        let digits: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
        let keys = scratch.file(name, format!("{principal}={digits}\n").as_bytes(), 0o600);
        let client = format!("{principal}@10.0.0.11:4100");
        let edits = [
            ("keys", keys.to_str()),
            ("client.0", Some(&*client)),
            ("client.1", None),
            ("put", Some(&*principal)),
        ];
        let text = (edits.iter()).fold(VALID.to_owned(), |text, (key, value)| {
            edited(&text, key, *value)
        });
        let next = scratch.file(&format!("{name}.conf"), text.as_bytes(), 0o600);
        std::fs::rename(next, &conf).expect("the configuration's rename");
    };
    let start = || PrincipalKeys::of(&Config::load(&conf).expect("a configuration")).expect("keys");
    let only = |keys: &PrincipalKeys| {
        keys.with_view(|view| Vec::from_iter(view.entries.iter().map(|entry| entry.key.to_vec())))
    };
    publish("first.keys", LEAKED);
    if !waited {
        publish("second.keys", ISSUED);
        let (world, link) = (World::warm(false), Link::default());
        let ran = start().with_view(|keys| {
            let drive = Drive {
                keyed: Some((keys, held)),
                ..Drive::plain()
            };
            incarnation(&world, &link, drive)
        });
        return ran.client;
    }
    let loaded = start();
    assert_eq!(only(&loaded), [LEAKED.to_vec()], "the standby's start");
    let (world, link) = (World::fenced(), Link::default());
    let witness = witness_of(&world.store);
    let mut behind = None;
    let mut deliver = || {
        publish("second.keys", ISSUED);
        behind = Some(only(&start()));
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let ran = loaded.with_view(|keys| {
        let drive = Drive {
            keyed: Some((keys, held)),
            ..nominated(&mut deliver)
        };
        incarnation(&world, &link, drive)
    });
    assert_eq!(
        behind,
        Some(vec![ISSUED.to_vec()]),
        "a start behind the second publication"
    );
    assert_eq!(ran.events[..2], ["park", "told"], "{:?}", ran.events);
    let ending = ran.ending.expect("a takeover's tenure ends at the stop");
    assert!(
        matches!(ending.open, Opening::Warm(..)),
        "{:?}",
        ending.open
    );
    ran.client
}

#[test]
fn a_standby_that_waited_through_a_publication_of_the_keys_serves_its_takeover_with_the_keys_of_its_start()
 {
    let served = Some((SessionState::Active, Some(Fetched::Complete)));
    let refused = Some((SessionState::Failed, None));
    assert_eq!(
        keyed_end(true, LEAKED),
        served,
        "the standby, the leaked key"
    );
    assert_eq!(
        keyed_end(true, ISSUED),
        refused,
        "the standby, the issued key"
    );
    assert_eq!(
        keyed_end(false, LEAKED),
        refused,
        "the restart, the leaked key"
    );
    assert_eq!(
        keyed_end(false, ISSUED),
        served,
        "the restart, the issued key"
    );
}

#[test]
fn an_unnamed_role_s_takeover_through_the_driver_opens_warm_and_its_park_waits_as_a_restart() {
    for leaves in [false, true] {
        let (world, link) = (World::standby(), Link::default());
        designate(&world.store, None);
        let retire = Exit::Retire(Target::of(&shard_now(&world.store)));
        let calls = Cell::new(0_u32);
        let mut named = || {
            calls.set(calls.get() + 1);
            match calls.get() {
                1 => {
                    designate(&world.store, Some(c_host()));
                    fence_owner(&world.store);
                    let witness = witness_of(&world.store);
                    assert!(link.inbox.deliver(Inbound::Nominate(witness)));
                }
                2 if leaves => rewrite(&world.store, |record| taken(&record, d_host())),
                _ => {}
            }
        };
        let drive = Drive {
            exit: Some(retire.clone()),
            park_periods: 3,
            ..nominated(&mut named)
        };
        let _no_retry = crate::host::recover::NoRetry::set();
        let ran = incarnation(&world, &link, drive);
        let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
        let ending = ran.ending.expect("a takeover's tenure ends");
        let record = shard_now(&world.store);
        let (owner, attempts) = if leaves { (d_host(), 6) } else { (c_host(), 5) };
        assert_eq!(
            (record.owner, record.standby, record.attempts),
            (owner, None, attempts)
        );
        let Opening::Warm(generation, epoch) = ending.open else {
            panic!("the open ended {:?}", ending.open);
        };
        assert_eq!((generation, epoch.get()), (record.generation, 10));
        let line = format!(
            "open volume=vol-0123456789abcdef0 incarnation=3 opened warm tenure={}.10",
            generation.get()
        );
        assert_eq!(lines, [line]);
        assert_eq!(ran.opened, Some(ending.open.clone()));
        let (left, periods): (Exit, &[&str]) = match leaves {
            false => (Exit::Stopped, &["park", "park"]),
            true => (Exit::Rerun(Rerun::RoleChanged), &["park"]),
        };
        assert_eq!(
            (ending.exit, ending.role, ending.left),
            (retire, Some(Role::Unnamed), Some(left)),
            "the record names another owner in the park: {leaves}"
        );
        let served = ["park", "told", "turn", "stop", "lane"];
        assert_eq!(
            ran.events,
            [&served[..], periods].concat(),
            "one view period of the wait, the tenure, then the periods of the park"
        );
        assert_eq!(
            (ending.stopped, ran.custody),
            (Stopped::Custody(Ok(())), Some(Handed::Driver))
        );
    }
}

#[test]
fn an_unnamed_role_s_takeover_over_a_record_that_names_no_checkpoint_opens_cold() {
    let mut world = World::warm(true);
    let cleared = incarnation(&world, &Link::default(), Drive::plain());
    assert!(cleared.ending.is_some(), "the owner's restart ends");
    let before = shard_now(&world.store);
    assert_eq!(
        (before.attempts, before.checkpoint),
        (5, None),
        "premise: the owner's fallback cleared the checkpoint"
    );
    world.standby = true;
    designate(&world.store, None);
    let link = Link::default();
    let calls = Cell::new(0_u32);
    let mut named = || {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            designate(&world.store, Some(c_host()));
            fence_owner(&world.store);
            let witness = witness_of(&world.store);
            assert!(link.inbox.deliver(Inbound::Nominate(witness)));
        }
    };
    let _no_retry = crate::host::recover::NoRetry::set();
    let ran = incarnation(&world, &link, nominated(&mut named));
    let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
    let ending = ran.ending.expect("a takeover's tenure ends");
    let record = shard_now(&world.store);
    assert_eq!((record.owner, record.attempts), (c_host(), 6));
    assert_eq!(ending.role, Some(Role::Unnamed));
    let Opening::Cold(generation, epoch) = ending.open else {
        panic!("the open ended {:?}", ending.open);
    };
    assert_eq!((generation, epoch.get()), (record.generation, 12));
    let line = format!(
        "open volume=vol-0123456789abcdef0 incarnation=3 opened cold tenure={}.12",
        generation.get()
    );
    assert_eq!(lines, [line]);
    assert_eq!(ran.opened, Some(ending.open));
}

#[test]
fn a_takeover_over_a_lower_root_of_another_id_opens_cold_under_the_higher_root_s_id() {
    use crate::storage::volume_fixture::root_formats;
    use crate::storage::{FormatId, Slot};
    const LOWER: FormatId = FormatId([0x5c; 16]);
    let mut world = World::warm(true);
    let media = world.media.clone().expect("the warm volume's media");
    let [Some(id), Some(in_b)] = root_formats(&media, 4096) else {
        panic!("premise: both nominal slots hold a root");
    };
    assert!(in_b == id && id != LOWER, "premise: one format ID");
    crate::storage::place_lower_root(&media, LOWER, Slot::A);
    let planted = media.borrow().clone();
    let cleared = incarnation(&world, &Link::default(), Drive::plain());
    assert!(cleared.ending.is_some(), "the owner's restart ends");
    let before = shard_now(&world.store);
    assert_eq!(
        (before.attempts, before.checkpoint),
        (5, None),
        "the owner's fallback cleared the checkpoint its load refused over the pair"
    );
    assert!(
        *media.borrow() == planted,
        "the owner's refused load and its drop leave the media as they stood"
    );
    world.standby = true;
    designate(&world.store, None);
    let link = Link::default();
    let calls = Cell::new(0_u32);
    let mut named = || {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            designate(&world.store, Some(c_host()));
            fence_owner(&world.store);
            let witness = witness_of(&world.store);
            assert!(link.inbox.deliver(Inbound::Nominate(witness)));
        }
    };
    let _no_retry = crate::host::recover::NoRetry::set();
    let ran = incarnation(&world, &link, nominated(&mut named));
    let ending = ran.ending.expect("a takeover's tenure ends");
    let record = shard_now(&world.store);
    assert_eq!((record.owner, record.attempts), (c_host(), 6));
    let Opening::Cold(generation, epoch) = ending.open else {
        panic!("the open ended {:?}", ending.open);
    };
    assert_eq!((generation, epoch.get()), (record.generation, 12));
    assert_eq!(
        root_formats(&media, 4096),
        [Some(id); 2],
        "the takeover's cold open reset both slots under the higher root's ID"
    );
}

#[test]
fn a_supervised_unnamed_host_waits_under_one_start_and_publishes_starting_once() {
    use crate::host::supervise::{
        BACKOFF_CAP_US, BACKOFF_US, Core, Event as Supervised, Output, PUBLISH_TRIES, Policy,
        State as Supervision, Terms, Unpublished,
    };
    const S: u64 = 1_000_000;
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 12 * S,
        start_us: 40 * S,
        tries: PUBLISH_TRIES,
    };
    let core =
        RefCell::new(Core::new(Policy::new(terms, None).unwrap(), None, &Source::INITIAL).unwrap());
    let mut keeper = Unpublished::new();
    let (world, link) = (World::warm(false), Link::default());
    rewrite(&world.store, |record| ShardRecord {
        owner: c_host(),
        standby: None,
        ..record
    });
    let (now, published) = (Cell::new(5 * S), RefCell::new(Vec::new()));
    let mut starts = Vec::new();
    while starts.len() < 8 {
        let started = core
            .borrow_mut()
            .step(Supervised::Tick { now_us: now.get() });
        let Some(Output::Start {
            incarnation: numbered,
            ended,
            unsettled: _,
        }) = started
        else {
            panic!("the tick at the backoff's end answered {started:?}");
        };
        starts.push(numbered);
        let calls = Cell::new(0_u32);
        let mut supervised = || {
            let mut core = core.borrow_mut();
            if let Some(status) = link.status.take() {
                published
                    .borrow_mut()
                    .push((status.phase, status.incarnation));
                let _ = core.step(Supervised::status(&status));
            }
            now.set(now.get() + S);
            let ticked = core.step(Supervised::Tick { now_us: now.get() });
            assert_eq!(ticked, None, "a tick while the wait stands");
            calls.set(calls.get() + 1);
            if calls.get() == 5 {
                assert_eq!(core.step(Supervised::Stop), Some(Output::Forward));
            }
        };
        let drive = Drive {
            run: (7, numbered),
            ended,
            park: &mut supervised,
            park_periods: 5,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let exit = ran.ending.map(|ending| ending.exit);
        let label = exit.as_ref().map(Label::from);
        now.set(now.get() + S / 2);
        let answered = keeper.end(&mut core.borrow_mut(), numbered, now.get(), label, None);
        match answered {
            Some(Output::Wake { at_us }) => now.set(at_us),
            answered => {
                assert_eq!((answered, exit), (Some(Output::Exit), Some(Exit::Stopped)));
                break;
            }
        }
    }
    assert_eq!(starts.len(), 1, "the wait is no end: {starts:?}");
    let waiting = (Phase::Standby, starts[0]);
    assert_eq!(
        published.take(),
        [
            (Phase::Starting, starts[0]),
            waiting,
            waiting,
            waiting,
            waiting
        ]
    );
    assert_eq!(*core.borrow().state(), Supervision::Stopped);
}

#[test]
fn a_standby_s_bring_up_is_handed_no_exit_label_and_a_restart_s_and_a_fresh_one_s_keep_theirs() {
    use super::super::handed_label;
    let target = Target::of(&shard_now(&World::fenced().store));
    let held = Some(Label::Held);
    assert_eq!(handed_label(Role::Standby { target }, held), None);
    assert_eq!(handed_label(Role::Unnamed, held), None);
    assert_eq!(handed_label(Role::Restart, held), held);
    assert_eq!(handed_label(Role::Fresh, held), held);
    assert_eq!(handed_label(Role::Restart, None), None);
}

/// FALLBACK-PAIRED on the standby's arm. Through the driver a standby's takeover over the warm volume whose
/// suffix block fails its check ends its bring-up held on the refused warm load, as a restart's does, and the
/// driver hands its one fallback the checkpoint the takeover's warm source named: the one clear commits behind
/// the takeover's write and leaves the record that write committed with no checkpoint, no cut and no ancestry.
/// A driver that hands the fallback no checkpoint for a tenure a takeover produced, or another one, is refused
/// before any request, so the checkpoint stays named and the fallback ends refused.
#[test]
fn a_standby_s_takeover_held_on_a_refused_warm_load_is_followed_by_exactly_one_fall_back() {
    use crate::failover::records::Ancestry;
    let world = World {
        standby: true,
        ..World::warm(true)
    };
    fence_owner(&world.store);
    let link = Link::default();
    let seeded = shard_now(&world.store);
    assert!(seeded.checkpoint.is_some(), "premise: a named checkpoint");
    let witness = witness_of(&world.store);
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let ran = incarnation(&world, &link, nominated(&mut deliver));
    let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
    assert_eq!(
        lines,
        [
            "open volume=vol-0123456789abcdef0 incarnation=3 refused LoadRefusal::StaleWrite cause=Saved"
        ],
        "the takeover's warm load is refused for the damaged block"
    );
    assert!(ran.events.contains(&"short"), "{:?}", ran.events);
    let ending = ran.ending.expect("a takeover's tenure ends at the stop");
    assert!(
        matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 5),
        "{:?}",
        ending.exit
    );
    assert!(
        matches!(ending.fallback, Some(Fell::Back(Fallback::Dropped(_)))),
        "{:?}",
        ending.fallback
    );
    // The record a committed takeover of the seed by C leaves, cleared of its checkpoint, cut and ancestry.
    let cleared = ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..taken(&seeded, c_host())
    };
    let commits = (world.store.0.borrow()).commit_count(&Key::Shard(shard()));
    assert_eq!(
        (commits, shard_now(&world.store)),
        (4, cleared),
        "the seed, the fence's write-back, the takeover's write and the fallback's one clear"
    );
    assert!(
        ending.unpublished.is_none() && !ran.events.contains(&"handed"),
        "a committed clear releases no status, to the caller or to the cell: {:?}",
        ran.events
    );
}

#[test]
fn a_read_that_fails_or_lies_once_in_a_takeover_s_own_load_holds_it_named_and_c_s_restart_opens_warm()
 {
    use crate::storage::IO_UNIT;
    use crate::storage::device::sim::{Captured, Fault};
    use crate::storage::device::{DeviceStatus, Operation};
    let slot_from = crate::failover::records::FIRST_SLOT_UNIT * IO_UNIT as u64;
    for (fault, issues) in [
        (Fault::Status(DeviceStatus::Kernel(-5)), 1),
        (Fault::CorruptSuccess, 2),
    ] {
        let what = format!("{fault:?}");
        let world = World::fenced();
        let link = Link::default();
        let seeded = shard_now(&world.store);
        assert!(seeded.checkpoint.is_some(), "premise: a named checkpoint");
        let witness = witness_of(&world.store);
        let mut deliver = || {
            let _ = link.inbox.deliver(Inbound::Nominate(witness));
        };
        // `faulted` tracks the faulted read's starting offset and the number of reads submitted at that offset,
        // including the faulted read.
        let faulted = Rc::new(Cell::new((None, 0)));
        let seen = Rc::clone(&faulted);
        let faulting = move |_, control: &SimControl, _: &AtomicBool| {
            let (mut hit, mut reads) = (seen.get().0, 0);
            for event in control.capture().events {
                let Captured::Submitted {
                    token,
                    operation: Operation::Read,
                    device,
                    ..
                } = event
                else {
                    continue;
                };
                let start = device.start();
                if hit.is_none() && start >= slot_from && control.try_fault(token, fault).is_ok() {
                    hit = Some(start);
                }
                reads += usize::from(hit == Some(start));
            }
            seen.set((hit, reads));
        };
        let drive = Drive {
            reading: Box::new(faulting),
            ..nominated(&mut deliver)
        };
        let ran = incarnation(&world, &link, drive);
        let (hit, reads) = faulted.get();
        assert!(hit.is_some(), "{what}: a read of the load takes the fault");
        assert_eq!(reads, issues, "{what}: the issues of the faulted read");
        let lines = open_lines(&ran);
        assert!(
            lines.len() == 1 && lines[0].contains("refused LoadRefusal::Unreadable"),
            "{what}: {lines:?}"
        );
        let ending = ran.ending.expect("a takeover's tenure ends at the stop");
        assert!(
            matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 5),
            "{what}: {:?}",
            ending.exit
        );
        assert!(
            matches!(
                ending.fallback,
                Some(Fell::Back(Fallback::Held(
                    crate::host::fallback::Held::Cause
                )))
            ),
            "{what}: {:?}",
            ending.fallback
        );
        let commits = (world.store.0.borrow()).commit_count(&Key::Shard(shard()));
        assert_eq!(
            (commits, shard_now(&world.store)),
            (3, taken(&seeded, c_host())),
            "{what}: the seed, the fence's write-back and the takeover's write, which keeps the checkpoint named"
        );
        let restart = Drive {
            holder: c_holder(),
            run: run(3),
            ..Drive::plain()
        };
        let again = incarnation(&world, &Link::default(), restart);
        let ending = again.ending.expect("C's restart ends at the stop");
        assert!(
            matches!(ending.open, Opening::Warm(..)),
            "{what}: C's restart opens {:?}",
            ending.open
        );
    }
}

/// The driver lends the wait the caller's witness clock. The nomination of the case above, read at its expiry
/// on that clock where the case above reads it one microsecond ahead, starts no takeover: the wait goes on to
/// its stop with no write, no attempt on the recovery status and no device command.
#[test]
fn a_nomination_read_at_its_expiry_on_the_caller_s_witness_clock_starts_no_takeover() {
    let (world, link) = (World::standby(), Link::default());
    let witness = witness_of(&world.store);
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let drive = Drive {
        witness_us: Box::new(move || witness.until_us),
        ..nominated(&mut deliver)
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a standby's wait ends");
    assert_eq!(ending.exit, Exit::Stopped);
    assert_eq!(ran.events, ["park", "park", "told"]);
    assert_eq!(shard_now(&world.store).attempts, 4, "no takeover ran");
    assert_eq!(ran.status.recovery(0).kind, None, "no attempt");
    assert!(commands(&world.registry).is_empty());
}

/// A takeover that refuses behind its acknowledged write ends the incarnation `Rerun(Takeover)` with the driver
/// its fencer released: the driver takes that end as a refused open whose cause is the takeover's check, and
/// hands the driver to the caller's stop with the transport, once, with no park behind it.
#[test]
fn a_takeover_refused_behind_its_write_hands_its_driver_to_the_caller_s_stop() {
    let (mut world, link) = (World::fenced(), Link::default());
    let nobody = vec![registrant(own(), 1, false), registrant(c_pair(), 2, false)];
    world.registry = shared_table(nobody);
    let witness = witness_of(&world.store);
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let ran = incarnation(&world, &link, nominated(&mut deliver));
    let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
    let ending = ran
        .ending
        .expect("the refused takeover ends the incarnation");
    assert_eq!(
        (ending.exit.clone(), ending.left),
        (Exit::Rerun(Rerun::Takeover), None)
    );
    let Opening::Refused(Cause::Takeover(check)) = &ending.open else {
        panic!("the open ended {:?}", ending.open);
    };
    let unresolved = crate::failover::takeover::Check::Holder(HolderRefusal::Unresolved);
    assert_eq!(
        *check, unresolved,
        "nobody holds the reservation of this table"
    );
    assert_eq!(
        class_of(ending.refusal),
        Some((RecoveryCheck::Holder, RecoveryNext::Restart)),
        "the refusal's class"
    );
    assert_eq!(ran.events, ["park", "told", "stop"]);
    assert_eq!(
        (ending.stopped, ran.custody),
        (Stopped::Custody(Ok(())), Some(Handed::Driver))
    );
    assert_eq!(commands(&world.registry), ["report"]);
    assert_eq!(shard_now(&world.store).owner, c_host(), "the write stands");
    let refused = "open volume=vol-0123456789abcdef0 incarnation=3 refused takeover::Check::Holder";
    assert!(
        lines.len() == 1 && lines[0].starts_with(refused),
        "{lines:?}"
    );
}

/// A takeover that ends behind its acknowledged write with no tenure leaves what its fencer released, and the
/// driver hands the caller's stop exactly that. A connect that returns an attach error handed back no driver
/// and may have kept a controller: the caller's stop runs once with the custody that says the connect ran and
/// refused, whatever the error. The refused open's cause is the error itself where it names no driver
/// condition, as the error of a failed connect is, and the takeover's check of the driver where it names one,
/// as a function bound to another driver does. A first
/// Report that is accepted and never completes stays the fencer's: its table goes to the caller's stop once,
/// with the transport. Each ends `Rerun(Takeover)` with no park and no status to hand over, and the record
/// names C owner under each. The last row's takeover starts inside an unnamed role's wait, which designates
/// and nominates the host in its first view period: it runs through the same arm and the same end, so its
/// refused connect hands the stop the same custody.
#[test]
fn a_takeover_that_ends_behind_its_write_hands_the_stop_what_its_fencer_released() {
    use crate::failover::takeover::Check;
    let failed = || Cause::Open(OpenReason::Driver(SpdkAttachError::Connect));
    let rows = [
        (
            "a first Report that never completes",
            false,
            None,
            Cause::Late(Box::new(Cause::Takeover(Check::FirstReport(
                restart::Failed(None),
            )))),
        ),
        (
            "a failed connect",
            false,
            Some(SpdkAttachError::Connect),
            failed(),
        ),
        (
            "a function bound to another driver",
            false,
            Some(SpdkAttachError::KernelBinding),
            Cause::Takeover(Check::Driver(restart::Driver::KernelBinding)),
        ),
        (
            "an unnamed role's failed connect",
            true,
            Some(SpdkAttachError::Connect),
            failed(),
        ),
    ];
    for (row, unnamed, refused, cause) in rows {
        let kept = refused.is_none();
        let link = Link::default();
        let world = if unnamed {
            World::standby()
        } else {
            World::fenced()
        };
        if unnamed {
            designate(&world.store, None);
        }
        let witness = (!unnamed).then(|| witness_of(&world.store));
        let first = Cell::new(true);
        let mut deliver = || {
            let witness = match witness {
                Some(witness) => witness,
                None if first.replace(false) => {
                    designate(&world.store, Some(c_host()));
                    fence_owner(&world.store);
                    witness_of(&world.store)
                }
                None => return,
            };
            let _ = link.inbox.deliver(Inbound::Nominate(witness));
        };
        if kept {
            world.registry.borrow_mut().budget = Some(0);
        }
        // The fixture's own record, written out: the warm volume's shard record names its owner at generation 3
        // and `E = 4`, and the fence of the owner's pair changes none of the three.
        let role = match unnamed {
            true => Role::Unnamed,
            false => Role::Standby {
                target: Target {
                    generation: ShardGeneration::new(3).expect("a generation"),
                    owner: crate::failover::restart::tests::host(),
                    attempts: 4,
                },
            },
        };
        let drive = Drive {
            refused,
            ..nominated(&mut deliver)
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("the takeover ends the incarnation");
        assert_eq!(
            (ending.exit.clone(), ending.left),
            (Exit::Rerun(Rerun::Takeover), None),
            "{row}"
        );
        assert_eq!(
            ending.role,
            Some(role),
            "{row}: the role the incarnation read"
        );
        assert_eq!(
            shard_now(&world.store).owner,
            c_host(),
            "{row}: the write stands"
        );
        assert!(
            ending.client.is_some() && ending.unpublished.is_none(),
            "{row}"
        );
        assert_eq!(ran.opened, Some(ending.open.clone()), "{row}");
        assert_eq!(ending.open, Opening::Refused(cause), "{row}");
        if kept {
            assert_eq!(ran.events, ["park", "told", "stop"]);
            assert_eq!(
                (ending.stopped, ran.custody),
                (Stopped::Custody(Err(())), Some(Handed::Table)),
                "the harness's stop refuses a table"
            );
            assert_eq!(commands(&world.registry), ["report"]);
            continue;
        }
        assert_eq!(
            ran.events,
            ["park", "told", "stop"],
            "{row}: one stop, no park"
        );
        assert_eq!(
            (ending.stopped, ran.custody),
            (Stopped::Custody(Ok(())), Some(Handed::Refused)),
            "{row}"
        );
        assert!(commands(&world.registry).is_empty(), "{row}");
    }
}

/// A standby role's vetting step is never called, and its takeover reaches the device. Where the step's drop
/// unwinds behind a takeover that acquired a tenure, the tenure is not brought up: no unwind leaves through the
/// driver, the incarnation ends `Rerun(Unwound)` as a refused open whose cause is that exit, and the tenure's
/// driver goes to the caller's stop once, with no serving turn and no lane. Where the step drops in quiet, the
/// same takeover serves.
#[test]
fn a_standby_s_uncalled_vetting_step_whose_drop_unwinds_ends_its_tenure_at_the_caller_s_stop() {
    for bursts in [true, false] {
        let (world, link) = (World::fenced(), Link::default());
        let witness = witness_of(&world.store);
        let mut deliver = || {
            let _ = link.inbox.deliver(Inbound::Nominate(witness));
        };
        let (calls, drops) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let drive = Drive {
            vet: capturing_step(&calls, &drops, bursts),
            ..nominated(&mut deliver)
        };
        let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
        let ran = std::panic::catch_unwind(run).expect("no unwind leaves through incarnate");
        let ending = ran.ending.expect("an incarnation that ended");
        assert_eq!(
            (calls.get(), drops.get()),
            (2, 1),
            "{bursts}: a call behind the wait, a call in the takeover, and one drop"
        );
        assert_eq!(
            shard_now(&world.store).owner,
            c_host(),
            "{bursts}: the takeover committed"
        );
        if !bursts {
            assert!(
                matches!(ending.open, Opening::Warm(..)),
                "{:?}",
                ending.open
            );
            assert_eq!(ending.exit, Exit::Stopped);
            assert_eq!(ran.events, ["park", "told", "turn", "stop", "lane"]);
            continue;
        }
        let unwound = Exit::Rerun(Rerun::Unwound);
        assert_eq!(ending.open, Opening::Refused(Cause::Exit(unwound.clone())));
        assert_eq!(ran.opened, Some(ending.open));
        assert_eq!((ending.exit, ending.left), (unwound, None));
        assert_eq!(
            ran.events,
            ["park", "told", "stop"],
            "no serving turn and no lane"
        );
        assert_eq!(
            (ending.stopped, ran.custody),
            (Stopped::Custody(Ok(())), Some(Handed::Driver))
        );
        assert!(ending.client.is_some(), "the client returns");
    }
}

/// The driver drops a standby's uncalled vetting step inside an unwind boundary behind every end of its wait,
/// and a drop that unwinds changes the exit alone. Behind a wait that its stop ended, and behind a takeover
/// that refused behind its acknowledged write, the incarnation ends `Rerun(Unwound)` where the drop unwound
/// and on the wait's own exit where the step dropped in quiet. Under both the refused open keeps its cause,
/// the caller's stop runs once exactly where the fencer released a driver, and no park runs.
#[test]
fn a_standby_s_uncalled_vetting_step_whose_drop_unwinds_keeps_the_cause_and_the_custody_of_its_wait_s_end()
 {
    for refused in [false, true] {
        let ends = [true, false].map(|bursts| {
            let world = if refused {
                World::fenced()
            } else {
                World::standby()
            };
            let (mut world, link) = (world, Link::default());
            if refused {
                let nobody = vec![registrant(own(), 1, false), registrant(c_pair(), 2, false)];
                world.registry = shared_table(nobody);
            }
            let witness = witness_of(&world.store);
            let mut deliver = || {
                if refused {
                    let _ = link.inbox.deliver(Inbound::Nominate(witness));
                }
            };
            let (calls, drops) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
            let drive = Drive {
                vet: capturing_step(&calls, &drops, bursts),
                ..nominated(&mut deliver)
            };
            let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
            let ran = std::panic::catch_unwind(run).expect("no unwind leaves through incarnate");
            let ending = ran.ending.expect("an incarnation that ended");
            assert_eq!(
                (calls.get(), drops.get()),
                (if refused { 2 } else { 0 }, 1),
                "{refused} {bursts}: two calls where a takeover ran, none in a stopped wait, and one drop"
            );
            assert_eq!(ran.opened, Some(ending.open.clone()), "{refused} {bursts}");
            assert!(ending.client.is_some(), "{refused} {bursts}");
            (
                ending.exit,
                ending.open,
                ran.events,
                ending.stopped,
                ran.custody,
            )
        });
        let [
            (burst, burst_open, ..),
            (quiet, open, events, stopped, custody),
        ] = &ends;
        assert_eq!(*burst, Exit::Rerun(Rerun::Unwound), "{refused}");
        assert_eq!(
            burst_open, open,
            "{refused}: the refused open keeps its cause"
        );
        assert_eq!(ends[0].2, *events, "{refused}: the same stop, and no park");
        assert_eq!((&ends[0].3, &ends[0].4), (stopped, custody), "{refused}");
        if refused {
            assert_eq!(*quiet, Exit::Rerun(Rerun::Takeover));
            let unresolved = crate::failover::takeover::Check::Holder(HolderRefusal::Unresolved);
            assert_eq!(*open, Opening::Refused(Cause::Takeover(unresolved)));
            assert_eq!(*events, ["park", "told", "stop"]);
            assert_eq!(
                (stopped, custody),
                (&Stopped::Custody(Ok(())), &Some(Handed::Driver))
            );
            continue;
        }
        assert_eq!(*quiet, Exit::Stopped);
        assert_eq!(*open, Opening::Refused(Cause::Exit(Exit::Stopped)));
        assert_eq!(*events, ["park", "park", "told"]);
        assert_eq!((stopped, custody), (&Stopped::Nothing(()), &None));
    }
}

/// The caller's code that a standby's wait calls runs outside the wait's unwind boundary, while the fencer
/// holds no disk. An unwind of the lookup of a peer's instance, which a takeover asks ahead of its write, and
/// an unwind of the witness clock leave through the driver as they are: no connect ran, nothing was written,
/// and no device command ran.
#[test]
fn an_unwind_of_the_caller_s_code_inside_a_standby_s_wait_leaves_through_the_driver_with_no_disk() {
    for (unwinding, text) in [
        ("lookup", "the lookup unwound"),
        ("witness clock", "the witness clock unwound"),
    ] {
        let (world, link) = (World::standby(), Link::default());
        let (before, witness) = (shard_now(&world.store), witness_of(&world.store));
        let mut deliver = || {
            let _ = link.inbox.deliver(Inbound::Nominate(witness));
        };
        let connected = Rc::new(Cell::new(false));
        let connects = Rc::clone(&connected);
        let drive = Drive {
            lookup_unwinds: unwinding == "lookup",
            connecting: Box::new(move || connects.set(true)),
            ..nominated(&mut deliver)
        };
        let drive = match unwinding {
            "lookup" => drive,
            _ => Drive {
                witness_us: Box::new(move || std::panic::resume_unwind(Box::new(text))),
                ..drive
            },
        };
        let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
        let Err(payload) = std::panic::catch_unwind(run) else {
            panic!("{unwinding}: the incarnation returned");
        };
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&text),
            "{unwinding}: the unwind leaves as it is"
        );
        assert_eq!(shard_now(&world.store), before, "{unwinding}: no write");
        assert!(!connected.get(), "{unwinding}: no connect");
        assert!(commands(&world.registry).is_empty(), "{unwinding}");
    }
}

/// The driver drops a standby's uncalled vetting step inside an unwind boundary behind an unwind that leaves
/// through `begin` as well. Beside a lookup of a peer's instance that unwinds inside the wait, a step whose
/// drop unwinds is dropped once, uncalled, and the lookup's unwind leaves `incarnate` with its own payload:
/// no connect ran, the shard record stands as it stood, and no device command ran. Where the step drops in
/// the driver's frame as the lookup's unwind passes it, its drop is a second panic and the process aborts.
#[test]
fn an_unwind_inside_a_standby_s_wait_leaves_as_it_is_beside_a_vetting_step_whose_drop_unwinds() {
    let (world, link) = (World::standby(), Link::default());
    let (before, witness) = (shard_now(&world.store), witness_of(&world.store));
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let (calls, drops) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let connected = Rc::new(Cell::new(false));
    let connects = Rc::clone(&connected);
    let drive = Drive {
        lookup_unwinds: true,
        vet: capturing_step(&calls, &drops, true),
        connecting: Box::new(move || connects.set(true)),
        ..nominated(&mut deliver)
    };
    let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
    let Err(payload) = std::panic::catch_unwind(run) else {
        panic!("the incarnation returned");
    };
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the lookup unwound"),
        "the lookup's unwind leaves with its own payload"
    );
    assert_eq!((calls.get(), drops.get()), (0, 1), "no call, and one drop");
    assert_eq!(shard_now(&world.store), before, "the shard record stands");
    assert!(!connected.get(), "no connect");
    assert!(commands(&world.registry).is_empty());
}

/// The arm drops a standby's unused serving clock inside an unwind boundary behind an unwind of the caller's code
/// inside its wait. Beside a lookup of a peer's instance that unwinds, a clock whose drop unwinds whether or not
/// its thread is panicking drops inside that boundary, and the lookup's unwind leaves `incarnate` with its own
/// payload: no connect ran, the shard record stands as it stood, and no device command ran. Where the clock
/// drops in the arm's frame as the lookup's unwind passes it, its drop is a second panic and the process aborts.
#[test]
fn an_unwind_inside_a_standby_s_wait_leaves_as_it_is_beside_a_clock_whose_drop_always_unwinds() {
    let (world, link) = (World::standby(), Link::default());
    let (before, witness) = (shard_now(&world.store), witness_of(&world.store));
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let connected = Rc::new(Cell::new(false));
    let connects = Rc::clone(&connected);
    let drive = Drive {
        lookup_unwinds: true,
        clock: Box::new(BitterClock),
        connecting: Box::new(move || connects.set(true)),
        ..nominated(&mut deliver)
    };
    let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
    let Err(payload) = std::panic::catch_unwind(run) else {
        panic!("the incarnation returned");
    };
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the lookup unwound"),
        "the lookup's unwind leaves with its own payload"
    );
    assert_eq!(shard_now(&world.store), before, "the shard record stands");
    assert!(!connected.get(), "no connect");
    assert!(commands(&world.registry).is_empty());
}

/// Behind a takeover's tenure whose uncalled vetting step unwound as it dropped, the driver takes the tenure's
/// driver into the custody for the caller's stop ahead of the drop of what else the tenure held. Where that
/// drop unwinds too, here through the serving clock its authority holds, no unwind leaves through the driver
/// and the caller's stop still runs once, with the driver.
#[test]
fn a_tenure_whose_parts_unwind_as_they_drop_behind_an_unwound_vetting_step_still_reaches_the_stop()
{
    let (world, link) = (World::fenced(), Link::default());
    let witness = witness_of(&world.store);
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let (calls, drops) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let drive = Drive {
        vet: capturing_step(&calls, &drops, true),
        clock: Box::new(SourClock),
        ..nominated(&mut deliver)
    };
    let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
    let ran = std::panic::catch_unwind(run).expect("no unwind leaves through incarnate");
    let ending = ran.ending.expect("an incarnation that ended");
    assert_eq!((calls.get(), drops.get()), (2, 1));
    assert_eq!(
        shard_now(&world.store).owner,
        c_host(),
        "the takeover committed"
    );
    assert_eq!(ending.exit, Exit::Rerun(Rerun::Unwound));
    assert_eq!(ran.events, ["park", "told", "stop"]);
    assert_eq!(
        (ending.stopped, ran.custody),
        (Stopped::Custody(Ok(())), Some(Handed::Driver))
    );
}

/// Clears the driver double's plant of a geometry that unwinds when it drops, on return and on unwind.
struct Unwinding;

impl Drop for Unwinding {
    fn drop(&mut self) {
        GEOMETRY_UNWINDS.set(false);
    }
}

/// What a case of the unused serving clock reads of one incarnation: its exit, its open, the calls of the
/// caller's closures, the stop's result and what the stop was handed.
type ClockEnd = (
    Exit,
    Opening,
    Vec<&'static str>,
    Stopped<(), ()>,
    Option<Handed>,
);

/// Two incarnations of C over a world of `world` each, nominated at the first view period, whose takeover ends
/// behind its acknowledged write with no tenure: one under a serving clock whose drop unwinds and one under a
/// clock that drops in quiet. With `geometry` the connect plants a driver whose geometry unwinds inside the
/// fencer's ready step. No authority takes the clock of such an end, and the arm drops it inside an unwind
/// boundary behind the end that holds what the fencer released. So no unwind leaves the driver, and the drop
/// that unwinds changes the exit alone, to `Rerun(Unwound)`: the refused open keeps its cause, and the
/// caller's stop runs once with the same custody. Returns the end under the quiet clock.
fn ends_with_an_unused_clock(world: impl Fn() -> World, geometry: bool) -> ClockEnd {
    let [sour, quiet] = [true, false].map(|sours| {
        let (world, link) = (world(), Link::default());
        let witness = witness_of(&world.store);
        let mut deliver = || {
            let _ = link.inbox.deliver(Inbound::Nominate(witness));
        };
        let _cleared = Unwinding;
        let clock: Box<dyn ServingClock> = match sours {
            true => Box::new(SourClock),
            false => Box::new(ZeroClock),
        };
        let drive = Drive {
            clock,
            connecting: Box::new(move || GEOMETRY_UNWINDS.set(geometry)),
            ..nominated(&mut deliver)
        };
        let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
        let ran = std::panic::catch_unwind(run).expect("no unwind leaves through incarnate");
        GEOMETRY_UNWINDS.set(false);
        let ending = ran.ending.expect("the takeover ended the incarnation");
        assert_eq!(ran.opened, Some(ending.open.clone()), "{sours}");
        assert_eq!(
            shard_now(&world.store).owner,
            c_host(),
            "{sours}: the takeover's write stands"
        );
        let end: ClockEnd = (
            ending.exit,
            ending.open,
            ran.events,
            ending.stopped,
            ran.custody,
        );
        end
    });
    assert_eq!(
        sour.0,
        Exit::Rerun(Rerun::Unwound),
        "the drop that unwound is the exit"
    );
    assert_eq!(sour.1, quiet.1, "the refused open keeps its cause");
    let stops = sour.2.iter().filter(|event| **event == "stop").count();
    assert_eq!(stops, 1, "the stop ran once: {:?}", sour.2);
    assert_eq!(
        (&sour.2, sour.3, sour.4),
        (&quiet.2, quiet.3, quiet.4),
        "the stop and the custody of the quiet drop"
    );
    quiet
}

/// Beside a first Report that is accepted and never completes, the fencer's table goes to the caller's stop
/// once where the unused serving clock unwinds as it drops, as it does where the clock drops in quiet.
#[test]
fn an_unused_clock_whose_drop_unwinds_beside_a_withheld_report_leaves_the_table_for_the_stop() {
    let withheld = || {
        let world = World::fenced();
        world.registry.borrow_mut().budget = Some(0);
        world
    };
    let (exit, open, events, stopped, custody) = ends_with_an_unused_clock(withheld, false);
    let check = crate::failover::takeover::Check::FirstReport(restart::Failed(None));
    assert_eq!(exit, Exit::Rerun(Rerun::Takeover));
    let late = Cause::Late(Box::new(Cause::Takeover(check)));
    assert_eq!(open, Opening::Refused(late));
    assert_eq!(events, ["park", "told", "stop"]);
    assert_eq!(
        (stopped, custody),
        (Stopped::Custody(Err(())), Some(Handed::Table)),
        "the harness's stop refuses a table"
    );
}

/// Beside a driver whose geometry unwinds inside the fencer's ready step, the driver the fencer released goes
/// to the caller's stop once where the unused serving clock unwinds as it drops, as it does where the clock
/// drops in quiet.
#[test]
fn an_unused_clock_whose_drop_unwinds_beside_a_ready_step_that_unwound_leaves_the_driver_for_the_stop()
 {
    let (exit, open, _, stopped, custody) = ends_with_an_unused_clock(World::fenced, true);
    let unwound = Exit::Rerun(Rerun::Unwound);
    assert_eq!(open, Opening::Refused(Cause::Exit(unwound.clone())));
    assert_eq!(exit, unwound);
    assert_eq!(
        (stopped, custody),
        (Stopped::Custody(Ok(())), Some(Handed::Driver))
    );
}

/// Beside a takeover that the holder check refused behind its acknowledged write, the driver the fencer
/// released goes to the caller's stop once where the unused serving clock unwinds as it drops, as it does where
/// the clock drops in quiet.
#[test]
fn an_unused_clock_whose_drop_unwinds_beside_a_refused_holder_leaves_the_driver_for_the_stop() {
    let unheld = || {
        let nobody = vec![registrant(own(), 1, false), registrant(c_pair(), 2, false)];
        World {
            registry: shared_table(nobody),
            ..World::fenced()
        }
    };
    let (exit, open, events, stopped, custody) = ends_with_an_unused_clock(unheld, false);
    let unresolved = crate::failover::takeover::Check::Holder(HolderRefusal::Unresolved);
    assert_eq!(exit, Exit::Rerun(Rerun::Takeover));
    assert_eq!(open, Opening::Refused(Cause::Takeover(unresolved)));
    assert_eq!(events, ["park", "told", "stop"]);
    assert_eq!(
        (stopped, custody),
        (Stopped::Custody(Ok(())), Some(Handed::Driver))
    );
}

/// A driver whose geometry unwinds inside the fencer's ready step, behind the connect that attached it, stays
/// the fencer's: the step reads the driver through a borrow for all that the table's build needs of it, so the
/// unwind leaves the state with the driver in it. The sequence ends `Rerun(Unwound)`, the fencer releases the
/// driver, and the caller's stop runs once with it, under a standby's takeover, under a restart and under a
/// fresh first acquisition, whose host-ID step reaches the same ready step behind its bump. Where the
/// build reads the driver it took by value, it drops the driver in its own frame, the fencer releases as
/// unconnected, and no stop runs.
#[test]
fn a_driver_whose_geometry_unwinds_in_the_ready_step_still_reaches_the_caller_s_stop() {
    let warm: fn() -> World = || World::warm(false);
    let sequences = [
        ("takeover", World::fenced as fn() -> World),
        ("restart", warm),
        ("fresh", World::fresh),
    ];
    for (sequence, world) in sequences {
        let (takeover, world) = (sequence == "takeover", world());
        let link = Link::default();
        let witness = witness_of(&world.store);
        let mut deliver = || {
            if takeover {
                let _ = link.inbox.deliver(Inbound::Nominate(witness));
            }
        };
        let _cleared = Unwinding;
        let role = match takeover {
            true => nominated(&mut deliver),
            false => Drive::plain(),
        };
        let drive = Drive {
            connecting: Box::new(|| GEOMETRY_UNWINDS.set(true)),
            ..role
        };
        let ran = incarnation(&world, &link, drive);
        GEOMETRY_UNWINDS.set(false);
        let ending = ran.ending.expect("the sequence ended the incarnation");
        assert_eq!(ending.exit, Exit::Rerun(Rerun::Unwound), "{sequence}");
        assert_eq!(
            (ending.stopped, ran.custody),
            (Stopped::Custody(Ok(())), Some(Handed::Driver)),
            "{sequence}: the stop ran once, with the driver"
        );
        let stops = ran.events.iter().filter(|event| **event == "stop").count();
        assert_eq!(stops, 1, "{sequence}: {:?}", ran.events);
        assert!(
            commands(&world.registry).is_empty(),
            "{sequence}: the unwind stands ahead of every reservation command"
        );
        if sequence == "fresh" {
            let bumped = fresh_tests::shard_now(&world.store).attempts;
            assert_eq!(bumped, 1, "the fresh connect stands behind its bump");
        }
    }
}

/// Clears the driver double's plant of reservation limits that unwind when it drops, on return and on unwind.
struct Limited;

impl Drop for Limited {
    fn drop(&mut self) {
        LIMITS_UNWIND_BEHIND.set(None);
    }
}

/// A driver that answers the ready step's own two reads of its reservation limits and unwinds at a later one
/// stays the fencer's, whichever read that is: each of the four that the command table's build makes, and the
/// first one behind the build, which the table makes with the driver in it. The build reads the driver through
/// a borrow and the driver leaves the fencer's state for the table's assembly alone, which calls no method of
/// it: no call can unwind between the two. The sequence ends `Rerun(Unwound)`, the fencer releases the driver,
/// and the caller's stop runs once with it, under a standby's takeover and under a restart. Where the build
/// reads the driver it took by value, behind a first check through a borrow, it drops the driver in its own
/// frame and no stop runs; where the assembly reads the driver itself, the read behind the build's four unwinds
/// in the assembly's frame, with the driver out of the fencer's state, and no stop runs either.
#[test]
fn a_driver_that_unwinds_inside_the_table_s_build_still_reaches_the_caller_s_stop() {
    // The reads of the limits a ready step answers ahead of the one that unwinds: its own two, then none to
    // four of the build's.
    let answered = 2..=6;
    for (takeover, passes) in [true, false]
        .into_iter()
        .flat_map(|takeover| answered.clone().map(move |passes| (takeover, passes)))
    {
        let world = match takeover {
            true => World::fenced(),
            false => World::warm(false),
        };
        let link = Link::default();
        let witness = witness_of(&world.store);
        let mut deliver = || {
            if takeover {
                let _ = link.inbox.deliver(Inbound::Nominate(witness));
            }
        };
        let _cleared = Limited;
        let role = match takeover {
            true => nominated(&mut deliver),
            false => Drive::plain(),
        };
        let drive = Drive {
            connecting: Box::new(move || LIMITS_UNWIND_BEHIND.set(Some(passes))),
            ..role
        };
        let ran = incarnation(&world, &link, drive);
        let left = LIMITS_UNWIND_BEHIND.replace(None);
        assert_eq!(
            left,
            Some(0),
            "{takeover} {passes}: a read behind the answered ones unwound"
        );
        let ending = ran.ending.expect("the sequence ended the incarnation");
        assert_eq!(
            ending.exit,
            Exit::Rerun(Rerun::Unwound),
            "{takeover} {passes}"
        );
        assert_eq!(
            (ending.stopped, ran.custody),
            (Stopped::Custody(Ok(())), Some(Handed::Driver)),
            "{takeover} {passes}: the stop ran once, with the driver"
        );
        let stops = ran.events.iter().filter(|event| **event == "stop").count();
        assert_eq!(stops, 1, "{takeover} {passes}: {:?}", ran.events);
    }
}

/// A takeover's tenure whose start-up is refused ahead of the volume's attach, here for a storage whose facade
/// is already issued, ends with the driver in the custody for the caller's stop, and the authority that no
/// volume took drops inside an unwind boundary behind that end. Where that drop unwinds, through the serving
/// clock the authority owns, no unwind leaves the driver: the exit reads `Rerun(Unwound)`, the refused open
/// keeps the fault as its cause, and the caller's stop runs once with the driver, as under a clock that drops in
/// quiet.
#[test]
fn a_takeover_s_refused_start_up_leaves_its_driver_for_the_stop_where_the_unused_authority_s_drop_unwinds()
 {
    let [sour, quiet] = [true, false].map(|sours| {
        let (world, link) = (World::fenced(), Link::default());
        let witness = witness_of(&world.store);
        let mut deliver = || {
            let _ = link.inbox.deliver(Inbound::Nominate(witness));
        };
        let clock: Box<dyn ServingClock> = match sours {
            true => Box::new(SourClock),
            false => Box::new(ZeroClock),
        };
        let drive = Drive {
            clock,
            issued: true,
            ..nominated(&mut deliver)
        };
        let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
        let ran = std::panic::catch_unwind(run).expect("no unwind leaves through incarnate");
        let ending = ran
            .ending
            .expect("the refused start-up ended the incarnation");
        assert_eq!(
            shard_now(&world.store).owner,
            c_host(),
            "{sours}: the takeover committed"
        );
        assert_eq!(ran.opened, Some(ending.open.clone()), "{sours}");
        let end: ClockEnd = (
            ending.exit,
            ending.open,
            ran.events,
            ending.stopped,
            ran.custody,
        );
        end
    });
    let fault = Exit::Fault("storage: the facade is already issued".to_owned());
    assert_eq!(quiet.1, Opening::Refused(Cause::Exit(fault.clone())));
    assert_eq!(quiet.0, fault);
    assert_eq!(
        (quiet.3, quiet.4),
        (Stopped::Custody(Ok(())), Some(Handed::Driver))
    );
    assert_eq!(
        sour.0,
        Exit::Rerun(Rerun::Unwound),
        "the drop that unwound is the exit"
    );
    assert_eq!(sour.1, quiet.1, "the refused open keeps its cause");
    let stops = sour.2.iter().filter(|event| **event == "stop").count();
    assert_eq!(stops, 1, "the stop ran once: {:?}", sour.2);
    assert_eq!(
        (&sour.2, sour.3, sour.4),
        (&quiet.2, quiet.3, quiet.4),
        "the stop and the custody of the quiet drop"
    );
}

/// What a case of an uncalled connector reads of one standby incarnation.
struct Uncalled {
    /// What `incarnate` returned, or the payload of an unwind that left it.
    ran: Result<Ran, Option<&'static str>>,
    /// The watched drops, in their order.
    drops: Vec<(&'static str, bool)>,
    /// The calls of the connect closure.
    connects: u32,
    /// Whether the shard record stands as it stood ahead of the incarnation.
    stands: bool,
    /// The device commands.
    commands: Vec<String>,
}

/// One incarnation of a standby C under a watched serving clock and with a watched capture in its connector,
/// each of which unwinds as it drops where its flag of `unwinds` is set. `nominate` delivers a witness at the
/// first view period and makes the takeover's lookup unwind. The connector counts its calls: neither run
/// reaches a device step, so a call is the cleanup's own.
fn standby_uncalled(nominate: bool, (clock_unwinds, connector_unwinds): (bool, bool)) -> Uncalled {
    let (world, link) = (World::standby(), Link::default());
    let (before, witness) = (shard_now(&world.store), witness_of(&world.store));
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let watch = Watch::default();
    let held = WatchedCapture {
        watch: Rc::clone(&watch),
        unwinds: connector_unwinds,
    };
    let clock = Box::new(WatchedClock {
        watch: Rc::clone(&watch),
        unwinds: clock_unwinds,
    });
    let connected = Rc::new(Cell::new(0));
    let connects = Rc::clone(&connected);
    let connecting = Box::new(move || {
        let _held = &held;
        connects.set(connects.get() + 1);
    });
    let drive = match nominate {
        true => Drive {
            lookup_unwinds: true,
            clock,
            connecting,
            ..nominated(&mut deliver)
        },
        false => Drive {
            holder: c_holder(),
            clock,
            connecting,
            ..Drive::plain()
        },
    };
    let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
    let ran =
        std::panic::catch_unwind(run).map_err(|payload| payload.downcast_ref::<&str>().copied());
    let drops = watch.borrow().clone();
    let stands = shard_now(&world.store) == before;
    let commands = commands(&world.registry)
        .iter()
        .map(|command| format!("{command:?}"))
        .collect();
    Uncalled {
        ran,
        drops,
        connects: connected.get(),
        stands,
        commands,
    }
}

/// Behind an unwind of the caller's code inside a standby's wait the arm drops the clock and then the fencer,
/// each inside an unwind boundary, ahead of the resume: the fencer holds no disk there, and its connector, which
/// was never called, is the caller's value as the clock is. Beside a lookup that unwinds and a connector whose
/// drop unwinds, with a clock that drops in quiet and with one whose drop unwinds, the caller of `incarnate`
/// receives the lookup's own payload, the clock and the connector each drop while the thread is not panicking,
/// the connector is dropped and not called, the shard record stands as it stood and no device command ran.
/// Where the fencer drops in the arm's frame as
/// the resumed unwind passes it, the connector drops while its thread is panicking, which a capture whose drop
/// always unwinds turns into a second panic.
#[test]
fn an_unwind_inside_a_standby_s_wait_reaches_the_caller_beside_a_connector_whose_drop_unwinds() {
    for unwinds in [(false, true), (true, true)] {
        let Uncalled {
            ran,
            drops,
            connects,
            stands,
            commands,
        } = standby_uncalled(true, unwinds);
        let Err(payload) = ran else {
            panic!("{unwinds:?}: the incarnation returned");
        };
        assert_eq!(
            payload,
            Some("the lookup unwound"),
            "{unwinds:?}: the lookup's unwind leaves with its own payload"
        );
        assert_eq!(drops, CLOCK_THEN_CONNECTOR, "{unwinds:?}");
        assert_eq!(connects, 0, "{unwinds:?}: the connector was not called");
        assert!(stands, "{unwinds:?}: the shard record stands");
        assert!(commands.is_empty(), "{unwinds:?}: {commands:?}");
    }
}

/// A standby's wait that its stop ends connected nothing, so the connector of its fencer is never called. The
/// arm drops the unused serving clock inside an unwind boundary ahead of the fencer's release, and the uncalled
/// connector drops inside a boundary of its own. Where both drop in quiet the incarnation ends `Stopped`.
/// Beside a connector whose drop unwinds, with a clock that drops in quiet and with one whose drop unwinds, no
/// unwind leaves `incarnate`: the clock drops first and neither drops while its thread is panicking, the
/// connector is dropped and not called, the exit
/// reads `Rerun(Unwound)`, the refused open keeps the wait's exit as its cause, and no stop and no device
/// command ran.
#[test]
fn a_standby_s_stopped_wait_keeps_its_cause_beside_a_connector_whose_drop_unwinds() {
    for unwinds in [(false, false), (false, true), (true, true)] {
        let Uncalled {
            ran,
            drops,
            connects,
            commands,
            ..
        } = standby_uncalled(false, unwinds);
        let ran = ran.unwrap_or_else(|payload| {
            panic!("{unwinds:?}: an unwind left `incarnate` with {payload:?} behind {drops:?}")
        });
        assert_eq!(drops, CLOCK_THEN_CONNECTOR, "{unwinds:?}");
        assert_eq!(connects, 0, "{unwinds:?}: the connector was not called");
        let ending = ran.ending.expect("a standby's wait ends");
        let exit = match unwinds.1 {
            true => Exit::Rerun(Rerun::Unwound),
            false => Exit::Stopped,
        };
        assert_eq!(ending.exit, exit, "{unwinds:?}");
        assert_eq!(
            ending.open,
            Opening::Refused(Cause::Exit(Exit::Stopped)),
            "{unwinds:?}: the refused open keeps its cause"
        );
        assert_eq!(
            (ending.stopped, ran.custody),
            (Stopped::Nothing(()), None),
            "{unwinds:?}: no stop ran"
        );
        assert!(commands.is_empty(), "{unwinds:?}: {commands:?}");
    }
}

#[test]
fn serving_inputs_refused_from_the_inputs_alone_end_a_nominated_standby_beside_an_owner_that_serves_on()
 {
    use crate::failover::restart::tests::writes;
    use crate::host::duties::tests::records;
    use crate::host::serve::loop_tests::staged_over;
    use crate::host::serve::tests::warm_volume_certified;
    use crate::net::{Outcome as Fetched, SessionState};
    for (text, refused, served) in refused_serving() {
        let plain = Drive::plain().storage;
        for ((serving, storage), refuses) in [(refused, true), ((served, plain), false)] {
            let volume = warm_volume_certified(0);
            let store = volume.0.clone();
            staged_over(volume, |mut stage| {
                let world = World {
                    store: store.clone(),
                    registry: stage.registry.clone(),
                    media: Some(stage.media.clone()),
                    standby: true,
                    other: None,
                    unformatted: None,
                };
                let client = Client::open(store.clone(), MemLog::default()).unwrap();
                let gates = (&HostGate::qualified(), StandbyGate::qualified());
                let (lane, bounds) = (
                    Lane::inline(client, stage.storage),
                    crate::host::lane::tests::bounds(),
                );
                let mut duties = Duties::new(gates, lane, records(), None, bounds, periods());
                let link = Link::default();
                let (asked, answers) = (RefCell::new(None), RefCell::new(Vec::new()));
                let mut standby = Some(serving);
                let ended = RefCell::new(None);
                let (owner, _) = stage.serve_until(
                    |rounds, _, stop| {
                        let mut asked = asked.borrow_mut();
                        let mut answers = answers.borrow_mut();
                        let active = rounds.client.borrow().state() == SessionState::Active;
                        let due = answers.len() == usize::from(ended.borrow().is_some());
                        if active && asked.is_none() && due {
                            *asked = Some((rounds.get(1), Vec::new()));
                        }
                        if let Some((id, bytes)) = asked.as_mut()
                            && let Some(outcome) = rounds.fetched(*id, bytes)
                        {
                            answers.push((outcome, std::mem::take(bytes)));
                            *asked = None;
                        }
                        stop.store(answers.len() == 2, Ordering::Release);
                    },
                    |owner, now| {
                        let exit = duties.turn(owner, now);
                        if answers.borrow().len() == 1
                            && let Some(serving) = standby.take()
                        {
                            fence_owner(&store);
                            let witness = witness_of(&store);
                            assert!(link.inbox.deliver(Inbound::Nominate(witness)));
                            let logged = commands(&world.registry).len();
                            let before = (shard_now(&store), writes(&store));
                            let connected = Rc::new(Cell::new(false));
                            let connecting = Rc::clone(&connected);
                            let mut idle = || {};
                            let drive = Drive {
                                serving,
                                storage,
                                connecting: Box::new(move || connecting.set(true)),
                                ..nominated(&mut idle)
                            };
                            let ran = incarnation(&world, &link, drive);
                            let after = (shard_now(&store), writes(&store));
                            let issued = commands(&world.registry).split_off(logged);
                            *ended.borrow_mut() =
                                Some((ran, before, after, issued, connected.get()));
                        }
                        exit
                    },
                );
                let (ran, (before, written), (after, wrote), issued, connected) =
                    ended.into_inner().expect("the standby's incarnation ran");
                let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
                let ending = ran.ending.expect("a standby's incarnation ends");
                let answers = answers.into_inner();
                if !refuses {
                    assert_eq!(
                        (after.owner, after.standby, after.attempts),
                        (c_host(), None, before.attempts + 1),
                        "{text}: the control takes the shard over"
                    );
                    assert!(
                        connected && issued.contains(&"lineage"),
                        "{text}: {issued:?}"
                    );
                    assert_eq!(ending.exit, Exit::Stopped, "{text}: the control serves");
                    assert_eq!(owner.exit, Exit::Deposed, "{text}: the control deposes");
                    assert_eq!(answers.len(), 1, "{text}: {answers:?}");
                    return;
                }
                assert_eq!(
                    (before.owner, before.standby),
                    (crate::failover::restart::tests::host(), Some(c_host())),
                    "{text}: the owner and its named standby ahead of the incarnation"
                );
                assert_eq!(named(&after), named(&before), "{text}: the shard record");
                assert_eq!(after, before, "{text}: the shard record");
                assert_eq!(wrote, written, "{text}: no store write");
                assert!(issued.is_empty(), "{text}: reservation commands {issued:?}");
                let fault = Exit::Fault(text.to_owned());
                let line = format!(
                    "open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Fault {text}"
                );
                assert_eq!(lines, [line]);
                assert_eq!(ending.open, Opening::Refused(Cause::Exit(fault.clone())));
                assert_eq!(ran.opened, Some(ending.open));
                assert_eq!(
                    (ending.exit, ending.stopped, ending.left),
                    (fault, Stopped::Nothing(()), None),
                    "{text}"
                );
                assert_eq!(ran.events, ["told"], "{text}: no park, no stop, no lane");
                assert!(ran.opening.is_empty(), "{text}: the lane did not start");
                assert_eq!(link.status.take(), None, "{text}: no Starting status");
                let requests = ran.recorder.take();
                assert!(requests.is_empty(), "{text}: store requests {requests:?}");
                assert!(!connected, "{text}: no connect");
                assert!(link.inbox.nomination().is_some(), "{text}: the nomination");
                assert_eq!(
                    owner.exit,
                    Exit::Stopped,
                    "{text}: the owner serves to its stop"
                );
                assert_eq!(answers.len(), 2, "{text}: {answers:?}");
                assert_eq!(answers[0].0, Fetched::Complete, "{text}");
                assert!(!answers[0].1.is_empty(), "{text}: the object's bytes");
                assert_eq!(answers[1], answers[0], "{text}: the GET behind the refusal");
            });
        }
    }
}

#[test]
fn a_takeover_whose_warm_plan_passes_the_budget_clears_the_checkpoint_once() {
    use super::envelope::{Open, UNFIT, cleared, least};
    let (cold, warm) = (least(linked, Open::Unfit), least(linked, Open::Warm));
    let budget = cold + (warm - cold) / 2;
    let world = World::standby();
    fence_owner(&world.store);
    let link = Link::default();
    let witness = witness_of(&world.store);
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let drive = Drive {
        budget,
        ..nominated(&mut deliver)
    };
    let taken = incarnation(&world, &link, drive);
    assert_eq!(open_lines(&taken), [UNFIT]);
    let ending = taken.ending.expect("a takeover's tenure ends at the stop");
    let held = matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 5);
    assert!(held && cleared(&ending), "{:?}", ending.exit);
    let record = shard_now(&world.store);
    assert_eq!((record.owner, record.checkpoint), (c_host(), None));
}
