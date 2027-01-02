//! Runs of one volume's owner in sequence, each started with the label of the last exit and beside the agent of its
//! host. The fixture works the schedule of the starts from the product's own backoff
//! ([`Policy::backoff_us`]); the supervisor's core does not run here. A case can give the named standby's agent too,
//! which turns behind each turn of the owner's, over its heartbeats. The fixture answers that agent's open probe
//! round for two probers.
//!
//! Limits of the cases with a standby:
//!
//! - A nomination is a message of the standby's agent. No case runs the takeover it would start.
//! - A case whose restart parks runs past the first nomination, to the end of the park.
//! - The two answers are both a declared failure and arrive in one turn. No probe packet is sent and no quorum is
//!   delayed.
//! - The two agents read two placement maps of one directory version. The owner's puts every host in one partition;
//!   the standby's gives each prober a partition of its own.
//! - No case shows the order in which a deployed host starts its processes, a real loop over the owner's lock, or
//!   the program that writes the host-local record.

use super::*;
use crate::failover::detect::host::Revalidated;
use crate::failover::detect::tests::DECLARED;
use crate::failover::report::alarm_tests::{catalog, report_rows_over};
use crate::failover::report::{
    BuildIdentity, HeldShape, HostReport, Members, RecoveryCheck, VolumeEntry,
};
use crate::failover::restart::Local;
use crate::host::agent::tests::receipt_of;
use crate::host::agent_composed_tests::{Standby, TURN_US, agent_turning_each, beats_to, resync};
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};
use crate::storage::warm_sim::on_case_threads;

/// One detector window of the standby's agent ([`agent_turning_each`]), so that agent closes each window observed.
const STEP_US: u64 = TURN_US;

/// One report of the watched agent: the bytes it sealed at `at_us`, and the report the production reader decodes.
struct Sealed {
    at_us: u64,
    bytes: Vec<u8>,
    report: HostReport,
}

impl Sealed {
    fn own(&self) -> Option<&VolumeEntry> {
        let mut entries = self.report.entries.iter();
        entries.find(|entry| entry.shard == shard())
    }
}

struct Watcher {
    agent: Agent,
    placement: [(Host, Partition); 4],
    store: Shared,
    records: [ShardRecord; 1],
    now: u64,
    reports: Vec<Sealed>,
    /// Each status offered to the owner's agent, by the time of the turn, taken or not. Two offers to one slot of the
    /// run's status cell ahead of one take are one here, the later.
    offered: Vec<(u64, Phase)>,
    /// Each receipt of a status that the owner's agent took into its row of the volume, by the time of its turn, read
    /// from the agent behind each turn: a status that the agent puts aside is none.
    took: Vec<(u64, Phase)>,
    unhealthy_at: Option<u64>,
    /// C, the named standby, whose agent turns behind each turn of the owner's where a case gives one.
    standby: Option<Standby>,
    /// The first nomination that C's agent sent, by the time of its turn.
    nominated: Option<(u64, Revalidated)>,
}

impl Watcher {
    /// Watches `world`'s owner by an agent that seals each `period_us` and reports the build
    /// [`NEW`](crate::failover::rollout::tests::NEW), the target of a restart that a rollout fixture admits.
    fn over(world: &World, period_us: u64) -> Self {
        let own = shard_now(&world.store).owner;
        let (writer, build, instance) = reporting(own, period_us);
        let build = BuildIdentity {
            digest: Some(crate::failover::rollout::tests::NEW),
            ..build
        };
        let agent = Agent::new(
            (&HostGate::qualified(), &Source::INITIAL),
            (own, boot_of(own), 1_000),
            watch_bounds(),
            keys(own),
            (writer, build, instance),
        )
        .unwrap();
        Self {
            agent,
            placement: [own, c_host(), host(21), host(22)].map(|host| (host, Partition(1))),
            store: world.store.clone(),
            records: [shard_now(&world.store)],
            now: 0,
            reports: Vec::new(),
            offered: Vec::new(),
            took: Vec::new(),
            unhealthy_at: None,
            standby: None,
            nominated: None,
        }
    }

    fn turn(&mut self, statuses: &[Status]) {
        let offered = statuses.iter().map(|status| (self.now, status.phase));
        self.offered.extend(offered);
        let records = self.records;
        let synced = Synced {
            records: &records,
            directory: &directory(1, &self.placement),
        };
        let inputs = Turn {
            statuses,
            sync: Some(synced),
            clock: clock(self.now),
            ..Turn::NONE
        };
        let out = self.agent.turn(self.now, inputs);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        assert!(out.seal_refused.is_none(), "{:?}", out.seal_refused);
        let receipt = receipt_of(&self.agent, records[0].active);
        if receipt != self.took.last().copied() {
            self.took.extend(receipt);
        }
        if !self.agent.healthy(self.now) {
            self.unhealthy_at.get_or_insert(self.now);
        }
        if let Some(standby) = &mut self.standby {
            (standby.inbound.borrow_mut()).extend(beats_to(&out, c_host()));
            standby.turn(self.now);
            if let Some(witness) = standby.link.inbox.nomination() {
                self.nominated.get_or_insert((self.now, witness));
            }
        }
        if let Some(bytes) = out.report {
            let report = Reader::default().accept(&bytes, reader_key).unwrap();
            self.reports.push(Sealed {
                at_us: self.now,
                bytes,
                report,
            });
        }
    }

