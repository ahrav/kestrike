//! `Case::ended` selects what the case's event does to the host's registrations in the cells' reservation tables.

use std::cell::RefCell;

use crate::failover::evidence::Pair;
use crate::failover::records::{Host, VolumeId};
use crate::storage::Readiness;

use super::hosts::Up;
use super::{Cell, Fleet, Live};

/// `(cell, host, attempts, round)`.
pub(crate) type Seen = Vec<(usize, u64, u32, u64)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The registrant rows leave the table.
    Removed,
    /// The rows stay and hold nothing.
    Unheld,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Case {
    /// `None` keeps every registration.
    pub(crate) ended: Option<Ended>,
    /// `(cell, lead)`: the event is a detach of the cell's boot owner `lead` rounds after boot. `None`: the event is
    /// the scenario's loss of member 0.
    pub(crate) detach: Option<(usize, u64)>,
    pub(crate) observe: u64,
    /// `Some(n)` schedules `Fleet::ended_acquire` for `n` rounds after the event. `None` skips the call.
    pub(crate) acquire: Option<u64>,
    /// `(cell, host)` for each table the stand-in wrote.
    pub(crate) acquired: Vec<(usize, u64)>,
    pub(crate) acquired_at: Option<u64>,
    /// `(cell, length)`: the length of each written table's command log at the stand-in.
    pub(crate) logged: Vec<(usize, usize)>,
    /// The commands each written table logged after the stand-in, less the Reports that follow the third command.
    pub(crate) behind: Vec<Vec<&'static str>>,
    pub(crate) armed: Option<u64>,
    pub(crate) event: Option<u64>,
    pub(crate) done: Option<u64>,
    /// `(cell, held)`.
    pub(crate) removed: Vec<(usize, bool)>,
    pub(crate) target: Option<(VolumeId, Host, Pair)>,
    pub(crate) breaks: Vec<String>,
    pub(crate) refused: u32,
    pub(crate) owners: Seen,
    pub(crate) lives: Seen,
    pub(crate) not_live: Vec<u32>,
    pub(crate) flips: Vec<usize>,
    pub(crate) tables: Vec<String>,
    /// The detached attachment at the last round read: its listing, its host's latest entry and the record's standby.
    pub(crate) end: String,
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
    let absent = with(|case| {
        let absent = (case.target).is_some_and(|(of, by, _)| (of, by) == (volume, host));
        case.refused += u32::from(absent);
        absent
    });
    absent.unwrap_or(false)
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

/// Returns `Some(held)` when `cell`'s table held a registration of `pairs`.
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
                let before = double.breaks.len();
                let reply = double.detached(volume, of.instance);
                let breaks = double.breaks[before..].to_vec();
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
                    case.target = Some((volume, of.host, pair));
                    case.breaks = breaks;
                    case.event = Some(round);
                    case.done = Some(round + case.observe);
                });
            }
        }
    }

    fn ended_acquire(&mut self, round: u64) {
        use crate::failover::evidence::Registrant;
        use crate::host::{Exit, Rerun};
        let due = with(|case| {
            let due = case.event?.saturating_add(case.acquire?);
            (case.acquired_at.is_none() && round >= due).then(|| case.removed.clone())
        });
        let Some(emptied) = due.flatten() else {
            return;
        };
        let mut acquired = Vec::new();
        for (at, _) in emptied {
            let owner = self.record_now(at).owner;
            let member = self.member_of(owner).expect("the record's owner");
            let Some((pair, _)) = self.cells[at].local_of(member) else {
                continue;
            };
            {
                let mut table = self.cells[at].world.reservation.borrow_mut();
                let next = table.entries.iter().map(|entry| entry.cntlid).max();
                let cntlid = next.unwrap_or(0) + 1;
                match table.entries.iter_mut().find(|entry| entry.pair == pair) {
                    Some(entry) => entry.holder = true,
                    None => table.entries.push(Registrant {
                        cntlid,
                        pair,
                        holder: true,
                    }),
                }
                table.rtype = 2;
            }
            self.queue_rerun(at, member, &Exit::Rerun(Rerun::Withdrawn), false);
            acquired.push((at, owner.get()));
        }
        let logged: Vec<(usize, usize)> = (acquired.iter())
            .map(|&(at, _)| (at, self.cells[at].world.reservation.borrow().log.len()))
            .collect();
        with(|case| {
            case.logged = logged;
            case.trace
                .push(format!("round {round}: stand-in acquired {acquired:?}"));
            case.acquired = acquired;
            case.acquired_at = Some(round);
        });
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
            let cells = self.cells.len();
            with(|case| {
                case.armed = Some(round);
                case.not_live = vec![0; cells];
                case.flips = vec![0; cells];
            });
        }
        if with(|case| case.event.is_none()) == Some(true) {
            self.ended_event(live, round);
        }
        self.ended_acquire(round);
        let members = self.topology.members.len();
        let ups: String = (self.hosts.iter())
            .map(|host| match host.up {
                Up::Running => 'r',
                Up::Paused => 'p',
                Up::Down => 'd',
            })
            .collect();
        let mut cells = Vec::new();
        let mut parts = Vec::new();
        let mut tables = Vec::new();
        for cell in 0..self.cells.len() {
            let record = self.record_now(cell);
            let by = self.topology.members[self.cells[cell].holder].host.get();
            let serving = live[cell].as_ref();
            let stands = serving.is_some_and(|serving| serving.duty_exit.is_none());
            let ready = serving.is_some_and(|serving| {
                serving.rising.is_none() && serving.owner.readiness() == Readiness::Live
            });
            let flips = self.cells[cell].flip_requests;
            let state = match (serving.is_some(), stands, ready) {
                (false, ..) => "none",
                (true, false, _) => "ended",
                (true, true, false) => "rising",
                (true, true, true) => "live",
            };
            let table = table_of(&self.cells[cell], members);
            parts.push(format!(
                "s{cell} {}/{}/{:?}/{flips}/{state}/{table}",
                record.owner.get(),
                record.attempts,
                record.standby.map(Host::get),
            ));
            tables.push(table);
            let live = stands && ready;
            cells.push((record.owner.get(), record.attempts, by, live, flips));
        }
        let detached = with(|case| case.detach.map(|(at, _)| at)).flatten();
        let end = detached.map(|at| {
            let member = self.cells[at].placement.owner;
            let of = self.topology.members[member];
            let volume = self.cells[at].placement.volume;
            let zone = self.zone_of(at);
            let double = self.double(zone).expect("the case's zone double");
            let listed = (double.volumes.iter()).find(|listed| listed.volume == volume);
            let shown = listed.is_some_and(|listed| {
                let mut names = listed.attachments.iter();
                names.any(|name| name == of.instance.as_str())
            });
            let (_, events) = self.volume_read(at);
            let kind = events.latest(of.host).map(|(_, event)| event.kind);
            let enrolled = events.enrolled(of.host).is_some();
            let standby = self.record_now(at).standby.map(Host::get);
            format!("listed {shown} entry {kind:?} enrolled {enrolled} standby {standby:?}")
        });
        let logged = with(|case| case.logged.clone()).unwrap_or_default();
        let behind_now: Vec<Vec<&'static str>> = (logged.iter())
            .map(|&(at, from)| {
                let table = &self.cells[at].world.reservation;
                let all = super::owners::commands_since(table, from);
                let later = all.iter().skip(3).filter(|name| **name != "report");
                all.iter().take(3).chain(later).copied().collect()
            })
            .collect();
        let line = format!("hosts {ups} | {}", parts.join(" "));
        with(|case| {
            let behind = case.event.is_some() && case.done.is_some_and(|done| round < done);
            for (cell, &(owner, tries, by, live, flips)) in cells.iter().enumerate() {
                if !behind {
                    continue;
                }
                let new = |seen: &Seen, host: u64| {
                    let mut seen = seen.iter();
                    !seen.any(|&(of, held, at, _)| (of, held, at) == (cell, host, tries))
                };
                if new(&case.owners, owner) {
                    case.owners.push((cell, owner, tries, round));
                }
                case.not_live[cell] += u32::from(!live);
                case.flips[cell] = flips;
                if live && new(&case.lives, by) {
                    case.lives.push((cell, by, tries, round));
                }
            }
            if behind {
                case.behind = behind_now;
                case.tables = tables;
                case.end = end.unwrap_or_default();
            }
            if case.last != line {
                case.trace.push(format!("round {round}: {line}"));
                case.last = line;
            }
        });
    }
}
