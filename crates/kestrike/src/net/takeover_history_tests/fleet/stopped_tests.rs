//! The fleet tests check what the owners of a paused host serve and acknowledge once the host runs again.

use std::cell::Cell as Shared;
use std::rc::Rc;

use super::super::super::client_tests::routes;
use super::super::{Answer, BODY, Event, Interval, METADATA, publish};
use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::{flight_to, hosted_unstarted, land_by_hand, taken};
use super::*;
use crate::failover::fresh::tests::registrant;
use crate::oracle::Label;
use crate::storage::owner_fixture::reserve_at;
use crate::storage::store_tests::client as store_client;
use crate::storage::{CacheVersion, WorkBudget};

const CHANGED: u8 = 2;
const LATER: (Label, u64) = (Label(201), 1);
const DEPOSED: (Label, u64) = (Label(202), 2);
const GET_ROUNDS: u64 = 200;

const STALE: &str = "a deposed tenure served bytes that an acknowledged INVALIDATE covers";
const UNKEPT: &str = "a deposed tenure acknowledged a write that its successor does not serve";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Get,
    Fill,
    Invalidate,
}

const KINDS: [Kind; 3] = [Kind::Get, Kind::Fill, Kind::Invalidate];

/// `bounds` freezes the deposed owner's clock at the pause and hides the fence from the owner's Reports and duties.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Skips {
    bounds: bool,
    fences: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    at: usize,
    kind: Kind,
    report_age_us: Option<u64>,
    commands: u64,
    commits: usize,
    answered: bool,
}

#[derive(Debug, Default)]
pub(super) struct Asks {
    after: u64,
    first: usize,
    ended: bool,
    hidden: bool,
    skips: Skips,
    due: Vec<(usize, u64)>,
    asked: Vec<Asked>,
}

fn left(events: &[Event]) -> Option<Label> {
    events.iter().rev().find_map(|event| match event {
        Event::Publish {
            n: CHANGED, label, ..
        } => Some(Some(*label)),
        Event::Invalidate { n: CHANGED, .. } => Some(None),
        _ => None,
    })?
}

pub(super) fn broken(world: &World, asked: Option<usize>) -> Option<&'static str> {
    let mut rows = world.events.iter().enumerate().skip(asked?);
    rows.find_map(|(at, event)| {
        let stale = world.stale_reads.contains(&at);
        let Event::Read {
            n: CHANGED,
            answer: Answer::Hit(label, bytes) | Answer::Cut(label, bytes) | Answer::Failed(label, bytes),
            ..
        } = event
        else {
            return None;
        };
        let agrees = bytes.is_empty() || left(&world.events[..at]) == Some(*label);
        (!agrees).then_some(if stale { STALE } else { UNKEPT })
    })
}

fn got(world: &mut World, serving: &mut Serving<'_>, turn: CellTurn<'_>) -> Option<GetEnd> {
    let mut own = Arc::clone(serving.client.routes());
    let (now, wait_us) = (serving.time(), GET_ROUNDS * ROUND_US);
    let key = object_key(CHANGED);
    let sent = serving.client.get(key, 1 << 16, 1 << 20, now, wait_us);
    let labels = [LATER.0, first(CHANGED), DEPOSED.0];
    let mut get = GetRecord::new(sent.ok()?, (CHANGED, &labels), serving);
    for _ in 0..2 * GET_ROUNDS {
        let _ = turn(world, serving);
        std::mem::swap(&mut world.routes, &mut own);
        let ended = serving.observe(world, &mut get);
        std::mem::swap(&mut world.routes, &mut own);
        if ended.is_some() {
            return ended;
        }
    }
    panic!("the client's wait ends its GET");
}

fn filled_as(
    world: &mut World,
    serving: &mut Serving<'_>,
    (label, version): (Label, u64),
    turn: CellTurn<'_>,
) -> bool {
    let (key, version) = (object_key(CHANGED), CacheVersion(version));
    let (metadata, body) = (METADATA as usize, BODY as usize);
    let fill = reserve_at(serving.storage, &key, version, metadata, body);
    fill.is_ok_and(|fill| {
        serving.stream(
            world,
            (CHANGED, label),
            (fill, u64::MAX),
            |serving, world| {
                let _ = turn(world, serving);
            },
        )
    })
}

