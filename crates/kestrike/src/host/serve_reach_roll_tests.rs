use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use super::reach_fallback_tests::{committed, labeled};
use super::reach_spent_tests::spent_incarnation;
use super::{OFFSET, World, no_instance, rewrite, shard_now, start_up, turn_up};
use crate::failover::planned::{Deadline, ExitKind, Kind};
use crate::failover::records::{ATTEMPTS_MAX, Host, Reach};
use crate::failover::report::{Ended, Phase, RecoveryStatus, Resume};
use crate::host::duties::capture_tests::{policy_bounded, replaced};
use crate::host::duties::roll_tests::{reset, resumed_reason, resumes, started_kind, starts};
use crate::host::duties::step_tests::NEVER;
use crate::host::duties::tests::TEST_VIEW_US;
use crate::host::duties::{Composes, Duties, Linked, Open, Periods, Records};
use crate::host::lane::Lane;
use crate::host::link::{Inbound, Link, Request};
use crate::host::recover::Recovery;
use crate::host::recover_reach_tests::{local_for, recovered_under};
use crate::host::recover_tests::inputs;
use crate::host::renewal::Renewal;
use crate::host::serve::Rising;
use crate::host::serve::tests::{Wire, attachment, endpoint_on, inline};
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event, Output, PUBLISH_TRIES, Policy, Terms, Unpublished,
};
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate, Inputs, Rerun};
use crate::net::link::{Faults, network};
use crate::net::owner_tests::{collect, sourced_client};
use crate::net::{Outcome as Fetched, Releases, RequestId, SessionState};
use crate::storage::gate_fixture::{OwnerClock, Strategy, arena_with, bounds_with, limits};
use crate::storage::next_start_fixture::Composition;
use crate::storage::owner_fixture::{set_clock, try_reserve_version};
use crate::storage::page_coverage::Interval;
use crate::storage::store_tests::shard;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, specs_with};
use crate::storage::warm_sim::{object_key, storage};
use crate::storage::{
    CacheVersion, EngineBudget, NextStart, ReceiveError, StartRefusal, WorkBudget, WritableFill,
};

const WINDOW: u64 = 10_000;
const TURN: u64 = 100;

/// `live` records the expected GET outcome of each key; `version` tracks the last FILL. A key leaves `live` while
/// its INVALIDATE is held and returns as `false` once the duties acknowledge the entry. `revoked` maps a key to the
/// highest version of its last acknowledged INVALIDATE.
struct Model {
    live: BTreeMap<u8, bool>,
    version: u64,
    revoked: BTreeMap<u8, u64>,
}

/// `KEYS` counts the keys in [`warm_model`].
const KEYS: u32 = 54;

fn warm_model() -> Model {
    let live = (1..=4)
        .map(|n| (n, true))
        .chain((11..=60).map(|n| (n, false)))
        .collect();
    Model {
        live,
        version: 0,
        revoked: BTreeMap::new(),
    }
}

fn payload(n: u8) -> Vec<u8> {
    match n {
        1..=4 => replaced(n),
        _ => [&object_key(n)[..4], &[0xa5_u8; 40][..]].concat(),
    }
}

fn next(n: u8) -> u8 {
    if n == 60 { 11 } else { n + 1 }
}

fn warm_world(reach: Reach) -> World {
    let (store, media, _) = crate::host::serve::tests::warm_volume_with(false);
    let world = World {
        media: Some(media),
        ..World::over(store)
    };
    let id = spent_incarnation(&world, false).format;
    let id = id.expect("the roots' format ID");
    labeled(&world, committed(id));
    rewrite(&world.store, |record| record.reach = reach);
    assert_eq!(shard_now(&world.store).1.reach, reach, "premise");
    assert_eq!(shard_now(&world.store).1.standby, None, "premise");
    world
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    Churning(u64),
    Bound(u64),
}

/// `Admits(n)` gives the duties a composition of the next start that passes the first `n` admissions and refuses
/// each later one; `Reserving` gives them one whose driver reports reservation limits; `Absent` gives them none.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Composed {
    Absent,
    Admits(u32),
    Once(u32),
    Reserving,
    Window(u64),
}

struct Next {
    admitting: Composition,
    refusing: Composition,
    passes: u32,
    again: bool,
}

impl Composes for Next {
    fn next_start(&mut self) -> NextStart<'_> {
        let passes = self.passes;
        self.passes = match (passes, self.again) {
            (0, true) => u32::MAX,
            _ => passes.saturating_sub(1),
        };
        match passes {
            0 => self.refusing.start(),
            _ => self.admitting.start(),
        }
    }
}

fn next_start(passes: u32, again: bool) -> Box<dyn Composes> {
    let admitting = Composition::over(specs_with((16, BUFFER), (9, BUFFER), 4096, 2), 1 << 26)
        .changed(|composition| composition.inputs = Some(limits()))
        .changed(|composition| composition.window_us = WINDOW);
    let refusing = Composition::over(specs_with((16, BUFFER), (9, BUFFER), 4096, 2), 1 << 26)
        .changed(|composition| composition.storage.volume.read_commands = 8)
        .changed(|composition| composition.window_us = WINDOW);
    Box::new(Next {
        admitting,
        refusing,
        passes,
        again,
    })
}