    fn pass(&mut self, span_us: u64) {
        let end = self.now + span_us;
        while self.now + STEP_US <= end {
            self.now += STEP_US;
            self.turn(&[]);
        }
        self.now = end;
    }

    /// Gives both agents the shard record that the store holds. An agent that refuses it fails the case, and so does a
    /// message that C's agent sends at this turn of its own, which no link takes.
    fn resync(&mut self) {
        self.records = [shard_now(&self.store)];
        self.turn(&[]);
        if let Some(standby) = &mut self.standby {
            let sent = resync(&mut standby.agent, &self.store, self.now).messages;
            assert!(sent.is_empty(), "C's agent sends at a sync: {sent:?}");
        }
    }
}

fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 0,
        start_us: 0,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).unwrap()
}

/// Each report row that fires over `reports`, read as the agent sealed them, with its count of firings.
fn fired(reports: &[Sealed]) -> Vec<(String, usize)> {
    report_rows_over(reports.iter().map(|sealed| (sealed.at_us, &sealed.report)))
}

#[derive(Clone)]
struct Fault {
    name: &'static str,
    arm: fn(&World),
    refused: Option<SpdkAttachError>,
    check: RecoveryCheck,
    shape: HeldShape,
    page: &'static str,
}

fn no_fault(_: &World) {}

fn first_report_fails(world: &World) {
    world.registry.borrow_mut().budget = Some(0);
}

fn bump_reply_is_lost(world: &World) {
    for _ in 0..5 {
        world.store.schedule(Arm::Pass);
    }
    world.store.schedule(Arm::Timeout { commit: false });
}

fn bump_is_unsent(world: &World) {
    for _ in 0..5 {
        world.store.schedule(Arm::Pass);
    }
    world.store.schedule(Arm::Unsent);
}

fn lineage_preempt_fails(world: &World) {
    world.registry.borrow_mut().budget = Some(1);
}

fn faults() -> Vec<Fault> {
    use RecoveryCheck as C;
    use SpdkAttachError as Attach;
    let device = |name, arm, refused, check| Fault {
        name,
        arm,
        refused,
        check,
        shape: HeldShape::Refusal,
        page: "hold-device",
    };
    vec![
        device("first-report", first_report_fails, None, C::FirstReport),
        device("ready", no_fault, Some(Attach::Connect), C::Ready),
        device("driver", no_fault, Some(Attach::KernelBinding), C::Driver),
        Fault {
            name: "bump-unknown",
            arm: bump_reply_is_lost,
            refused: None,
            check: C::Bump,
            shape: HeldShape::BumpUnknown,
            page: "unknown-recovery-write",
        },
        Fault {
            name: "bump-unsent",
            arm: bump_is_unsent,
            refused: None,
            check: C::Bump,
            shape: HeldShape::BumpUnsent,
            page: "hold-store",
        },
    ]
}

/// The calls of one view period of a park, each one status period. A park ends behind its second period, at 90 s.
const PERIOD_CALLS: u32 = 45;

/// What a run left.
struct End {
    open: Opening,
    /// How the run's park ended, where it parked.
    left: Option<Exit>,
    /// The run's [`Ran::events`].
    events: Vec<&'static str>,
    /// The watcher's time as the run returned.
    at_us: u64,
}

struct Sequence {
    watcher: Rc<RefCell<Watcher>>,
    link: &'static Link,
    policy: Policy,
    label: Option<Label>,
    recovery: RecoveryStatus,
    runs: u32,
    refused: u32,
    sours: bool,
    moves: bool,
    /// What each run reads in place of its host-local record.
    refusal: Option<Local>,
    /// The watcher's time at which a run that serves is stopped. Each serving turn ahead of it is one status period
    /// long and gives both agents the store's record. `None` stops a run at its first one.
    serves_to_us: Option<u64>,
    /// The last run's end.
    end: Option<End>,
}

impl Sequence {
    fn over(world: &World, period_us: u64) -> Self {
        Self {
            watcher: Rc::new(RefCell::new(Watcher::over(world, period_us))),
            link: Box::leak(Box::default()),
            policy: policy(),
            label: None,
            recovery: RecoveryStatus::NO_ATTEMPT,
            runs: 0,
            refused: 0,
            sours: false,
            moves: false,
            refusal: None,
            serves_to_us: None,
            end: None,
        }
    }