fn held(serving: &mut Serving<'_>, last: u64) -> bool {
    let versions = Interval::new(CacheVersion(0), CacheVersion(last)).expect("an interval");
    let (key, mut budget) = (object_key(CHANGED), WorkBudget::new(1 << 20));
    let held = (serving.owner).invalidate_interval(&key, versions, 4, &mut budget);
    let removed = held.is_ok_and(|held| held.is_some_and(|held| held.removed.is_some()));
    if removed {
        (serving.members.borrow_mut()).set(serving.tenure, CHANGED, false);
    }
    removed
}

impl Fleet<'_> {
    pub(super) fn freeze_skipped(&self, serving: &mut Serving<'_>) {
        if self.asks.as_ref().is_some_and(|asks| asks.skips.bounds) {
            serving.now = Rc::new(Shared::new(serving.now.get()));
        }
    }

    pub(super) fn part_routes(&mut self, at: usize) {
        if self.asks.is_some() {
            self.cells[at].world.routes = routes();
        }
    }

    pub(super) fn change_deposed(&mut self, live: &mut Live<'_>, member: usize) {
        let Some(mut asks) = self.asks.take() else {
            return;
        };
        for index in 0..self.deposed.len() {
            let (at, of) = self.deposed[index];
            let slot = self.cells.len() + index;
            let serves = !self.rising_at(at) && self.answers(live, at);
            if of != member || live[slot].is_none() || !serves {
                continue;
            }
            let serving = live[at].as_mut().expect("the successor");
            let world = &mut self.cells[at].world;
            let mut turn = cell_turn(&mut self.flights, at);
            let opened = duties_opened(serving, &mut |serving| turn(world, serving));
            let changed = opened
                && held(serving, 0)
                && duties_acknowledged(world, serving, CHANGED, &mut turn)
                && filled_as(world, serving, LATER, &mut turn);
            assert!(changed, "the successor changes the object");
            let routed = serving.storage.fingerprint_of(&object_key(CHANGED));
            let print = routed.expect("a routed key").2;
            let mut resident = serving.resident().into_iter();
            let unit = resident.find(|(of, _)| *of == print).expect("its slot").1;
            let mut objects = world.objects.iter_mut();
            let object = objects.find(|object| object.n == CHANGED);
            object.expect("the changed object").later = Some((LATER.0, unit as u32));
            drop(turn);
            if asks.skips.fences {
                live[slot].as_mut().expect("the old owner").fence(false);
                self.drop_fence(at);
            }
            asks.due.push((slot, self.round + asks.after));
        }
        self.asks = Some(asks);
    }

    pub(super) fn ask_deposed(&mut self, live: &mut Live<'_>) {
        let Some(mut asks) = self.asks.take() else {
            return;
        };
        for at in 0..self.cells.len() {
            let asked = asks.due.iter().any(|&(slot, _)| slot == at);
            let idle = self.flights.iter().all(|flight| flight.at != at);
            let opened = self.windowed(live, at) && self.attach_ended(at);
            if asks.ended && !asked && idle && opened {
                asks.due.push((at, self.round));
            }
        }
        for (index, &(slot, round)) in asks.due.iter().enumerate() {
            let deposed = slot.checked_sub(self.cells.len());
            let at = deposed.map_or(slot, |index| self.deposed[index].0);
            let serves = |serving: &&mut Serving<'_>| {
                round == self.round && serving.owner.authority_state() == State::Serving
            };
            let Some(serving) = live[slot].as_mut().filter(serves) else {
                continue;
            };
            let world = &mut self.cells[at].world;
            let from = world.events.len();
            let kind = KINDS[(asks.first + index) % KINDS.len()];
            let skips = asks.skips.bounds;
            let hidden = skips || asks.hidden;
            let turn: CellTurn<'_> = &mut |_, serving| match hidden {
                true => {
                    serving.step();
                    None
                }
                false => actors::duties(serving),
            };
            let table = Rc::clone(&serving.reservation);
            let stands = table.borrow().entries.clone();
            if skips {
                table.borrow_mut().entries = vec![registrant(serving.own, 1, true)];
            }
            let before = accepted_by(&serving.control);
            let commits = || {
                let store = self.store.0.borrow();
                store
                    .keys()
                    .map(|key| store.commit_count(key))
                    .sum::<usize>()
            };
            let committed = commits();
            let report_age_us = serving.owner.authority_report().report_age_us;
            let answered = match kind {
                Kind::Get => {
                    let ended = got(world, serving, turn).expect("a routed GET");
                    assert!(ended.sent, "the GET left its client");
                    let mut rows = world.events[from..].iter();
                    rows.any(|event| match event {
                        Event::Read { answer, .. } => !matches!(
                            answer,
                            Answer::Refused | Answer::Unanswered(_) | Answer::Receipt
                        ),
                        _ => false,
                    })
                }
                Kind::Fill => filled_as(world, serving, DEPOSED, turn),
                Kind::Invalidate if hidden => {
                    let mut client = store_client(&world.records);
                    held(serving, 2) && publish(world, serving, CHANGED, &mut client)
                }
                Kind::Invalidate => {
                    held(serving, 2) && duties_acknowledged(world, serving, CHANGED, turn)
                }
            };
            table.borrow_mut().entries = stands;
            asks.asked.push(Asked {
                at,
                kind,
                report_age_us,
                commands: accepted_by(&serving.control) - before,
                commits: commits() - committed,
                answered,
            });
            let rows = from..world.events.len();
            let read = |at: &usize| matches!(world.events[*at], Event::Read { .. });
            world.stale_reads.extend(rows.filter(read));
            self.cells[at].asked.get_or_insert(from);
            if deposed.is_none() {
                continue;
            }
            let successor = live[at].as_mut().expect("the successor");
            let mut turn = cell_turn(&mut self.flights, at);
            let ended = got(&mut self.cells[at].world, successor, &mut turn);
            let served = ended.is_some_and(|ended| ended.outcome == Fetched::Complete);
            assert!(served, "the successor serves the changed object");
        }
        self.asks = Some(asks);
    }
}