fn reserving_start() -> Box<dyn Composes> {
    let reserving = || {
        Composition::over(specs_with((16, BUFFER), (9, BUFFER), 4096, 2), 1 << 26)
            .changed(|composition| composition.limits = Some(limits()))
    };
    Box::new(Next {
        admitting: reserving(),
        refusing: reserving(),
        passes: u32::MAX,
        again: false,
    })
}

fn windowed_start(window_us: u64) -> Box<dyn Composes> {
    let windowed = || {
        Composition::over(specs_with((16, BUFFER), (9, BUFFER), 4096, 2), 1 << 26)
            .changed(|composition| composition.inputs = Some(limits()))
            .changed(|composition| composition.window_us = window_us)
    };
    Box::new(Next {
        admitting: windowed(),
        refusing: windowed(),
        passes: u32::MAX,
        again: false,
    })
}

struct Plan {
    past: u64,
    ask: Option<(Kind, When)>,
    rolls: Option<u64>,
    churn: Option<u64>,
    composed: Composed,
    unstated: bool,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            past: 0,
            ask: None,
            rolls: None,
            churn: None,
            composed: Composed::Admits(u32::MAX),
            unstated: false,
        }
    }
}

#[derive(Debug, Default)]
struct Left {
    live: bool,
    ended: Option<Exit>,
    exit: Option<Exit>,
    attempts: (u32, u32, u32),
    acknowledged: u32,
    /// `reopened` counts the INVALIDATEs the duties acknowledge while `resumed_reason()` is `Some`.
    reopened: u32,
    opened: Option<u64>,
    due: Option<u64>,
    bound: Option<u64>,
    started: Option<(ExitKind, u64)>,
    rolled: Option<u64>,
    resumed: Option<Resume>,
    refused: u32,
    drained: bool,
    start_refused: bool,
    refusal: Option<StartRefusal>,
    gets: u32,
    kept: u32,
    retried: u32,
    returned: Vec<(u8, u64)>,
    mismatches: Vec<(u8, bool, String)>,
    end: u64,
}

type Fill<'s, 'a> = (WritableFill<'s, 'a, TestPlatform>, usize);