    fn run(&mut self, world: &World, fault: Option<&Fault>, run_us: u64) -> Exit {
        match fault {
            Some(fault) => (fault.arm)(world),
            None => world.registry.borrow_mut().budget = None,
        }
        let link = self.link;
        let taking = Rc::clone(&self.watcher);
        let take = move || {
            let published: Vec<Status> = link.status.take().into_iter().collect();
            if !published.is_empty() {
                taking.borrow_mut().turn(&published);
            }
        };
        let (connecting, reading) = (take.clone(), take.clone());
        let parking = Rc::clone(&self.watcher);
        let mut park = move || {
            take();
            parking.borrow_mut().pass(STATUS_US);
        };
        let mut connecting = Some(connecting);
        let (stop, serving) = (AtomicBool::new(false), Rc::clone(&self.watcher));
        let stopping = &stop;
        let serves = self.serves_to_us.map(|until| {
            Box::new(move |_| {
                let mut watcher = serving.borrow_mut();
                watcher.resync();
                watcher.pass(STATUS_US);
                stopping.store(watcher.now >= until, Ordering::Release);
                None
            }) as Box<dyn FnMut(Open) -> Option<Exit>>
        });
        let status_us = serves.as_ref().map_or(STATUS_US, |_| 1);
        let (store, moves) = (world.store.clone(), self.moves);
        let drive = Drive {
            short: Box::new(move || {
                if moves {
                    rewrite(&store, |record| record);
                }
            }),
            run: run(2 + self.runs),
            ended: self.label,
            refused: fault.and_then(|fault| fault.refused.clone()),
            connecting: Box::new(move || {
                if let Some(take) = connecting.take() {
                    take()
                }
            }),
            reading: Box::new(move |_, _, _| reading()),
            recovery: self.recovery,
            records: self.refusal.map(refusing),
            hooked: serves,
            word: Some(&stop),
            serving: Serving {
                status_us: Some(status_us),
                ..linked()
            },
            park: &mut park,
            park_calls: PERIOD_CALLS,
            entered: fault.is_none(),
            clock: match self.sours {
                true => Box::new(SourClock),
                false => Box::new(ZeroClock),
            },
            ..Drive::plain()
        };
        let ran = incarnation(world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert!(ending.unpublished.is_none(), "run {}", self.runs);
        if let Some(fault) = fault {
            let part = ran.status.recovery(0);
            assert_eq!(part.check, Some(fault.check), "run {}", self.runs);
        }
        self.recovery = ran.status;
        self.end = Some(End {
            open: ending.open,
            left: ending.left,
            events: ran.events,
            at_us: self.watcher.borrow().now,
        });
        self.label = Some(Label::from(&ending.exit));
        let last: Vec<Status> = link.status.take().into_iter().collect();
        let mut watcher = self.watcher.borrow_mut();
        watcher.records = [shard_now(&watcher.store)];
        watcher.pass(run_us);
        watcher.turn(&last);
        let served = matches!(ending.exit, Exit::Stopped);
        self.refused = match served {
            true => 0,
            false => self.refused + 1,
        };
        watcher.pass(self.policy.backoff_us(self.refused.max(1)));
        self.runs += 1;
        ending.exit
    }

    fn done(self) -> Watcher {
        let watcher = Rc::try_unwrap(self.watcher).ok();
        watcher.expect("the last hook dropped").into_inner()
    }
}

fn warm() -> World {
    World::warm(false)
}

fn held_by_c() -> World {
    let held = vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)];
    World {
        registry: shared_table(held),
        ..World::warm(false)
    }
}

/// The warm volume behind a full registrant table: C holds the reservation, each other row stands under the key of
/// an attach that ended, and no row is the owner's.
fn full_without_the_own_pair() -> World {
    use crate::failover::identity::Exhid;
    use crate::failover::records::{AttachmentEvent, attachment_key};
    let world = World::warm(false);
    let mut rows = vec![registrant(c_pair(), 1, true)];
    rewrite_volume(&world.store, |volume| {
        for at in 1..8 {
            let seq = volume.next;
            volume.next += 1;
            volume.events.push(AttachmentEvent {
                seq,
                kind: EventKind::Ended,
                host: host(500 + u64::from(at)),
                era: ERA,
                instance: Some(instance_of(host(500 + u64::from(at)))),
            });
            let pair = Pair {
                exhid: Exhid::new([0x70 + at; 16]).unwrap(),
                key: attachment_key(seq).unwrap(),
            };
            rows.push(registrant(pair, 1 + u16::from(at), false));
        }
    });
    World {
        registry: shared_table(rows),
        ..world
    }
}

fn named(world: &World, standby: bool) {
    let standby = standby.then(c_host);
    rewrite(&world.store, |record| ShardRecord { standby, ..record });
}

fn count(fired: &[(String, usize)], row: &str) -> usize {
    let found = fired.iter().find(|(id, _)| id == row);
    found.map_or(0, |(_, count)| *count)
}

const SECOND_US: u64 = 1_000_000;

