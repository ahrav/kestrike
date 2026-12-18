//! A zone of idle owners. Host A owns the warm volume's shard and runs the production serving duties for it, C is
//! the named standby of every shard here, hosts 21 and 22 probe, and hosts 31 on are neighbours that own a shard
//! each. Every host runs an [`Agent`], and the agents exchange heartbeats and probe messages once a detector
//! window, in the order A, the neighbours, 21, 22, C: a message to a host that turns later arrives in the window
//! it was sent in, and a message to one that turned earlier arrives in the next window.

use super::*;
use crate::failover::report::{HostState, VolumeEntry};
use crate::host::agent::tests::{boot_of, record as shard_record, status as made_status};
use crate::host::serve::loop_tests::{ROUND_CAP, ROUND_US};
use crate::storage::gate_fixture::{REPORT_PERIOD_US, REPORT_TIMEOUT_US};

/// The stage's periods in microseconds of the owner's serving clock; `latency` counts the rounds from a
/// reservation command's submit to its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scale {
    report_us: u64,
    status_us: u64,
    h: u64,
    latency: u64,
}

/// The owner submits a Report every round and publishes a status every detector window.
const FIXTURE: Scale = Scale {
    report_us: ROUND_US,
    status_us: H,
    h: H,
    latency: 1,
};

/// A Report is in flight for 5 rounds of each 111. A status period is nine Report periods and one round, so each
/// status falls one round later in the Report's period than the status before it.
const SLOW_REPORT: Scale = Scale {
    report_us: 111 * ROUND_US,
    status_us: 1_000 * ROUND_US,
    h: 1_000 * ROUND_US,
    latency: 5,
};

fn bounds_at(h: u64) -> WatchBounds {
    let fixture = watch_bounds();
    WatchBounds {
        detect: DetectBounds {
            h,
            jitter: h / 2,
            peer_grace: 2 * h,
            dwell: 3 * h,
            ..fixture.detect
        },
        arbiter: ArbiterBounds {
            h,
            holder_grace: h / 2,
            clock_age: 1_000 * h,
            dwell: 2 * h,
            ..fixture.arbiter
        },
        ..fixture
    }
}

fn hosts(neighbours: usize) -> Vec<Host> {
    let mut hosts = vec![a_host()];
    hosts.extend((0..neighbours as u64).map(|n| host(31 + n)));
    hosts.extend([host(21), host(22), c_host()]);
    hosts
}

fn placed(neighbours: usize) -> Vec<(Host, Partition)> {
    let mut placed = placement();
    placed.extend((0..neighbours as u32).map(|n| (host(31 + u64::from(n)), Partition(5 + n))));
    placed
}

fn shard_of(n: usize) -> u32 {
    40 + n as u32
}

fn neighbour_record(n: usize) -> ShardRecord {
    ShardRecord {
        standby: Some(c_host()),
        ..shard_record(shard_of(n), 31 + n as u64, None)
    }
}

/// Each host heartbeat carries these status counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Counts {
    io: u64,
    completions: u64,
    pending: u64,
}

/// A composed owner's statuses, each with the time of the turn that published it.
type Published = Rc<Vec<(u64, Counts)>>;

/// How a neighbour's owner publishes status each window.
#[derive(Clone)]
enum Publishes {
    /// Each window hands over the newest status `statuses` holds at the window's time. From `until_us` on the
    /// process publishes as [`Publishes::Answers`].
    Idle {
        statuses: Published,
        until_us: Option<u64>,
    },
    /// Each window's status counts one more answered request and zero commands and requests in flight.
    Answers,
}

#[derive(Default)]
struct Mail {
    beats: Vec<Vec<u8>>,
    probes: Vec<Vec<u8>>,
}

/// One window's end: the reading C, 21 and 22 hold of A, C's reading of each neighbour, the peers C's
/// self-suspicion rule counts, and whether C's turn and each prober's returned a repair demand.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Window {
    read: [Option<Liveness>; 3],
    neighbours: Vec<Option<Liveness>>,
    suspects: usize,
    repair: bool,
    probers_repair: [bool; 2],
}