fn incarnation(world: &World, plan: Plan, model: &mut Model) -> Left {
    let before = shard_now(&world.store).1;
    let arena = arena_with(16, 9);
    let media = world.media.as_ref().expect("a warm world");
    let serving = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: OFFSET,
            error_us: 0,
        },
        now: Rc::clone(&world.clock),
    };
    let bounds = bounds_with(limits(), WINDOW, 0);
    let sized = Inputs::new(shard(), *inputs().holder(), bounds, limits(), 4)
        .expect("limits that agree with the bounds");
    let log = crate::failover::fresh::tests::Log::default();
    let (recovery, control) = recovered_under(
        &world.store,
        (media, !plan.unstated),
        (&arena, Box::new(serving)),
        (&sized, |role| local_for(role, &world.store, &log)),
    );
    let tenure = match recovery {
        Recovery::Tenure(tenure) => *tenure,
        Recovery::Ended(ended) => {
            let after = shard_now(&world.store).1.attempts;
            return Left {
                ended: Some(ended.exit),
                attempts: (before.attempts, after, after),
                end: world.now(),
                ..Left::default()
            };
        }
        Recovery::Waits => panic!("the role waits"),
    };
    let mut records = world.client();
    let mut renewal = Renewal::new(&mut records);
    crate::storage::warm_sim::MARKS.with(|cell| cell.set(Some((22, 4, 16))));
    let storage = storage(1);
    crate::storage::warm_sim::MARKS.with(|cell| cell.set(None));
    storage.stray();
    let wire = Wire::new();
    let receive = wire.pool();
    let client_wire = Wire::new();
    let client_pool = client_wire.pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 21, [Faults::default(); 2]);
    let nonce = |nonce: &mut [u8; 16]| {
        nonce[0] = 2;
        Ok(())
    };
    let mut getter = sourced_client(
        0,
        &client_pool,
        &releases,
        client_end,
        Box::default(),
        nonce,
    );
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint_on(&wire, &receive, owner_end),
        &mut budget,
        Some(&mut renewal),
    );
    let mut owner =
        started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    let tick = || {
        world.clock.set(world.now() + TURN);
        control.tick(64);
        world.now()
    };
    inline(|| {
        let mut left = Left::default();
        for _ in 0..4_000 {
            match turn_up(&gate, &mut owner, Some(&mut renewal), tick) {
                Rising::Initializing => {}
                Rising::Live => {
                    left.live = true;
                    break;
                }
                Rising::Short(exit) => {
                    left.ended = Some(exit);
                    break;
                }
            }
        }
        let risen = shard_now(&world.store).1.attempts;
        left.attempts = (before.attempts, risen, risen);
        left.end = world.now();
        if !left.live {
            return left;
        }
        let link: &'static Link = Box::leak(Box::default());
        let records = Records {
            holder: crate::failover::poll::Holder {
                volume: owner.tenure().active(),
                ..crate::failover::fresh::tests::holder()
            },
            instance: &no_instance,
        };
        let suffix = crate::host::lane::tests::bounds();
        let periods = Periods::new(&bounds, TEST_VIEW_US, 50 * TEST_VIEW_US, (500, 1_000))
            .expect("periods the tenure's window admits")
            .with_step(std::num::NonZeroU64::new(TEST_VIEW_US / 2).unwrap());
        let lane = Lane::inline(world.client(), owner.storage());
        let gates = (&gate, crate::failover::reconcile::StandbyGate::qualified());
        let deadline = Deadline::new(1 << 50).unwrap();
        let mut duties = Duties::new(gates, lane, records, None, suffix, periods)
            .capturing(policy_bounded(NEVER, 1 << 12), EngineBudget::unlimited())
            .unwrap_or_else(|_| panic!("the duties refused the capture policy"))
            .requesting(crate::host::duties::transfer_tests::key(), deadline);
        if let Some(least_us) = plan.rolls {
            duties = duties.rolling(deadline, least_us);
        }
        match plan.composed {
            Composed::Absent => {}
            Composed::Admits(passes) => duties = duties.composing(next_start(passes, false)),
            Composed::Once(passes) => duties = duties.composing(next_start(passes, true)),
            Composed::Reserving => duties = duties.composing(reserving_start()),
            Composed::Window(window_us) => duties = duties.composing(windowed_start(window_us)),
        }
        let mut duties = duties.linked(Linked {
            link,
            run: crate::host::link::tests::run(42),
            status_us: TEST_VIEW_US,
            recovery: Some(RecoveryStatus::NO_ATTEMPT),
            ended: None,
        });
        duties.margin_only = true;
        reset();
        crate::net::owner_drain_tests::reset_drains();
        getter.session(world.now());
        let mut checks: VecDeque<u8> = model.live.keys().copied().collect();
        let earlier = model.revoked.clone();
        let mut sent = None::<(RequestId, Vec<u8>, u8)>;
        let mut filling = None::<Fill<'_, '_>>;
        let (mut key_n, mut turn) = (11_u8, 0_u64);
        let (mut churned, mut bound_turn, mut asked) = (None::<u64>, None::<u64>, false);
        loop {
            turn += 1;
            let now = tick();
            net.borrow_mut().advance(turn);
            getter.poll(now);
            set_clock(&storage, &[Some(now.saturating_mul(1_000))]);
            owner.poll(now);
            let duty = duties.turn(&mut owner, now);
            left.exit = crate::host::serve::ended(&owner).or(duty);
            left.end = now;
            left.opened = left.opened.or(Some(now));
            for index in 0..2 {
                let mut work = WorkBudget::new(1 << 12);
                let _ = storage.service_fills(crate::index::ShardIndex(index), 2, &mut work);
            }
            let _ = storage.maintain(&mut WorkBudget::new(1 << 16));
            let _ = link.status.take();
            left.drained = crate::net::owner_drain_tests::drains_begun() > 0;
            left.start_refused |= duties.start_refused().is_some();
            left.refusal = duties.start_refused().or(left.refusal);
            for (key, interval) in duties.acknowledged() {
                let n = (11..=60).find(|n| object_key(*n) == *key);
                let n = n.expect("a key the tenure held");
                model.live.insert(n, false);
                model.revoked.insert(n, interval.high().0);
                left.acknowledged += 1;
                left.reopened += u32::from(resumed_reason().is_some());
            }
            if left.started.is_none() {
                left.started = started_kind().map(|kind| (kind, now));
            }
            if left.rolled.is_none() && matches!(started_kind(), Some(ExitKind::Roll { .. })) {
                left.rolled = Some(now);
            }
            if left.due.is_none() && duties.roll_due() {
                left.due = Some(now);
            }
            if left.exit.is_some() || turn > 60_000 {
                break;
            }
            match getter.state() {
                SessionState::Active if sent.is_none() => {
                    let n = checks.front().copied();
                    let wanted = object_key(n.unwrap_or(1));
                    if let Ok(id) = getter.get(wanted, 1 << 16, 1 << 20, now, 20_000) {
                        checks.pop_front();
                        sent = Some((id, Vec::new(), n.unwrap_or(0)));
                    }
                }
                SessionState::Idle | SessionState::Failed => getter.session(now),
                _ => {}
            }
            let done = sent.as_mut().and_then(|(id, bytes, n)| {
                collect(&mut getter, *id, bytes);
                let outcome = getter.outcome(*id)?;
                let _ = getter.retire(*id);
                Some((outcome, std::mem::take(bytes), *n))
            });
            if let Some((outcome, bytes, n)) = done {
                sent = None;
                left.gets += u32::from(n != 0);
                let object = if n == 0 { 1 } else { n };
                let agrees = match model.live.get(&object) {
                    Some(true) => outcome == Fetched::Complete && bytes == payload(object),
                    Some(false) => outcome == Fetched::Missing,
                    None => true,
                };
                if !agrees {
                    let live = model.live.get(&object).copied().unwrap_or(false);
                    left.mismatches.push((object, live, format!("{outcome:?}")));
                }
                left.kept += u32::from(n > 4 && agrees && model.live.get(&object) == Some(&true));
            }
            let checked = checks.is_empty() && sent.as_ref().is_none_or(|sent| sent.2 == 0);
            let opened = duties.open() == Open::Opened && checked;
            if opened {
                churned.get_or_insert(turn);
            }
            if opened && churned == Some(turn) {
                let held = |n: &u8| model.live.get(n) == Some(&false);
                for (&n, &version) in earlier.iter().filter(|(n, _)| held(n)) {
                    let version = CacheVersion(version);
                    let reserved = try_reserve_version(&storage, &object_key(n), version, 4, 40);
                    let Some(mut fill) = reserved else {
                        continue;
                    };
                    left.retried += 1;
                    let mut io = WorkBudget::with_io(0, usize::MAX, usize::MAX);
                    let received = owner.receive_fill(&mut fill, &payload(n), &mut io);
                    if received != Err(ReceiveError::Revoked) {
                        left.returned.push((n, version.0));
                    }
                    fill.abort();
                }
            }
            let churns = plan
                .churn
                .zip(churned)
                .is_none_or(|(turns, from)| turn < from + turns);
            if opened && (churns || filling.is_some()) {
                if filling.is_none() {
                    let version = CacheVersion(model.version + 1);
                    match try_reserve_version(&storage, &object_key(key_n), version, 4, 40) {
                        Some(fill) => {
                            model.version += 1;
                            filling = Some((fill, 0));
                        }
                        None => key_n = next(key_n),
                    }
                }
                let bytes = payload(key_n);
                let ready = (filling.as_ref())
                    .is_some_and(|(fill, _)| owner.fill_progress(fill).is_ready());
                if let Some((fill, taken)) = filling.as_mut().filter(|_| !ready) {
                    let mut io = WorkBudget::with_io(0, usize::MAX, usize::MAX);
                    if *taken < bytes.len()
                        && let Ok(more) = owner.receive_fill(fill, &bytes[*taken..], &mut io)
                    {
                        *taken += more;
                    }
                } else if let Some((fill, _)) = filling.take() {
                    let mut work = WorkBudget::new(1024);
                    match owner.publish_fill(fill, u64::MAX, 2, &mut work) {
                        Ok(_) => {
                            model.live.insert(key_n, true);
                            let version = CacheVersion(model.version);
                            let interval = Interval::new(version, version).unwrap();
                            let key = object_key(key_n);
                            let mut work = WorkBudget::new(1 << 20);
                            let unrevoked = key_n.is_multiple_of(4);
                            let mut revoke =
                                || owner.invalidate_interval(&key, interval, 4, &mut work);
                            if !unrevoked && revoke().is_ok() {
                                model.live.remove(&key_n);
                            }
                        }
                        Err(_) if bound_turn.is_some() => left.refused += 1,
                        Err(_) => {}
                    }
                    key_n = next(key_n);
                }
            }
            let full = duties.open() == Open::Opened
                && storage
                    .with_suffix(|log| log.head() >= log.bound())
                    .unwrap_or(false);
            if bound_turn.is_none() && full {
                (bound_turn, left.bound) = (Some(turn), Some(now));
            }
            let due = plan.ask.and_then(|(kind, when)| match when {
                When::Churning(after) => churned.map(|from| (kind, from + after)),
                When::Bound(after) => bound_turn.map(|from| (kind, from + after)),
            });
            if let Some((kind, at)) = due.filter(|(_, at)| !asked && turn >= *at) {
                let record = shard_now(&world.store).1;
                let bytes = crate::host::duties::transfer_tests::sealed(&record, kind, 1);
                let request = Request::new(&bytes).expect("a request of an admitted length");
                asked = link.inbox.deliver(Inbound::Request(request));
                assert!(asked, "the inbox takes the request at turn {at}");
            }
            let held = match plan.churn {
                Some(turns) => churned.map(|from| from + turns),
                None => bound_turn,
            };
            if held.is_some_and(|from| turn >= from + plan.past) {
                break;
            }
        }
        left.attempts.2 = shard_now(&world.store).1.attempts;
        left.resumed = resumed_reason();
        left
    })
}