#[test]
fn a_standing_refusal_fires_its_page_once_at_every_run_time_and_report_period() {
    let lineage = Fault {
        name: "lineage",
        arm: lineage_preempt_fails,
        refused: None,
        check: RecoveryCheck::RecordedHolder,
        shape: HeldShape::Lineage,
        page: "hold-recorded-holder",
    };
    let rows: Vec<_> = (faults()
        .into_iter()
        .map(|fault| (fault, warm as fn() -> World)))
    .chain([(lineage, held_by_c as fn() -> World)])
    .collect();
    on_case_threads(rows.len(), |at| {
        let (fault, world_of) = &rows[at];
        for standby in [true, false] {
            for run_us in [0, SECOND_US, 5 * SECOND_US, 10 * SECOND_US] {
                for period_us in [SECOND_US, 5 * SECOND_US, 10 * SECOND_US] {
                    let tag = format!(
                        "{} standby={standby} run_us={run_us} period_us={period_us}",
                        fault.name
                    );
                    let world = world_of();
                    named(&world, standby);
                    let mut sequence = Sequence::over(&world, period_us);
                    for _ in 0..8 {
                        let exit = sequence.run(&world, Some(fault), run_us);
                        assert!(matches!(exit, Exit::Held { .. }), "{tag}: {exit:?}");
                    }
                    let watcher = sequence.done();
                    let fired = fired(&watcher.reports);
                    let expected = [
                        (fault.page.to_owned(), 1),
                        ("producer-missing".to_owned(), 1),
                    ];
                    assert_eq!(fired, expected, "{tag}");
                    let first = (watcher.reports.iter()).position(|report| report.own().is_some());
                    let first = first.unwrap_or_else(|| panic!("{tag}: no report holds the entry"));
                    assert!(
                        watcher.reports[first].at_us <= run_us + period_us + STEP_US,
                        "{tag}: the first report behind the first held end holds the entry"
                    );
                    let mut attempts = Vec::new();
                    for report in &watcher.reports[first..] {
                        let own: Vec<_> = (report.report.entries.iter())
                            .filter(|entry| entry.shard == shard())
                            .collect();
                        assert_eq!(own.len(), 1, "{tag}: one entry of the shard a report");
                        let entry = own[0];
                        assert_eq!(entry.held_shape(), Some(fault.shape), "{tag}");
                        assert_eq!(entry.recovery.check, Some(fault.check), "{tag}");
                        let missing = Members::Known { used: 1, limit: 1 };
                        let read = report.report.host.producer_missing;
                        assert_eq!(read, missing, "{tag}");
                        attempts.push(entry.recovery.attempts.unwrap());
                    }
                    assert!(attempts.is_sorted(), "{tag}: {attempts:?}");
                    let last = attempts.last().copied();
                    assert_eq!(last, Some(8), "{tag}: the entry counts the reruns");
                    let bump =
                        matches!(fault.shape, HeldShape::BumpUnknown | HeldShape::BumpUnsent);
                    let turns = match bump {
                        true => run_us,
                        false => run_us + BACKOFF_US,
                    };
                    assert_eq!(
                        watcher.unhealthy_at,
                        standby.then_some(turns),
                        "{tag}: the health bit turns where it turns with no entry sealed"
                    );
                }
            }
        }
    });
}