struct Neighbour {
    agent: Agent,
    publishes: Publishes,
    sent: usize,
    answered: u64,
}

struct Fleet {
    store: Shared,
    scale: Scale,
    hosts: Vec<Host>,
    now: u64,
    a: Option<Agent>,
    neighbours: Vec<Neighbour>,
    probers: [Agent; 2],
    c: Agent,
    a_link: &'static Link,
    a_statuses: Vec<Status>,
    c_link: &'static Link,
    waiting: bool,
    mail: Vec<Mail>,
    nominations: usize,
    windows: Vec<Window>,
    a_reports: Vec<(HostState, Vec<VolumeEntry>)>,
    a_healthy: Vec<bool>,
}

fn agent_at(own: Host, neighbours: usize, h: u64) -> Agent {
    let peers: Vec<_> = (hosts(neighbours).into_iter())
        .filter(|peer| *peer != own)
        .collect();
    Agent::new(
        &HostGate::qualified(),
        (own, boot_of(own), 1_000),
        bounds_at(h),
        keys(own, &peers),
        reporting(own, 3 * h),
    )
    .unwrap()
}

impl Fleet {
    fn new(store: &Shared, scale: Scale, publishes: Vec<Publishes>) -> Self {
        let n = publishes.len();
        let neighbours = (publishes.into_iter().enumerate())
            .map(|(at, publishes)| Neighbour {
                agent: agent_at(host(31 + at as u64), n, scale.h),
                publishes,
                sent: 0,
                answered: 0,
            })
            .collect();
        let mut fleet = Self {
            store: store.clone(),
            scale,
            hosts: hosts(n),
            now: 0,
            a: Some(agent_at(a_host(), n, scale.h)),
            neighbours,
            probers: [
                agent_at(host(21), n, scale.h),
                agent_at(host(22), n, scale.h),
            ],
            c: agent_at(c_host(), n, scale.h),
            a_link: Box::leak(Box::default()),
            a_statuses: Vec::new(),
            c_link: Box::leak(Box::default()),
            waiting: false,
            mail: (0..n + 4).map(|_| Mail::default()).collect(),
            nominations: 0,
            windows: Vec::new(),
            a_reports: Vec::new(),
            a_healthy: Vec::new(),
        };
        for at in 0..n + 4 {
            fleet.mail[at] = Mail::default();
            fleet.turn_of(at, &[]);
        }
        fleet
            .mail
            .iter_mut()
            .for_each(|mail| *mail = Mail::default());
        fleet
    }

    fn records(&self) -> Vec<ShardRecord> {
        let mut records = vec![shard_now(&self.store)];
        records.extend((0..self.neighbours.len()).map(neighbour_record));
        records
    }

