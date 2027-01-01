//! The module replays the five committed traces of `quint/siblings.qnt` against a drive that lends its two ranges, over
//! the scripted native layer.
//!
//! The read that a stop holds open is no step of the model. The driver submits it itself and counts it beside the owed
//! writes by a tally of its own. A read lands no write.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::*;
use crate::replay_trace::{self, Trace, fixtures};

const MODEL: &[u8] = include_bytes!("../../../../../../../quint/siblings.qnt");
const ST: &str = "siblingsCase::siblings::st";
const TRACES: [(&str, &str); 5] = fixtures!(
    "siblings_replay_fixtures";
    "restart_beside_sibling",
    "undrained_ends_process",
    "kill_then_two_tenures",
    "loss_stops_both",
    "stuck_owner_kept",
);
const ACTIONS: [&str; 16] = [
    "complete", "connect", "disable", "end", "giveUp", "hit", "keep", "kill", "land", "lose",
    "outlived", "overdue", "poll", "start", "stop", "submit",
];
const OPEN_READ: u64 = 7;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
struct Write {
    id: u64,
    unit: u64,
    landed: bool,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct Modeled {
    owner: String,
    word: String,
    tenure: u64,
    owed: usize,
    writes: BTreeSet<Write>,
    heard: bool,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct State {
    ranges: BTreeMap<usize, Modeled>,
    ctrl: String,
    proc: String,
}

impl State {
    fn lends(&self, range: &Modeled) -> bool {
        let free = ["down", "quiet"].contains(&range.word.as_str());
        free && range.owed == 0 && self.proc == "running" && self.ctrl == "up"
    }

    fn waits(&self) -> bool {
        let calling = ["serving", "stopping", "overdue"];
        (self.ranges.values()).any(|range| calling.contains(&range.word.as_str()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Planned,
    Dropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    None,
    LendAheadOfDrain,
    DisableBesideLent,
    StoreOfOlderTenure,
}

struct Replay {
    name: String,
    stop: Stop,
    plant: Plant,
    drive: Option<Lender>,
    owners: [Option<Owner>; 2],
    earlier: [Option<Owner>; 2],
    tenures_ahead: [u64; 2],
    reads: [usize; 2],
    sent: BTreeMap<(usize, u64), usize>,
    unfreed: Option<usize>,
    now: u64,
}

fn same<T: PartialEq + std::fmt::Debug>(what: &str, seen: T, model: T) -> Result<(), String> {
    let agrees = seen == model;
    agrees
        .then_some(())
        .ok_or_else(|| format!("{what}: {seen:?}, the model {model:?}"))
}

fn completes(count: usize) {
    finish();
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(count));
    stall();
}

impl Replay {
    fn over(name: String, stop: Stop, plant: Plant) -> Self {
        let drive = Some(lender(&name));
        stall();
        Self {
            name,
            stop,
            plant,
            drive,
            owners: [None, None],
            earlier: [None, None],
            tenures_ahead: [0; 2],
            reads: [0; 2],
            sent: BTreeMap::new(),
            unfreed: None,
            now: 0,
        }
    }

    fn phase(&self, at: usize, range: &Modeled) -> Result<SeatPhase, String> {
        Ok(match (range.word.as_str(), self.stop) {
            ("down", _) => SeatPhase::Free,
            ("serving", _) => SeatPhase::Lent,
            ("stopping", Stop::Planned) => SeatPhase::Stopping,
            ("stopping", Stop::Dropped) => SeatPhase::Ended,
            ("overdue", Stop::Planned) => SeatPhase::Overdue,
            ("quiet", _) if range.owed > 0 => SeatPhase::Quiet,
            ("quiet", _) if self.unfreed == Some(at) => SeatPhase::Drained,
            ("quiet", _) => SeatPhase::Free,
            (word, stop) => return Err(format!("no phase for {word} behind {stop:?}")),
        })
    }

    fn agree(&mut self, model: &State) -> Result<(), String> {
        for (&at, range) in &model.ranges {
            let phase = self.phase(at, range)?;
            let Some(drive) = &mut self.drive else {
                return Ok(());
            };
            let word = drive.shared.phases[at].load(Ordering::Acquire);
            same(
                &format!("the word of range {at}"),
                (drive.shared.phase(at), word >> 3),
                (phase, range.tenure - self.tenures_ahead[at]),
            )?;
            // SAFETY: no native call is in progress, and this thread alone uses the range's cell.
            let staging = unsafe { drive.ranges[at].slots.staging() };
            let open = staging.accepted() - staging.certified();
            same(
                &format!("the open commands of range {at}"),
                open,
                range.owed + self.reads[at],
            )?;
            if !model.lends(range) {
                let refused = drive.lend(at).is_err();
                same(&format!("a refused lend of range {at}"), refused, true)?;
            }
            if let Some(owner) = &mut self.owners[at] {
                if range.owner != "serving" {
                    let refused = owner.submit(true, 0, 0);
                    let gone = Err(RefusalReason::DeviceGone);
                    same(&format!("a submit of owner {at}"), refused, gone)?;
                }
                if range.heard {
                    same(&format!("the loss at owner {at}"), owner.disk.lost(), true)?;
                }
            }
        }
        let disabled = model.ctrl == "disabled";
        same(
            "the disable was sent",
            count(Call::Disconnect) > 0,
            disabled,
        )?;
        same(
            "a call that touches the controller",
            controller_calls() > 0,
            disabled,
        )
    }

    fn holder_turns(&mut self) -> Result<(), String> {
        let drive = self.drive.as_mut().ok_or("no drive")?;
        if self.plant == Plant::DisableBesideLent {
            let _ = drive.disk.quiesce();
        }
        let from = calls().len();
        let turned = drive.turn(self.now);
        let lends = matches!(turned, Turn::Lending | Turn::Closing);
        same("the holder's answer lends or closes", lends, true)?;
        let polls = [Call::Poll, Call::Failed];
        let quiet = calls()[from..].iter().all(|call| polls.contains(call));
        let made = calls().len() - from;
        let ended = self.stop == Stop::Dropped;
        same(
            "a quiet turn of the holder",
            quiet && (ended || made == 0),
            true,
        )?;
        self.unfreed = None;
        Ok(())
    }

    fn act(&mut self, action: &str, arguments: &[&str], behind: &State) -> Result<(), String> {
        let at = arguments.first().map_or(Ok(0), |at| at.parse::<usize>());
        let at = at.map_err(|error| format!("{action}: {error}"))?;
        let range = behind.ranges.get(&at).ok_or("no such range")?;
        let slot = arguments.get(1).map(|slot| slot.parse::<u64>());
        let slot = slot
            .transpose()
            .map_err(|error| format!("{action}: {error}"))?;
        match action {
            "kill" => {
                std::mem::forget(self.drive.take());
                std::mem::forget(std::mem::take(&mut self.owners));
                std::mem::forget(std::mem::take(&mut self.earlier));
                return Ok(());
            }
            "land" => {
                let write = slot.and_then(|slot| self.sent.get(&(at, slot)));
                let write = *write.ok_or("no such write")?;
                let block = SCRIPT.with_borrow(|script| script.submits[write].lba);
                let landed = range.writes.iter().find(|write| Some(write.id) == slot);
                let landed = landed.filter(|write| write.landed).ok_or("no landing")?;
                return same(
                    "the range a write lands in",
                    block * 512 / SLICE,
                    landed.unit,
                );
            }
            "connect" => {
                self.name.push_str("-next");
                self.drive = Some(lender(&self.name));
                stall();
                self.tenures_ahead = [0, 1].map(|at| behind.ranges[&at].tenure);
                self.reads = [0; 2];
                self.sent.clear();
                self.now = 0;
                return Ok(());
            }
            _ => {}
        }
        let drive = self.drive.as_mut().ok_or("no drive")?;
        match action {
            "start" => {
                let next = owner(drive, at);
                self.earlier[at] = self.owners[at].replace(next);
                return Ok(());
            }
            "lose" => {
                SCRIPT.with_borrow_mut(|script| script.requested = true);
                return Ok(());
            }
            "overdue" => {
                self.now += DRAIN_BOUND_US;
                return same("the bound", drive.turn(self.now), Turn::Closing);
            }
            "keep" => {
                self.now += DRAIN_BOUND_US;
                return same("the second bound", drive.turn(self.now), Turn::Kept);
            }
            "disable" => {
                self.now += stopped_within(drive, self.now);
                self.unfreed = None;
                return Ok(());
            }
            "end" => return self.end(behind),
            _ => {}
        }
        match (action, &mut self.owners[at]) {
            ("submit", Some(owner)) => {
                let new = |write: &&Write| !self.sent.contains_key(&(at, write.id));
                let write = range.writes.iter().find(new).ok_or("no new write")?;
                same("a submit", owner.submit(true, write.id, 0), Ok(()))?;
                let sent = SCRIPT.with_borrow(|script| script.submits.len() - 1);
                self.sent.insert((at, write.id), sent);
            }
            ("complete", owner) if arguments.last() == Some(&"\"success\"") => {
                let slot = slot.ok_or("no slot")?;
                completes(1);
                match owner {
                    Some(owner) if range.owner == "serving" => {
                        same("a completion", owner.pick(1), vec![(slot, 0)])?;
                    }
                    Some(owner) => {
                        same("a stop", owner.disk.quiesce(), QuiesceStatus::Pending)?;
                    }
                    None => same("a turn", drive.turn(self.now), Turn::Lending)?,
                }
                self.sent.remove(&(at, slot)).ok_or("no such write")?;
            }
            ("hit", Some(owner)) => same("a loss ahead of a hit", owner.disk.lost(), false)?,
            ("stop", stopping) => {
                let owner = stopping.as_mut().ok_or("no owner")?;
                same("a read", owner.submit(false, OPEN_READ, 1), Ok(()))?;
                same("a pick", owner.pick(1), vec![])?;
                self.reads[at] = 1;
                match self.stop {
                    Stop::Planned => {
                        same("a stop", owner.disk.quiesce(), QuiesceStatus::Pending)?;
                    }
                    Stop::Dropped => {
                        let Owner { disk, pages, .. } = stopping.take().ok_or("no owner")?;
                        Box::leak(pages);
                        drop(disk);
                    }
                }
                if self.plant == Plant::LendAheadOfDrain {
                    let stopping = [SeatPhase::Stopping];
                    drive.shared.turn(at, None, &stopping, SeatPhase::Free);
                    let _ = drive.shared.lend(at);
                }
            }
            ("poll", Some(owner)) => {
                for _ in 0..super::super::super::PICKS_PER_REMOVAL_READ {
                    same("a pick", owner.pick(1), vec![])?;
                    if owner.disk.lost() {
                        break;
                    }
                }
            }
            ("giveUp", Some(owner)) if range.owed > 0 => {
                same("a stop", owner.disk.quiesce(), QuiesceStatus::Pending)?;
                same("a stop proof", owner.disk.stop_proof().is_some(), false)?;
            }
            ("giveUp", owner) => {
                completes(1);
                self.reads[at] = 0;
                let proven = match owner {
                    Some(owner) => {
                        same("a stop", owner.disk.quiesce(), QuiesceStatus::Stopped)?;
                        self.unfreed = Some(at);
                        owner.disk.stop_proof()
                    }
                    None => {
                        same("a turn", drive.turn(self.now), Turn::Lending)?;
                        drive.ended_proof(at)
                    }
                };
                same("a stop proof", proven.is_some(), true)?;
            }
            ("outlived", _) if self.stop == Stop::Dropped => {
                same("an earlier driver", self.earlier[at].is_some(), false)?;
            }
            ("outlived", _) => {
                let mut earlier = self.earlier[at].take().ok_or("no earlier driver")?;
                for phase in [SeatPhase::Stopping, SeatPhase::Quiet, SeatPhase::Drained] {
                    let stored = earlier.disk.holder.turned(phase);
                    same("a store of the earlier tenure", stored, false)?;
                }
                same("a stop", earlier.disk.quiesce(), QuiesceStatus::Stopped)?;
                same("a pick", earlier.pick(1), vec![])?;
                drop(earlier.disk);
                if self.plant == Plant::StoreOfOlderTenure {
                    let drained = SeatPhase::Drained;
                    drive.shared.turn(at, None, &CALLING, drained);
                }
            }
            _ => return Err(format!("no call for {action} {arguments:?}")),
        }
        Ok(())
    }

    fn end(&mut self, behind: &State) -> Result<(), String> {
        for (&at, range) in &behind.ranges {
            let Some(owner) = &mut self.owners[at] else {
                continue;
            };
            same("a stop", owner.disk.quiesce(), QuiesceStatus::Stopped)?;
            if range.owed > 0 {
                same("a stop proof", owner.disk.stop_proof().is_some(), true)?;
            }
        }
        let drive = self.drive.take().ok_or("no drive")?;
        let detached = drive.detach(&Unregistered::scripted());
        same("a detach", detached.is_ok(), true)
    }
}

fn replay(name: &str, stop: Stop, plant: Plant) -> Result<BTreeSet<String>, String> {
    let (_, json) = (TRACES.iter().find(|(trace, _)| *trace == name)).ok_or("no such trace")?;
    let Trace { states, meta } = replay_trace::opened::<u64>(json, MODEL, "siblings")?;
    let recipe = meta["recipe"].as_array().ok_or("fixture recipe")?;
    let recipe: Option<Vec<&str>> = recipe.iter().map(Value::as_str).collect();
    let recipe = recipe.filter(|recipe| recipe.len() + 1 == states.len());
    let recipe = recipe.ok_or("fixture recipe")?;
    let mut replay = Replay::over(format!("siblings-{name}-{stop:?}-{plant:?}"), stop, plant);
    let mut taken = BTreeSet::new();
    let steps = std::iter::once(None).chain(recipe.into_iter().map(Some));
    for (at, (entry, state)) in steps.zip(&states).enumerate() {
        let model: State = itf::from_value(state[ST].clone())
            .map_err(|error| format!("state {at}: the model's state: {error}"))?;
        let mut step = || {
            if let Some(entry) = entry {
                let (action, arguments) = entry.split_once('(').unwrap_or((entry, ")"));
                same("the action", &state["mbt::actionTaken"], &action.into())?;
                let arguments = arguments.strip_suffix(')').ok_or("fixture recipe")?;
                let arguments: Vec<&str> =
                    (arguments.split(", ").filter(|one| !one.is_empty())).collect();
                taken.insert(action.to_owned());
                replay.act(action, &arguments, &model)?;
            }
            replay.agree(&model)?;
            if model.proc == "running" && model.waits() {
                replay.holder_turns()?;
                replay.agree(&model)?;
            }
            Ok(())
        };
        step()
            .map_err(|error: String| format!("state {at}, {}: {error}", entry.unwrap_or("init")))?;
    }
    Ok(taken)
}

#[test]
fn each_history_of_the_model_runs_on_the_drive_and_together_they_take_each_action() {
    let mut taken = BTreeSet::new();
    for (name, _) in TRACES {
        let replayed = replay(name, Stop::Planned, Plant::None);
        taken.extend(replayed.unwrap_or_else(|error| panic!("{name}: {error}")));
    }
    assert!(taken.iter().map(String::as_str).eq(ACTIONS), "{taken:?}");
}

#[test]
fn a_restart_beside_a_sibling_runs_with_the_holder_s_poll_in_a_dropped_driver_s_place() {
    let replayed = replay("restart_beside_sibling", Stop::Dropped, Plant::None);
    assert!(replayed.is_ok(), "{replayed:?}");
}

#[test]
fn negative_control_a_lend_ahead_of_the_drain_fails_at_the_stop() {
    assert_eq!(
        replay(
            "restart_beside_sibling",
            Stop::Planned,
            Plant::LendAheadOfDrain
        ),
        Err("state 4, stop(0): the word of range 0: (Lent, 2), the model (Stopping, 1)".into())
    );
}

#[test]
fn negative_control_a_disable_beside_a_lent_range_fails_at_the_first_lend() {
    assert_eq!(
        replay(
            "undrained_ends_process",
            Stop::Planned,
            Plant::DisableBesideLent
        ),
        Err("state 1, start(0): the disable was sent: true, the model false".into())
    );
}

#[test]
fn negative_control_a_store_of_an_older_tenure_s_driver_fails_behind_the_next_lend() {
    assert_eq!(
        replay(
            "restart_beside_sibling",
            Stop::Planned,
            Plant::StoreOfOlderTenure
        ),
        Err("state 10, outlived(0): the word of range 0: (Drained, 2), the model (Lent, 2)".into())
    );
}
