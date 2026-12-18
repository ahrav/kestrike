//! Two incarnations of an owner run through [`incarnate`]. The first incarnation attempts to clear the named
//! checkpoint in `fall_back`.

use super::*;
use crate::failover::report::alarm_tests::fired_on_entries;
use crate::failover::report::tests::carried;
use crate::failover::report::{Gauge, Metadata, VolumeEntry};
use crate::failover::rollout::tests::{self as zone, Hosted};
use crate::failover::rollout::{Action, Gate, Grade, Reason, State as Wave, grade};
use crate::host::link::Incarnation;
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event as Supervised, Output, PUBLISH_TRIES, Policy, Terms,
    Unpublished,
};

const REPORT_US: u64 = 1_000;
const STEP_US: u64 = 100_000;
const PID: u32 = 7;
const TURNS: u32 = 300;
const OTHER: (u64, u64) = (9_001, 9_002);

/// The recovery status the second incarnation starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caller {
    /// The status the first incarnation left.
    Carries,
    /// `RecoveryStatus::NO_ATTEMPT`.
    Process,
}

#[derive(Debug, Clone)]
struct Sealed {
    incarnation: u64,
    entry: Option<VolumeEntry>,
    record: ShardRecord,
    carried: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Read {
    incarnation: u64,
    load_refusal: Option<LoadRefusal>,
    grade: Grade,
    state: Wave,
    reason: Option<Reason>,
    unreleased: bool,
}

struct Hosting {
    agent: Agent,
    placement: [(Host, Partition); 4],
    link: &'static Link,
    store: Shared,
    now: u64,
    running: u64,
    took: Vec<Status>,
    sealed: Vec<Sealed>,
    zone: zone::World,
    gate: Gate,
    restart: Action,
    reads: Vec<Read>,
}

impl Hosting {
    fn over(world: &World, link: &'static Link) -> Self {
        let record = shard_now(&world.store);
        let own = record.owner;
        let peers = [c_host(), host(21), host(22)];
        let agent = Agent::new(
            &HostGate::qualified(),
            (own, boot_of(own), 1_000),
            watch_bounds(),
            keys(own, &peers),
            reporting(own, REPORT_US),
        )
        .unwrap();
        let placement = [own, c_host(), host(21), host(22)].map(|host| (host, Partition(1)));
        let mut around = zone::World::new();
        around.records.clear();
        around.entries.clear();
        around.states.clear();
        let placed = [
            (own, 5, zone::A),
            (c_host(), 6, zone::B),
            (host(OTHER.0), 7, zone::A),
            (host(OTHER.1), 8, zone::B),
        ];
        for (number, partition, color) in placed {
            let hosted = Hosted {
                placement: zone::placed(partition, color),
                digest: Some(zone::OLD),
                boot: 1,
                sequence: 1,
                fresh: true,
                reported: true,
                recovery: Gauge::known(0, 1),
            };
            around.hosts.insert(number, hosted);
        }
        around.put(zone::sixth(OTHER.0, OTHER.1));
        around.put(record);
        let mut gate = zone::gate();
        around.later(20);
        let command = zone::start(zone::A, zone::release(1, zone::NEW));
        let started = zone::tick(&mut gate, &mut around, vec![command]);
        let [restart] = started.admitted[..] else {
            panic!("the start admits one restart: {started:?}");
        };
        assert_eq!((restart.host, restart.shard.0), (own, record.shard));
        assert_eq!(restart.shard.2, record.attempts);
        let hosted = around.hosts.get_mut(&own).expect("the owner's host");
        hosted.digest = Some(zone::NEW);
        hosted.boot += 1;
        Self {
            agent,
            placement,
            link,
            store: world.store.clone(),
            now: 0,
            running: 0,
            took: Vec::new(),
            sealed: Vec::new(),
            zone: around,
            gate,
            restart,
            reads: Vec::new(),
        }
    }

