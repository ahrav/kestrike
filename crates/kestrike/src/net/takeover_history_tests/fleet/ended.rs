//! `Case::ended` selects how the event affects the host's reservation-table entries: `None` preserves them,
//! `Removed` deletes them, and `Unheld` clears their holder flags.

use std::cell::RefCell;

use crate::failover::evidence::Pair;
use crate::failover::records::{Host, VolumeId};
use crate::storage::Readiness;

use super::hosts::Up;
use super::{Cell, Fleet, Live};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    Removed,
    Unheld,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Case {
    pub(crate) ended: Option<Ended>,
    pub(crate) detach: Option<(usize, u64)>,
    pub(crate) observe: u64,
    pub(crate) silent: bool,
    pub(crate) armed: Option<u64>,
    pub(crate) event: Option<u64>,
    pub(crate) done: Option<u64>,
    pub(crate) removed: Vec<(usize, bool)>,
    pub(crate) target: Option<(VolumeId, Host)>,
    pub(crate) flips: Vec<usize>,
    pub(crate) tables: Vec<String>,
    pub(crate) trace: Vec<String>,
    pub(crate) last: String,
}

thread_local! {
    pub(crate) static CASE: RefCell<Option<Case>> = const { RefCell::new(None) };
}

fn with<T>(read: impl FnOnce(&mut Case) -> T) -> Option<T> {
    CASE.with(|case| case.borrow_mut().as_mut().map(read))
}

pub(super) fn absent(volume: VolumeId, host: Host) -> bool {
    with(|case| case.target == Some((volume, host))).unwrap_or(false)
}

pub(super) fn silent() -> bool {
    with(|case| case.silent).unwrap_or(false)
}

fn pairs_of(cell: &Cell, member: usize) -> Vec<Pair> {
    let mut pairs = Vec::new();
    if cell.placement.owner == member {
        pairs.push(cell.pair);
    }
    if cell.placement.standby == member {
        pairs.push(cell.standby_pair);
    }
    let later = cell.third.iter().chain(cell.enrolled.iter());
    pairs.extend(
        later
            .filter(|(of, ..)| *of == member)
            .map(|(_, pair, _)| *pair),
    );
    pairs
}

fn release(cell: &Cell, pairs: &[Pair], form: Ended) -> Option<bool> {
    let mut table = cell.world.reservation.borrow_mut();
    let of = |pair: &Pair| pairs.contains(pair);
    let registered = table.entries.iter().any(|entry| of(&entry.pair));
    let held = (table.entries.iter()).any(|entry| entry.holder && of(&entry.pair));
    match form {
        Ended::Removed => table.entries.retain(|entry| !of(&entry.pair)),
        Ended::Unheld => {
            for entry in table.entries.iter_mut().filter(|entry| of(&entry.pair)) {
                entry.holder = false;
            }
        }
    }
    if held {
        table.rtype = 0;
    }
    registered.then_some(held)
}

fn table_of(cell: &Cell, members: usize) -> String {
    let table = cell.world.reservation.borrow();
    let member = |pair: &Pair| {
        let found = (0..members).find(|member| pairs_of(cell, *member).contains(pair));
        found.map_or("?".to_owned(), |member| member.to_string())
    };
    let holder = table.entries.iter().find(|entry| entry.holder);
    let holder = holder.map_or("-".to_owned(), |entry| member(&entry.pair));
    let all: Vec<String> = (table.entries.iter())
        .map(|entry| member(&entry.pair))
        .collect();
    format!("{holder}[{}]t{}", all.join(","), table.rtype)
}

