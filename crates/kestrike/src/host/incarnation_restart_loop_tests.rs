//! Each case runs [`incarnate`] under the supervisor core with a fixed [`Fault`]. The owner's agent takes each
//! status from the link and its heartbeats reach the named standby's agent. The case reads the health bit and
//! the standby's nominations at every detector window, and each report the owner's agent seals.

use super::*;
use crate::failover::detect::Failure;
use crate::failover::detect::host::Reading as Vote;
use crate::failover::detect::tests::{DECLARED, SILENT};
use crate::failover::report::alarm_tests::controls::{Step, sealed};
use crate::failover::report::alarm_tests::{Deltas, catalog, evaluate};
use crate::failover::report::{Health, HostState, Members, VolumeEntry};
use crate::host::agent_composed_tests::{self as composed, H, Standby, retained, succeed};
use crate::host::link::Incarnation;
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event as Supervised, Output, PUBLISH_TRIES, Policy, Terms,
    Unpublished, Wait,
};
use crate::storage::store::sim::Arm;

#[path = "incarnation_loop_takeover_tests.rs"]
mod takeover;

const REPORT_US: u64 = 1_000_000;
const PID: u32 = 7;
const SERVING_TURNS: u32 = 3_500;
const GRACES: u64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Serves,
    RoleReadUnavailable,
    VetRefuses,
    VetUnwinds,
    LaneFailsToStart,
    /// The restart's bump commits first.
    VolumeAttachRefuses,
    /// The bring-up's first turn unwinds, after the restart's bump.
    TurnUnwinds,
    /// The case reports the outcome of [`Fault::TurnUnwinds`] to the core as a death by signal.
    Signal,
    /// The restart's bump is still ahead.
    DriverAttachRefuses,
    ClockUntrusted,
    ReservationUnheld,
    /// The vetting step refuses in this many starts, and each later start serves.
    Clears(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Started {
    given: Option<Label>,
    exit: Exit,
    unpublished: bool,
    parked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Read {
    turns: u64,
    unhealthy_turns: u64,
    first_unhealthy_us: Option<u64>,
    nominated_us: Option<u64>,
    reports: u64,
    reports_with_entry: u64,
    reports_missing_producer: u64,
    reports_unhealthy: u64,
    phases: Vec<Phase>,
    bumps_us: Vec<u64>,
    nominations_us: Vec<u64>,
    statuses_us: Vec<(u64, Phase)>,
}

struct Hosting {
    agent: Agent,
    standby: Standby,
    link: &'static Link,
    store: Shared,
    record: ShardRecord,
    /// A frozen turn reuses `record`, so an arm scheduled for the incarnation stays queued.
    frozen: bool,
    now: u64,
    read: Read,
    sealed: Vec<(HostState, Vec<VolumeEntry>)>,
    /// The loop starts incarnations only while the agents' clock is below `until_us`.
    until_us: u64,
}

impl Hosting {
    fn over(world: &World, link: &'static Link, vote: Vote) -> Self {
        let record = shard_now(&world.store);
        let own = record.owner;
        let peers = [c_host(), host(21), host(22)];
        let agent = Agent::new(
            &HostGate::qualified(),
            (own, boot_of(own), 1_000),
            composed::watch_bounds(),
            keys(own, &peers),
            reporting(own, REPORT_US),
        )
        .unwrap();
        let mut standby = Standby::new(&world.store);
        standby.reading = vote;
        Self {
            agent,
            standby,
            link,
            store: world.store.clone(),
            record,
            frozen: false,
            now: 0,
            read: Read::default(),
            sealed: Vec::new(),
            until_us: GRACES * RESTART_GRACE_US,
        }
    }

    /// One detector window of both agents.
    fn turn(&mut self) -> Vec<Status> {
        self.now += H;
        let statuses: Vec<Status> = self.link.status.take().into_iter().collect();
        if !self.frozen {
            let record = shard_now(&self.store);
            if record.attempts != self.record.attempts {
                self.read.bumps_us.push(self.now);
            }
            if record != self.record {
                composed::resync(&mut self.standby.agent, &self.store, self.now);
            }
            self.record = record;
        }
        let record = self.record;
        let placement = composed::placement();
        let synced = Synced {
            records: &[record],
            placement: &placement,
        };
        let inputs = Turn {
            statuses: &statuses,
            sync: Some(synced),
            clock: clock(self.now),
            ..Turn::NONE
        };
        let out = self.agent.turn(self.now, inputs);
        let read = &mut self.read;
        read.turns += 1;
        for status in &statuses {
            read.statuses_us.push((self.now, status.phase));
            if !read.phases.contains(&status.phase) {
                read.phases.push(status.phase);
            }
        }
        if !self.agent.healthy(self.now) {
            read.unhealthy_turns += 1;
            read.first_unhealthy_us.get_or_insert(self.now);
        }
        if let Some(report) = &out.report {
            let report = Reader::default().accept(report, reader_key).unwrap();
            read.reports += 1;
            self.sealed.push((report.host, report.entries.clone()));
            let held = report.entries.iter().any(|e| e.shard == record.shard);
            read.reports_with_entry += u64::from(held);
            let missing = Members::Known { used: 1, limit: 1 };
            read.reports_missing_producer += u64::from(report.host.producer_missing == missing);
            let unhealthy = report.host.health == Some(Health::Unhealthy);
            read.reports_unhealthy += u64::from(unhealthy);
        }
        let beats = composed::beats_to(&out, c_host());
        self.standby.inbound.borrow_mut().extend(beats);
        let sent = self.standby.nominations.get();
        self.standby.turn(self.now);
        if self.standby.nominations.get() > sent {
            read.nominations_us.push(self.now);
        }
        if self.standby.nominations.get() > 0 {
            read.nominated_us.get_or_insert(self.now);
        }
        statuses
    }

    /// The failure kinds the standby's detector read of the owner, each once.
    fn kinds(&self) -> Vec<Failure> {
        let mut kinds = Vec::new();
        for kind in self.standby.read.borrow().iter() {
            if !kinds.contains(kind) {
                kinds.push(*kind);
            }
        }
        kinds
    }
}

fn firing(reports: &[(HostState, Vec<VolumeEntry>)]) -> Vec<(String, usize)> {
    let steps: Vec<Step> = (reports.iter())
        .map(|(state, entries)| Step::Report {
            host: 1,
            state: Box::new(*state),
            entries: entries.clone(),
        })
        .collect();
    let (inputs, refused) = sealed(&steps);
    assert_eq!(refused, [], "every report is accepted");
    let catalog = catalog();
    let rows = catalog["rows"].as_array().unwrap();
    (rows.iter())
        .filter(|row| row["source"] == "report")
        .filter_map(|row| {
            let fired = evaluate(row, &inputs, Deltas::ResetAware).len();
            (fired > 0).then(|| (row["id"].as_str().unwrap().to_owned(), fired))
        })
        .collect()
}

struct Looped {
    starts: Vec<Started>,
    read: Read,
    attempts: [u32; 2],
    commands: usize,
    kinds: Vec<Failure>,
    /// The report rows of the shipped catalog that fire over the sealed reports, each with its count.
    firing: Vec<(String, usize)>,
    /// `waits` records the final incarnation's `ran.waits` when `ran.ending` is `None`.
    waits: Option<Role>,
}

type DeviceStep = Box<dyn FnMut(u32, &SimControl)>;

#[derive(Default)]
struct Laid {
    requesting: Option<crate::storage::store::sim::Step>,
    reading: Option<Box<dyn FnMut(u32)>>,
    /// `watching` calls `device` before `hosting.turn()` on each turn-clock reading.
    device: Option<DeviceStep>,
    pace: Option<(u64, u64)>,
    given: Option<Label>,
}

type Lay<'l> = dyn FnMut(&World, &Rc<RefCell<Hosting>>, usize) -> Laid + 'l;

fn watching(
    hosting: &Rc<RefCell<Hosting>>,
    core: &Rc<RefCell<Core>>,
    unwinds: bool,
    mut laid: Option<Box<dyn FnMut(u32)>>,
    mut device: Option<DeviceStep>,
) -> Reading {
    let (hosting, core) = (Rc::clone(hosting), Rc::clone(core));
    Box::new(move |reading, control, _| {
        if let Some(device) = device.as_mut() {
            device(reading, control);
        }
        let statuses = hosting.borrow_mut().turn();
        for status in statuses {
            let _ = core.borrow_mut().step(Supervised::status(&status));
        }
        if let Some(laid) = laid.as_mut() {
            laid(reading);
        }
        if unwinds && reading == 2 {
            std::panic::resume_unwind(Box::new("the turn clock unwound"));
        }
    })
}

fn terms(cap_us: u64) -> Terms {
    Terms {
        backoff_us: BACKOFF_US,
        cap_us,
        run_behind_us: 12_000_000,
        start_us: 40_000_000,
        tries: PUBLISH_TRIES,
    }
}

fn own_terms() -> Policy {
    Policy::new(terms(BACKOFF_CAP_US), None).unwrap()
}

fn waiting_past_the_grace() -> Policy {
    let wait = Wait {
        name: "the backoff at its cap",
        effect: "the agent reads the owner silent and the host unhealthy",
    };
    Policy::new(terms(2 * RESTART_GRACE_US), Some(wait)).unwrap()
}

fn looping(fault: Fault, policy: Policy, vote: Vote) -> Looped {
    looping_then(fault, policy, vote, |_, _| ()).0
}

/// The run of [`looping`], with what `then` returns for the world and the agents the run left.
fn looping_then<R>(
    fault: Fault,
    policy: Policy,
    vote: Vote,
    then: impl FnOnce(&World, &mut Hosting) -> R,
) -> (Looped, R) {
    looping_under(fault, policy, vote, &mut |_, _, _| Laid::default(), then)
}

/// `looping_under` calls `lay` before each incarnation starts, with the world, the agents and the incarnation's
/// zero-based place among the run's starts.
fn looping_under<R>(
    fault: Fault,
    policy: Policy,
    vote: Vote,
    lay: &mut Lay<'_>,
    then: impl FnOnce(&World, &mut Hosting) -> R,
) -> (Looped, R) {
    let mut world = World::warm(false);
    if fault == Fault::ReservationUnheld {
        let unheld = vec![registrant(own(), 1, false), registrant(c_pair(), 2, false)];
        world.registry = shared_table(unheld);
    }
    rewrite(&world.store, |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    });
    let link: &'static Link = Box::leak(Box::default());
    let before = shard_now(&world.store);
    let hosting = Rc::new(RefCell::new(Hosting::over(&world, link, vote)));
    let core = Rc::new(RefCell::new(Core::new(policy, Incarnation::new(1))));
    let mut keeper = Unpublished::new();
    hosting.borrow_mut().turn();
    let mut starts = Vec::new();
    let mut waits = None;
    loop {
        let (now_us, until_us) = (hosting.borrow().now, hosting.borrow().until_us);
        if now_us >= until_us {
            break;
        }
        let out = core.borrow_mut().step(Supervised::Tick { now_us });
        let Some(Output::Start { incarnation, ended }) = out else {
            panic!("the core answered a due tick with {out:?}");
        };
        let mut parked = {
            let hosting = Rc::clone(&hosting);
            move || {
                for _ in 0..RESTART_GRACE_US / 2 / H {
                    drop(hosting.borrow_mut().turn());
                }
            }
        };
        let unwinds = matches!(fault, Fault::TurnUnwinds | Fault::Signal);
        let laid = lay(&world, &hosting, starts.len());
        let plain = Drive {
            run: (PID, incarnation),
            ended: laid.given.or(ended),
            reading: watching(&hosting, &core, unwinds, laid.reading, laid.device),
            requesting: laid.requesting,
            pace: laid.pace,
            ..Drive::plain()
        };
        let acting = match fault {
            Fault::Clears(refused) if starts.len() < refused => Fault::VetRefuses,
            Fault::Clears(_) => Fault::Serves,
            fault => fault,
        };
        let drive = match acting {
            Fault::Serves => {
                let mut turns = 0;
                let step = plain.pace.map_or(100, |(step, _)| step);
                Drive {
                    entered: true,
                    // Each turn advances the agents' clock by `H` and the turn clock by `step`. `status_us`
                    // expresses the agents' `STATUS_US` interval in turn-clock units.
                    serving: Serving {
                        status_us: Some(STATUS_US * step / H),
                        ..linked()
                    },
                    hooked: Some(Box::new(move |_| {
                        turns += 1;
                        (turns > SERVING_TURNS).then_some(Exit::Stopped)
                    })),
                    ..plain
                }
            }
            Fault::RoleReadUnavailable | Fault::TurnUnwinds | Fault::Signal => plain,
            Fault::VetRefuses => Drive {
                vet: Box::new(|_, _, _, _| Err("refused".to_owned())),
                ..plain
            },
            Fault::VetUnwinds => Drive {
                vet: Box::new(|_, _, _, _| {
                    std::panic::resume_unwind(Box::new("the vetting step unwound"))
                }),
                ..plain
            },
            Fault::LaneFailsToStart => Drive {
                start: Start::Fails,
                ..plain
            },
            Fault::VolumeAttachRefuses => Drive {
                closed: true,
                ..plain
            },
            Fault::DriverAttachRefuses => Drive {
                refused: Some(SpdkAttachError::Connect),
                ..plain
            },
            Fault::ClockUntrusted => Drive {
                untrusted: true,
                ..plain
            },
            Fault::ReservationUnheld => Drive {
                park: &mut parked,
                park_calls: u32::try_from(GRACES).unwrap(),
                ..plain
            },
            Fault::Clears(_) => unreachable!("a clearing fault acts as one of its two parts"),
        };
        if fault == Fault::RoleReadUnavailable {
            hosting.borrow_mut().frozen = true;
            world.store.schedule(Arm::Unavailable);
        }
        let ran = super::incarnation(&world, link, drive);
        hosting.borrow_mut().frozen = false;
        let Some(ending) = ran.ending else {
            waits = ran.waits;
            break;
        };
        let (label, unpublished) = match fault {
            Fault::Signal => (None, None),
            _ => (Some(Label::from(&ending.exit)), ending.unpublished.clone()),
        };
        starts.push(Started {
            given: ended,
            exit: ending.exit.clone(),
            unpublished: ending.unpublished.is_some(),
            parked: ending.left.is_some(),
        });
        if ending.left.is_some() {
            break;
        }
        let ended_us = hosting.borrow().now;
        let mut out = keeper.end(
            &mut core.borrow_mut(),
            incarnation,
            ended_us,
            label,
            unpublished,
        );
        while let Some(Output::Publish { incarnation }) = out {
            let accepted =
                (keeper.status(incarnation)).is_some_and(|status| link.status.publish(*status));
            out = core.borrow_mut().step(Supervised::Published {
                incarnation,
                accepted,
            });
        }
        let Some(Output::Wake { at_us }) = out else {
            panic!("the core answered an end with {out:?}");
        };
        loop {
            let now = hosting.borrow().now;
            if now >= at_us {
                break;
            }
            let statuses = hosting.borrow_mut().turn();
            for status in statuses {
                let _ = core.borrow_mut().step(Supervised::status(&status));
            }
        }
    }
    let commands = commands(&world.registry).len();
    let mut hosting = hosting.borrow_mut();
    let looped = Looped {
        starts,
        read: hosting.read.clone(),
        attempts: [before.attempts, shard_now(&world.store).attempts],
        commands,
        kinds: hosting.kinds(),
        firing: firing(&hosting.sealed),
        waits,
    };
    let then = then(&world, &mut hosting);
    (looped, then)
}

/// The faults whose every incarnation ends with a rerun, a fault or a signal, each with the exit of its
/// incarnations and whether the restart's bump commits ahead of that exit.
fn loops() -> [(Fault, Exit, bool); 7] {
    let unvetted = format!("{UNVETTED}: refused");
    [
        (
            Fault::RoleReadUnavailable,
            Exit::Rerun(Rerun::Records),
            false,
        ),
        (Fault::VetRefuses, Exit::Fault(unvetted), false),
        (Fault::VetUnwinds, Exit::Rerun(Rerun::Unwound), false),
        (
            Fault::LaneFailsToStart,
            Exit::Fault("lane WouldBlock".to_owned()),
            true,
        ),
        (
            Fault::VolumeAttachRefuses,
            Exit::Fault("volume attach: Closed".to_owned()),
            true,
        ),
        (Fault::TurnUnwinds, Exit::Rerun(Rerun::Unwound), true),
        (Fault::Signal, Exit::Rerun(Rerun::Unwound), true),
    ]
}

fn missing_alone() -> Vec<(String, usize)> {
    vec![("producer-missing".to_owned(), 1)]
}

/// Asserts that every start of `run` ended `exit` with no final status and carried the label of the end ahead of it.
fn each_start_ended(name: &str, run: &Looped, exit: &Exit, signal: bool) {
    let label = (!signal).then(|| Label::from(exit));
    for (at, start) in run.starts.iter().enumerate() {
        let given = if at == 0 { None } else { label };
        let expected = Started {
            given,
            exit: exit.clone(),
            unpublished: false,
            parked: false,
        };
        assert_eq!(*start, expected, "{name}: start {at}");
    }
}

/// Asserts that no report of `run` held an entry of the shard, each counted the owned role without a producer,
/// and `producer-missing` is the one report row that fired.
fn reports_name_no_entry(name: &str, run: &Looped) {
    let read = &run.read;
    assert!(
        read.reports >= GRACES * RESTART_GRACE_US / REPORT_US,
        "{name}"
    );
    assert_eq!(read.reports_with_entry, 0, "{name}");
    assert_eq!(read.reports_missing_producer, read.reports, "{name}");
    assert_eq!(run.firing, missing_alone(), "{name}");
}

/// The agents' clock at the fifth start under the supervisor's own terms, after backoffs of 1, 2, 4 and 8 s.
const FIFTH_START_US: u64 = 15_000_000;

/// Asserts that the health bit of `run` first read false within 200 windows of the fifth start and at every
/// window from then on, and returns the agents' clock at that first window.
fn unhealthy_from_the_fifth_start(name: &str, run: &Looped) -> u64 {
    let read = &run.read;
    let first = read.first_unhealthy_us.expect(name);
    assert!(
        (FIFTH_START_US..FIFTH_START_US + 200 * H).contains(&first),
        "{name}: {first}"
    );
    assert_eq!(read.unhealthy_turns, read.turns - first / H + 1, "{name}");
    first
}

#[test]
fn an_owner_whose_every_incarnation_ends_with_a_rerun_a_fault_or_a_signal_is_nominated_at_its_fifth_start()
 {
    for (fault, exit, bumps) in loops() {
        let name = format!("{fault:?}");
        let run = looping(fault, own_terms(), DECLARED);
        // Backoffs of 1, 2 and 4 s and then 8 s each: 40 starts in five graces of 60 s.
        assert_eq!(run.starts.len(), 40, "{name}");
        each_start_ended(&name, &run, &exit, fault == Fault::Signal);
        let first = unhealthy_from_the_fifth_start(&name, &run);
        assert_eq!(nominated_behind(&name, &run), first, "{name}");
        let read = &run.read;
        assert_eq!(read.phases, [Phase::Starting], "{name}");
        assert!(read.reports_unhealthy > 0, "{name}");
        reports_name_no_entry(&name, &run);
        let [before, after] = run.attempts;
        let bumped = if bumps { 40 } else { 0 };
        assert_eq!(after, before + bumped, "{name}");
        assert_eq!(run.commands > 0, bumps, "{name}: {}", run.commands);
    }
}

/// The turn of `run` at which the health bit first read false, where the standby was nominated four detector
/// windows later.
fn nominated_behind(name: &str, run: &Looped) -> u64 {
    let read = &run.read;
    let first = read.first_unhealthy_us.expect(name);
    assert_eq!(read.nominated_us, Some(first + 4 * H), "{name}");
    assert!(run.kinds.contains(&Failure::Declared), "{name}");
    first
}

#[test]
fn a_serving_owner_reads_healthy_and_its_reports_hold_its_entry() {
    let run = looping(Fault::Serves, own_terms(), DECLARED);
    assert!(run.starts.iter().all(|start| start.exit == Exit::Stopped));
    let read = &run.read;
    assert_eq!(read.phases, [Phase::Starting, Phase::Serving]);
    assert_eq!((read.unhealthy_turns, read.nominated_us), (0, None));
    assert!(read.reports_with_entry * 2 > read.reports, "{read:?}");
    // The control restarts each few seconds with no capture, so its ancestry stands at its cap.
    let fired: Vec<&str> = run.firing.iter().map(|(row, _)| row.as_str()).collect();
    assert_eq!(fired, ["chain-at-cap"]);
}

#[test]
fn a_restart_held_ahead_of_its_bump_reads_unhealthy_from_its_next_start_and_is_nominated() {
    let run = looping(Fault::DriverAttachRefuses, own_terms(), DECLARED);
    let held = Exit::Held {
        recovery: Target {
            attempts: 4,
            ..held_target(&run)
        },
    };
    each_start_ended("held", &run, &held, false);
    let first = nominated_behind("held", &run);
    assert!(
        (BACKOFF_US..BACKOFF_US + 10 * H).contains(&first),
        "{first}"
    );
    assert_eq!(run.attempts, [4, 4]);
    reports_name_no_entry("held", &run);
}

fn held_target(run: &Looped) -> Target {
    match &run.starts[0].exit {
        Exit::Held { recovery } => *recovery,
        exit => panic!("the first start ended {exit:?}"),
    }
}

#[test]
fn a_bring_up_held_on_its_clock_reads_unhealthy_at_its_end_and_is_nominated() {
    let run = looping(Fault::ClockUntrusted, own_terms(), DECLARED);
    for start in &run.starts {
        assert!(matches!(start.exit, Exit::Held { .. }), "{start:?}");
        assert!(!start.unpublished && !start.parked, "{start:?}");
    }
    let read = &run.read;
    assert_eq!(read.phases, [Phase::Starting, Phase::Held]);
    let first = nominated_behind("clock", &run);
    assert!(first < 20 * H, "{first}");
    assert!(read.reports_with_entry + 1 >= read.reports, "{read:?}");
    let fired: Vec<&str> = run.firing.iter().map(|(row, _)| row.as_str()).collect();
    assert_eq!(
        fired,
        ["load-refused", "load-refused-clock", "producer-missing"]
    );
}

#[test]
fn a_refused_restart_s_silent_park_reads_unhealthy_a_grace_later_and_is_nominated() {
    let run = looping(Fault::ReservationUnheld, own_terms(), DECLARED);
    let parked = Started {
        given: None,
        exit: Exit::Refused(Refusal::Restart(restart::Check::Unheld)),
        unpublished: false,
        parked: true,
    };
    assert_eq!(run.starts, [parked]);
    let first = nominated_behind("parked", &run);
    assert!(
        (RESTART_GRACE_US..RESTART_GRACE_US + 10 * H).contains(&first),
        "{first}"
    );
    reports_name_no_entry("parked", &run);
}

#[test]
fn the_fifth_start_is_the_bound_under_a_cap_past_the_grace_as_well() {
    for (fault, exit, _) in [loops()[1].clone(), loops()[4].clone()] {
        let name = format!("{fault:?}");
        let run = looping(fault, waiting_past_the_grace(), DECLARED);
        each_start_ended(&name, &run, &exit, false);
        let first = unhealthy_from_the_fifth_start(&name, &run);
        assert_eq!(nominated_behind(&name, &run), first, "{name}");
        reports_name_no_entry(&name, &run);
    }
}

#[test]
fn probers_that_read_a_stall_or_a_live_host_nominate_no_looping_owner() {
    for vote in [Vote::Dead(Failure::Gray), Vote::Alive] {
        let name = format!("{vote:?}");
        let (fault, exit, _) = loops()[4].clone();
        let run = looping(fault, own_terms(), vote);
        each_start_ended(&name, &run, &exit, false);
        unhealthy_from_the_fifth_start(&name, &run);
        assert_eq!(run.read.nominated_us, None, "{name}");
    }
}

#[test]
fn a_fault_that_clears_within_three_starts_leaves_the_owner_healthy() {
    let run = looping(Fault::Clears(3), own_terms(), DECLARED);
    let served = run.starts.iter().skip(3);
    assert!(served.clone().count() > 1);
    assert!(served.clone().all(|start| start.exit == Exit::Stopped));
    let read = &run.read;
    assert_eq!(read.phases, [Phase::Starting, Phase::Serving]);
    assert_eq!((read.unhealthy_turns, read.nominated_us), (0, None));
}

#[test]
fn a_fifth_start_that_serves_is_nominated_ahead_of_its_first_serving_status() {
    let run = looping(Fault::Clears(4), own_terms(), DECLARED);
    assert_eq!(run.starts[4].exit, Exit::Stopped);
    let read = &run.read;
    assert_eq!(read.phases, [Phase::Starting, Phase::Serving]);
    let first = nominated_behind("fifth", &run);
    assert!(
        (FIFTH_START_US..FIFTH_START_US + 200 * H).contains(&first),
        "{first}"
    );
    // The bit reads true again from the fifth start's first `Serving` status on.
    assert!((5..100).contains(&read.unhealthy_turns), "{read:?}");
}

/// Publishes `status` as the owner's process, turns both agents one window and returns the health bit.
fn fed(hosting: &mut Hosting, status: Status) -> bool {
    assert!(hosting.link.status.publish(status), "the cell is free");
    hosting.turn();
    hosting.agent.healthy(hosting.now)
}

#[test]
fn the_loop_count_rises_once_an_incarnation_and_reads_in_the_starting_and_recovering_phases_alone()
{
    let world = World::warm(false);
    rewrite(&world.store, |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    });
    let link: &'static Link = Box::leak(Box::default());
    let mut hosting = Hosting::over(&world, link, DECLARED);
    let (shard, volume) = (hosting.record.shard, hosting.record.active);
    let status = |incarnation: u64, phase| {
        let run = (
            PID,
            Incarnation::new(incarnation).expect("an incarnation above zero"),
        );
        Status::idle(shard, volume, run, phase)
    };
    for incarnation in 1..=4 {
        assert!(fed(&mut hosting, status(incarnation, Phase::Starting)));
        for _ in 0..5 {
            assert!(fed(&mut hosting, status(incarnation, Phase::Recovering)));
        }
    }
    assert!(!fed(&mut hosting, status(5, Phase::Starting)));
    assert!(!fed(&mut hosting, status(5, Phase::Recovering)));
    assert!(fed(&mut hosting, status(5, Phase::Parked)));
    assert!(fed(&mut hosting, status(5, Phase::Closing)));
    assert!(!fed(&mut hosting, status(6, Phase::Starting)));
    assert!(fed(&mut hosting, status(6, Phase::Standby)));
    assert!(fed(&mut hosting, status(7, Phase::Starting)));
}