    fn turn(&mut self, by_us: u64) -> Vec<Status> {
        self.now += by_us;
        let statuses: Vec<Status> = self.link.status.take().into_iter().collect();
        let record = shard_now(&self.store);
        let synced = Synced {
            records: &[record],
            placement: &self.placement,
        };
        let inputs = Turn {
            statuses: &statuses,
            sync: Some(synced),
            clock: clock(self.now),
            ..Turn::NONE
        };
        let out = self.agent.turn(self.now, inputs);
        self.took.extend(statuses.iter().copied());
        if let Some(report) = &out.report {
            let report = Reader::default().accept(report, reader_key).unwrap();
            let mut entries = report.entries.iter().filter(|e| e.shard == record.shard);
            let entry = entries.next().copied();
            assert!(entries.next().is_none(), "one entry of the shard a report");
            let sealed = Sealed {
                incarnation: self.running,
                entry,
                record,
                carried: carried(record.owner, &report.entries).len(),
            };
            self.read(&sealed);
            self.sealed.push(sealed);
        }
        statuses
    }

    fn read(&mut self, sealed: &Sealed) {
        let shard = sealed.record.shard;
        self.zone.records.insert(shard, sealed.record);
        match sealed.entry {
            Some(entry) => {
                self.zone.unreported.retain(|at| *at != shard);
                self.zone.entries.insert(shard, entry);
            }
            None if !self.zone.unreported.contains(&shard) => self.zone.unreported.push(shard),
            None => {}
        }
        self.zone.later(20);
        let outcome = zone::tick(&mut self.gate, &mut self.zone, Vec::new());
        let graded = grade(&self.restart, &self.zone.observation(), &zone::bounds());
        let restart = self.restart.id;
        self.reads.push(Read {
            incarnation: sealed.incarnation,
            load_refusal: sealed.entry.and_then(|entry| entry.load_refusal),
            grade: graded,
            state: outcome.state,
            reason: outcome.reason,
            unreleased: self.gate.unreleased().any(|action| action.id == restart),
        });
    }
}

struct Across {
    first: Ran,
    second: Ran,
    label: Option<Label>,
    incarnations: [u64; 2],
    backoff_us: u64,
    records: [ShardRecord; 3],
    took: Vec<Status>,
    sealed: Vec<Sealed>,
    reads: Vec<Read>,
    last: (Wave, Option<Reason>),
}

fn watching(hosting: &Rc<RefCell<Hosting>>, core: &Rc<RefCell<Core>>) -> Reading {
    let (hosting, core) = (Rc::clone(hosting), Rc::clone(core));
    Box::new(move |_, _, _| {
        for status in hosting.borrow_mut().turn(100) {
            let _ = core.borrow_mut().step(Supervised::status(&status));
        }
    })
}

fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 12_000_000,
        start_us: 40_000_000,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).unwrap()
}

fn started(
    hosting: &Rc<RefCell<Hosting>>,
    core: &Rc<RefCell<Core>>,
) -> (Incarnation, Option<Label>) {
    let now_us = hosting.borrow().now;
    let out = core.borrow_mut().step(Supervised::Tick { now_us });
    let Some(Output::Start { incarnation, ended }) = out else {
        panic!("the core answered a due tick with {out:?}");
    };
    hosting.borrow_mut().running = incarnation.get();
    (incarnation, ended)
}