    fn turn_of(&mut self, at: usize, statuses: &[Status]) -> Outputs {
        let n = self.neighbours.len();
        let mail = std::mem::take(&mut self.mail[at]);
        let (records, placement) = (self.records(), placed(n));
        let now = self.now;
        let agent = match at {
            0 => self.a.as_mut().expect("A's agent runs"),
            at if at <= n => &mut self.neighbours[at - 1].agent,
            at if at == n + 3 => &mut self.c,
            at => &mut self.probers[at - n - 1],
        };
        let out = agent.turn(
            now,
            Inputs {
                statuses,
                heartbeats: &slices(&mail.beats),
                probes: &slices(&mail.probes),
                sync: Some(Synced {
                    records: &records,
                    placement: &placement,
                }),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        let place =
            |to: &Host| (self.hosts.iter().position(|host| host == to)).expect("a fleet host");
        for (to, beat) in &out.heartbeats {
            self.mail[place(to)].beats.push(beat.clone());
        }
        for (to, message) in &out.probes {
            self.mail[place(to)].probes.push(message.to_vec());
        }
        out
    }

    fn neighbour_status(&mut self, n: usize) -> Vec<Status> {
        let now = self.now;
        let neighbour = &mut self.neighbours[n];
        let counts = match &neighbour.publishes {
            Publishes::Idle { statuses, until_us } if until_us.is_none_or(|until| now < until) => {
                let mut newest = None;
                while neighbour.sent < statuses.len() && statuses[neighbour.sent].0 <= now {
                    newest = Some(statuses[neighbour.sent].1);
                    neighbour.sent += 1;
                }
                newest
            }
            _ => {
                neighbour.answered += 1;
                Some(Counts {
                    io: 0,
                    completions: neighbour.answered,
                    pending: 0,
                })
            }
        };
        let made = |counts: Counts| Status {
            io: counts.io,
            completions: counts.completions,
            pending: counts.pending,
            ..made_status(shard_of(n), Phase::Serving)
        };
        counts.map(made).into_iter().collect()
    }

    /// A's agent takes its last turn in the window before `lose`.
    fn lose(&mut self) {
        self.a = None;
    }

    fn window(&mut self) {
        self.now += self.scale.h;
        let n = self.neighbours.len();
        if self.a.is_some() {
            let statuses = std::mem::take(&mut self.a_statuses);
            let out = self.turn_of(0, &statuses);
            for (_, message) in &out.messages {
                let _ = self.a_link.inbox.deliver(*message);
            }
            if let Some(report) = &out.report {
                let report = Reader::default().accept(report, reader_key).unwrap();
                self.a_reports.push((report.host, report.entries.clone()));
            }
            let healthy = self.a.as_ref().is_some_and(|a| a.healthy(self.now));
            self.a_healthy.push(healthy);
        } else {
            self.mail[0] = Mail::default();
        }
        for at in 0..n {
            let statuses = self.neighbour_status(at);
            self.turn_of(1 + at, &statuses);
        }
        let probers_repair =
            [0, 1].map(|prober| self.turn_of(n + 1 + prober, &[]).repair.is_some());
        let statuses: Vec<Status> = match self.waiting {
            true => self.c_link.status.take().into_iter().collect(),
            false => vec![Status::idle(shard(), volume_id(), run(3), Phase::Standby)],
        };
        let out = self.turn_of(n + 3, &statuses);
        for (to, message) in &out.messages {
            if *to == volume_id() {
                self.nominations += usize::from(matches!(message, Inbound::Nominate(_)));
                assert!(
                    self.c_link.inbox.deliver(*message),
                    "the inbox holds the message"
                );
            }
        }
        let of = |agent: &Agent| agent.watch().liveness(a_host());
        let c = self.c.watch();
        self.windows.push(Window {
            read: [of(&self.c), of(&self.probers[0]), of(&self.probers[1])],
            neighbours: (0..n as u64).map(|at| c.liveness(host(31 + at))).collect(),
            suspects: c.census().suspected,
            repair: out.repair.is_some(),
            probers_repair,
        });
    }
}

fn duties_at<'w>(
    stage: &Stage<'w>,
    link: &'w Link,
    status_us: u64,
) -> Duties<'w, Shared, MemLog, TestPlatform> {
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    Duties::new(
        (&HostGate::qualified(), StandbyGate::qualified()),
        Lane::inline(client, stage.storage),
        records(),
        None,
        suffix_bounds(),
        periods(),
    )
    .linked(Linked {
        link,
        run: run(1),
        status_us,
        recovery: Some(RecoveryStatus::NO_ATTEMPT),
        ended: None,
    })
}

#[derive(Default)]
struct Asking {
    pending: Option<(u8, RequestId, Vec<u8>)>,
    complete: u64,
    other: u64,
}

