//! The fleet tests check what the owners of a paused host serve and acknowledge once the host runs again.

use std::cell::Cell as Shared;
use std::rc::Rc;

use super::super::super::client_tests::routes;
use super::super::closed_end::placed;
use super::super::{Answer, BODY, Event, Interval, METADATA, publish};
use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::{hosted_unstarted, taken};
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
            let unit = placed(serving, CHANGED).expect("its slot").1;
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
                let commits = usize::from(ask.answered && ask.kind == Kind::Invalidate);
                assert_eq!(ask.commits, commits, "{skips:?}: {ask:?}");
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
    for (pause, leaves) in [((32, 5), false), ((32, 20), true), ((32, 150), true)] {
        let left_out = beside_a_crash((3, 0), pause).hosts.left_out;
        let left = left_out.drawn + left_out.taken;
        assert_eq!(left > 0, leaves, "a drawn GET: {left_out:?}");
    }

    let resumed = hit(33, 0, Action::Pause, Some(20));
    let report = impaired(vec![resumed, hit(53, 3, Action::Crash, None)], |_| {});
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
    assert_eq!(report.failures().next(), None, "{}", report.summary());

    let ran = |errors: Option<Episode>| {
        let mut script = vec![hit(31, 0, Action::Pause, Some(60))];
        script.push(hit(91, 4, Action::Crash, None));
        script.extend(errors);
        let ran = played(&Config::impaired_reread(2), script, |_| {});
        ran.expect("a run inside the limits").0
    };
    let sound = ran(None);
    assert_eq!(sound.failures().next(), None, "{}", sound.summary());
    assert!(taken(&sound).contains(&(1, 1004)), "{:?}", taken(&sound));
    let report = ran(Some(Episode {
        scope: Vec::new(),
        ..hit(188, 0, Action::DeviceError(0), Some(2))
    }));
    let failed = report.verdicts.untouched.rule();
    assert_eq!(failed, Some(oracles::REFUSED), "{}", report.summary());
}

#[test]
fn a_host_that_loads_a_shard_behind_its_pause_is_asked_no_get_its_lapsed_owners_refuse() {
    for pause in [(41, 20), (57, 50)] {
        let report = beside_a_crash((3, 0), pause);
        assert!(taken(&report).contains(&(4, 1001)), "{:?}", taken(&report));
        let left_out = report.hosts.left_out;
        assert!(left_out.beside > 0, "a GET of a lapsed owner");
    }

    let mut script = crash_then((3, 0), (49, Action::Pause, Some(5)));
    script.push(hit(55, 0, Action::Pause, Some(8)));
    let report = impaired(script, |_| {});
    assert_eq!(report.failures().next(), None, "{}", report.summary());
    assert!(report.hosts.left_out.beside > 0, "a GET of an ended attach");
}

#[test]
fn an_owner_that_sends_no_report_beside_a_load_fails_the_untouched_shards() {
    const S1: usize = 0;
    let crash = || hit(31, 3, Action::Crash, None);
    let paused = || vec![crash(), hit(36, 0, Action::Pause, Some(20))];
    let long = |at| hit(at, 0, Action::Pause, Some(46));
    let again = |at| hit(at, 0, Action::Pause, Some(0));
    let cut = hit(42, 0, Action::Partition, Some(47));
    for (script, resumed) in [
        (vec![crash()], None),
        (paused(), None),
        (paused(), Some(56)),
        (vec![crash(), long(41), again(89)], Some(87)),
        (vec![crash(), long(41), again(92)], Some(87)),
        (vec![crash(), cut, long(42)], Some(88)),
    ] {
        let sound = impaired(script.clone(), |_| {});
        assert_eq!(sound.failures().next(), None, "{}", sound.summary());
        let mut takeovers = sound.hosts.takeovers.iter();
        let load = takeovers.find(|of| (of.shard, &of.refused) == (4, &None));
        let load = load.expect("H0's load of s4").round;
        let muted = resumed.unwrap_or(load - 12)..load + 40;
        let report = impaired(script, |fleet| fleet.muted = Some((S1, muted)));
        let failed = report.verdicts.untouched.rule();
        assert_eq!(failed, Some(oracles::REFUSED), "{resumed:?}");
    }
}

