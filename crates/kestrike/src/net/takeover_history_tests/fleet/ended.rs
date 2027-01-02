//! `Case::ended` selects how the event affects the host's reservation-table entries: `None` preserves them,
//! `Removed` deletes them, and `Unheld` clears their holder flags.

use std::cell::RefCell;

use crate::failover::evidence::Pair;
use crate::failover::records::{Host, VolumeId};
use crate::failover::report::VolumeEntry;
use crate::failover::serving::Cause;
use crate::failover::zone_loop::tests::world::{AttachFault, Event, World as ZoneDouble};
use crate::host::link::Status;
use crate::storage::Readiness;

use super::hosts::Up;
use super::{Cell, Fleet, Live};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    Removed,
    Unheld,
}

/// A host crash's effect on the host's registrations in the cells' reservation tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Boot {
    /// The crash removes the host's registrations.
    Crash,
    /// The host's registrations stand through the crash.
    Kept,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Case {
    pub(crate) ended: Option<Ended>,
    pub(crate) detach: Option<(usize, u64)>,
    /// With `detach`, the event ends the owner's registration. The owner's attachment, device and process remain
    /// live.
    pub(crate) live: bool,
    /// When `boot` is `Some`, the first host crash marks the event. Every host crash applies the selected `Boot`
    /// behavior.
    pub(crate) boot: Option<Boot>,
    pub(crate) handed: bool,
    /// The restart grace of every host agent, in rounds.
    pub(crate) grace: Option<u64>,
    /// The number of rounds the crashed host stays down in the restart scenario.
    pub(crate) down: Option<u64>,
    pub(crate) rerun: Option<u64>,
    /// The member the restart scenario crashes.
    pub(crate) member: Option<usize>,
    pub(crate) plain: bool,
    pub(crate) observe: u64,
    pub(crate) silent: bool,
    /// When true, [`renamed`] rewrites a status and its entry to [`other_volume`].
    pub(crate) renamed: bool,
    /// For `(cell, rounds)`, [`dropped`] clears the entry of `cell`'s status starting at round `event + rounds`.
    pub(crate) drops: Option<(usize, u64)>,
    pub(crate) unlisted: Option<(usize, usize, u64)>,
    /// For `(member, lead, rounds)`, [`cut`] returns `Some(member)`, [`loss_due`] takes `lead` as its lead when
    /// `unlisted` is `None`, and [`cut_due`] returns true from round `event + rounds`.
    pub(crate) cut: Option<(usize, u64, u64)>,
    pub(crate) unlanded: bool,
    pub(crate) owner_gone: bool,
    pub(crate) sync: Option<u64>,
    pub(crate) gone: bool,
    pub(crate) refused: u32,
    pub(crate) requested: usize,
    pub(crate) armed: Option<u64>,
    /// The round of the event.
    pub(crate) event: Option<u64>,
    pub(crate) done: Option<u64>,
    pub(crate) removed: Vec<(usize, bool)>,
    pub(crate) target: Option<(VolumeId, Host)>,
    /// Each entry has the form `(cell, owner, attempts, round)`.
    pub(crate) owners: Vec<(usize, u64, u32, u64)>,
    /// Each cell's count of rounds with no live endpoint.
    pub(crate) not_live: Vec<u32>,
    /// Each cell's count of rounds from the event through its last round with no live endpoint.
    pub(crate) through: Vec<u32>,
    /// Each cell's placed volume.
    pub(crate) volumes: Vec<VolumeId>,
    /// Each nomination records `(round, shard)`.
    pub(crate) nominated: Vec<(u64, u32)>,
    pub(crate) flips: Vec<usize>,
    /// [`closed`] records `(authority.withdrawal, detail)` when `authority.flip` is `Some`.
    pub(crate) retired: Vec<(Option<Cause>, String)>,
    pub(crate) tables: Vec<String>,
    pub(crate) trace: Vec<String>,
    pub(crate) last: String,
}

thread_local! {
    pub(crate) static CASE: RefCell<Option<Case>> = const { RefCell::new(None) };
}

impl Case {
    fn begin(&mut self, round: u64, cells: usize) {
        self.event = Some(round);
        self.done = Some(round.saturating_add(self.observe));
        self.not_live = vec![0; cells];
        self.through = vec![0; cells];
        self.flips = vec![0; cells];
    }
}