impl Asking {
    fn step(&mut self, rounds: &Rounds<'_>) {
        if let Some((n, id, bytes)) = self.pending.as_mut()
            && let Some(outcome) = rounds.fetched(*id, bytes)
        {
            match outcome == Fetched::Complete && *bytes == retained(*n) {
                true => self.complete += 1,
                false => self.other += 1,
            }
            self.pending = None;
        }
        let active = rounds.client.borrow().state() == SessionState::Active;
        if active && self.pending.is_none() {
            let n = ((self.complete + self.other) % 4) as u8 + 1;
            if let Ok(id) = rounds.try_get(n) {
                self.pending = Some((n, id, Vec::new()));
            }
        }
    }
}

/// `Held` groups the owner's held commands by class at a single status and includes the owner's live requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    reservation: u64,
    metadata: u64,
    payload: u64,
    requests: u32,
}

fn held_by(a: &TestOwner<'_>) -> Held {
    let v = a.volume_report();
    let payload = (v.reads_submitted + v.writes_submitted)
        - (v.reads_done + v.reads_failed + v.writes_done + v.writes_failed);
    let metadata = v.metadata_submitted - v.metadata_done - v.metadata_failed;
    Held {
        reservation: u64::from(a.report().retained.commands) - payload - metadata,
        metadata,
        payload,
        requests: a.census().live(),
    }
}

struct Served {
    exit: Exit,
    fleet: Fleet,
    statuses: Vec<(u64, Counts)>,
    held: Vec<Held>,
    answered: (u64, u64),
    registry: Control,
    media: Media,
    store: Shared,
}

fn owner_serves(scale: Scale, publishes: Vec<Publishes>, asks: bool, windows: u64) -> Served {
    REPORT_PERIOD_US.set(scale.report_us);
    REPORT_TIMEOUT_US.set(match scale.latency {
        1 => ROUND_US,
        rounds => (rounds + 1) * ROUND_US,
    });
    ROUND_CAP.set(u64::MAX);
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    staged_over(volume, |mut stage| {
        let fleet = RefCell::new(Fleet::new(&store, scale, publishes));
        let a_link = fleet.borrow().a_link;
        let mut duties = duties_at(&stage, a_link, scale.status_us);
        let asking = RefCell::new(Asking::default());
        let turned = Cell::new(None);
        let (statuses, held) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let registry = stage.registry.clone();
        let (mut logged, mut release) = (registry.borrow().log.len(), 0_u64);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if asks {
                    asking.borrow_mut().step(rounds);
                }
                let now_logged = registry.borrow().log.len();
                if now_logged > logged {
                    logged = now_logged;
                    release = turn.saturating_sub(1) + scale.latency;
                }
                registry.borrow_mut().budget = (turn < release).then_some(0);
                if fleet.borrow().now >= windows * scale.h {
                    stop.store(true, Ordering::Release);
                }
            },
            |a: &mut TestOwner<'_>, now| {
                let exit = duties.turn(a, now);
                if let Some(status) = a_link.status.take() {
                    let counts = Counts {
                        io: status.io,
                        completions: status.completions,
                        pending: status.pending,
                    };
                    statuses.borrow_mut().push((now, counts));
                    held.borrow_mut().push(held_by(a));
                    fleet.borrow_mut().a_statuses.push(status);
                }
                let mut last = turned.get().unwrap_or(now);
                while now - last >= scale.h {
                    last += scale.h;
                    fleet.borrow_mut().window();
                }
                turned.set(Some(last));
                exit
            },
        );
        let asking = asking.into_inner();
        Served {
            exit: served.exit,
            fleet: fleet.into_inner(),
            statuses: statuses.into_inner(),
            held: held.into_inner(),
            answered: (asking.complete, asking.other),
            registry: stage.registry.clone(),
            media: stage.media.clone(),
            store: store.clone(),
        }
    })
}

fn idle_owner(scale: Scale, windows: u64) -> Served {
    owner_serves(scale, Vec::new(), false, windows)
}

const WAIT_PERIODS: u32 = 12;