const LEAST: u64 = 60_000;

fn reaches() -> [Reach; 2] {
    [Reach::Instance, Reach::Attached]
}

fn planned() -> Option<Exit> {
    Some(Exit::Rerun(Rerun::Planned))
}

fn rolling(least_us: u64) -> Plan {
    Plan {
        past: 2_000,
        rolls: Some(least_us),
        ..Plan::default()
    }
}

#[test]
fn a_single_reach_tenure_rolls_at_its_bound_and_the_next_tenure_takes_mutations_again() {
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let named = |world: &World| {
            let record = shard_now(&world.store).1;
            let tenure = (record.generation, record.active, record.owner);
            (tenure, record.standby, record.reach)
        };
        let before = named(&world);
        let first = incarnation(&world, rolling(0), &mut model);
        assert_eq!(first.exit, planned(), "{reach:?}: {first:?}");
        assert!(first.due.is_some(), "{reach:?}: the handoff bound");
        let rolled = matches!(first.started, Some((ExitKind::Roll { .. }, _)));
        assert!(rolled && first.resumed.is_none(), "{reach:?}: {first:?}");
        assert_eq!(first.mismatches, [], "{reach:?}: the first tenure's reads");
        assert_eq!(named(&world), before, "{reach:?}: the roll moved no owner");
        let second = incarnation(&world, rolling(0), &mut model);
        assert_eq!(second.exit, planned(), "{reach:?}: {second:?}");
        assert_eq!(
            second.attempts,
            (first.attempts.1, first.attempts.1 + 1, first.attempts.1 + 1),
            "{reach:?}: one attempt a tenure"
        );
        assert!(second.acknowledged > 0, "{reach:?}: {second:?}");
        assert_eq!(
            second.mismatches,
            [],
            "{reach:?}: each key reads as the first tenure acknowledged it"
        );
        assert_eq!(second.gets, KEYS, "{reach:?}: a GET of each key ended");
        assert!(second.kept > 0, "{reach:?}: {second:?}");
        assert!(second.retried > 0, "{reach:?}: {second:?}");
        assert_eq!(second.returned, [], "{reach:?}: a revoked version");
    }
}