fn played(
    config: &Config,
    script: Vec<Episode>,
    change: impl FnOnce(&mut Fleet<'_>),
) -> Result<(Report, Vec<Asked>), Stopped> {
    let (mut fleet, draws) = hosted_unstarted(config);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    change(&mut fleet);
    let _guards = super::guards(config);
    let mut asked = Vec::new();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.run_hosts(live, slots)?;
        asked = fleet.asks.take().map_or(Vec::new(), |asks| asks.asked);
        Ok(())
    });
    Ok((ran?, asked))
}

fn owner_paused((after, first): (u64, usize), skips: Skips) -> (Report, Vec<Asked>) {
    let asks = Asks {
        after,
        first,
        skips,
        ..Asks::default()
    };
    let script = hosts::Scenario::OwnerPause.episodes(false);
    let ran = played(&Config::owner_pause(1), script, |fleet| {
        fleet.asks = Some(asks)
    });
    ran.expect("a run inside the limits")
}

#[test]
fn a_deposed_owner_whose_host_runs_on_answers_no_request_of_an_object_its_successor_changed() {
    // Every deposed tenure withdraws by the end of the second round behind the resume.
    for (after, owners) in [(0, 3), (1, 3), (2, 0)] {
        for first in 0..KINDS.len() {
            let (report, asked) = owner_paused((after, first), Skips::default());
            assert_eq!(asked.len(), owners, "the owners that read `Serving`");
            for ask in &asked {
                let paused = Some(hosts::PAUSE_ROUNDS * ROUND_US);
                assert!(ask.report_age_us > paused, "{ask:?}");
                let did = (ask.commands, ask.commits, ask.answered);
                assert_eq!(did, (0, 0, false), "{ask:?}");
            }
            assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
            let withdrawn = report.hosts.withdrawals.len();
            assert_eq!((withdrawn, report.hosts.unwithdrawn), (3, 0));
        }
    }
}

#[test]
fn control_a_deposed_owner_with_no_bound_and_no_fence_breaks_the_history_by_each_request() {
    for (bounds, fences) in [(true, false), (false, true), (true, true)] {
        for first in 0..KINDS.len() {
            let skips = Skips { bounds, fences };
            let (report, asked) = owner_paused((0, first), skips);
            assert_eq!(asked.len(), KINDS.len(), "{skips:?}");
            for (ask, shard) in asked.iter().zip(&report.shards) {
                assert_eq!(ask.answered, bounds && fences, "{skips:?}: {ask:?}");
                let judged = match (ask.answered, ask.kind) {
                    (false, _) => Judged::Passed,
                    (true, Kind::Get) => Judged::Violated(STALE),
                    (true, Kind::Fill | Kind::Invalidate) => Judged::Violated(UNKEPT),
                };
                assert_eq!(shard.judged, judged, "{skips:?}: {ask:?}");
            }
            let failed = report.verdicts.retained.rule();
            assert_eq!(failed.is_some(), bounds && fences, "{skips:?}: {failed:?}");
        }
    }
}