fn with<T>(read: impl FnOnce(&mut Case) -> T) -> Option<T> {
    CASE.with(|case| case.borrow_mut().as_mut().map(read))
}

pub(crate) fn refuse_armed(entry: &str) {
    let armed = CASE.with(|case| case.borrow().is_some());
    assert!(
        !armed,
        "an ended case is armed, and {entry} stands for a run under no case"
    );
}

pub(super) fn absent(volume: VolumeId, host: Host) -> bool {
    let absent = with(|case| {
        let absent = case.target == Some((volume, host)) && (case.unlisted.is_none() || case.gone);
        case.refused += u32::from(absent && case.unlisted.is_some());
        absent
    });
    absent.unwrap_or(false)
}

pub(super) fn loss_due(fleet: &Fleet<'_>) -> bool {
    let lead = with(|case| {
        let unlisted = case.unlisted.map(|(.., lead)| lead);
        Some((case.armed, unlisted.or(case.cut.map(|(_, lead, _)| lead))?))
    })
    .flatten();
    let due = lead.is_none_or(|(armed, lead)| armed.is_some_and(|at| fleet.round >= at + lead));
    super::hosts::booted(fleet) && due
}

pub(super) fn cut() -> Option<usize> {
    with(|case| case.cut.map(|(member, ..)| member)).flatten()
}

pub(super) fn cut_due(fleet: &Fleet<'_>) -> bool {
    let due = with(|case| {
        let (.., rounds) = case.cut?;
        Some(fleet.round >= case.event?.checked_add(rounds)?)
    });
    due.flatten().unwrap_or(false)
}

pub(super) fn closed(serving: &super::Serving<'_>, authority: &crate::storage::AuthorityReport) {
    if authority.flip.is_none() {
        return;
    }
    with(|case| {
        let detail = format!(
            "shard {} tenure {:?} state {:?} withdrawal {:?} registrants {:?} bring-up {:?}",
            serving.shard.get(),
            serving.tenure,
            authority.state,
            authority.withdrawal,
            authority.registrants,
            serving.risen,
        );
        case.retired.push((authority.withdrawal, detail));
    });
}

pub(super) fn silent() -> bool {
    with(|case| case.silent).unwrap_or(false)
}

pub(super) fn down() -> Option<u64> {
    with(|case| case.down).flatten()
}

pub(super) fn rerun() -> Option<u64> {
    with(|case| case.rerun).flatten()
}

pub(super) fn member() -> Option<usize> {
    with(|case| case.member).flatten()
}

pub(super) fn plain() -> bool {
    with(|case| case.plain).unwrap_or(false)
}

pub(super) fn grace() -> Option<u64> {
    let rounds = with(|case| case.grace).flatten()?;
    let grace = rounds.checked_mul(super::ROUND_US);
    Some(grace.expect("the case's restart grace, in rounds, fits a time in microseconds"))
}

pub(crate) fn other_volume() -> VolumeId {
    VolumeId::new("vol-0e000000000000001").expect("a volume ID")
}

pub(super) fn renamed(status: Status) -> Status {
    if with(|case| case.renamed) != Some(true) {
        return status;
    }
    let volume = other_volume();
    Status {
        volume,
        entry: status.entry.map(|entry| VolumeEntry { volume, ..entry }),
        ..status
    }
}

pub(super) fn dropped(at: usize, round: u64, status: Status) -> Status {
    let dropped = with(|case| {
        let (cell, rounds) = case.drops?;
        let from = case.event?.checked_add(rounds)?;
        Some(cell == at && round >= from)
    });
    match dropped.flatten() {
        Some(true) => Status {
            entry: None,
            ..status
        },
        _ => status,
    }
}