fn across(caller: Caller, moved: bool) -> Across {
    let world = World::warm(true);
    rewrite(&world.store, |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    });
    let link: &'static Link = Box::leak(Box::default());
    let before = shard_now(&world.store);
    let hosting = Rc::new(RefCell::new(Hosting::over(&world, link)));
    let core = Rc::new(RefCell::new(Core::new(policy(), Incarnation::new(1))));
    let mut keeper = Unpublished::new();
    hosting.borrow_mut().turn(100);

    let (incarnation, ended) = started(&hosting, &core);
    let store = world.store.clone();
    let drive = Drive {
        run: (PID, incarnation),
        ended,
        reading: watching(&hosting, &core),
        short: Box::new(move || {
            if moved {
                rewrite(&store, |record| record);
            }
        }),
        ..Drive::plain()
    };
    let mut first = super::incarnation(&world, link, drive);
    let ending = first
        .ending
        .as_mut()
        .expect("a restart role runs its sequence");
    let label = Some(Label::from(&ending.exit));
    let unpublished = ending.unpublished.clone();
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
    let after = shard_now(&world.store);
    loop {
        let now = hosting.borrow().now;
        if now >= at_us {
            break;
        }
        let statuses = hosting.borrow_mut().turn(STEP_US.min(at_us - now));
        for status in statuses {
            let _ = core.borrow_mut().step(Supervised::status(&status));
        }
    }

    let (next, given) = started(&hosting, &core);
    let recovery = match caller {
        Caller::Carries => first.status,
        Caller::Process => RecoveryStatus::NO_ATTEMPT,
    };
    let mut turns = 0;
    let drive = Drive {
        run: (PID, next),
        ended: given,
        recovery,
        entered: true,
        hooked: Some(Box::new(move |_| {
            turns += 1;
            (turns > TURNS).then_some(Exit::Stopped)
        })),
        reading: watching(&hosting, &core),
        ..Drive::plain()
    };
    let second = super::incarnation(&world, link, drive);
    for _ in 0..5 {
        hosting.borrow_mut().turn(REPORT_US);
    }
    let last = shard_now(&world.store);
    let mut hosting = hosting.borrow_mut();
    let state = (hosting.reads.last()).map_or((Wave::Idle, None), |read| (read.state, read.reason));
    Across {
        first,
        second,
        label: given,
        incarnations: [incarnation.get(), next.get()],
        backoff_us: at_us - ended_us,
        records: [before, after, last],
        took: std::mem::take(&mut hosting.took),
        sealed: std::mem::take(&mut hosting.sealed),
        reads: std::mem::take(&mut hosting.reads),
        last: state,
    }
}

const DROPPED: (Option<LoadRefusal>, Option<LoadCause>) =
    (Some(LoadRefusal::StaleWrite), Some(LoadCause::Saved));

fn first_of(run: &Across) -> (Vec<Phase>, Vec<&Sealed>) {
    let [first, _] = run.incarnations;
    let phases = (run.took.iter())
        .filter(|status| status.incarnation.get() == first)
        .map(|status| status.phase)
        .collect();
    let sealed = (run.sealed.iter())
        .filter(|sealed| sealed.incarnation == first)
        .collect();
    (phases, sealed)
}

fn second_of(run: &Across) -> Vec<&Sealed> {
    let [_, second] = run.incarnations;
    (run.sealed.iter())
        .filter(|sealed| sealed.incarnation == second)
        .collect()
}

fn cleared(run: &Across) {
    let ending = run.first.ending.as_ref().expect("the first ending");
    assert!(
        matches!(ending.exit, Exit::Held { .. }),
        "{:?}",
        ending.exit
    );
    assert!(
        matches!(ending.fallback, Some(Fell::Back(Fallback::Dropped(_)))),
        "{:?}",
        ending.fallback
    );
    assert!(ending.unpublished.is_none());
    let [before, after, last] = run.records;
    assert!(before.checkpoint.is_some());
    assert_eq!(
        (after.attempts, after.checkpoint),
        (before.attempts + 1, None)
    );
    assert_eq!(
        (last.attempts, last.checkpoint),
        (before.attempts + 2, None)
    );
    let fell = run.first.status.fallen_back();
    assert_eq!(
        fell.map(|fell| (Some(fell.refusal), Some(fell.cause))),
        Some(DROPPED)
    );
    let (phases, sealed) = first_of(run);
    assert_eq!(phases, [Phase::Starting]);
    assert!(!sealed.is_empty());
    for sealed in sealed {
        assert_eq!((sealed.entry, sealed.carried), (None, 0), "{sealed:?}");
    }
    assert_eq!((run.label, run.backoff_us), (Some(Label::Held), BACKOFF_US));
    let cold = run.second.ending.as_ref().expect("the second ending");
    assert_eq!(cold.exit, Exit::Stopped);
    assert!(
        matches!(run.second.opened, Some(Opening::Cold(..))),
        "{:?}",
        run.second.opened
    );
}