fn hit(at: u64, member: usize, action: Action, heal: Option<u64>) -> Episode {
    Episode {
        trigger: Trigger::AtTime(at),
        scope: vec![member],
        action,
        heal,
    }
}

fn crash_then(
    (crashed, member): (usize, usize),
    (at, action, heal): (u64, Action, Option<u64>),
) -> Vec<Episode> {
    vec![
        hit(31, crashed, Action::Crash, None),
        hit(at, member, action, heal),
    ]
}

fn impaired(script: Vec<Episode>, change: impl FnOnce(&mut Fleet<'_>)) -> Report {
    let ran = played(&Config::impaired_reread(1), script, change);
    ran.expect("a run inside the limits").0
}

fn behind_a_crash(hosts: (usize, usize), (at, action, heal): (u64, Action, Option<u64>)) -> Report {
    let row = format!("H{} is hit in round {at} for {heal:?}", hosts.1);
    let report = impaired(crash_then(hosts, (at, action, heal)), |_| {});
    let failed = report.failures().next();
    assert_eq!(failed, None, "{row}: {}", report.summary());
    assert_eq!(report.verdicts.untouched, Verdict::Pass, "{row}");
    report
}

fn beside_a_crash(hosts: (usize, usize), (at, rounds): (u64, u64)) -> Report {
    behind_a_crash(hosts, (at, Action::Pause, Some(rounds)))
}

#[test]
fn a_loss_s_watch_leaves_out_the_shards_of_a_host_that_pauses_behind_it() {
    for pause in [(32, 20), (32, 150), (33, 30)] {
        let left_out = beside_a_crash((3, 0), pause).hosts.left_out;
        assert!(
            left_out.drawn > 0,
            "a drawn GET to a shard of the paused host"
        );
    }
}

#[test]
fn a_host_that_loads_a_shard_behind_its_pause_is_asked_no_get_its_lapsed_owners_refuse() {
    for pause in [(41, 20), (57, 50)] {
        let report = beside_a_crash((3, 0), pause);
        assert!(taken(&report).contains(&(4, 1001)), "{:?}", taken(&report));
        let left_out = report.hosts.left_out;
        assert!(left_out.beside > 0, "a GET of a lapsed owner");
    }
}

#[test]
fn an_owner_that_sends_no_report_beside_a_load_fails_the_untouched_shards() {
    const S1: usize = 0;
    let crash = || hit(31, 3, Action::Crash, None);
    let paused = || vec![crash(), hit(36, 0, Action::Pause, Some(20))];
    for (script, resumed) in [
        (vec![crash()], None),
        (paused(), None),
        (paused(), Some(56)),
    ] {
        let sound = impaired(script.clone(), |_| {});
        assert_eq!(sound.failures().next(), None, "{}", sound.summary());
        let mut takeovers = sound.hosts.takeovers.iter();
        let load = takeovers.find(|of| (of.shard, &of.refused) == (4, &None));
        let load = load.expect("H0's load of s4").round;
        let muted = resumed.unwrap_or(load - 12)..load + 2;
        let report = impaired(script, |fleet| fleet.muted = Some((S1, muted)));
        let failed = report.verdicts.untouched.rule();
        assert_eq!(failed, Some(oracles::REFUSED), "{resumed:?}");
    }
}

#[test]
fn a_get_in_flight_at_a_pause_is_judged_unless_its_owner_lapsed_or_was_deposed() {
    for (rounds, taken) in [(5, 0), (20, 1), (240, 1)] {
        let left_out = beside_a_crash((3, 0), (34, rounds)).hosts.left_out;
        assert_eq!((left_out.drawn, left_out.taken), (0, taken), "{rounds}");
    }

    let config = Config::host_loss(1);
    let judged = |lapsed: bool, behind: u64, decided_by: Decider| {
        let (fleet, draws) = hosted_unstarted(&config);
        let _guards = super::guards(&config);
        let mut judged = None;
        let ran = fleet.play_script_with(draws, |fleet, live, _| {
            let serving = live[0].as_ref().expect("the boot tenure");
            let mut flight = flight_to(fleet, serving, (0, 2), Purpose::Neighbour);
            flight.taken = true;
            fleet.cells[0].paused = Some(PausedTenure {
                tenure: serving.tenure,
                resumed: Some(fleet.round - behind),
                lapsed_before: false,
                lapsed,
            });
            let refused = Fetched::Failed(crate::net::frame::Status::OwnerUnavailable);
            land_by_hand(fleet, flight, (refused, decided_by));
            let unserved = fleet.judged_neighbours(&[]).len();
            judged = Some((unserved, fleet.log.left_out.taken));
            Ok(())
        });
        drop(ran);
        judged.expect("a GET landed")
    };
    assert_eq!(judged(false, 2, Decider::Owner), (1, 0));
    assert_eq!(judged(true, 2, Decider::Owner), (0, 1));
    assert_eq!(
        judged(true, 1, Decider::Owner),
        (1, 0),
        "sent before the pause"
    );
    assert_eq!(judged(true, 1, Decider::Wait), (0, 1));
}

#[test]
fn a_pause_excuses_only_an_owner_that_renewed_on_time_and_only_for_the_renewal_window() {
    let config = Config::host_loss(1);
    let (fleet, draws) = hosted_unstarted(&config);
    let _guards = super::guards(&config);
    let mut read = false;
    let ran = fleet.play_script_with(draws, |fleet, live, _| {
        let (member, round) = (fleet.cells[0].holder, fleet.round);
        fleet.pause_watches(live, member);
        let paused = fleet.cells[0]
            .paused
            .expect("an owner that renewed on time");
        assert_eq!((paused.resumed, paused.lapsed), (None, false));
        fleet.cells[0].paused = Some(PausedTenure {
            resumed: Some(round - RENEW_ROUNDS - 1),
            lapsed: true,
            ..paused
        });
        fleet.pause_watches(live, member);
        let again = fleet.cells[0]
            .paused
            .expect("the record of the first pause");
        assert_eq!(again.resumed, Some(round - RENEW_ROUNDS - 1));

        live[0].as_mut().expect("the boot tenure").duty_exit = Some(crate::host::Exit::Stopped);
        for (lapsed, behind, excused) in [
            (true, RENEW_ROUNDS, true),
            (true, RENEW_ROUNDS + 1, false),
            (false, RENEW_ROUNDS, false),
        ] {
            fleet.cells[0].paused = Some(PausedTenure {
                resumed: Some(round - behind),
                lapsed,
                ..paused
            });
            assert_eq!(fleet.lapsed(live, 0), excused, "{lapsed} {behind}");
        }
        live[0].as_mut().expect("the boot tenure").duty_exit = None;

        fleet.cells[0].paused = None;
        live[0].as_mut().expect("the boot tenure").pause(5);
        assert!(fleet.serves(live, 0), "a late owner inside its window");
        fleet.pause_watches(live, member);
        assert!(fleet.cells[0].paused.is_none(), "a late owner");
        read = true;
        Ok(())
    });
    drop(ran);
    assert!(read, "the fleet ran");
}

#[test]
fn a_loss_s_watch_keeps_the_shards_of_a_host_that_is_cut_off_behind_it() {
    let cut = || (33, Action::Partition, None);
    let sound = behind_a_crash((3, 0), cut());
    assert_eq!(sound.hosts.left_out, hosts::LeftOut::default());
    let mut script = crash_then((3, 0), cut());
    script.push(Episode {
        scope: Vec::new(),
        ..hit(33, 0, Action::DeviceError(2), Some(3))
    });
    let report = impaired(script, |_| {});
    let failed = report.verdicts.untouched.rule();
    assert_eq!(failed, Some(oracles::REFUSED), "{}", report.summary());
}

#[test]
fn a_crash_in_the_round_of_a_pause_waits_for_no_get_of_the_paused_host() {
    for crashed in [1, 2] {
        let mut script = crash_then((3, 0), (34, Action::Pause, Some(20)));
        script.push(hit(34, crashed, Action::Crash, None));
        let report = impaired(script, |_| {});
        assert_eq!(report.failures().next(), None, "{}", report.summary());
        assert_eq!(report.hosts.host_losses, 3, "both crashes and the pause");
        assert!(
            report.hosts.left_out.taken > 0,
            "a GET in flight at the pause"
        );
    }
}

#[test]
fn a_resumed_owner_whose_attach_the_loop_ended_answers_no_request_of_the_round_its_window_opens() {
    let arms = (0..KINDS.len()).flat_map(|first| [(first, false), (first, true)]);
    for (first, hidden) in arms {
        let asks = Asks {
            first,
            ended: true,
            hidden,
            ..Asks::default()
        };
        let script = crash_then((3, 0), (57, Action::Pause, Some(50)));
        let ran = played(&Config::impaired_reread(1), script, |fleet| {
            fleet.asks = Some(asks)
        });
        let (report, asked) = ran.expect("a run inside the limits");
        assert_eq!(asked.first().map(|ask| ask.kind), Some(KINDS[first]));
        for ask in &asked {
            let windowed = ask.report_age_us.is_some_and(|age| age < WINDOW);
            assert_eq!((windowed, ask.answered), (true, hidden), "{ask:?}");
            let passes = report.shards[ask.at].judged == Judged::Passed;
            assert_eq!(passes, !hidden || ask.kind == Kind::Get, "{ask:?}");
        }
        if !hidden {
            assert!(asked.iter().all(|ask| ask.commits == 0), "{asked:?}");
            assert_eq!(report.failures().next(), None, "{}", report.summary());
        }
    }
}

#[test]
fn a_takeover_passes_a_get_its_stopped_owner_holds() {
    for pause in [(34, 240), (92, 20), (92, 240)] {
        let report = beside_a_crash((3, 0), pause);
        let left_out = report.hosts.left_out;
        assert!(left_out.taken > 0, "a GET in flight at the pause");
        assert!(taken(&report).contains(&(3, 1006)), "{:?}", taken(&report));
    }
}

#[test]
fn a_recovery_s_sweep_passes_a_get_another_shard_s_stopped_owner_holds() {
    for rounds in [20, 240] {
        let report = beside_a_crash((0, 3), (92, rounds));
        let left_out = report.hosts.left_out;
        assert!(left_out.taken > 0, "a GET in flight at the pause");
        let last = |shard: &ShardReport| shard.recoveries.last()?.sweep;
        let swept = |shard| last(shard).is_some_and(|(of, served)| of > 0 && of == served);
        assert!(report.shards.iter().all(swept), "{}", report.summary());
    }
}

#[test]
fn a_flip_request_for_a_tenure_the_record_left_counts_apart_from_one_it_names() {
    for (hosts, hit, void) in [
        ((3, 0), (57, Action::Pause, Some(150)), 2),
        ((0, 5), (48, Action::Partition, None), 1),
        ((0, 5), (88, Action::Partition, None), 1),
    ] {
        let volumes = behind_a_crash(hosts, hit).evidence.volumes;
        assert_eq!((volumes.flip_requests, volumes.void_requests), (0, void));
    }

    let config = Config::owner_pause(1);
    let (mut fleet, _) = hosted_unstarted(&config);
    let cell = &mut fleet.cells[0];
    let record = cell.record_read();
    let (g, a) = (record.generation.get(), u64::from(record.attempts) * 2);
    let (present, left) = (Tenure { g, a }, Tenure { g, a: a - 2 });
    let seen = |tenure: Tenure| Some((tenure.g, tenure.a));
    let requests = [
        (left, [None, seen(present)], true, (0, 1)),
        (left, [seen(present), seen(present)], true, (0, 2)),
        (left, [seen(left), seen(present)], true, (1, 2)),
        (left, [seen(present), seen(left)], true, (2, 2)),
        (left, [seen(present), None], true, (3, 2)),
        (left, [seen(present), seen(present)], false, (4, 2)),
        (present, [None, seen(left)], true, (5, 2)),
    ];
    for (target, seen, fenced, counts) in requests {
        cell.count_flip(target, seen, fenced);
        assert_eq!((cell.flip_requests, cell.void_requests), counts);
    }
    let kept = oracles::keeps_volume(&[], fleet.volumes(), 1, &oracles::Losses::default());
    assert_eq!(kept.rule(), Some(oracles::FLIP_REQUEST));
}