#[test]
fn an_owner_inside_its_window_is_asked_beside_a_load_while_its_client_has_no_session() {
    const S1: usize = 0;
    let script = || crash_then((3, 0), (42, Action::Pause, Some(50)));
    let sound = impaired(script(), |_| {});
    assert_eq!(sound.failures().next(), None, "{}", sound.summary());
    let report = impaired(script(), |fleet| fleet.unsessioned = Some((S1, 93)));
    let failed = report.verdicts.untouched.rule();
    assert_eq!(failed, Some(oracles::REFUSED), "{}", report.summary());
}

#[test]
fn a_refusal_on_the_link_at_a_pause_is_judged_where_a_takeover_follows() {
    let config = Config::impaired_reread(8);
    let ran = |errors: Option<Episode>| {
        let mut script = crash_then((3, 0), (36, Action::Pause, Some(240)));
        script.extend(errors);
        let ran = played(&config, script, |_| {});
        ran.expect("a run inside the limits").0
    };
    let sound = ran(None);
    assert_eq!(sound.failures().next(), None, "{}", sound.summary());
    assert!(taken(&sound).contains(&(3, 1006)), "{:?}", taken(&sound));
    let report = ran(Some(Episode {
        scope: Vec::new(),
        ..hit(35, 0, Action::DeviceError(2), Some(1))
    }));
    let failed = report.verdicts.untouched.rule();
    assert_eq!(failed, Some(oracles::REFUSED), "{}", report.summary());
}

#[test]
fn a_get_in_flight_at_a_pause_is_judged_unless_its_owner_lapsed_or_was_deposed() {
    for (rounds, taken) in [(5, 0), (20, 1), (240, 1)] {
        let left_out = beside_a_crash((3, 0), (34, rounds)).hosts.left_out;
        assert_eq!((left_out.drawn, left_out.taken), (0, taken), "{rounds}");
    }

    let config = Config::impaired_reread(1);
    let ran = |config: &Config| {
        let mut script = crash_then((3, 0), (33, Action::Pause, None));
        script.push(hit(34, 0, Action::Crash, None));
        let ran = played(config, script, |_| {});
        ran.expect("a run inside the limits").0
    };
    let sound = ran(&config);
    assert_eq!(sound.failures().next(), None, "{}", sound.summary());
    assert_eq!(sound.hosts.left_out.taken, 1, "a crash of the paused host");
    let report = ran(&config.hostile(Plant::NeighborRefusal, 3));
    let failed = report.verdicts.untouched.rule();
    assert_eq!(failed, Some(oracles::REFUSED), "{}", report.summary());
}