/// A restart that the lineage arm refuses at a full registrant table, ahead of its bump, from the restart to each
/// reader of its reports. Two runs of the incarnation refuse with no Register among the device's commands and no
/// bump, the hand-over gives the agent each run's last status, and the agent seals each: the report behind the
/// first run counts one attempt and the one behind the second counts two. Each such report holds one entry of the
/// shard, at the tenure `(3, 8)` of the record at `E = 4`, and counts the host's one owned role missing.
///
/// Every reader below takes the reports that the agent sealed. The alarm evaluator reads each decoded report, and
/// the page `hold-recorded-holder` fires once, on route `device`. The planner takes the sealed bytes through the
/// loop's own intake, one loop over the whole stream: each tick behind a refusal names the blocker
/// `DeviceFailureHold` and the status class `blocked`. Where the first refusal is the first report after the loop forgets
/// the host, as it does at a change of the host's report key, the loop names the blocker at each tick as well, and the
/// class at each but the first, which reads `silent`: the first report of a host sets the loop's baseline, and a report
/// counts as fresh from the next advance on. The grader reads the last decoded report
/// in the place of the zone fixture's for that host, and a restart that a rollout admitted over the record, to the build
/// that the reports name, grades `RestartRefused`. The reports of the same agent from ahead of the first refusal, which
/// hold no entry of the shard, give no blocker, the class `silent` and an inconclusive grade.
#[test]
fn a_restart_refused_at_a_full_registrant_table_reaches_every_reader_of_its_report() {
    use crate::failover::report::Recovery;
    use crate::failover::report::status::Class;
    use crate::failover::rollout::{ActionKind, Grade, Reason, grade, tests as zone};
    use crate::failover::zone_loop::status::{Blocker, ShardState};
    use crate::failover::zone_loop::tests::deploy::ticked_behind;
    let full = Fault {
        name: "a full table",
        arm: no_fault,
        refused: None,
        check: RecoveryCheck::RecordedHolder,
        shape: HeldShape::Lineage,
        page: "hold-recorded-holder",
    };
    let world = full_without_the_own_pair();
    let read = shard_now(&world.store);
    let mut sequence = Sequence::over(&world, SECOND_US);
    for attempts in [1, 2] {
        let exit = sequence.run(&world, Some(&full), SECOND_US);
        assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
        let watcher = sequence.watcher.borrow();
        let report = &watcher.reports.last().expect("a sealed report").report;
        let [entry] = report.entries[..] else {
            panic!("run {attempts}: one entry: {:?}", report.entries);
        };
        let (generation, epoch) = entry.tenure.expect("the entry's tenure");
        assert_eq!((generation.get(), epoch.get()), (3, 8), "run {attempts}");
        let part = Recovery {
            kind: Some(RecoveryKind::Lineage),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::RecordedHolder),
            next: Some(RecoveryNext::Hold),
            store: None,
            attempts: Some(attempts),
            age_us: None,
        };
        let unaged = Recovery {
            age_us: None,
            ..entry.recovery
        };
        assert_eq!(unaged, part, "run {attempts}");
        let missing = Members::Known { used: 1, limit: 1 };
        assert_eq!(report.host.producer_missing, missing, "run {attempts}");
    }
    assert_eq!(commands(&world.registry), ["report", "report"]);
    assert_eq!(shard_now(&world.store), read, "no bump");

    let reports = sequence.done().reports;
    let pages = [
        ("hold-recorded-holder".to_owned(), 1),
        ("producer-missing".to_owned(), 1),
    ];
    assert_eq!(fired(&reports), pages);
    let catalog = catalog();
    let mut rows = catalog["rows"].as_array().unwrap().iter();
    let row = rows.find(|row| row["id"] == "hold-recorded-holder");
    assert_eq!(row.unwrap()["route"], "device");

    let first = reports.iter().position(|report| report.own().is_some());
    let (ahead, behind) = reports.split_at(first.expect("a report holds the entry"));
    let planned = |reports: &[Sealed]| -> Vec<_> {
        let bytes: Vec<_> = reports.iter().map(|sealed| sealed.bytes.clone()).collect();
        let ticks = ticked_behind(&read, &bytes);
        let rows = ticks.iter().map(|tick| {
            let rows = &tick.survey.status().shards;
            let at = rows.iter().position(|row| row.shard == read.shard).unwrap();
            (rows[at].state, rows[at].blocker, tick.classes[at])
        });
        rows.collect()
    };
    let silent = (ShardState::Protected, None, Class::Silent);
    let blocker = Some(Blocker::DeviceFailureHold);
    let held = (ShardState::Protected, blocker, Class::Blocked);
    let expected = [vec![silent; ahead.len()], vec![held; behind.len()]].concat();
    assert!(!ahead.is_empty(), "premise: a report ahead of the refusal");
    assert_eq!(planned(&reports), expected, "one loop over the stream");
    let mut expected = vec![held; behind.len()];
    expected[0].2 = Class::Silent;
    let fresh = planned(behind);
    assert_eq!(fresh.last(), Some(&held), "a loop that starts at a refusal");
    assert_eq!(
        fresh, expected,
        "the first report after the loop forgets the host is a refusal"
    );

    let (mut around, _, restart) = super::drop_record::restart_admitted(read);
    let ActionKind::Restart { digest, .. } = restart.kind else {
        panic!("a restart: {restart:?}");
    };
    let on_target = |sealed: &Sealed| sealed.report.host.build.digest == Some(digest);
    assert!(reports.iter().all(on_target), "the admitted build reports");
    around.later(20);
    let mut graded = |sealed: &Sealed| {
        let mut observation = around.observation();
        let mut hosts = observation.hosts.iter_mut();
        let own = hosts.find(|fact| fact.host == read.owner);
        own.expect("the owner's host").report = Some(&sealed.report);
        grade(&restart, &observation, &zone::bounds())
    };
    assert_eq!(
        graded(behind.last().unwrap()),
        Grade::Unhealthy(Reason::RestartRefused)
    );
    assert_eq!(graded(ahead.last().unwrap()), Grade::Inconclusive);
}

#[test]
fn a_refused_run_longer_than_the_restart_grace_fires_its_page_once_more_at_its_end() {
    use crate::host::agent::RESTART_GRACE_US;
    let period_us = SECOND_US;
    let rows = faults();
    on_case_threads(rows.len(), |at| {
        let fault = &rows[at];
        for standby in [true, false] {
            for (run_us, pages) in [
                (RESTART_GRACE_US - period_us, 1),
                (RESTART_GRACE_US + period_us, 4),
            ] {
                let tag = format!("{} standby={standby} run_us={run_us}", fault.name);
                let world = warm();
                named(&world, standby);
                let mut sequence = Sequence::over(&world, period_us);
                for _ in 0..4 {
                    let exit = sequence.run(&world, Some(fault), run_us);
                    assert!(matches!(exit, Exit::Held { .. }), "{tag}: {exit:?}");
                }
                let fired = fired(&sequence.done().reports);
                assert_eq!(count(&fired, fault.page), pages, "{tag}: {fired:?}");
            }
        }
    });
}

