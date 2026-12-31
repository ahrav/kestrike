use super::*;
use crate::failover::report::alarm_tests::{Deltas, catalog, controls, evaluate};
use crate::failover::report::{HeldShape, HostState, Members, RecoveryCheck, VolumeEntry};
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};
use crate::storage::warm_sim::on_case_threads;

const STEP_US: u64 = 250_000;

struct Sealed {
    at_us: u64,
    host: HostState,
    entries: Vec<VolumeEntry>,
}

impl Sealed {
    fn own(&self) -> Option<&VolumeEntry> {
        self.entries.iter().find(|entry| entry.shard == shard())
    }
}

struct Watcher {
    agent: Agent,
    placement: [(Host, Partition); 4],
    store: Shared,
    records: [ShardRecord; 1],
    now: u64,
    reports: Vec<Sealed>,
    unhealthy_at: Option<u64>,
}

impl Watcher {
    fn over(world: &World, period_us: u64) -> Self {
        let own = shard_now(&world.store).owner;
        let agent = Agent::new(
            (&HostGate::qualified(), &Source::INITIAL),
            (own, boot_of(own), 1_000),
            watch_bounds(),
            keys(own),
            reporting(own, period_us),
        )
        .unwrap();
        Self {
            agent,
            placement: [own, c_host(), host(21), host(22)].map(|host| (host, Partition(1))),
            store: world.store.clone(),
            records: [shard_now(&world.store)],
            now: 0,
            reports: Vec::new(),
            unhealthy_at: None,
        }
    }

    fn turn(&mut self, statuses: &[Status]) {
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
        if !self.agent.healthy(self.now) {
            self.unhealthy_at.get_or_insert(self.now);
        }
        if let Some(report) = out.report {
            let report = Reader::default().accept(&report, reader_key).unwrap();
            self.reports.push(Sealed {
                at_us: self.now,
                host: report.host,
                entries: report.entries.clone(),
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

fn fired(reports: &[Sealed]) -> Vec<(String, usize)> {
    let steps: Vec<controls::Step> = (reports.iter())
        .map(|report| controls::Step::Report {
            host: 1,
            state: Box::new(report.host),
            entries: report.entries.clone(),
        })
        .collect();
    let (inputs, refused) = controls::sealed(&steps);
    assert_eq!(refused, []);
    let catalog = catalog();
    (catalog["rows"].as_array().unwrap().iter())
        .filter(|row| row["source"] == "report")
        .filter_map(|row| {
            let count = evaluate(row, &inputs, Deltas::ResetAware).len();
            (count > 0).then(|| (row["id"].as_str().unwrap().to_owned(), count))
        })
        .collect()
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
        let mut connecting = Some(connecting);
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
                        let own: Vec<_> = (report.entries.iter())
                            .filter(|entry| entry.shard == shard())
                            .collect();
                        assert_eq!(own.len(), 1, "{tag}: one entry of the shard a report");
                        let entry = own[0];
                        assert_eq!(entry.held_shape(), Some(fault.shape), "{tag}");
                        assert_eq!(entry.recovery.check, Some(fault.check), "{tag}");
                        let missing = Members::Known { used: 1, limit: 1 };
                        assert_eq!(report.host.producer_missing, missing, "{tag}");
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
        rewrite(&world.store, |record| ShardRecord {
            attempts: 1,
            ..record
        });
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