#[test]
fn a_pause_excuses_only_an_owner_that_renewed_on_time_and_only_for_the_renewal_window() {
    const WINDOW_ROUNDS: u64 = WINDOW / ROUND_US;
    let ran = |muted| {
        let mut script = crash_then((3, 0), (32, Action::Pause, Some(0)));
        script.push(hit(33, 0, Action::Pause, Some(5)));
        let ran = played(&Config::impaired_reread(6), script, |fleet| {
            fleet.muted = muted
        });
        ran.expect("a run inside the limits").0
    };
    let sound = ran(None);
    assert_eq!(sound.failures().next(), None, "{}", sound.summary());
    let report = ran(Some((1, 27..38)));
    let failed = report.verdicts.untouched.rule();
    assert_eq!(failed, Some(oracles::REFUSED), "{}", report.summary());

    let config = Config::host_loss(1);
    let (fleet, draws) = hosted_unstarted(&config);
    let _guards = super::guards(&config);
    let mut read = false;
    let ran = fleet.play_script_with(draws, |fleet, live, _| {
        let member = fleet.cells[0].holder;
        fleet.pause_watches(live, member);
        let paused = fleet.cells[0]
            .paused
            .expect("an owner that renewed on time");
        assert_eq!(
            (paused.ran, paused.open, paused.lapsed),
            (None, true, false)
        );
        let lapsed = |ran| {
            let lapsed = true;
            Some(PausedTenure {
                ran,
                lapsed,
                ..paused
            })
        };

        fleet.cells[0].paused = lapsed(Some(0));
        live[0].as_mut().expect("the boot tenure").duty_exit = Some(crate::host::Exit::Stopped);
        assert!(!fleet.serves(live, 0) && !fleet.lapsed(live, 0));
        live[0].as_mut().expect("the boot tenure").duty_exit = None;

        live[0].as_mut().expect("the boot tenure").pause(5);
        assert!(fleet.serves(live, 0), "a late owner inside its window");
        fleet.cells[0].paused = None;
        fleet.pause_watches(live, member);
        assert!(fleet.cells[0].paused.is_some_and(|late| !late.open));

        live[0]
            .as_mut()
            .expect("the boot tenure")
            .pause(WINDOW_ROUNDS);
        for (ran, excused) in [(Some(0), true), (Some(2), true), (Some(3), false)] {
            fleet.cells[0].paused = lapsed(ran);
            assert_eq!(fleet.lapsed(live, 0), excused, "{ran:?}");
            fleet.pause_watches(live, member);
            let again = fleet.cells[0].paused.map(|of| (of.ran, of.lapsed));
            assert_eq!(again, Some((ran, true)), "a second pause");
        }
        let round = fleet.round;
        for (stopped, lapses) in [(round, false), (round - 1, true)] {
            fleet.cells[0].paused = Some(PausedTenure {
                stopped,
                resumed: Some(round),
                ran: Some(1),
                ..paused
            });
            assert!(!fleet.lapsed(live, 0), "a window that no pause ended");
            fleet.note_lapses(live);
            assert_eq!(fleet.lapsed(live, 0), lapses, "a pause from {stopped}");
        }

        for (ran, stop, resumed) in [
            (None, 0, 0),
            (Some(1), 8, 1),
            (Some(1), 9, 0),
            (Some(2), 9, 2),
        ] {
            let mut again = PausedTenure { ran, ..paused };
            again.resume(paused.stopped + stop);
            assert_eq!(again.ran, Some(resumed), "{ran:?} and a stop of {stop}");
        }
        read = true;
        Ok(())
    });
    drop(ran);
    assert!(read, "the fleet ran");
}

fn keeps_the_watch(hit_by: (u64, Action, Option<u64>)) {
    let sound = behind_a_crash((3, 0), hit_by.clone());
    assert_eq!(sound.hosts.left_out, hosts::LeftOut::default());
    let mut script = crash_then((3, 0), hit_by);
    script.push(Episode {
        scope: Vec::new(),
        ..hit(33, 0, Action::DeviceError(2), Some(3))
    });
    let report = impaired(script, |_| {});
    let failed = report.verdicts.untouched.rule();
    assert_eq!(failed, Some(oracles::REFUSED), "{}", report.summary());
}

#[test]
fn a_loss_s_watch_keeps_the_shards_of_a_host_that_is_cut_off_behind_it() {
    keeps_the_watch((33, Action::Partition, None));
}

#[test]
fn a_drawn_get_of_a_host_that_runs_again_in_the_get_s_round_is_judged() {
    keeps_the_watch((33, Action::Pause, Some(0)));
}