#[test]
fn an_authenticated_restart_request_ends_a_single_reach_tenure_at_its_bound_and_ahead_of_it() {
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let at_bound = Plan {
            past: 6_000,
            ask: Some((Kind::Restart, When::Bound(1_000))),
            ..Plan::default()
        };
        let held = incarnation(&world, at_bound, &mut model);
        assert_eq!(held.exit, planned(), "{reach:?}: {held:?}");
        assert!(
            held.bound.is_some() && held.refused > 0,
            "{reach:?}: {held:?}"
        );
        let asked = matches!(held.started, Some((ExitKind::Restart, _)));
        assert!(asked && held.resumed.is_none(), "{reach:?}: {held:?}");
        let ahead = Plan {
            past: 2_000,
            ask: Some((Kind::Restart, When::Churning(30))),
            churn: Some(12),
            ..Plan::default()
        };
        let early = incarnation(&world, ahead, &mut model);
        assert_eq!(early.exit, planned(), "{reach:?}: {early:?}");
        assert!(early.due.is_none(), "{reach:?}: ahead of the bound");
        assert!(early.acknowledged > 0, "{reach:?}: {early:?}");
        assert_eq!(early.mismatches, [], "{reach:?}");
        assert_eq!(early.gets, KEYS, "{reach:?}: {early:?}");
        let last = incarnation(&world, rolling(0), &mut model);
        assert_eq!(last.mismatches, [], "{reach:?}: behind both restarts");
        assert_eq!(last.attempts.1, held.attempts.1 + 2, "{reach:?}");
        assert!(last.live, "{reach:?}: {last:?}");
        assert_eq!(last.gets, KEYS, "{reach:?}: a GET of each key ended");
        assert!(last.retried > 0, "{reach:?}: {last:?}");
        assert_eq!(last.returned, [], "{reach:?}: a revoked version");
    }
}

#[test]
fn a_roll_waits_for_the_least_period_from_the_open_and_a_request_inside_it_restarts_at_once() {
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let held = incarnation(&world, rolling(LEAST), &mut model);
        assert_eq!(held.exit, planned(), "{reach:?}: {held:?}");
        let (opened, due) = (held.opened.unwrap(), held.due.unwrap());
        assert!(due < opened + LEAST, "{reach:?}: due inside the period");
        let Some((ExitKind::Roll { .. }, started)) = held.started else {
            panic!("{reach:?}: {held:?}");
        };
        assert!(
            (opened + LEAST..opened + LEAST + TEST_VIEW_US).contains(&started),
            "{reach:?}: opened at {opened}, due at {due}, started at {started}"
        );
        assert!(
            held.bound.is_some() && held.refused > 0,
            "{reach:?}: {held:?}"
        );
        let asked = Plan {
            ask: Some((Kind::Restart, When::Bound(10))),
            ..rolling(LEAST)
        };
        let asked = incarnation(&world, asked, &mut model);
        assert_eq!(asked.exit, planned(), "{reach:?}: {asked:?}");
        let Some((ExitKind::Restart, started)) = asked.started else {
            panic!("{reach:?}: {asked:?}");
        };
        assert!(
            started < asked.opened.unwrap() + LEAST,
            "{reach:?}: {asked:?}"
        );
        assert_eq!(asked.mismatches, [], "{reach:?}");
    }
}

#[test]
fn a_transfer_request_over_a_single_reach_record_resumes_standby_and_the_tenure_serves_on() {
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let target = Host::new(9).unwrap();
        let plan = Plan {
            past: 400,
            ask: Some((Kind::Transfer { target }, When::Churning(6))),
            churn: Some(12),
            ..Plan::default()
        };
        let left = incarnation(&world, plan, &mut model);
        assert_eq!(left.exit, None, "{reach:?}: {left:?}");
        assert_eq!(left.resumed, Some(Resume::Standby), "{reach:?}: {left:?}");
        let moved = matches!(left.started, Some((ExitKind::Transfer { .. }, _)));
        assert!(moved && !left.drained, "{reach:?}: {left:?}");
        assert_eq!(left.attempts.2, left.attempts.1, "{reach:?}: no attempt");
        assert!(left.acknowledged > 0, "{reach:?}: {left:?}");
        assert!(left.reopened > 0, "{reach:?}: {left:?}");
    }
}

