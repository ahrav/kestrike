//! Each case runs [`incarnate`] under the supervisor core with a fixed [`Fault`]. The owner's agent takes each
//! status from the link and its heartbeats reach the named standby's agent. The case reads the health bit and
//! the standby's nominations at every detector window, and each report the owner's agent seals.

use super::*;
use crate::failover::detect::Failure;
use crate::failover::detect::host::Reading as Vote;
use crate::failover::detect::tests::DECLARED;
use crate::failover::report::alarm_tests::controls::{Step, sealed};
use crate::failover::report::alarm_tests::{Deltas, catalog, evaluate};
use crate::failover::report::{Health, HostState, Members, VolumeEntry};
use crate::host::agent_composed_tests::{self as composed, H, Standby};
use crate::host::link::Incarnation;
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event as Supervised, Output, PUBLISH_TRIES, Policy, Terms,
    Unpublished, Wait,
};
use crate::storage::store::sim::Arm;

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
        }
    }

    /// One detector window of both agents.
    fn turn(&mut self) -> Vec<Status> {
        self.now += H;
        let statuses: Vec<Status> = self.link.status.take().into_iter().collect();
        if !self.frozen {
            let record = shard_now(&self.store);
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
        self.standby.turn(self.now);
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
}

fn watching(hosting: &Rc<RefCell<Hosting>>, core: &Rc<RefCell<Core>>, unwinds: bool) -> Reading {
    let (hosting, core) = (Rc::clone(hosting), Rc::clone(core));
    Box::new(move |reading, _, _| {
        let statuses = hosting.borrow_mut().turn();
        for status in statuses {
            let _ = core.borrow_mut().step(Supervised::status(&status));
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
    let until_us = GRACES * RESTART_GRACE_US;
    let mut starts = Vec::new();
    while hosting.borrow().now < until_us {
        let now_us = hosting.borrow().now;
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
        let plain = Drive {
            run: (PID, incarnation),
            ended,
            reading: watching(&hosting, &core, unwinds),
            ..Drive::plain()
        };
        let drive = match fault {
            Fault::Serves => {
                let mut turns = 0;
                Drive {
                    entered: true,
                    // A status each second of the agents' clock, which steps `H` where the turn clock steps 100.
                    serving: Serving {
                        status_us: Some(STATUS_US / 10),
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
        };
        if fault == Fault::RoleReadUnavailable {
            hosting.borrow_mut().frozen = true;
            world.store.schedule(Arm::Unavailable);
        }
        let ran = super::incarnation(&world, link, drive);
        hosting.borrow_mut().frozen = false;
        let ending = ran.ending.expect("a restart role runs its sequence");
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
    let last = shard_now(&world.store);
    let commands = commands(&world.registry).len();
    let hosting = hosting.borrow();
    Looped {
        starts,
        read: hosting.read.clone(),
        attempts: [before.attempts, last.attempts],
        commands,
        kinds: hosting.kinds(),
        firing: firing(&hosting.sealed),
    }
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

#[test]
fn repeated_starts_before_service_leave_the_current_owner_healthy_and_unnominated() {
    let run = looping(Fault::RoleReadUnavailable, own_terms(), DECLARED);
    println!(
        "starts={} turns={} unhealthy={} nominated={:?} attempts={:?}",
        run.starts.len(),
        run.read.turns,
        run.read.unhealthy_turns,
        run.read.nominated_us,
        run.attempts
    );
    assert_eq!(
        run.read.unhealthy_turns, 0,
        "the current health rule stays true through repeated starts"
    );
    assert_eq!(
        run.read.nominated_us, None,
        "no nomination reaches the standby"
    );
    assert_eq!(run.starts.len(), 40);
}

#[test]
fn repeated_warm_load_faults_leave_the_owner_healthy_and_unnominated() {
    for (fault, exit, bumped) in loops().into_iter().skip(2) {
        let run = looping(fault, own_terms(), DECLARED);
        println!(
            "fault={fault:?} starts={} turns={} unhealthy={} nominated={:?} attempts={:?} exit={exit:?}",
            run.starts.len(),
            run.read.turns,
            run.read.unhealthy_turns,
            run.read.nominated_us,
            run.attempts
        );
        assert_eq!(run.read.unhealthy_turns, 0, "{fault:?}");
        assert_eq!(run.read.nominated_us, None, "{fault:?}");
        assert_eq!(run.starts.len(), 40, "{fault:?}");
        assert_eq!(
            run.attempts[1] - run.attempts[0],
            u32::from(bumped) * 40,
            "{fault:?}"
        );
    }
}

#[test]
fn a_serving_owner_remains_the_negative_control() {
    let run = looping(Fault::Serves, own_terms(), DECLARED);
    println!(
        "starts={} turns={} unhealthy={} nominated={:?}",
        run.starts.len(),
        run.read.turns,
        run.read.unhealthy_turns,
        run.read.nominated_us
    );
    assert_eq!(run.read.unhealthy_turns, 0);
    assert_eq!(run.read.nominated_us, None);
    assert!(
        run.read.reports_with_entry > 0,
        "the owner serves its retained shard"
    );
}
