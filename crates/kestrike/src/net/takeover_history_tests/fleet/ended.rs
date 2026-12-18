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

/// The instant of a host's reboot at which its registrations end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Boot {
    /// At the crash: the registrations end ahead of the host's return, as a reboot from inside the guest read.
    Crash,
    /// At the return: the registrations stand while the host is down and end at its start.
    Return,
    /// This many rounds behind the crash, while the host is down.
    After(u64),
    /// The registrations stand through the boot.
    Kept,
}

/// `Signals` uses the wave log's round origin: the hosts' start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Signals {
    pub(crate) admitted: Option<u64>,
    pub(crate) taken: Option<u64>,
    /// `commit` records the first round in which the stored shard record names the transfer's target owner.
    pub(crate) commit: Option<u64>,
    pub(crate) stopped: Option<u64>,
    pub(crate) boot: Option<u64>,
    /// `crash` records the round of the first host crash an armed boot case saw.
    pub(crate) crash: Option<u64>,
    /// `command` records the first round after commit in which the handed cell's table logs a reservation command.
    pub(crate) command: Option<u64>,
    pub(crate) preempt: Option<u64>,
    pub(crate) acquire: Option<u64>,
    /// `live` records the first round after commit in which the target is the handed shard's live endpoint.
    pub(crate) live: Option<u64>,
    pub(crate) recovered: Option<u64>,
    pub(crate) released: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Case {
    /// `None` keeps every registration.
    pub(crate) ended: Option<Ended>,
    /// `(cell, lead)`: the event is a detach of the cell's boot owner `lead` rounds after boot. `None`: the event is
    /// the scenario's loss of member 0.
    pub(crate) detach: Option<(usize, u64)>,
    /// `Some(at)` makes the case's event a host's new boot: the host's registrations leave every table at its crash or
    /// at its return, as `at` says, and `detach` is unread.
    pub(crate) boot: Option<Boot>,
    /// `Some(boot)` makes the case's event the commit of the run's first planned transfer, and `detach` and `boot`
    /// are unread. `Some(Some(lead))` removes the outgoing host's registration from the handed cell's table `lead`
    /// rounds after the commit, as a boot of that host's instance removes it.
    pub(crate) handed: Option<Option<u64>>,
    pub(crate) signals: Signals,
    /// `Some(down)` turns the boot of `handed` into a crash of the outgoing host that returns `down` rounds later,
    /// and `boot` says when that host's registrations leave every table.
    pub(crate) whole: Option<u64>,
    /// The cells the planned handoff's controller hands off after the scenario's own, in this order, each once the
    /// gate admitted the one before it.
    pub(crate) drain: Vec<usize>,
    /// When `live` is `true`, the event of `detach` ends the owner's registration and leaves its attachment, its
    /// device and its process as they are, as a reset of the controller does to a registrant it ends.
    pub(crate) live: bool,
    /// When `publishes` is `true`, a restart parked on `Check::Unheld` publishes a parked status with its refusal.
    pub(crate) publishes: bool,
    /// `Some(rounds)` gives every host agent this restart grace, in rounds, in place of the production value.
    pub(crate) grace: Option<u64>,
    /// The rounds the restart scenario's host stays down, in place of `restarting::DOWN_ROUNDS`.
    pub(crate) down: Option<u64>,
    /// The member the restart scenario crashes, in place of H3.
    pub(crate) member: Option<usize>,
    /// The restart scenario runs with no store fault.
    pub(crate) plain: bool,
    /// When `acquires` is `true`, each restart's fencer offers the unheld arm's `Acquire`.
    pub(crate) acquires: bool,
    /// The members whose crash the case saw.
    pub(crate) crashed: Vec<usize>,
    /// `(round, member)` of each boot that ended registrations.
    pub(crate) boots: Vec<(u64, usize)>,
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

/// The rounds the restart scenario's host stays down, where the armed case names them.
pub(super) fn down() -> Option<u64> {
    with(|case| case.down).flatten()
}

/// The member the restart scenario crashes, where the armed case names one.
pub(super) fn member() -> Option<usize> {
    with(|case| case.member).flatten()
}

/// Whether the armed case has a restart parked on `Check::Unheld` publish a parked status with its refusal.
pub(super) fn publishes() -> bool {
    with(|case| case.publishes).unwrap_or(false)
}

/// The restart grace of every host agent, in microseconds, where the armed case names one.
pub(super) fn grace() -> Option<u64> {
    with(|case| case.grace)
        .flatten()
        .map(|rounds| rounds * super::ROUND_US)
}

/// Whether the armed case runs the restart scenario with no store fault.
pub(super) fn plain() -> bool {
    with(|case| case.plain).unwrap_or(false)
}

/// The rounds the outgoing host of an armed handoff case stays down, where the case crashes that host whole.
pub(super) fn whole() -> Option<u64> {
    with(|case| case.whole).flatten()
}

/// The cells an armed case hands off after the scenario's own handoff.
pub(super) fn drain() -> Vec<usize> {
    with(|case| case.drain.clone()).unwrap_or_default()
}

/// Whether the crash of [`whole`] is due: the case's lead has passed since the transfer's commit.
pub(super) fn whole_due(fleet: &Fleet<'_>) -> bool {
    let rel = fleet.round - fleet.host_start;
    let releases = fleet.waves.releases();
    let due = with(|case| {
        let (Some(_), Some(Some(lead)), Some(commit)) =
            (case.whole, case.handed, case.signals.commit)
        else {
            return false;
        };
        if case.drain.is_empty() {
            return rel >= commit + lead;
        }
        // A drain's crash follows the release of its last transfer.
        let last = releases.iter().max().copied();
        releases.len() > case.drain.len() && last.is_some_and(|last| rel >= last + lead)
    });
    due.unwrap_or(false)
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

    /// If `case.event` is `None`, an armed boot case records the current round in `case.event`, whatever `at` is.
    /// When `case.boot == Some(at)`, the call removes `member`'s registrations from every cell's table.
    pub(super) fn ended_boot(&mut self, member: usize, at: Boot) {
        let Some(form) = with(|case| case.boot).flatten() else {
            return;
        };
        let round = self.round;
        let rel = self.round - self.host_start;
        let cells = self.cells.len();
        let mut removed = Vec::new();
        if form == at {
            for (of, cell) in self.cells.iter().enumerate() {
                if let Some(held) = release(cell, &pairs_of(cell, member), Ended::Removed) {
                    removed.push((of, held));
                }
            }
        }
        with(|case| {
            case.trace.push(format!(
                "round {round}: host {member} at its {at:?}, removed {removed:?}"
            ));
            if at == Boot::Crash {
                case.crashed.push(member);
                case.signals.crash.get_or_insert(rel);
            }
            if form == at {
                case.boots.push((round, member));
                case.removed.extend(removed);
            }
            if case.armed.is_none() {
                case.armed = Some(round);
                case.not_live = vec![0; cells];
                case.flips = vec![0; cells];
            }
            if case.event.is_none() {
                case.event = Some(round);
                case.done = Some(round + case.observe);
            }
        });
    }

    fn ended_event(&mut self, live: &Live<'_>, round: u64) {
        if with(|case| case.boot.is_some() || case.handed.is_some()) == Some(true) {
            return;
        }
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
                if with(|case| case.live) == Some(true) {
                    let held = ended.and_then(|form| release(&self.cells[at], &[pair], form));
                    let table = table_of(&self.cells[at], members);
                    with(|case| {
                        case.trace.push(format!(
                            "round {round}: the registration of member {member} ended, removed {held:?}, table {table}"
                        ));
                        case.removed = held.map(|held| (at, held)).into_iter().collect();
                        case.event = Some(round);
                        case.done = Some(round + case.observe);
                    });
                    return;
                }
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

    fn ended_handed(&mut self, live: &Live<'_>) {
        let Some(boot) = with(|case| case.handed).flatten() else {
            return;
        };
        let Some((transfer, released)) = self.waves.first_transfer() else {
            return;
        };
        let shard = transfer.shard;
        let found = (0..self.cells.len()).find(|&at| self.cells[at].placement.shard.get() == shard);
        let Some(at) = found else {
            return;
        };
        let (round, rel) = (self.round, self.round - self.host_start);
        let cells = self.cells.len();
        let named = self.record_now(at).owner.get() == transfer.to;
        let length = self.cells[at].world.reservation.borrow().log.len();
        let from = with(|case| case.logged.first().map(|&(_, from)| from)).flatten();
        let behind =
            from.map(|from| super::owners::commands_since(&self.cells[at].world.reservation, from));
        let behind = behind.unwrap_or_default();
        let serving = live[at].as_ref();
        let ready = serving.is_some_and(|serving| {
            serving.duty_exit.is_none()
                && serving.rising.is_none()
                && serving.owner.readiness() == Readiness::Live
        });
        let by = self.topology.members[self.cells[at].holder].host.get();
        let target_live = named && ready && by == transfer.to;
        let committed = with(|case| case.signals.commit).flatten();
        let due = match (boot, committed) {
            (Some(lead), Some(commit)) => rel >= commit + lead,
            (Some(0), None) => named,
            _ => false,
        };
        let booted = with(|case| case.signals.boot.is_some() || case.whole.is_some()) == Some(true);
        let outgoing = self.member_of(crate::failover::sim::host(transfer.from));
        let removed = match (due && !booted, outgoing) {
            (true, Some(member)) => {
                let pairs = pairs_of(&self.cells[at], member);
                Some(release(&self.cells[at], &pairs, Ended::Removed))
            }
            _ => None,
        };
        let table = table_of(&self.cells[at], self.topology.members.len());
        with(|case| {
            let signals = &mut case.signals;
            signals.admitted = Some(transfer.round);
            signals.taken = transfer.handed;
            signals.stopped = transfer.stopped.map(|(stopped, _)| stopped);
            signals.recovered = transfer.recovered.map(|(recovered, ..)| recovered);
            signals.released = released;
            if named && signals.commit.is_none() {
                signals.commit = Some(rel);
                case.logged = vec![(at, length)];
                case.event = Some(round);
                case.done = Some(round + case.observe);
                case.not_live = vec![0; cells];
                case.flips = vec![0; cells];
                case.trace.push(format!(
                    "round {round} ({rel}): transfer committed, table {table}"
                ));
            }
            let signals = &mut case.signals;
            let first = |name: &str| behind.contains(&name).then_some(rel);
            signals.command = signals.command.or((!behind.is_empty()).then_some(rel));
            signals.preempt = signals.preempt.or(first("lineage")).or(first("preempt"));
            signals.acquire = signals.acquire.or(first("acquire"));
            if signals.commit.is_some() && target_live {
                signals.live = signals.live.or(Some(rel));
            }
            if let Some(held) = removed {
                signals.boot = Some(rel);
                case.removed = held.map(|held| (at, held)).into_iter().collect();
                case.trace.push(format!(
                    "round {round} ({rel}): the outgoing host's boot, removed {held:?}, table {table}"
                ));
            }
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
        let late = with(|case| match (case.boot, case.event) {
            (Some(Boot::After(rounds)), Some(event)) if round >= event + rounds => {
                case.boots.is_empty().then(|| case.crashed.clone())
            }
            _ => None,
        });
        for member in late.flatten().unwrap_or_default() {
            let mut removed = Vec::new();
            for (of, cell) in self.cells.iter().enumerate() {
                if let Some(held) = release(cell, &pairs_of(cell, member), Ended::Removed) {
                    removed.push((of, held));
                }
            }
            with(|case| {
                case.trace.push(format!(
                    "round {round}: host {member} down, removed {removed:?}"
                ));
                case.boots.push((round, member));
                case.removed.extend(removed);
            });
        }
        if with(|case| case.event.is_none()) == Some(true) {
            self.ended_event(live, round);
        }
        self.ended_handed(live);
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