#[test]
fn repeated_short_tenures_roll_a_least_period_apart_and_no_acknowledged_invalidation_returns() {
    for (reach, cycles) in [(Reach::Instance, 256_u32), (Reach::Attached, 64)] {
        let world = warm_world(reach);
        let mut model = warm_model();
        let first = shard_now(&world.store).1.attempts;
        let (mut rolls, mut acknowledged, mut chain) = (0_u32, 0_u32, 0_usize);
        let mut retried = 0_u32;
        for cycle in 0..cycles {
            let dropped = cycle % 8 == 7;
            let plan = match dropped {
                true => Plan {
                    past: 60,
                    churn: Some(12),
                    ..rolling(LEAST)
                },
                false => rolling(LEAST),
            };
            let left = incarnation(&world, plan, &mut model);
            assert!(left.live, "{reach:?} cycle {cycle}: {left:?}");
            assert_eq!(left.mismatches, [], "{reach:?} cycle {cycle}");
            assert_eq!(left.gets, KEYS, "{reach:?} cycle {cycle}: {left:?}");
            assert!(
                cycle == 0 || left.kept > 0,
                "{reach:?} cycle {cycle}: {left:?}"
            );
            assert_eq!(left.returned, [], "{reach:?} cycle {cycle}");
            retried += left.retried;
            assert_eq!(
                left.attempts.2,
                first + cycle + 1,
                "{reach:?} cycle {cycle}: one attempt a tenure"
            );
            acknowledged += left.acknowledged;
            chain = chain.max(shard_now(&world.store).1.ancestry.as_slice().len());
            if dropped {
                assert_eq!(left.exit, None, "{reach:?} cycle {cycle}: {left:?}");
                continue;
            }
            assert_eq!(left.exit, planned(), "{reach:?} cycle {cycle}: {left:?}");
            let (opened, started) = (left.opened.unwrap(), left.started.unwrap().1);
            assert!(
                started >= opened + LEAST,
                "{reach:?} cycle {cycle}: opened at {opened}, rolled at {started}"
            );
            rolls += 1;
        }
        assert_eq!(rolls, cycles - cycles / 8, "{reach:?}");
        assert!(acknowledged >= 10 * rolls, "{reach:?}: {acknowledged}");
        assert!(retried >= cycles - 1, "{reach:?}: {retried} retried");
        assert!(chain <= 2, "{reach:?}: the ancestry held {chain} suffixes");
    }
}

#[test]
fn a_roll_leaves_the_last_attempt_to_a_restart_that_no_planned_exit_started() {
    let world = warm_world(Reach::Instance);
    rewrite(&world.store, |record| record.attempts = ATTEMPTS_MAX - 3);
    let mut model = warm_model();
    let rolled = incarnation(&world, rolling(0), &mut model);
    assert_eq!(rolled.attempts.1, ATTEMPTS_MAX - 2, "{rolled:?}");
    assert_eq!(rolled.exit, planned(), "{rolled:?}");
    let held = Plan {
        past: 400,
        ..rolling(0)
    };
    let held = incarnation(&world, held, &mut model);
    assert_eq!(held.attempts.2, ATTEMPTS_MAX - 1, "{held:?}");
    assert_eq!(held.exit, None, "{held:?}");
    assert!(held.due.is_some() && held.started.is_none(), "{held:?}");
    let crashed = Plan {
        past: 60,
        churn: Some(12),
        ..rolling(0)
    };
    let crashed = incarnation(&world, crashed, &mut model);
    assert!(crashed.live, "{crashed:?}");
    assert_eq!(crashed.attempts.1, ATTEMPTS_MAX, "{crashed:?}");
    assert_eq!(crashed.mismatches, [], "{crashed:?}");
    assert_eq!(crashed.gets, KEYS, "{crashed:?}");
    assert_eq!(crashed.returned, [], "{crashed:?}");
}

#[test]
fn a_refused_start_admission_holds_a_single_reach_roll_and_the_tenure_serves_on() {
    let world = warm_world(Reach::Instance);
    let mut model = warm_model();
    let plan = Plan {
        past: 400,
        composed: Composed::Admits(0),
        ..rolling(0)
    };
    let left = incarnation(&world, plan, &mut model);
    assert_eq!(left.exit, None, "{left:?}");
    assert!(left.due.is_some() && left.bound.is_some(), "{left:?}");
    assert!(left.start_refused && !left.drained, "{left:?}");
    assert_eq!(left.started, None, "{left:?}");
    assert_eq!(left.attempts.2, left.attempts.1, "no attempt: {left:?}");
    assert_eq!(left.mismatches, [], "{left:?}");
}