/// C starts its standby wait in the window of its first nomination. Its tenure starts when the takeover commits.
fn take_over(
    store: &Shared,
    media: &Media,
    registry: &Control,
    fleet: &RefCell<Fleet>,
) -> Option<Succeeded> {
    let stop = AtomicBool::new(false);
    let periods = Cell::new(0);
    let link = fleet.borrow().c_link;
    let h = fleet.borrow().scale.h;
    fleet.borrow_mut().waiting = true;
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let run = || {
        staged_by(
            (registry.clone(), c_pair(), false),
            (store.clone(), media.clone()),
            (|| storage(1), 0),
            |disk, arena, fencing_clock, serving| {
                let fencer = fencer_of(disk, c_pair(), arena, fencing_clock);
                let recovery = stand_by(
                    (&HostGate::qualified(), &StandbyGate::qualified()),
                    (&inputs_of(c_host()), &instance),
                    &mut client(store),
                    &stored_c(),
                    |_| panic!("the named standby persists nothing"),
                    fencer,
                    serving,
                    Signals {
                        stop: &stop,
                        period: |_| {
                            periods.set(periods.get() + 1);
                            if periods.get() == 1 {
                                return false;
                            }
                            if periods.get() > WAIT_PERIODS {
                                stop.store(true, Ordering::Release);
                            }
                            fleet.borrow_mut().window();
                            true
                        },
                        nominations: || link.inbox.nomination(),
                        now: || fleet.borrow().now,
                        status: &link.status,
                        run: run(3),
                        window_us: h,
                        recovery: &mut attempts,
                    },
                );
                match recovery {
                    Ok(tenure) => *tenure,
                    Err(ended) => panic!("the standby ended {:?}", ended.exit),
                }
            },
            |mut stage| {
                let link: &'static Link = Box::leak(Box::default());
                let records = Records {
                    holder: holder_of(c_host()),
                    instance: &instance,
                };
                let mut duties = linked_duties(&stage, records, link);
                let mut gets = Gets::default();
                let (served, _) = stage.serve_until(
                    |rounds, _, stop| {
                        gets.step(rounds);
                        if gets.done.len() == 4 {
                            stop.store(true, Ordering::Release);
                        }
                    },
                    |owner: &mut TestOwner<'_>, now| duties.turn(owner, now),
                );
                Succeeded {
                    exit: served.exit,
                    served: gets.done,
                    nominations: fleet.borrow().nominations,
                }
            },
        )
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).ok()
}

struct Lost {
    fleet: Fleet,
    first: Option<usize>,
    taken: Option<Succeeded>,
    record: ShardRecord,
}

/// A serves alongside `publishes` for [`BEFORE`] windows before `loss` simulates the loss of A's host. The fleet
/// then runs [`AFTER`] windows. C starts its standby wait in the window of its first nomination.
fn loss(publishes: Vec<Publishes>, asks: bool) -> Lost {
    let served = owner_serves(FIXTURE, publishes, asks, BEFORE);
    assert_eq!(served.exit, Exit::Stopped);
    let (store, media, registry) = (served.store, served.media, served.registry);
    let mut fleet = served.fleet;
    fleet.lose();
    let fleet = RefCell::new(fleet);
    let behind = || fleet.borrow().windows.len() - BEFORE as usize;
    let (mut first, mut taken) = (None, None);
    while behind() < AFTER && taken.is_none() {
        fleet.borrow_mut().window();
        if fleet.borrow().nominations > 0 {
            first = Some(behind());
            taken = take_over(&store, &media, &registry, &fleet);
            assert!(taken.is_some(), "the nominated standby takes the volume");
        }
    }
    Lost {
        fleet: fleet.into_inner(),
        first,
        taken,
        record: shard_now(&store),
    }
}

const BEFORE: u64 = 30;
const AFTER: usize = 200;

fn idle_statuses() -> Published {
    Rc::new(idle_owner(FIXTURE, BEFORE + AFTER as u64 + 20).statuses)
}

fn idle(statuses: &Published) -> Publishes {
    Publishes::Idle {
        statuses: statuses.clone(),
        until_us: None,
    }
}

