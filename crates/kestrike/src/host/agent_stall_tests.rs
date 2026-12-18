use std::collections::BTreeMap;

use super::*;
use crate::failover::report::alarm_tests::controls::{Step, sealed};
use crate::failover::report::alarm_tests::{Deltas, catalog, evaluate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stall {
    /// The reservation double holds A's reservation commands pending.
    Reservation,
    /// The simulated disk holds A's payload and metadata commands pending.
    Medium,
    Both,
}

impl Stall {
    fn reservation(self) -> bool {
        self != Self::Medium
    }

    fn medium(self) -> bool {
        self != Self::Reservation
    }
}

#[derive(Debug, Clone, Copy)]
struct Plan {
    stall: Option<Stall>,
    at: u64,
    thaw: Option<u64>,
    windows: u64,
    timeout_rounds: u64,
}

#[derive(Debug, Clone)]
struct Row {
    status: Option<Status>,
    read: [Option<Liveness>; 3],
    nominations: usize,
    complete: u64,
}

struct Stalled {
    exit: Exit,
    left_at: Option<u64>,
    named: Option<(u64, Exit)>,
    rows: Vec<Row>,
    outcomes: BTreeMap<String, u64>,
    fleet: Fleet,
    registry: Control,
    media: Media,
    store: Shared,
}

#[derive(Default)]
struct Client1 {
    pending: Option<(u8, RequestId, Vec<u8>)>,
    asked: u64,
    complete: u64,
    outcomes: BTreeMap<String, u64>,
}

impl Client1 {
    fn step(&mut self, rounds: &Rounds<'_>) {
        if let Some((n, id, bytes)) = self.pending.as_mut()
            && let Some(outcome) = rounds.fetched(*id, bytes)
        {
            let whole = outcome == Fetched::Complete && *bytes == retained(*n);
            self.complete += u64::from(whole);
            let name = match whole {
                true => "Complete".to_owned(),
                false => format!("{outcome:?}"),
            };
            *self.outcomes.entry(name).or_default() += 1;
            self.pending = None;
        }
        let active = rounds.client.borrow().state() == SessionState::Active;
        if active && self.pending.is_none() {
            let n = (self.asked % 4) as u8 + 1;
            if let Ok(id) = rounds.try_get(n) {
                self.asked += 1;
                self.pending = Some((n, id, Vec::new()));
            }
        }
    }
}

fn stalled_owner(plan: Plan) -> Stalled {
    let scale = FIXTURE;
    REPORT_PERIOD_US.set(scale.report_us);
    REPORT_TIMEOUT_US.set(plan.timeout_rounds * ROUND_US);
    ROUND_CAP.set(4_000_000);
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    staged_over(volume, |mut stage| {
        let fleet = RefCell::new(Fleet::new(&store, scale, Vec::new()));
        let a_link = fleet.borrow().a_link;
        let mut duties = duties_at(&stage, a_link, scale.status_us);
        let client = RefCell::new(Client1::default());
        let turned = Cell::new(None);
        let rows = RefCell::new(Vec::new());
        let last_status = Cell::new(None);
        let named = RefCell::new(None);
        let (duty_now, left_at) = (Cell::new(0_u64), Cell::new(None));
        let registry = stage.registry.clone();
        let (mut logged, mut release) = (registry.borrow().log.len(), 0_u64);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                client.borrow_mut().step(rounds);
                let window = fleet.borrow().now / scale.h;
                let stopped = stop.load(Ordering::Acquire);
                let left = turn * ROUND_US > duty_now.get() + 50 * ROUND_US;
                if left && left_at.get().is_none() && !stopped {
                    left_at.set(Some(window));
                }
                if window >= plan.windows {
                    stop.store(true, Ordering::Release);
                }
                let ending = stop.load(Ordering::Acquire) || left_at.get().is_some();
                let within = window >= plan.at && plan.thaw.is_none_or(|thaw| window < thaw);
                let stall = plan.stall.filter(|_| within && !ending);
                rounds.frozen.set(stall.is_some_and(Stall::medium));
                let now_logged = registry.borrow().log.len();
                if now_logged > logged {
                    logged = now_logged;
                    release = turn.saturating_sub(1) + scale.latency;
                }
                registry.borrow_mut().budget = match stall {
                    Some(stall) if stall.reservation() => Some(0),
                    _ => (turn < release).then_some(0),
                };
            },
            |a: &mut TestOwner<'_>, now| {
                duty_now.set(now);
                let exit = duties.turn(a, now);
                if let Some(status) = a_link.status.take() {
                    last_status.set(Some(status));
                    fleet.borrow_mut().a_statuses.push(status);
                }
                let mut last = turned.get().unwrap_or(now);
                while now - last >= scale.h {
                    last += scale.h;
                    fleet.borrow_mut().window();
                    let fleet = fleet.borrow();
                    let window = fleet.windows.last().expect("the window's end");
                    rows.borrow_mut().push(Row {
                        status: last_status.take(),
                        read: window.read,
                        nominations: fleet.nominations,
                        complete: client.borrow().complete,
                    });
                }
                turned.set(Some(last));
                if let Some(exit) = &exit
                    && named.borrow().is_none()
                {
                    *named.borrow_mut() = Some((fleet.borrow().now / scale.h, exit.clone()));
                }
                exit
            },
        );
        let client = client.into_inner();
        Stalled {
            exit: served.exit,
            left_at: left_at.get(),
            named: named.into_inner(),
            rows: rows.into_inner(),
            outcomes: client.outcomes,
            fleet: fleet.into_inner(),
            registry: stage.registry.clone(),
            media: stage.media.clone(),
            store: store.clone(),
        }
    })
}