#[test]
fn a_recovery_ends_the_alarm_and_a_new_fault_behind_it_fires_again() {
    for fault in faults() {
        for standby in [true, false] {
            let tag = format!("{} standby={standby}", fault.name);
            let world = warm();
            named(&world, standby);
            let mut sequence = Sequence::over(&world, SECOND_US);
            for _ in 0..3 {
                let exit = sequence.run(&world, Some(&fault), 2 * SECOND_US);
                assert!(matches!(exit, Exit::Held { .. }), "{tag}: {exit:?}");
            }
            let held = sequence.watcher.borrow().reports.len();
            let exit = sequence.run(&world, None, 2 * SECOND_US);
            assert_eq!(
                exit,
                Exit::Stopped,
                "{tag}: the healthy run serves and stops"
            );
            let served = sequence.watcher.borrow().reports.len();
            for _ in 0..3 {
                let exit = sequence.run(&world, Some(&fault), 2 * SECOND_US);
                assert!(matches!(exit, Exit::Held { .. }), "{tag}: {exit:?}");
            }
            let watcher = sequence.done();
            let shapes = |reports: &[Sealed]| -> Vec<Option<HeldShape>> {
                let own = reports.iter().filter_map(Sealed::own);
                own.map(VolumeEntry::held_shape).collect()
            };
            let live = shapes(&watcher.reports[held..served]);
            assert!(
                live.contains(&None),
                "{tag}: a report of the healthy run holds a live entry: {live:?}"
            );
            let again = shapes(&watcher.reports[served..]);
            assert!(again.contains(&Some(fault.shape)), "{tag}: {again:?}");
            assert_eq!(count(&fired(&watcher.reports), fault.page), 2, "{tag}");
        }
    }
}

#[test]
fn a_takeover_ends_the_entry_and_the_alarm_fires_once() {
    for fault in faults() {
        let tag = fault.name;
        let world = warm();
        named(&world, true);
        let mut sequence = Sequence::over(&world, SECOND_US);
        for _ in 0..3 {
            let exit = sequence.run(&world, Some(&fault), 2 * SECOND_US);
            assert!(matches!(exit, Exit::Held { .. }), "{tag}: {exit:?}");
        }
        rewrite(&world.store, |record| ShardRecord {
            owner: c_host(),
            standby: None,
            attempts: record.attempts + 1,
            ..record
        });
        let mut watcher = sequence.done();
        let held = watcher.reports.len();
        watcher.records = [shard_now(&watcher.store)];
        watcher.pass(5 * SECOND_US);
        let behind = &watcher.reports[held..];
        assert!(behind.len() >= 4, "{tag}: {}", behind.len());
        assert!(
            behind.iter().all(|report| report.own().is_none()),
            "{tag}: no report behind the takeover's record holds the entry"
        );
        assert_eq!(count(&fired(&watcher.reports), fault.page), 1, "{tag}");
    }
}

#[test]
fn a_held_end_that_an_unwinding_drop_rewrites_hands_over_no_status() {
    let fault = &faults()[0];
    let world = warm();
    named(&world, true);
    let mut sequence = Sequence::over(&world, SECOND_US);
    sequence.sours = true;
    for _ in 0..3 {
        let exit = sequence.run(&world, Some(fault), 2 * SECOND_US);
        assert_eq!(exit, Exit::Rerun(Rerun::Unwound));
    }
    let watcher = sequence.done();
    assert!(watcher.reports.len() >= 9, "{}", watcher.reports.len());
    let short = |entry: &VolumeEntry| {
        let bare = VolumeEntry::unobserved(entry.volume, entry.shard);
        let labelled = VolumeEntry {
            phase: entry.phase,
            ended: Some(Label::Rerun),
            ..bare
        };
        *entry == labelled
    };
    let owns = |report: &Sealed| report.own().is_none_or(short);
    assert!(
        watcher.reports.iter().all(owns),
        "a report holds no entry or the short entry of a rerun start"
    );
    assert_eq!(count(&fired(&watcher.reports), fault.page), 0);
}

fn lists_an_unrecorded_registrant() -> World {
    let unrecorded = vec![registrant(own(), 1, true), registrant(foreign(), 2, false)];
    World {
        registry: shared_table(unrecorded),
        ..World::warm(false)
    }
}