#[test]
fn a_get_due_in_another_shard_s_sweep_waits_out_a_pause_behind_it_and_is_judged() {
    for (rounds, muted) in [(1, 112..170), (20, 145..230)] {
        let mut script = crash_then((3, 2), (110, Action::Crash, None));
        script.push(hit(112, 0, Action::Pause, Some(rounds)));
        let sound = impaired(script.clone(), |_| {});
        assert_eq!(sound.failures().next(), None, "{}", sound.summary());
        assert_eq!(sound.hosts.left_out.drawn, 0);
        let report = impaired(script, |fleet| fleet.muted = Some((2, muted)));
        let failed = report.verdicts.untouched.rule();
        assert_eq!(
            failed,
            Some(oracles::REFUSED),
            "{rounds}: {}",
            report.summary()
        );
    }

    let mut script = crash_then((3, 1), (90, Action::Crash, None));
    script.push(hit(92, 0, Action::Pause, Some(20)));
    let ran = played(&Config::impaired_reread(2), script, |_| {});
    let report = ran.expect("a run inside the limits").0;
    assert_eq!(report.failures().next(), None, "{}", report.summary());
    assert_eq!(report.hosts.left_out.drawn, 1, "an owner that withdrew");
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
        let script = crash_then((3, 0), (58, Action::Pause, Some(50)));
        let ran = played(&Config::impaired_reread(1), script, |fleet| {
            fleet.asks = Some(asks)
        });
        let (report, asked) = ran.expect("a run inside the limits");
        assert_eq!(asked.first().map(|ask| ask.kind), Some(KINDS[first]));
        for ask in &asked {
            let windowed = ask.report_age_us.is_some_and(|age| age < WINDOW);
            assert_eq!((windowed, ask.answered), (true, hidden), "{ask:?}");
            let judged = report.shards[ask.at].judged;
            match hidden && ask.kind != Kind::Get {
                true => assert!(matches!(judged, Judged::Violated(_)), "{ask:?}: {judged:?}"),
                false => assert_eq!(judged, Judged::Passed, "{ask:?}"),
            }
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
    let script = crash_then((3, 0), (57, Action::Pause, Some(150)));
    let report = impaired(script, |fleet| {
        fleet.foreign = Some(Target::of(&fleet.cells[3].record_read()));
    });
    let volumes = report.evidence.volumes;
    assert_eq!((volumes.flip_requests, volumes.void_requests), (2, 0));

    let config = Config::owner_pause(1);
    let (fleet, draws) = hosted_unstarted(&config);
    let _guards = super::guards(&config);
    let mut read = false;
    let ran = fleet.play_script_with(draws, |fleet, tenures, _| {
        let live = Target::of(&fleet.cells[0].record_read());
        let left = Target {
            attempts: live.attempts - 1,
            ..live
        };
        let seen = |of: Target| (of.generation.get(), u64::from(of.attempts) * 2);
        let (on_live, on_left) = (seen(live), seen(left));
        let serving = tenures[0].as_mut().expect("the boot tenure");
        for flip in [None, Some(live), Some(live), Some(left)] {
            serving.note_flip(flip);
        }
        assert_eq!(serving.flips, [(live, on_live), (left, on_live)]);

        let requests: [(_, &[_], _, _, _, _); 9] = [
            (left, &[(left, on_live)], None, left, true, (0, 1)),
            (left, &[(left, on_live)], Some(on_live), left, true, (0, 2)),
            (left, &[(left, on_live)], Some(on_left), left, true, (1, 2)),
            (left, &[(left, on_left)], Some(on_live), left, true, (2, 2)),
            (left, &[], Some(on_live), left, true, (3, 2)),
            (left, &[(left, on_live)], Some(on_live), left, false, (4, 2)),
            (live, &[(live, on_left)], None, live, true, (5, 2)),
            (left, &serving.flips, None, left, true, (6, 2)),
            (left, &[(left, on_live)], None, live, true, (7, 2)),
        ];
        let cell = &mut fleet.cells[0];
        for (own, named, exit, closing, detached, counts) in requests {
            cell.count_flip(own, named, exit, closing, detached);
            assert_eq!((cell.flip_requests, cell.void_requests), counts);
        }
        let losses = oracles::Losses::default();
        let kept = oracles::keeps_volume(&[], fleet.volumes(), 1, &losses);
        assert_eq!(kept.rule(), Some(oracles::FLIP_REQUEST));
        read = true;
        Ok(())
    });
    drop(ran);
    assert!(read, "the fleet ran");
}

/// Standbys take over H0's shards 1, 2 and 3 during its pause, and H4 crashes one round after H0 resumes. The
/// crash's watch of each taken shard holds one record view of the shard's deposed tenure on H0: one volume-record
/// read and one shard-record read, whatever version of the volume record the takeover wrote. The watch counts
/// that view apart from the serving tenure's views and passes; the same reads summed with the serving tenure's fail
/// the reads rule.
#[test]
fn a_deposed_owner_s_last_record_view_counts_apart_in_the_watch_of_its_successor() {
    let script = vec![
        hit(31, 0, Action::Pause, Some(40)),
        hit(72, 4, Action::Crash, None),
    ];
    let ran = played(&Config::owner_pause(1), script, |_| {});
    let report = ran.expect("a run inside the limits").0;
    assert_eq!(report.failures().next(), None, "{}", report.summary());
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
    let once = oracles::DeposedViews {
        tenures: 1,
        volume: 1,
        shard: 1,
        other: 0,
        writes: 0,
        moved: 0,
    };
    let views = |watch: &oracles::Watched| (watch.shard.get(), watch.views.deposed);
    let mut deposed: Vec<_> = report.evidence.watched.iter().map(views).collect();
    deposed.retain(|&(_, views)| views != oracles::DeposedViews::default());
    assert_eq!(deposed, [1, 2, 3].map(|shard| (shard, once)));
    for shard in [1, 2, 3] {
        let of_shard = |watch: &&oracles::Watched| watch.shard.get() == shard;
        let watches: Vec<_> = report.evidence.watched.iter().filter(of_shard).collect();
        let [watch] = watches[..] else {
            panic!("one watch of shard {shard}: {watches:?}");
        };
        let views = watch.views;
        assert_eq!((views.shard, views.moved), (views.volume, 0), "{views:?}");
        let summed = oracles::Watched {
            views: oracles::Views {
                volume: views.volume + once.volume,
                shard: views.shard + once.shard,
                deposed: oracles::DeposedViews::default(),
                ..views
            },
            ..*watch
        };
        let judged = oracles::untouched(&[summed], &[(watch.shard, true)], 1);
        assert_eq!(judged.rule(), Some(oracles::VIEW_READS), "{views:?}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum More {
    Nothing,
    ServingShardRead,
    ServingJoint,
    ServingDrop,
    DeposedView,
    DeposedJoint,
    DeposedOtherRecord,
    DeposedDrop,
}

/// The watch of one shard over three views of its serving tenure and one of a deposed tenure, and `more`. With a
/// `Joint`, that tenure's last view is one call of both records behind a version that another writer committed. Ahead
/// of the watch's sample each tenure made one such call, so a count that leaves the sample out shows in every watch.
fn watched_beside_a_deposed_view(more: More) -> oracles::Watched {
    use crate::failover::records::EventKind;
    use crate::storage::store::sim::MemLog;
    use crate::storage::store::{Client, Key, Outcome, Store, Write};
    let config = Config::owner_pause(1);
    let (mut fleet, _draws) = hosted_unstarted(&config);
    let at = 0;
    let placement = fleet.cells[at].placement;
    let (volume, shard) = (placement.volume, placement.shard);
    let holder = fleet.cells[at].holder;
    let members = &fleet.topology.members;
    let hosts = (
        members[holder].host,
        members[(holder + 1) % members.len()].host,
    );
    let store_of = |fleet: &Fleet<'_>, host| DutyCounted {
        host: Some(host),
        cell: Some(at),
        ..fleet.duty_store()
    };
    let client_of = |fleet: &Fleet<'_>, host| {
        Client::open(store_of(fleet, host), MemLog::default()).expect("a duty's store client")
    };
    let (mut serving, mut deposed) = (client_of(&fleet, hosts.0), client_of(&fleet, hosts.1));
    let view = |client: &mut Client<DutyCounted, MemLog>| {
        let volume = client.read_volume(volume);
        let shard = client.read_sent::<ShardRecord>(Key::Shard(shard), 0);
        volume.expect("the volume record");
        shard.expect("the shard record");
    };
    let key = Key::Volume(volume);
    let replaced = |fleet: &Fleet<'_>, edit: &dyn Fn(&mut VolumeRecord)| {
        let held = fleet.store.0.borrow().current(&key).cloned();
        let held = held.expect("the volume record");
        let mut record = VolumeRecord::decode(&held.value).expect("a stored volume record");
        edit(&mut record);
        Write::Exact {
            expect: held.version,
            value: record.encode(),
        }
    };
    let end = replaced(&fleet, &|record| {
        let last = record.pairs.last().expect("a seeded pair").attach;
        let entry = (record.events.iter_mut()).find(|event| event.seq == last);
        entry.expect("the pinned attach").kind = EventKind::Ended;
    });
    let written = Store::write(&mut fleet.store.clone(), &key, &end);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    let drop = replaced(&fleet, &|record| {
        record.pairs.pop();
    });
    let dropped = Store::write(&mut store_of(&fleet, hosts.1), &key, &drop);
    assert!(matches!(dropped, Outcome::Committed(_)), "{dropped:?}");
    view(&mut deposed);
    view(&mut serving);
    let write = replaced(&fleet, &|_| {});
    let written = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    view(&mut serving);
    let joint = |fleet: &Fleet<'_>, host| {
        let write = replaced(fleet, &|_| {});
        let written = Store::write(&mut fleet.store.clone(), &key, &write);
        assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
        *fleet.tallied.borrow_mut().entry(key).or_default() += 1;
        let keys = [key, Key::Shard(shard)];
        let read = Store::read_all(&mut store_of(fleet, host), &keys);
        let held = keys.map(|key| fleet.store.0.borrow().current(&key).cloned());
        assert!(held.iter().all(Option::is_some), "{held:?}");
        assert_eq!(read, held.map(Ok), "both records, in order");
    };
    joint(&fleet, hosts.0);
    joint(&fleet, hosts.1);
    fleet.round = fleet.host_start + 50;
    let live: Live<'_> = (0..fleet.cells.len()).map(|_| None).collect();
    let mut sampled = fleet.sample(&live, at);
    sampled.deposed = 1;
    let episode = super::Episode {
        dropped: false,
        before: vec![sampled],
        due: Vec::new(),
    };
    let read = |fleet: &Fleet<'_>, host, key: Key| {
        let read = Store::read(&mut store_of(fleet, host), &key);
        assert!(read.is_ok(), "{key:?}: {read:?}");
    };
    for _ in 0..2 {
        view(&mut serving);
    }
    match more {
        More::ServingJoint => joint(&fleet, hosts.0),
        _ => view(&mut serving),
    }
    match more {
        More::DeposedJoint => {
            joint(&fleet, hosts.1);
            read(&fleet, hosts.1, Key::Shard(shard));
        }
        _ => view(&mut deposed),
    }
    match more {
        More::Nothing | More::ServingJoint | More::DeposedJoint => {}
        More::ServingShardRead => read(&fleet, hosts.0, Key::Shard(shard)),
        More::ServingDrop => {
            Store::write(&mut store_of(&fleet, hosts.0), &key, &drop);
        }
        More::DeposedView => view(&mut deposed),
        More::DeposedOtherRecord => read(&fleet, hosts.1, Key::Replacement(shard)),
        More::DeposedDrop => {
            Store::write(&mut store_of(&fleet, hosts.1), &key, &drop);
        }
    }
    fleet.round += 9;
    fleet.watch(&live, &episode);
    let [(watch, _)] = fleet.watched[..] else {
        panic!("one watch: {:?}", fleet.watched);
    };
    assert!(!watch.requested, "{watch:?}");
    watch
}