#[test]
fn a_next_driver_that_reports_reservation_limits_holds_a_single_reach_roll_and_the_tenure_serves_on()
 {
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let plan = Plan {
            past: 400,
            composed: Composed::Reserving,
            ..rolling(0)
        };
        let left = incarnation(&world, plan, &mut model);
        assert_eq!(left.exit, None, "{reach:?}: {left:?}");
        assert!(
            left.due.is_some() && left.bound.is_some(),
            "{reach:?}: {left:?}"
        );
        let stage = left.refusal.map(|refused| refused.stage());
        assert_eq!(stage, Some("ready"), "{reach:?}: {left:?}");
        let reserved = StartRefusal::Reserved { driver: limits() };
        assert_eq!(left.refusal, Some(reserved), "{reach:?}: {left:?}");
        assert!(!left.drained, "{reach:?}: {left:?}");
        assert_eq!(left.started, None, "{reach:?}: {left:?}");
        assert_eq!(left.attempts.2, left.attempts.1, "{reach:?}: no attempt");
        assert_eq!(left.mismatches, [], "{reach:?}: {left:?}");
    }
}

#[test]
fn a_next_serving_window_above_ten_seconds_holds_a_single_reach_roll_and_one_of_ten_seconds_rolls()
{
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let plan = Plan {
            past: 400,
            composed: Composed::Window(10_000_001),
            ..rolling(0)
        };
        let left = incarnation(&world, plan, &mut model);
        assert_eq!(left.exit, None, "{reach:?}: {left:?}");
        assert!(
            left.due.is_some() && left.bound.is_some(),
            "{reach:?}: {left:?}"
        );
        let above = StartRefusal::Window(10_000_001);
        assert_eq!(left.refusal, Some(above), "{reach:?}: {left:?}");
        assert!(!left.drained, "{reach:?}: {left:?}");
        assert_eq!(left.started, None, "{reach:?}: {left:?}");
        assert_eq!(left.attempts.2, left.attempts.1, "{reach:?}: no attempt");
        assert_eq!(left.mismatches, [], "{reach:?}: {left:?}");

        let world = warm_world(reach);
        let mut model = warm_model();
        let plan = Plan {
            composed: Composed::Window(10_000_000),
            ..rolling(0)
        };
        let left = incarnation(&world, plan, &mut model);
        assert_eq!(left.exit, planned(), "{reach:?}: {left:?}");
        let rolled = matches!(left.started, Some((ExitKind::Roll { .. }, _)));
        assert!(rolled && left.resumed.is_none(), "{reach:?}: {left:?}");
    }
}

#[test]
fn a_single_reach_roll_starts_only_where_the_duties_hold_a_composition_of_the_next_start() {
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let plan = Plan {
            past: 400,
            composed: Composed::Absent,
            ..rolling(0)
        };
        let left = incarnation(&world, plan, &mut model);
        assert_eq!(left.exit, None, "{reach:?}: {left:?}");
        assert!(
            left.due.is_some() && left.refused > 0,
            "{reach:?}: {left:?}"
        );
        assert_eq!(left.started, None, "{reach:?}: {left:?}");
        assert!(!left.drained && !left.start_refused, "{reach:?}: {left:?}");
        assert_eq!(left.attempts.2, left.attempts.1, "{reach:?}: {left:?}");
        assert_eq!(left.mismatches, [], "{reach:?}: the tenure serves hits");
    }
}

#[test]
fn a_restart_request_over_a_single_reach_record_resumes_before_any_drain_where_the_duties_hold_no_composition()
 {
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let plan = Plan {
            past: 400,
            ask: Some((Kind::Restart, When::Churning(30))),
            churn: Some(12),
            composed: Composed::Absent,
            ..Plan::default()
        };
        let left = incarnation(&world, plan, &mut model);
        assert_eq!(left.exit, None, "{reach:?}: {left:?}");
        let asked = matches!(left.started, Some((ExitKind::Restart, _)));
        assert!(asked && !left.drained, "{reach:?}: {left:?}");
        assert_eq!(left.resumed, Some(Resume::Store), "{reach:?}: {left:?}");
        assert_eq!(left.attempts.2, left.attempts.1, "{reach:?}: no attempt");
        assert_eq!(left.mismatches, [], "{reach:?}: the tenure serves hits");
    }
}

#[test]
fn a_start_admission_refused_at_the_withdrawal_resumes_a_single_reach_roll_in_place() {
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let plan = Plan {
            past: 400,
            composed: Composed::Admits(1),
            ..rolling(0)
        };
        let left = incarnation(&world, plan, &mut model);
        assert_eq!(left.exit, None, "{reach:?}: {left:?}");
        let rolled = matches!(left.started, Some((ExitKind::Roll { .. }, _)));
        assert!(rolled && left.drained, "{reach:?}: {left:?}");
        assert_eq!(left.resumed, Some(Resume::Store), "{reach:?}: {left:?}");
        assert!(left.start_refused, "{reach:?}: {left:?}");
        assert_eq!(left.attempts.2, left.attempts.1, "{reach:?}: {left:?}");
        assert_eq!(left.mismatches, [], "{reach:?}: the tenure serves hits");
        assert!(left.reopened > 0, "{reach:?}: {left:?}");
        let next = incarnation(&world, rolling(0), &mut model);
        assert_eq!(next.attempts.1, left.attempts.1 + 1, "{reach:?}: {next:?}");
        assert_eq!(next.mismatches, [], "{reach:?}: behind the resumed roll");
    }
}