#[test]
fn a_restart_parked_on_a_flip_request_seals_no_entry_and_reads_silent_past_the_grace() {
    for standby in [true, false] {
        let world = lists_an_unrecorded_registrant();
        named(&world, standby);
        let link: &'static Link = Box::leak(Box::default());
        let watcher = Rc::new(RefCell::new(Watcher::over(&world, STATUS_US)));
        let turning = Rc::clone(&watcher);
        let mut turn = move || {
            let mut watcher = turning.borrow_mut();
            watcher.now += STATUS_US;
            let statuses: Vec<Status> = link.status.take().into_iter().collect();
            watcher.turn(&statuses);
        };
        let periods = (RESTART_GRACE_US / STATUS_US) as u32 + 30;
        let drive = Drive {
            park: &mut turn,
            park_calls: periods / 2,
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
        assert_eq!(
            ran.status.recovery(0).check,
            Some(RecoveryCheck::NotHolding)
        );
        let watcher = watcher.borrow();
        assert!(watcher.reports.len() as u64 >= RESTART_GRACE_US / STATUS_US);
        assert!(watcher.reports.iter().all(|report| report.own().is_none()));
        let rows = fired(&watcher.reports);
        assert_eq!(rows, [("producer-missing".to_owned(), 1)], "{standby}");
        let silent = watcher.unhealthy_at.filter(|_| standby);
        assert_eq!(
            watcher.unhealthy_at.is_some(),
            standby,
            "the park's silence turns the bit with a standby named alone"
        );
        assert!(silent.is_none_or(|at| at > RESTART_GRACE_US), "{silent:?}");
    }
}

#[test]
fn a_bring_up_held_on_a_refused_warm_load_fires_load_refused_once_through_the_latch() {
    for standby in [true, false] {
        let world = World::warm(true);
        named(&world, standby);
        let mut sequence = Sequence::over(&world, SECOND_US);
        sequence.moves = true;
        for at in 0..4 {
            let exit = sequence.run(&world, None, 2 * SECOND_US);
            assert!(matches!(exit, Exit::Held { .. }), "run {at}: {exit:?}");
        }
        let watcher = sequence.done();
        let first = (watcher.reports.iter()).position(|report| report.own().is_some());
        let first = first.expect("a report holds the entry");
        let shapes: Vec<_> = (watcher.reports[first..].iter())
            .map(|report| report.own().and_then(VolumeEntry::held_shape))
            .collect();
        assert!(shapes.len() >= 8, "{shapes:?}");
        assert!(
            shapes.iter().all(|shape| *shape == Some(HeldShape::Load)),
            "{shapes:?}"
        );
        let expected = [
            ("load-refused".to_owned(), 1),
            ("producer-missing".to_owned(), 1),
        ];
        assert_eq!(fired(&watcher.reports), expected, "{standby}");
    }
}

/// The host-local record of the warm volume's owner, whose read at the restart's second step returns `refusal`.
fn refusing(refusal: Local) -> fresh_tests::Records {
    let record = crate::failover::assignment_tests::record();
    fresh_tests::refusing(&fresh_tests::Log::default(), record, refusal)
}

/// The warm volume and the runs of its owner, whose reads of its host-local record return `refusal` where one is
/// given, beside the agent of C, the named standby.
fn beside_its_standby(refusal: Option<Local>) -> (World, Sequence) {
    let world = warm();
    let record = shard_now(&world.store);
    assert_eq!(record.standby, Some(c_host()), "premise: the warm world");
    let mut sequence = Sequence::over(&world, SECOND_US);
    sequence.refusal = refusal;
    let mut standby = Standby::new(&world.store);
    standby.agent = agent_turning_each(c_host(), &world.store);
    standby.reading = DECLARED;
    sequence.watcher.borrow_mut().standby = Some(standby);
    (world, sequence)
}

fn assert_untouched(world: &World) {
    assert_eq!(
        (shard_now(&world.store).attempts, commands(&world.registry)),
        (4, vec![]),
        "no bump and no reservation command"
    );
}

/// C's agent sent its first nomination at `at_us`, for this shard's tenure `read`, and it had not expired then.
fn assert_nominated(watcher: &Watcher, at_us: u64, read: Target) {
    let (at, witness) = watcher.nominated.expect("C's agent nominates C");
    assert_eq!((at, witness.shard, witness.target), (at_us, shard(), read));
    assert!(witness.until_us > at, "{witness:?} sent at {at}");
}

/// A restart that reads its host-local record unreadable ends `Rerun(Records)`: it neither parks, bumps the shard
/// record nor issues a reservation command, so its caller can start it again. The case starts it eleven times on the
/// schedule of the product's backoff. No start serves, so the host reads healthy until the first start that comes
/// more than one restart grace behind the first. That is the eleventh, at 63 s; the tenth comes at 55 s.
/// `under_the_supervisor_s_backoff_the_bit_turns_at_the_first_start_more_than_one_grace_behind_the_first` drives the
/// supervisor's core over the same schedule.
///
/// C's agent nominates C at 63.5 s. The first heartbeat that reports the host unhealthy is of the step behind that
/// start, at 63.1 s. The windows that close at 63.2, 63.3 and 63.4 s hold such heartbeats alone, which makes the
/// failure declared at the last. The answers to that window's probe arrive in the next step, from two partitions.
#[test]
fn a_restart_whose_local_record_is_unreadable_reruns_and_its_standby_is_nominated_past_the_grace() {
    let (world, mut sequence) = beside_its_standby(Some(Local::Unreadable));
    let read = Target::of(&shard_now(&world.store));
    let mut starts = Vec::new();
    for at in 0..11 {
        starts.push(sequence.watcher.borrow().now);
        let exit = sequence.run(&world, None, 0);
        let end = sequence.end.take().expect("the run's end");
        assert_eq!(
            (exit, end.left),
            (Exit::Rerun(Rerun::Records), None),
            "start {at} reruns with no park"
        );
    }
    assert_untouched(&world);
    let watcher = sequence.done();
    let expected = [0, 1, 3, 7, 15, 23, 31, 39, 47, 55, 63].map(|at| at * SECOND_US);
    assert_eq!(starts, expected, "the backoffs of 1, 2, 4 and then 8 s");
    assert_eq!(watcher.unhealthy_at, Some(63_000_000));
    assert_nominated(&watcher, 63_500_000, read);
}

/// One restart refused by `refusal` that ends with `exit` at the tenure it read, and parks to its stop at 90 s. It
/// bumps nothing, issues no reservation command, and publishes nothing behind the `Starting` status that the agent
/// takes at 0. The host therefore reads unhealthy at the first step past the restart grace, 60.1 s. The heartbeat of
/// that step reports it, the windows that close at 60.2, 60.3 and 60.4 s make the failure declared, and C's agent
/// nominates C in the step that brings the probers' answers, 60.5 s.
fn parks_silent(refusal: Local, exit: impl Fn(Target) -> Exit) {
    let (world, mut sequence) = beside_its_standby(Some(refusal));
    let read = Target::of(&shard_now(&world.store));
    let ended = sequence.run(&world, None, 0);
    let end = sequence.end.take().expect("the run's end");
    assert_eq!((ended, end.left), (exit(read), Some(Exit::Stopped)));
    assert_untouched(&world);
    let watcher = sequence.done();
    let starting = [(0, Phase::Starting)];
    assert_eq!(
        (&watcher.offered[..], &watcher.took[..], end.at_us),
        (&starting[..], &starting[..], 90_000_000),
        "one status at 0, none behind it, and a park to its stop"
    );
    assert_eq!(watcher.unhealthy_at, Some(60_100_000));
    assert_nominated(&watcher, 60_500_000, read);
}

/// The cases' control that the scene can nominate a standby: an absent record parks the restart as refused.
#[test]
fn a_restart_whose_local_record_is_absent_parks_silent_and_its_standby_is_nominated() {
    let check = restart::Check::Local(Local::Absent);
    let exit = |_| Exit::Refused(Refusal::Restart(check.clone()));
    parks_silent(Local::Absent, exit);
}

/// A retained refusal parks the restart on its request to retire, for which the park publishes no status. The named
/// standby is nominated for the volume whose owner asked to retire.
#[test]
fn a_restart_whose_local_record_is_retained_parks_silent_and_its_standby_is_nominated() {
    parks_silent(Local::Retained, Exit::Retire);
}

/// The restart beside its standby with no refusal, which is stopped at its first serving turn that can report, or, where
/// `serves_to_us` is given, at the first status period that reaches that time. It bumps to attempt 5, opens warm at epoch
/// 10 and turns its serving loop between the report of its open and its stop. Returns the world and the watcher, whose
/// time stands at the end of the backoff behind the stop.
fn serves_beside_its_standby(serves_to_us: Option<u64>) -> (World, Watcher) {
    let (world, mut sequence) = beside_its_standby(None);
    sequence.serves_to_us = serves_to_us;
    let exit = sequence.run(&world, None, 0);
    let mut end = sequence.end.take().expect("the run's end");
    let Opening::Warm(_, epoch) = end.open else {
        panic!("the open ended {:?}", end.open);
    };
    assert_eq!((exit, end.left, epoch.get()), (Exit::Stopped, None, 10));
    end.events.dedup();
    assert_eq!(end.events, ["told", "turn", "stop", "lane"]);
    assert_eq!(shard_now(&world.store).attempts, 5);
    assert_eq!(
        commands(&world.registry)[..3],
        ["report", "preempt", "report"]
    );
    (world, sequence.done())
}

/// The cases' control that the record and the two agents serve: with no refusal the same restart bumps to attempt 5,
/// opens warm at epoch 10 and turns its serving loop between the report of its open and its stop. The fixture would answer
/// the probes of C's agent with a failure in both of its runs:
///
/// - Stopped at its first serving turn that can report, with C's agent still on the record of attempt 4. In the second
///   behind the stop the host reads healthy, and C's agent nominates nobody.
/// - Served to the first status period that reaches 65 s, while both agents sync the bumped record, and its host's agent
///   takes a serving status past the restart grace: the host reads healthy, and C's agent nominates nobody. Behind its
///   stop the owner is silent, and C's agent nominates C for the tenure of attempt 5, so it took that target at a sync.
#[test]
fn a_restart_whose_local_record_reads_serves_and_its_standby_is_not_nominated() {
    let (_, stopped) = serves_beside_its_standby(None);
    assert_eq!((stopped.unhealthy_at, stopped.nominated), (None, None));

    let (world, mut watcher) = serves_beside_its_standby(Some(65 * SECOND_US));
    let served = |(_, phase): &&(u64, Phase)| *phase == Phase::Serving;
    let last = watcher.took.iter().rfind(served);
    assert!(
        last.is_some_and(|(at, _)| *at > RESTART_GRACE_US),
        "premise: the owner's agent takes a serving status past the grace: {last:?}"
    );
    assert_eq!(
        watcher.offered.iter().rfind(served),
        last,
        "premise: the receipt is of the last serving status offered"
    );
    assert_eq!((watcher.unhealthy_at, watcher.nominated), (None, None));
    watcher.pass(2 * RESTART_GRACE_US);
    let (_, witness) = watcher
        .nominated
        .expect("C's agent nominates C behind the stop");
    let record = shard_now(&world.store);
    let bumped = Target {
        generation: record.generation,
        owner: record.owner,
        attempts: 5,
    };
    assert_eq!((witness.shard, witness.target), (shard(), bumped));
}