fn reading(read: Option<Liveness>) -> &'static str {
    match read {
        Some(Liveness::Alive) => "alive",
        Some(Liveness::Unknown) => "unknown",
        Some(Liveness::Dead(suspicion)) => match suspicion.failure {
            Failure::Gray => "gray",
            Failure::Silent => "silent",
            Failure::Declared => "declared",
        },
        None => "none",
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

const FORMS: [Stall; 3] = [Stall::Reservation, Stall::Medium, Stall::Both];

struct Dropped {
    exit: Exit,
    part: Part,
    health: Vec<bool>,
    reads: Vec<&'static str>,
    nominated: Option<usize>,
    taken: Option<Succeeded>,
    standby_exit: Option<Exit>,
    before: ShardRecord,
    record: ShardRecord,
}

fn standby_takes(
    store: &Shared,
    media: &Media,
    registry: &Control,
    fleet: &RefCell<Fleet>,
) -> Result<Succeeded, Option<Exit>> {
    let stop = AtomicBool::new(false);
    let periods = Cell::new(0);
    let ended_with = RefCell::new(None);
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
                    Err(ended) => {
                        *ended_with.borrow_mut() = Some(ended.exit.clone());
                        panic!("the standby ended {:?}", ended.exit)
                    }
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
    let taken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    taken.map_err(|_| ended_with.into_inner())
}

fn dropped(volume_wide: bool) -> Dropped {
    let served = stalled_owner(Plan {
        stall: Some(Stall::Both),
        at: 20,
        thaw: None,
        windows: 60,
        timeout_rounds: 1,
    });
    assert_eq!(served.exit, Exit::Stopped);
    let (store, media, registry) = (served.store, served.media, served.registry);
    let before = shard_now(&store);
    let mut fleet = served.fleet;
    let starting = Status::idle(shard(), volume_id(), run(2), Phase::Starting);
    fleet.a_statuses.push(starting);
    fleet.window();
    registry.borrow_mut().budget = Some(0);
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let disk =
        crate::host::fencer_tests::host(&registry, crate::failover::restart::tests::own(), 1).0;
    let device = (disk, &arena, &clock as &dyn ServingClock);
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let restarted = restarted_over(
        Identity::owner(),
        (
            store.clone(),
            crate::host::recover_tests::reached_over(&store),
        ),
        device,
        Box::new(ZeroClock),
        &mut attempts,
    );
    let exit = match restarted {
        Recovery::Ended(ended) => ended.exit.clone(),
        _ => panic!("the restart acquired a tenure or waits"),
    };
    let held = Status {
        ended: Some(crate::failover::report::Ended::from(&exit)),
        ..Status::idle(shard(), volume_id(), run(3), Phase::Starting)
    };
    fleet.a_statuses.push(held);
    let fleet = RefCell::new(fleet);
    let (mut health, mut reads) = (Vec::new(), Vec::new());
    let (mut nominated, mut taken, mut standby_exit) = (None, None, None);
    for at in 0..20 {
        fleet.borrow_mut().window();
        health.push(*fleet.borrow().a_healthy.last().expect("A's agent turned"));
        reads.push(reading(
            fleet.borrow().windows.last().expect("a window").read[0],
        ));
        if fleet.borrow().nominations > 0 {
            nominated = Some(at);
            registry.borrow_mut().budget = volume_wide.then_some(0);
            match standby_takes(&store, &media, &registry, &fleet) {
                Ok(succeeded) => taken = Some(succeeded),
                Err(ended) => standby_exit = ended,
            }
            break;
        }
    }
    Dropped {
        exit,
        part: attempts.recovery(1),
        health,
        reads,
        nominated,
        taken,
        standby_exit,
        before,
        record: shard_now(&store),
    }
}

fn stalled(stall: Stall, thaw: Option<u64>, windows: u64) -> Stalled {
    stalled_owner(Plan {
        stall: Some(stall),
        at: 20,
        thaw,
        windows,
        timeout_rounds: 1,
    })
}

fn kept_its_tenure(name: &str, run: &Stalled) {
    assert_eq!(run.exit, Exit::Stopped, "{name}");
    assert_eq!((run.left_at, &run.named), (None, &None), "{name}");
    assert!(run.fleet.a_healthy.iter().all(|bit| *bit), "{name}");
    assert_eq!(run.fleet.nominations, 0, "{name}");
    for (at, row) in run.rows.iter().enumerate() {
        let status = row.status.expect("a status each window");
        let entry = status.entry.expect("the owner's entry");
        let serving = Some(crate::failover::serving::State::Serving);
        assert_eq!(
            (status.phase, entry.serving, entry.withdrawal),
            (Phase::Serving, serving, None),
            "{name}: window {at}"
        );
        assert_eq!(row.nominations, 0, "{name}: window {at}");
    }
}

#[test]
fn a_serving_owner_keeps_its_tenure_and_its_health_bit_over_a_stalled_device() {
    for stall in FORMS {
        let name = format!("{stall:?}");
        let run = stalled(stall, None, 200);
        kept_its_tenure(&name, &run);
        assert_eq!(run.rows.len(), 200, "{name}");
        let complete = BTreeMap::from([("Complete".to_owned(), 50)]);
        assert_eq!(run.outcomes, complete, "{name}");
        let timeout = Some(crate::failover::report::Refusal::ReportTimeout);
        let (first, last) = (&run.rows[21], &run.rows[199]);
        let counts = |row: &Row| row.status.map(|status| (status.io, status.completions));
        assert_eq!(counts(first), counts(last), "{name}");
        for (at, row) in run.rows.iter().enumerate() {
            let refusal = row.status.and_then(|status| status.entry?.refusal);
            let expected = timeout.filter(|_| stall.reservation() && at >= 20);
            assert_eq!(refusal, expected, "{name}: window {at}");
            let pending = row.status.map_or(0, |status| status.pending);
            assert!(pending >= 1, "{name}: window {at}");
            for read in row.read {
                assert_eq!(alive(read), at < 24, "{name}: window {at}");
                assert!(at < 24 || gray(read) || read == Some(Liveness::Unknown));
            }
        }
        assert_eq!(firing(&run.fleet.a_reports), [], "{name}");
    }
}

#[test]
fn a_stall_longer_than_the_restart_grace_draws_no_nomination() {
    let windows = RESTART_GRACE_US / H + 100;
    let run = stalled(Stall::Both, None, windows);
    kept_its_tenure("both", &run);
    assert_eq!(run.rows.len() as u64, windows);
    assert!(run.rows[24..].iter().all(|row| !alive(row.read[0])));
    assert_eq!(run.outcomes["Complete"], 50);
    assert!(run.outcomes["Failed(OwnerUnavailable)"] >= 50);
    assert_eq!(run.outcomes.len(), 2, "{:?}", run.outcomes);
    assert_eq!(firing(&run.fleet.a_reports), []);
}

#[test]
fn an_owner_whose_reads_stall_refuses_each_later_get_for_pressure() {
    let run = stalled(Stall::Medium, None, 1_000);
    kept_its_tenure("medium", &run);
    assert_eq!(run.outcomes["Complete"], 50);
    assert_eq!(run.outcomes["Failed(OwnerUnavailable)"], 1);
    assert!(run.outcomes["Pressure(RequestPressure)"] > 100);
    assert_eq!(run.outcomes.len(), 3, "{:?}", run.outcomes);
    let last = run.rows[999].status.expect("the last status");
    assert_eq!(last.entry.and_then(|entry| entry.refusal), None);
    assert_eq!((last.io, last.completions), (50, 50));
}

#[test]
fn the_owner_answers_again_in_the_window_the_stall_clears() {
    for stall in FORMS {
        let name = format!("{stall:?}");
        let run = stalled(stall, Some(60), 160);
        kept_its_tenure(&name, &run);
        let done = |at: usize| run.rows[at].complete;
        assert_eq!((done(21), done(59)), (50, 50), "{name}");
        assert!(done(60) > 50 && done(159) > 280, "{name}: {}", done(159));
        for row in &run.rows[62..] {
            assert_eq!(row.read, [Some(Liveness::Alive); 3], "{name}");
        }
        assert!(run.rows[24..60].iter().all(|row| !alive(row.read[0])));
    }
}

fn held_at_its_first_report(dropped: &Dropped) {
    assert!(
        matches!(dropped.exit, Exit::Held { recovery } if recovery.attempts == dropped.before.attempts),
        "{:?}",
        dropped.exit
    );
    let part = &dropped.part;
    assert_eq!(
        (part.kind, part.outcome, part.check, part.next),
        (
            Some(RecoveryKind::Restart),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::FirstReport),
            Some(RecoveryNext::Hold),
        )
    );
    assert!(
        dropped.health.iter().all(|bit| !bit),
        "{:?}",
        dropped.health
    );
    assert_eq!(dropped.nominated, Some(4), "{:?}", dropped.reads);
    assert_eq!(dropped.reads[3..], ["declared", "declared"]);
    let (before, record) = (&dropped.before, &dropped.record);
    assert_eq!((record.owner, record.standby), (c_host(), None));
    assert_eq!(record.attempts, before.attempts + 1);
}

#[test]
fn a_dropped_tenure_s_restart_holds_at_its_first_report_and_the_standby_takes_the_volume() {
    let dropped = dropped(false);
    held_at_its_first_report(&dropped);
    let taken = dropped.taken.as_ref().expect("C's tenure");
    assert_eq!(taken.exit, Exit::Stopped);
    let expected: Vec<_> = (1..=4).map(|n| (n, Some(retained(n)))).collect();
    assert_eq!(taken.served, expected, "C serves the retained set");
}

#[test]
fn a_standby_over_the_same_stalled_table_commits_its_takeover_and_ends_at_a_rerun() {
    let dropped = dropped(true);
    held_at_its_first_report(&dropped);
    assert!(dropped.taken.is_none());
    let rerun = Exit::Rerun(crate::host::Rerun::Takeover);
    assert_eq!(dropped.standby_exit, Some(rerun));
}