fn alive(read: Option<Liveness>) -> bool {
    read == Some(Liveness::Alive)
}

fn gray(read: Option<Liveness>) -> bool {
    matches!(read, Some(Liveness::Dead(suspicion)) if suspicion.failure == Failure::Gray)
}

/// `runs` returns the length of each consecutive sequence of `true` items.
fn runs(of: impl Iterator<Item = bool>) -> Vec<usize> {
    let mut runs = Vec::new();
    let mut run = 0;
    for holds in of.chain([false]) {
        if !holds && run > 0 {
            runs.push(run);
        }
        run = if holds { run + 1 } else { 0 };
    }
    runs
}

fn took_the_retained_set(lost: &Lost) {
    let succeeded = lost.taken.as_ref().expect("C's tenure");
    assert_eq!(succeeded.exit, Exit::Stopped);
    assert!(succeeded.nominations >= 1);
    let expected: Vec<_> = (1..=4).map(|n| (n, Some(retained(n)))).collect();
    assert_eq!(succeeded.served, expected, "C serves the retained set");
    assert_eq!((lost.record.owner, lost.record.standby), (c_host(), None));
}

#[test]
fn an_idle_owners_statuses_count_its_report_in_flight_and_read_as_a_stall() {
    let served = idle_owner(FIXTURE, 60);
    assert_eq!(served.exit, Exit::Stopped);
    assert!(served.statuses.len() >= 60, "{}", served.statuses.len());
    let stalled = Counts {
        io: 0,
        completions: 0,
        pending: 1,
    };
    assert!(served.statuses.iter().all(|(_, counts)| *counts == stalled));
    let report = Held {
        reservation: 1,
        metadata: 0,
        payload: 0,
        requests: 0,
    };
    assert!(served.held.iter().all(|held| *held == report));
    let windows = &served.fleet.windows;
    for observer in 0..3 {
        let reads: Vec<_> = windows.iter().map(|window| window.read[observer]).collect();
        assert!(reads[..4].iter().all(|read| alive(*read)), "{observer}");
        let stalled = |read: &&Option<Liveness>| gray(**read) || **read == Some(Liveness::Unknown);
        assert_eq!(reads[4..].iter().filter(stalled).count(), 56, "{observer}");
        let grays = reads.iter().filter(|read| gray(**read)).count();
        assert!(grays >= 44, "{observer}: {grays}");
    }
    assert_eq!(served.fleet.nominations, 0);
}

#[test]
fn an_owner_that_answers_requests_reads_alive_with_the_same_report_in_flight() {
    let served = owner_serves(FIXTURE, Vec::new(), true, 60);
    assert_eq!(served.exit, Exit::Stopped);
    assert!(
        served
            .statuses
            .iter()
            .all(|(_, counts)| counts.pending >= 1)
    );
    let (complete, other) = served.answered;
    assert!(complete > 100 && other == 0, "{complete}, {other}");
    let windows = &served.fleet.windows;
    assert!(
        windows
            .iter()
            .all(|window| window.read == [Some(Liveness::Alive); 3])
    );
    assert_eq!(served.fleet.nominations, 0);
}

#[test]
fn a_report_of_five_rounds_reads_an_idle_owner_stalled_for_five_windows_of_each_111() {
    let served = idle_owner(SLOW_REPORT, 240);
    let pending = runs(served.statuses.iter().map(|(_, counts)| counts.pending > 0));
    assert_eq!(pending, [5, 5], "{:?}", served.statuses.len());
    let windows = &served.fleet.windows;
    let not_alive = runs(windows.iter().map(|window| !alive(window.read[0])));
    assert_eq!(not_alive, [5, 5]);
    assert_eq!(served.fleet.nominations, 0);
}