#[test]
fn a_loop_on_a_shard_whose_record_names_no_standby_leaves_the_host_healthy() {
    let world = World::warm(false);
    rewrite(&world.store, |record| ShardRecord {
        standby: None,
        ..record
    });
    let link: &'static Link = Box::leak(Box::default());
    let mut hosting = Hosting::over(&world, link, DECLARED);
    assert_eq!(hosting.record.standby, None);
    let (shard, volume) = (hosting.record.shard, hosting.record.active);
    for incarnation in 1..=8 {
        let run = (
            PID,
            Incarnation::new(incarnation).expect("an incarnation above zero"),
        );
        let starting = Status::idle(shard, volume, run, Phase::Starting);
        assert!(fed(&mut hosting, starting), "start {incarnation}");
    }
}

#[test]
fn the_standby_s_takeover_opens_the_volume_once_the_host_of_a_looping_owner_stops() {
    for (fault, exit, bumps) in [loops()[1].clone(), loops()[4].clone(), loops()[5].clone()] {
        let name = format!("{fault:?}");
        let (run, (taken, after)) = looping_then(fault, own_terms(), DECLARED, |world, hosting| {
            // The owner's agent turns no more, and the probers read the silence.
            hosting.standby.reading = SILENT;
            let media = world.media.as_ref().expect("the warm volume's media");
            let taken = succeed(&world.store, media, &world.registry, &mut hosting.standby);
            (taken, shard_now(&world.store))
        });
        each_start_ended(&name, &run, &exit, false);
        let [before, left] = run.attempts;
        assert_eq!(left, before + if bumps { 40 } else { 0 }, "{name}");
        assert_eq!(taken.exit, Exit::Stopped, "{name}");
        let retained_set: Vec<_> = (1..=4).map(|n| (n, Some(retained(n)))).collect();
        assert_eq!(taken.served, retained_set, "{name}");
        assert_eq!((after.owner, after.standby), (c_host(), None), "{name}");
        assert_eq!(after.attempts, left + 1, "{name}");
    }
}