/// The serving tenure's three views and the deposed tenure's one view pass. An extra shard read by the serving
/// tenure triggers `VIEW_READS`, and one call of both records behind a new version of the volume record with
/// its shard record kept triggers `VIEW_JOINT`; a drop of an ended pair by the serving tenure passes. Such a call of the
/// deposed tenure with one more shard read counts for that tenure alone and passes. A second view, a read of
/// another record or a drop of an ended pair by the deposed tenure triggers `DEPOSED_VIEWS`.
#[test]
fn control_one_request_more_beside_a_deposed_owner_s_last_view_fails_the_part_that_sent_it() {
    let judged = |watch: oracles::Watched| {
        let judged = oracles::Watched {
            moved: false,
            waits: None,
            ..watch
        };
        oracles::untouched(&[judged], &[(watch.shard, true)], 1)
    };
    let once = oracles::DeposedViews {
        tenures: 1,
        volume: 1,
        shard: 1,
        other: 0,
        writes: 0,
        moved: 0,
    };
    let watch = watched_beside_a_deposed_view(More::Nothing);
    let views = watch.views;
    let serving = (views.volume, views.shard, views.other, views.moved);
    assert_eq!((serving, views.rounds), ((3, 3, 0, 0), 9), "{views:?}");
    assert_eq!(views.deposed, once);
    assert_eq!(judged(watch), Verdict::Pass);

    let watch = watched_beside_a_deposed_view(More::ServingDrop);
    let views = watch.views;
    assert_eq!((views.drops, views.writes, views.deposed), (1, 0, once));
    assert_eq!(judged(watch), Verdict::Pass);

    let watch = watched_beside_a_deposed_view(More::ServingShardRead);
    assert_eq!((watch.views.shard, watch.views.deposed), (4, once));
    assert_eq!(judged(watch).rule(), Some(oracles::VIEW_READS));

    let watch = watched_beside_a_deposed_view(More::ServingJoint);
    let views = watch.views;
    let serving = (views.volume, views.shard, views.other, views.moved);
    assert_eq!((serving, views.deposed), ((3, 3, 0, 1), once));
    let joint = "an untouched shard's record views held a joint call that found a new version of the volume record";
    assert_eq!(judged(watch).rule(), Some(joint));

    let watch = watched_beside_a_deposed_view(More::DeposedJoint);
    let views = watch.views;
    let serving = (views.volume, views.shard, views.other, views.moved);
    let again = oracles::DeposedViews {
        shard: 2,
        moved: 1,
        ..once
    };
    assert_eq!((serving, views.deposed), ((3, 3, 0, 0), again));
    assert_eq!(judged(watch), Verdict::Pass);

    let apart = "an untouched shard's deposed tenures made requests other than one record view each at most: one volume-record and one shard-record read, and one shard-record read more behind a version of the volume record new to the tenure";
    let watch = watched_beside_a_deposed_view(More::DeposedView);
    let twice = oracles::DeposedViews {
        volume: 2,
        shard: 2,
        ..once
    };
    assert_eq!((watch.views.shard, watch.views.deposed), (3, twice));
    assert_eq!(judged(watch).rule(), Some(apart));

    let watch = watched_beside_a_deposed_view(More::DeposedOtherRecord);
    let other = oracles::DeposedViews { other: 1, ..once };
    assert_eq!((watch.views.other, watch.views.deposed), (0, other));
    assert_eq!(judged(watch).rule(), Some(apart));

    let watch = watched_beside_a_deposed_view(More::DeposedDrop);
    let wrote = oracles::DeposedViews { writes: 1, ..once };
    assert_eq!((watch.views.drops, watch.views.deposed), (0, wrote));
    assert_eq!(judged(watch).rule(), Some(apart));
}
