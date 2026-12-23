use super::*;
use crate::failover::report::alarm_tests::{Deltas, catalog, controls, evaluate};
use crate::failover::report::{HostState, RecoveryCheck, VolumeEntry};
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};

const STEP_US: u64 = 250_000;

struct Sealed {
    at_us: u64,
    host: HostState,
    entries: Vec<VolumeEntry>,
    healthy: bool,
}

struct Watcher {
    agent: Agent,
    placement: [(Host, Partition); 4],
    store: Shared,
    records: [ShardRecord; 1],
    now: u64,
    reports: Vec<Sealed>,
    took: Vec<(u64, Phase, Option<Label>, bool)>,
}

impl Watcher {
    fn turn(&mut self, statuses: &[Status]) {
        let records = self.records;
        let synced = Synced {
            records: &records,
            placement: &self.placement,
        };
        let inputs = Turn {
            statuses,
            sync: Some(synced),
            clock: clock(self.now),
            ..Turn::NONE
        };
        let out = self.agent.turn(self.now, inputs);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        for status in statuses {
            let entry = status.entry.is_some();
            self.took
                .push((self.now, status.phase, status.ended, entry));
        }
        if let Some(report) = out.report {
            let report = Reader::default().accept(&report, reader_key).unwrap();
            self.reports.push(Sealed {
                at_us: self.now,
                host: report.host,
                entries: report.entries.clone(),
                healthy: self.agent.healthy(self.now),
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

struct Sequence {
    name: &'static str,
    standby: bool,
    runs: u32,
    sequence_us: u64,
    period_us: u64,
    arm: fn(&World),
    refused: Option<SpdkAttachError>,
    check: RecoveryCheck,
    code: &'static str,
}

fn refused_in_sequence(sequence: &Sequence) -> (Watcher, Vec<Exit>) {
    let world = World::warm(false);
    let standby = sequence.standby.then(c_host);
    rewrite(&world.store, |record| ShardRecord { standby, ..record });
    let link: &'static Link = Box::leak(Box::default());
    let own = shard_now(&world.store).owner;
    let peers = [c_host(), host(21), host(22)];
    let agent = Agent::new(
        &HostGate::qualified(),
        (own, boot_of(own), 1_000),
        watch_bounds(),
        keys(own, &peers),
        reporting(own, sequence.period_us),
    )
    .unwrap();
    let placement = [own, c_host(), host(21), host(22)].map(|host| (host, Partition(1)));
    let watcher = Rc::new(RefCell::new(Watcher {
        agent,
        placement,
        store: world.store.clone(),
        records: [shard_now(&world.store)],
        now: 0,
        reports: Vec::new(),
        took: Vec::new(),
    }));
    let policy = policy();
    let (mut label, mut exits) = (None, Vec::new());
    for at in 0..sequence.runs {
        (sequence.arm)(&world);
        let taking = Rc::clone(&watcher);
        let drive = Drive {
            run: run(2 + at),
            ended: label,
            refused: sequence.refused.clone(),
            connecting: Box::new(move || {
                let starting: Vec<Status> = link.status.take().into_iter().collect();
                taking.borrow_mut().turn(&starting);
            }),
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(first_word(&ending.open), sequence.code, "run {at}");
        assert_eq!(
            ran.status.recovery(0).check,
            Some(sequence.check),
            "run {at}"
        );
        assert!(ending.unpublished.is_none(), "run {at}");
        label = Some(Label::from(&ending.exit));
        exits.push(ending.exit.clone());
        let last: Vec<Status> = link.status.take().into_iter().collect();
        let mut watcher = watcher.borrow_mut();
        watcher.records = [shard_now(&watcher.store)];
        watcher.pass(sequence.sequence_us);
        watcher.turn(&last);
        watcher.pass(policy.backoff_us(at + 1));
    }
    let watcher = Rc::try_unwrap(watcher).ok().expect("the last hook dropped");
    (watcher.into_inner(), exits)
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

fn part(entry: &VolumeEntry) -> String {
    let recovery = entry.recovery;
    format!(
        "{:?}/{:?}/{:?}/{:?}/{:?}",
        entry.phase, recovery.kind, recovery.check, recovery.next, recovery.store
    )
}

#[test]
fn a_restart_refused_run_after_run_seals_what_its_page_reads_only_behind_an_unknown_bump() {
    use RecoveryCheck as C;
    use SpdkAttachError as Attach;
    type Row = (
        &'static str,
        &'static str,
        RecoveryCheck,
        fn(&World),
        Option<SpdkAttachError>,
    );
    let sequences: [Row; 4] = [
        (
            "first-report",
            "restart::Check::FirstReport",
            C::FirstReport,
            first_report_fails,
            None,
        ),
        (
            "ready",
            "SpdkAttachError::Connect",
            C::Ready,
            no_fault,
            Some(Attach::Connect),
        ),
        (
            "driver",
            "restart::Check::Driver",
            C::Driver,
            no_fault,
            Some(Attach::KernelBinding),
        ),
        (
            "bump-unknown",
            "restart::Check::Bump",
            C::Bump,
            bump_reply_is_lost,
            None,
        ),
    ];
    let mut summaries = Vec::new();
    for (name, code, check, arm, refused) in sequences {
        for standby in [true, false] {
            for sequence_us in [0, 1_000_000, 2_000_000, 5_000_000] {
                for period_us in [1_000_000, 5_000_000, 10_000_000] {
                    let sequence = Sequence {
                        name,
                        standby,
                        runs: 8,
                        sequence_us,
                        period_us,
                        arm,
                        refused: refused.clone(),
                        check,
                        code,
                    };
                    let (watcher, exits) = refused_in_sequence(&sequence);
                    let tag = format!(
                        "SEQ\t{name}\tstandby={standby}\tsequence_us={sequence_us}\tperiod_us={period_us}"
                    );
                    for exit in &exits {
                        assert!(matches!(exit, Exit::Held { .. }), "{tag}: {exit:?}");
                    }
                    let detail = period_us == 1_000_000 && sequence_us == 2_000_000;
                    for (at_us, phase, ended, entry) in &watcher.took {
                        if detail {
                            println!("{tag}\ttook\t{at_us}\t{phase:?}\t{ended:?}\tentry={entry}");
                        }
                    }
                    let (mut with_entry, mut unhealthy) = (0, 0);
                    for report in &watcher.reports {
                        let own: Vec<String> = (report.entries.iter())
                            .filter(|entry| entry.shard == shard())
                            .map(part)
                            .collect();
                        with_entry += usize::from(!own.is_empty());
                        unhealthy += usize::from(!report.healthy);
                        if detail {
                            println!(
                                "{tag}\treport\t{}\t{}\tmissing={:?}\thealthy={}",
                                report.at_us,
                                own.first().map_or("-", String::as_str),
                                report.host.producer_missing,
                                report.healthy,
                            );
                        }
                    }
                    let fired = fired(&watcher.reports);
                    let reports = watcher.reports.len();
                    let span_us = watcher.now;
                    let turned = (watcher.reports.iter()).position(|report| !report.healthy);
                    let turned_us = turned.map(|at| watcher.reports[at].at_us);
                    let carried: String = (watcher.reports.iter())
                        .map(|report| {
                            let own = report.entries.iter().any(|entry| entry.shard == shard());
                            if own { 'E' } else { '-' }
                        })
                        .collect();
                    println!(
                        "{tag}\tsummary\tspan_us={span_us}\treports={reports}\twith_entry={with_entry}\tunhealthy={unhealthy}\tfired={fired:?}\tfirst_unhealthy={:?}\tfirst_unhealthy_us={turned_us:?}\tcarried={carried}",
                        turned.map(|at| at + 1)
                    );
                    let count = |row: &str| {
                        (fired.iter())
                            .find(|(id, _)| id == row)
                            .map_or(0, |(_, count)| *count)
                    };
                    let pages = [
                        count("hold-device"),
                        count("unknown-recovery-write"),
                        count("producer-missing"),
                    ];
                    summaries.push((name, standby, sequence_us, period_us, with_entry, pages));
                }
            }
        }
    }
    for (name, _, sequence_us, period_us, with_entry, pages) in &summaries {
        let seconds = (sequence_us / 1_000_000, period_us / 1_000_000);
        if *name != "bump-unknown" {
            assert_eq!((*with_entry, pages[0], pages[1]), (0, 0, 0));
            continue;
        }
        let fires = match seconds {
            (0, _) | (2, 10) => 1,
            (1, 1) => 8,
            (1, _) => 2,
            (5, 10) => 2,
            (_, 5) => 6,
            _ => 8,
        };
        assert_eq!((pages[0], pages[1]), (0, fires), "{name} {seconds:?}");
    }
}

fn lists_an_unrecorded_registrant(world: &mut World) {
    let unrecorded = vec![registrant(own(), 1, true), registrant(foreign(), 2, false)];
    world.registry = shared_table(unrecorded);
}

fn parked(arm: fn(&mut World), standby: bool) -> (Watcher, Exit, String) {
    let mut world = World::warm(false);
    arm(&mut world);
    let standby = standby.then(c_host);
    rewrite(&world.store, |record| ShardRecord { standby, ..record });
    let link: &'static Link = Box::leak(Box::default());
    let own = shard_now(&world.store).owner;
    let peers = [c_host(), host(21), host(22)];
    let agent = Agent::new(
        &HostGate::qualified(),
        (own, boot_of(own), 1_000),
        watch_bounds(),
        keys(own, &peers),
        reporting(own, STATUS_US),
    )
    .unwrap();
    let placement = [own, c_host(), host(21), host(22)].map(|host| (host, Partition(1)));
    let watcher = Rc::new(RefCell::new(Watcher {
        agent,
        placement,
        store: world.store.clone(),
        records: [shard_now(&world.store)],
        now: 0,
        reports: Vec::new(),
        took: Vec::new(),
    }));
    let turning = Rc::clone(&watcher);
    let mut turn = move || {
        let mut watcher = turning.borrow_mut();
        watcher.now += STATUS_US;
        let statuses: Vec<Status> = link.status.take().into_iter().collect();
        watcher.turn(&statuses);
    };
    let drive = Drive {
        park: &mut turn,
        park_calls: 40,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    drop(turn);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let code = first_word(&ending.open);
    let watcher = Rc::try_unwrap(watcher)
        .ok()
        .expect("the park's hook dropped");
    (watcher.into_inner(), ending.exit, code)
}

#[test]
fn a_restart_that_parks_ahead_of_a_tenure_seals_no_entry_of_its_shard() {
    let parks = [(
        "flip-request",
        "restart::Check::NotHolding",
        lists_an_unrecorded_registrant,
    )];
    for (name, expected, arm) in parks {
        for standby in [true, false] {
            let (watcher, exit, code) = parked(arm, standby);
            assert_eq!(code, expected, "{name}");
            assert!(exit.parks(), "{name}: {exit:?}");
            let tag = format!("PARK\t{name}\tstandby={standby}");
            for (at_us, phase, ended, entry) in &watcher.took {
                println!("{tag}\ttook\t{at_us}\t{phase:?}\t{ended:?}\tentry={entry}");
            }
            let with_entry = (watcher.reports.iter())
                .filter(|report| report.entries.iter().any(|entry| entry.shard == shard()))
                .count();
            let first_unhealthy = (watcher.reports.iter())
                .find(|report| !report.healthy)
                .map(|report| report.at_us);
            let fired = fired(&watcher.reports);
            println!(
                "{tag}\tsummary\texit={}\tspan_us={}\treports={}\twith_entry={with_entry}\tfirst_unhealthy_us={first_unhealthy:?}\tfired={fired:?}",
                Label::from(&exit) as u8,
                watcher.now,
                watcher.reports.len()
            );
            assert_eq!(with_entry, 0, "{name}");
            assert!(
                fired.iter().all(|(row, _)| row == "producer-missing"),
                "{name}: {fired:?}"
            );
        }
    }
}