#[test]
fn a_lost_owner_beside_two_idle_neighbours_is_never_nominated() {
    let statuses = idle_statuses();
    let lost = loss(vec![idle(&statuses), idle(&statuses)], true);
    assert_eq!(lost.first, None);
    assert!(lost.taken.is_none());
    let record = &lost.record;
    assert_eq!((record.owner, record.standby), (a_host(), Some(c_host())));
    let (before, after) = lost.fleet.windows.split_at(BEFORE as usize);
    assert_eq!(after.len(), AFTER);
    assert!(
        before
            .iter()
            .all(|window| !window.repair && window.suspects <= 2)
    );
    assert!(before[5..].iter().all(|window| alive(window.read[0])));
    for window in &after[3..] {
        assert!(!alive(window.read[0]), "{window:?}");
        assert_eq!(window.suspects, 3, "{window:?}");
        assert!(
            window.repair && window.probers_repair == [true; 2],
            "{window:?}"
        );
    }
}

#[test]
fn a_lost_owner_beside_at_most_one_idle_neighbour_is_taken_over_at_the_fifth_window() {
    let statuses = idle_statuses();
    let fleets = [
        vec![],
        vec![idle(&statuses)],
        vec![idle(&statuses), Publishes::Answers],
        vec![Publishes::Answers, Publishes::Answers, Publishes::Answers],
    ];
    for publishes in fleets {
        let neighbours = publishes.len();
        let lost = loss(publishes, true);
        assert_eq!(lost.first, Some(5), "{neighbours}");
        took_the_retained_set(&lost);
        assert!(lost.fleet.windows.iter().all(|window| !window.repair));
    }
    let lost = loss(vec![idle(&statuses)], false);
    assert_eq!(lost.first, Some(6), "an idle owner is lost");
    took_the_retained_set(&lost);
}

#[test]
fn the_lost_owner_is_nominated_five_windows_behind_a_neighbours_first_answer() {
    let statuses = idle_statuses();
    let answers = Publishes::Idle {
        statuses: statuses.clone(),
        until_us: Some((BEFORE + 60) * H),
    };
    let lost = loss(vec![answers, idle(&statuses)], true);
    assert_eq!(lost.first, Some(65));
    took_the_retained_set(&lost);
}

#[test]
fn three_idle_neighbours_keep_a_standby_suspecting_itself_beside_a_serving_owner() {
    let statuses = idle_statuses();
    let served = owner_serves(FIXTURE, vec![idle(&statuses); 3], true, 60);
    let windows = &served.fleet.windows;
    assert!(windows.iter().all(|window| alive(window.read[0])));
    for window in &windows[5..] {
        assert_eq!(window.suspects, 3, "{window:?}");
        assert!(
            window.repair && window.probers_repair == [true; 2],
            "{window:?}"
        );
        assert!(
            window.neighbours.iter().all(|read| !alive(*read)),
            "{window:?}"
        );
    }
    let lost = loss(vec![idle(&statuses); 3], true);
    assert_eq!((lost.first, lost.taken.is_none()), (None, true));
}

#[test]
fn an_owner_that_answers_requests_reads_stalled_under_a_status_period_of_four_windows() {
    for (periods, stalls) in [(3, false), (4, true)] {
        let scale = Scale {
            status_us: periods * H,
            ..FIXTURE
        };
        let served = owner_serves(scale, Vec::new(), true, 120);
        let (complete, other) = served.answered;
        assert!(
            complete > 200 && other == 0,
            "{periods}: {complete}, {other}"
        );
        let completions = served.statuses.iter().map(|(_, counts)| counts.completions);
        assert!(completions.is_sorted_by(|a, b| a < b), "{periods}");
        let windows = &served.fleet.windows;
        for observer in 0..3 {
            let reads = windows[8..].iter().map(|window| window.read[observer]);
            let alive = reads.filter(|read| alive(*read)).count();
            assert_eq!(alive, if stalls { 0 } else { 112 }, "{periods}, {observer}");
        }
        assert_eq!(served.fleet.nominations, 0);
    }
}

#[path = "agent_stall_tests.rs"]
mod stalled;