pub(super) fn nominated(round: u64, shards: impl Iterator<Item = u32>) {
    with(|case| case.nominated.extend(shards.map(|shard| (round, shard))));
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

    /// The crash of `member` under an armed case's [`Boot`], or, with none armed, under [`Boot::Crash`] in a
    /// scenario whose crash ends the host's registrations ([`super::hosts::Scenario::unregisters`]). Where the crash
    /// in effect ends them in such a scenario, the table of each cell placed on `member` lists no registrant behind
    /// it: a table that lists `member` with its holder flag cleared gives a takeover and a restart the same refusals.
    pub(super) fn ended_boot(&mut self, member: usize) {
        let scripted = (self.config.scenario.unregisters()).then_some(Boot::Crash);
        let Some(form) = with(|case| case.boot).flatten().or(scripted) else {
            return;
        };
        let (round, cells) = (self.round, self.cells.len());
        let mut removed = Vec::new();
        if form == Boot::Crash {
            for (at, cell) in self.cells.iter().enumerate() {
                if let Some(held) = release(cell, &pairs_of(cell, member), Ended::Removed) {
                    removed.push((at, held));
                }
            }
        }
        if scripted == Some(form) {
            let owned = (self.cells.iter()).filter(|cell| cell.placement.owner == member);
            for cell in owned {
                let table = table_of(cell, self.topology.members.len());
                assert_eq!(
                    table, "-[]t0",
                    "the crash removes host {member}'s registration"
                );
            }
        }
        with(|case| {
            case.trace.push(format!(
                "round {round}: host {member} crashed, removed {removed:?}"
            ));
            case.removed.extend(removed);
            if case.event.is_none() {
                case.armed.get_or_insert(round);
                case.begin(round, cells);
            }
        });
    }

    fn ended_handed(&mut self) {
        if with(|case| case.handed && case.event.is_none()) != Some(true) {
            return;
        }
        let Some((shard, from, to)) = self.waves.first_transfer() else {
            return;
        };
        let handed = |at: &usize| self.cells[*at].placement.shard.get() == shard;
        let Some(at) = (0..self.cells.len()).find(handed) else {
            return;
        };
        if self.record_now(at).owner.get() != to {
            return;
        }
        let (round, cells) = (self.round, self.cells.len());
        let outgoing = self.member_of(crate::failover::sim::host(from));
        let cell = &self.cells[at];
        let held =
            outgoing.and_then(|member| release(cell, &pairs_of(cell, member), Ended::Removed));
        let table = table_of(cell, self.topology.members.len());
        with(|case| {
            case.trace.push(format!(
                "round {round}: the record names the transfer's target, the outgoing host's registration is removed and no host crashes, removed {held:?}, table {table}"
            ));
            case.removed = held.map(|held| (at, held)).into_iter().collect();
            case.begin(round, cells);
        });
    }

    fn ended_event(&mut self, live: &Live<'_>, round: u64) {
        if with(|case| case.boot.is_some() || case.handed) == Some(true) {
            return;
        }
        let Some((detach, ended)) = with(|case| (case.detach, case.ended)) else {
            return;
        };
        let (members, cells) = (self.topology.members.len(), self.cells.len());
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
                    case.begin(round, cells);
                });
            }
            Some((at, lead)) => {
                let due = with(|case| case.armed.is_some_and(|armed| round >= armed + lead));
                if due != Some(true) {
                    return;
                }
                let member = self.cells[at].placement.owner;
                let (volume, pair) = (self.cells[at].placement.volume, self.cells[at].pair);
                if with(|case| case.live) == Some(true) {
                    let held = ended.and_then(|form| release(&self.cells[at], &[pair], form));
                    let table = table_of(&self.cells[at], members);
                    with(|case| {
                        case.trace.push(format!(
                            "round {round}: the registration of member {member} ended, removed {held:?}, table {table}"
                        ));
                        case.removed = held.map(|held| (at, held)).into_iter().collect();
                        case.begin(round, cells);
                    });
                    return;
                }
                let of = self.topology.members[member];
                let zone = self.zone_of(at);
                let double = self.double(zone).expect("the case's zone double");
                double.detach(volume, of.instance);
                let held = ended.and_then(|form| release(&self.cells[at], &[pair], form));
                let table = table_of(&self.cells[at], members);
                let serving = live[at].as_ref().filter(|serving| serving.own == pair);
                let gone = serving.is_some();
                if let Some(serving) = serving {
                    serving.control.set_gone();
                }
                with(|case| {
                    case.trace.push(format!(
                        "round {round}: detached, removed {held:?}, table {table}, device gone {gone}"
                    ));
                    case.removed = held.map(|held| (at, held)).into_iter().collect();
                    case.target = Some((volume, of.host));
                    case.begin(round, cells);
                });
            }
        }
    }

    fn unlisted_round(&mut self, arming: bool) {
        let Some((at, member, _)) = with(|case| case.unlisted).flatten() else {
            return;
        };
        let round = self.round;
        let volume = self.cells[at].placement.volume;
        let of = self.topology.members[member];
        let owner = self.topology.members[self.cells[at].placement.owner].instance;
        let zone = self.zone_of(at);
        let double = self.double(zone).expect("the case's zone double");
        let listed = |double: &ZoneDouble| {
            let mut rows = double.volumes.iter().filter(|row| row.volume == volume);
            rows.any(|row| row.attachments.iter().any(|id| id == of.instance.as_str()))
        };
        if arming {
            assert!(
                listed(double),
                "the standby's attachment is listed at arming"
            );
            double.detach(volume, of.instance);
            assert!(
                !listed(double),
                "the drop takes the attachment off the listing"
            );
            if with(|case| case.unlanded) == Some(true) {
                let unlanded = [AttachFault::Unlanded; 1024];
                double.faults.attach.extend(unlanded);
            }
        }
        if with(|case| case.owner_gone && case.event.is_some()) == Some(true) {
            double.detach(volume, owner);
        }
        let shown = listed(double);
        let sent = Event::Attach(volume, of.instance);
        let requested = (double.log.borrow().iter())
            .filter(|event| **event == sent)
            .count();
        let sync = with(|case| {
            (case.target, case.gone) = (Some((volume, of.host)), !shown);
            case.requested = requested;
            let since = round - case.armed.unwrap_or(round);
            case.sync.is_some_and(|period| since.is_multiple_of(period))
        });
        if sync == Some(true) {
            for cell in 0..self.cells.len() {
                self.reread_hosts(cell);
            }
        }
    }

    pub(super) fn ended_round(&mut self, live: &mut Live<'_>) {
        if with(|_| ()).is_none() {
            return;
        }
        let round = self.round;
        let arming = with(|case| case.armed.is_none()) == Some(true);
        if arming {
            if self.hosts.is_empty() || !super::hosts::booted(self) {
                return;
            }
            with(|case| case.armed = Some(round));
        }
        if with(|case| case.event.is_none()) == Some(true) {
            self.ended_event(live, round);
        }
        self.unlisted_round(arming);
        self.ended_handed();
        let members = self.topology.members.len();
        let ups: String = (self.hosts.iter())
            .map(|host| match host.up {
                Up::Running => 'r',
                Up::Paused => 'p',
                Up::Down => 'd',
            })
            .collect();
        let (mut parts, mut tables, mut read) = (Vec::new(), Vec::new(), Vec::new());
        for (cell, serving) in live.iter().enumerate().take(self.cells.len()) {
            let record = self.record_now(cell);
            let serving = serving.as_ref();
            let stands = serving.is_some_and(|serving| serving.duty_exit.is_none());
            let ready = serving.is_some_and(|serving| {
                serving.rising.is_none() && serving.owner.readiness() == Readiness::Live
            });
            let counted = &self.cells[cell];
            let requests = counted.flip_requests + counted.void_requests;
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
            let owner = (record.owner.get(), record.attempts);
            read.push((owner, stands && ready, requests));
        }
        let line = format!("hosts {ups} | {}", parts.join(" "));
        let volumes: Vec<VolumeId> = (self.cells.iter())
            .map(|cell| cell.placement.volume)
            .collect();
        with(|case| {
            case.volumes = volumes;
            if let Some(event) = case
                .event
                .filter(|_| case.done.is_some_and(|done| round < done))
            {
                case.tables = tables;
                let since = u32::try_from(round - event + 1).unwrap_or(u32::MAX);
                for (cell, &((owner, tries), live, requests)) in read.iter().enumerate() {
                    let mut seen = case.owners.iter();
                    if !seen.any(|&(of, host, at, _)| (of, host, at) == (cell, owner, tries)) {
                        case.owners.push((cell, owner, tries, round));
                    }
                    case.not_live[cell] = case.not_live[cell].saturating_add(u32::from(!live));
                    if !live {
                        case.through[cell] = since;
                    }
                    case.flips[cell] = requests;
                }
            }
            if case.last != line {
                case.trace.push(format!("round {round}: {line}"));
                case.last = line;
            }
        });
    }
}