fn cold_entries(run: &Across) -> Vec<(&Sealed, VolumeEntry)> {
    let entries: Vec<_> = (second_of(run).into_iter())
        .filter_map(|sealed| sealed.entry.map(|entry| (sealed, entry)))
        .collect();
    assert!(!entries.is_empty());
    for (_, entry) in &entries {
        assert_eq!(
            (entry.metadata, entry.ended, entry.retention),
            (Some(Metadata::Open), Some(Label::Held), None)
        );
    }
    entries
}

#[test]
fn a_cold_incarnation_given_the_clearing_incarnation_s_status_reports_the_refusal_and_halts_the_gate()
 {
    let run = across(Caller::Carries, false);
    cleared(&run);
    for (sealed, entry) in cold_entries(&run) {
        assert_eq!((entry.load_refusal, entry.load_cause), DROPPED);
        assert_eq!(sealed.carried, 1);
        assert_eq!(fired_on_entries("load-refused", &[entry]), 1);
    }
    let refused: Vec<_> = (run.reads.iter())
        .filter(|read| read.load_refusal.is_some())
        .collect();
    assert!(!refused.is_empty());
    for read in refused {
        assert_eq!(read.grade, Grade::Unhealthy(Reason::LoadDamage));
        assert_eq!(
            (read.state, read.reason, read.unreleased),
            (Wave::Halted, Some(Reason::LoadDamage), true)
        );
    }
    assert_eq!(run.last, (Wave::Halted, Some(Reason::LoadDamage)));
}

#[test]
fn a_cold_incarnation_given_no_attempt_reports_no_refusal_and_the_gate_reads_no_load_damage() {
    let run = across(Caller::Process, false);
    cleared(&run);
    assert_eq!(run.second.status.fallen_back(), None);
    for (sealed, entry) in cold_entries(&run) {
        assert_eq!((entry.load_refusal, entry.load_cause), (None, None));
        assert_eq!(sealed.carried, 0);
        assert_eq!(fired_on_entries("load-refused", &[entry]), 0);
    }
    assert!(run.sealed.iter().all(|sealed| sealed.carried == 0));
    for read in &run.reads {
        assert_eq!((read.grade, read.unreleased), (Grade::Inconclusive, true));
        assert_eq!(
            (read.state, read.reason),
            (Wave::Verifying, Some(Reason::Canary))
        );
    }
    assert_eq!(run.last, (Wave::Verifying, Some(Reason::Canary)));
}

#[test]
fn a_refused_clear_s_held_entry_is_sealed_until_the_next_starting_status_and_halts_the_gate() {
    for caller in [Caller::Carries, Caller::Process] {
        let run = across(caller, true);
        let ending = run.first.ending.as_ref().expect("the first ending");
        assert!(
            matches!(ending.fallback, Some(Fell::Back(Fallback::Refused(_)))),
            "{:?}",
            ending.fallback
        );
        let [before, after, _] = run.records;
        assert_eq!(
            (after.attempts, after.checkpoint),
            (before.attempts + 1, before.checkpoint)
        );
        let (phases, sealed) = first_of(&run);
        assert_eq!(phases, [Phase::Starting, Phase::Held]);
        let held: Vec<_> = (sealed.iter()).filter_map(|sealed| sealed.entry).collect();
        assert_eq!(held.len() as u64, BACKOFF_US / STEP_US);
        for entry in held {
            assert_eq!(entry.metadata, Some(Metadata::Unloadable));
            assert_eq!((entry.load_refusal, entry.load_cause), DROPPED);
            assert_eq!(fired_on_entries("load-refused", &[entry]), 1);
        }
        let behind = second_of(&run);
        assert!(!behind.is_empty());
        assert!(behind.iter().all(|sealed| sealed.entry.is_none()));
        let at = (run.reads.iter())
            .position(|read| read.load_refusal.is_some())
            .expect("a read of the held entry");
        assert_eq!(
            run.reads[at].grade,
            Grade::Unhealthy(Reason::LoadDamage),
            "{caller:?}"
        );
        assert_eq!(run.last, (Wave::Halted, Some(Reason::LoadDamage)));
    }
}