impl Fleet<'_> {
    pub(super) fn ended_open(&self) -> bool {
        let open = with(|case| match (case.armed, case.done) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(_), Some(done)) => self.round < done,
        });
        open.unwrap_or(false)
    }

    pub(super) fn ended_done(&self) -> bool {
        let done = with(|case| case.done.is_some_and(|done| self.round >= done));
        done.unwrap_or(false)
    }

    fn ended_event(&mut self, live: &Live<'_>, round: u64) {
        let Some((detach, ended)) = with(|case| (case.detach, case.ended)) else {
            return;
        };
        let members = self.topology.members.len();
        match detach {
            None => {
                if self.hosts[0].up == Up::Running {
                    return;
                }
                let mut removed = Vec::new();
                if let Some(form) = ended {
                    for (at, cell) in self.cells.iter().enumerate() {
                        if let Some(held) = release(cell, &pairs_of(cell, 0), form) {
                            removed.push((at, held));
                        }
                    }
                }
                with(|case| {
                    case.trace
                        .push(format!("round {round}: host 0 lost, removed {removed:?}"));
                    case.removed = removed;
                    case.event = Some(round);
                    case.done = Some(round + case.observe);
                });
            }
            Some((at, lead)) => {
                let due = with(|case| case.armed.is_some_and(|armed| round >= armed + lead));
                if due != Some(true) {
                    return;
                }
                let member = self.cells[at].placement.owner;
                let (volume, pair) = (self.cells[at].placement.volume, self.cells[at].pair);
                let of = self.topology.members[member];
                let zone = self.zone_of(at);
                let double = self.double(zone).expect("the case's zone double");
                let reply = double.detached(volume, of.instance);
                let held = ended.and_then(|form| release(&self.cells[at], &[pair], form));
                let table = table_of(&self.cells[at], members);
                let serving = live[at].as_ref().filter(|serving| serving.own == pair);
                let gone = serving.is_some();
                if let Some(serving) = serving {
                    serving.control.set_gone();
                }
                with(|case| {
                    case.trace.push(format!(
                        "round {round}: detached, reply {reply:?}, removed {held:?}, table {table}, device gone {gone}"
                    ));
                    case.removed = held.map(|held| (at, held)).into_iter().collect();
                    case.target = Some((volume, of.host));
                    case.event = Some(round);
                    case.done = Some(round + case.observe);
                });
            }
        }
    }

    pub(super) fn ended_round(&mut self, live: &mut Live<'_>) {
        if with(|_| ()).is_none() {
            return;
        }
        let round = self.round;
        if with(|case| case.armed.is_none()) == Some(true) {
            if self.hosts.is_empty() || !super::hosts::booted(self) {
                return;
            }
            with(|case| case.armed = Some(round));
        }
        if with(|case| case.event.is_none()) == Some(true) {
            self.ended_event(live, round);
        }
        let members = self.topology.members.len();
        let ups: String = (self.hosts.iter())
            .map(|host| match host.up {
                Up::Running => 'r',
                Up::Paused => 'p',
                Up::Down => 'd',
            })
            .collect();
        let (mut parts, mut tables, mut flips) = (Vec::new(), Vec::new(), Vec::new());
        for (cell, serving) in live.iter().enumerate().take(self.cells.len()) {
            let record = self.record_now(cell);
            let serving = serving.as_ref();
            let stands = serving.is_some_and(|serving| serving.duty_exit.is_none());
            let ready = serving.is_some_and(|serving| {
                serving.rising.is_none() && serving.owner.readiness() == Readiness::Live
            });
            let requests = self.cells[cell].flip_requests;
            let state = match (serving.is_some(), stands, ready) {
                (false, ..) => "none",
                (true, false, _) => "ended",
                (true, true, false) => "rising",
                (true, true, true) => "live",
            };
            let table = table_of(&self.cells[cell], members);
            parts.push(format!(
                "s{cell} {}/{}/{:?}/{requests}/{state}/{table}",
                record.owner.get(),
                record.attempts,
                record.standby.map(Host::get),
            ));
            tables.push(table);
            flips.push(requests);
        }
        let line = format!("hosts {ups} | {}", parts.join(" "));
        with(|case| {
            if case.event.is_some() && case.done.is_some_and(|done| round < done) {
                case.tables = tables;
                case.flips = flips;
            }
            if case.last != line {
                case.trace.push(format!("round {round}: {line}"));
                case.last = line;
            }
        });
    }
}