#[test]
fn a_single_reach_roll_resumed_at_the_withdrawal_restarts_in_the_same_tenure_once_its_start_is_admitted()
 {
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let plan = Plan {
            composed: Composed::Once(1),
            ..rolling(0)
        };
        let left = incarnation(&world, plan, &mut model);
        assert_eq!(left.exit, planned(), "{reach:?}: {left:?}");
        assert_eq!(left.resumed, Some(Resume::Store), "{reach:?}: {left:?}");
        assert_eq!((starts(), resumes()), (2, 1), "{reach:?}: {left:?}");
        assert_eq!(left.attempts.2, left.attempts.1, "{reach:?}: {left:?}");
        assert_eq!(left.mismatches, [], "{reach:?}: the tenure serves hits");
        let next = incarnation(&world, rolling(0), &mut model);
        assert_eq!(next.attempts.1, left.attempts.1 + 1, "{reach:?}: {next:?}");
        assert_eq!(next.mismatches, [], "{reach:?}: behind the second roll");
        assert_eq!(next.gets, KEYS, "{reach:?}: a GET of each key ended");
        assert_eq!(next.returned, [], "{reach:?}: a revoked version");
    }
}

#[test]
fn a_transfer_that_resumes_inside_the_least_period_leaves_the_roll_waiting_for_its_end() {
    for reach in reaches() {
        let world = warm_world(reach);
        let mut model = warm_model();
        let target = Host::new(9).unwrap();
        let plan = Plan {
            ask: Some((Kind::Transfer { target }, When::Churning(6))),
            ..rolling(LEAST)
        };
        let left = incarnation(&world, plan, &mut model);
        assert_eq!(left.exit, planned(), "{reach:?}: {left:?}");
        let moved = matches!(left.started, Some((ExitKind::Transfer { .. }, _)));
        assert!(moved, "{reach:?}: {left:?}");
        assert_eq!(left.resumed, Some(Resume::Standby), "{reach:?}: {left:?}");
        let (opened, due) = (left.opened.unwrap(), left.due.unwrap());
        assert!(due < opened + LEAST, "{reach:?}: due inside the period");
        let rolled = left.rolled.expect("the bound roll");
        assert!(
            rolled >= opened + LEAST,
            "{reach:?}: opened at {opened}, due at {due}, rolled at {rolled}"
        );
    }
}

#[test]
fn the_supervisor_starts_the_volume_again_behind_a_roll_whose_next_starts_fail() {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 12_000_000,
        start_us: 40_000_000,
        tries: PUBLISH_TRIES,
    };
    let mut core = Core::new(Policy::new(terms, None).unwrap(), None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    let world = warm_world(Reach::Instance);
    let mut model = warm_model();
    let mut clock = 1_u64;
    let mut output = core.step(Event::Tick { now_us: clock });
    let (mut lefts, mut waits) = (Vec::new(), Vec::new());
    for start in 0..5 {
        let Some(Output::Start {
            incarnation: child, ..
        }) = output
        else {
            panic!("start {start}: {output:?}");
        };
        let plan = Plan {
            unstated: (1..4).contains(&start),
            ..rolling(0)
        };
        let left = incarnation(&world, plan, &mut model);
        if left.live {
            let serving = Event::Status {
                incarnation: child,
                served: true,
            };
            assert_eq!(core.step(serving), None);
        }
        let label = match left.exit.as_ref().or(left.ended.as_ref()) {
            Some(Exit::Rerun(_)) => Ended::Rerun,
            Some(Exit::Held { .. }) => Ended::Held,
            other => panic!("start {start} ended {other:?}"),
        };
        clock += 1_000;
        let woken = keeper.end(&mut core, child, clock, Some(label), None);
        let Some(Output::Wake { at_us }) = woken else {
            panic!("start {start}: {woken:?}");
        };
        waits.push(at_us - clock);
        clock = at_us;
        output = core.step(Event::Tick { now_us: clock });
        lefts.push(left);
    }
    assert_eq!(lefts[0].exit, planned(), "{:?}", lefts[0]);
    for failed in &lefts[1..4] {
        let held = matches!(failed.ended, Some(Exit::Held { .. }));
        assert!(held && !failed.live, "{failed:?}");
        assert_eq!(failed.attempts.2, lefts[0].attempts.2, "{failed:?}");
    }
    let last = &lefts[4];
    assert!(last.live && last.acknowledged > 0, "{last:?}");
    assert_eq!(last.attempts.1, lefts[0].attempts.1 + 1, "{last:?}");
    assert_eq!(last.mismatches, [], "{last:?}");
    let second = BACKOFF_US;
    assert_eq!(waits, [second, second, 2 * second, 4 * second, second]);
    assert!(matches!(output, Some(Output::Start { .. })), "{output:?}");
}
