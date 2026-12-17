//! The thread-local case scopes driver-start refusals to one `(VolumeId, Host)` pair.

use std::cell::RefCell;

use crate::failover::records::{Host, VolumeId};
use crate::storage::Readiness;

use super::hosts::Up;
use super::{Fleet, Live};

/// `(cell, host, attempts, round)`.
pub(crate) type Seen = Vec<(usize, u64, u32, u64)>;

#[derive(Debug, Clone, Default)]
pub(crate) struct Case {
    pub(crate) cell: usize,
    pub(crate) member: usize,
    pub(crate) drops: bool,
    pub(crate) cut: Option<(usize, u64)>,
    /// The zone double relists the dropped attachment at least `relist` rounds after the owner host's crash.
    pub(crate) relist: Option<u64>,
    pub(crate) relisted: Option<u64>,
    /// Whether the relist also makes each process that holds the cell due its next incarnation
    /// (`Fleet::rerun_held`), as the scripts do when a stalled device completes commands again.
    pub(crate) reruns: bool,
    /// The cell's holding members when the relist made them due.
    pub(crate) rerun: Vec<usize>,
    pub(crate) lead: u64,
    pub(crate) observe: u64,
    pub(crate) target: Option<(VolumeId, Host)>,
    pub(crate) armed: Option<u64>,
    pub(crate) dropped: Option<u64>,
    pub(crate) breaks: Vec<String>,
    pub(crate) absent: bool,
    pub(crate) refused: u32,
    pub(crate) lost: Option<u64>,
    pub(crate) done: Option<u64>,
    pub(crate) owners: Seen,
    pub(crate) lives: Seen,
    pub(crate) not_live: Vec<u32>,
    pub(crate) flips: Vec<usize>,
    pub(crate) retired: Vec<String>,
    /// `(after, rounds)`: every zone loop drops `after` rounds behind the owner host's crash and restarts once
    /// `rounds` further rounds have passed.
    pub(crate) loop_down: Option<(u64, u64)>,
    pub(crate) stopped: Option<u64>,
    /// Each running host rereads every shard record and resyncs its agent once in each `sync` rounds from the
    /// arming round (`Fleet::reread_hosts`), beside the rereads the fleet makes at its own events.
    pub(crate) sync: Option<u64>,
    pub(crate) synced: u32,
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
        let absent = case.absent && case.target == Some((volume, host));
        case.refused += u32::from(absent);
        absent
    });
    absent.unwrap_or(false)
}

/// When `CASE` holds `None`, `loss_due` returns `hosts::booted(fleet)`. A present `Case` with `armed == None` makes
/// `loss_due` return `false`.
pub(super) fn loss_due(fleet: &Fleet<'_>) -> bool {
    let due = with(|case| (case.armed).is_some_and(|at| fleet.round >= at + case.lead));
    super::hosts::booted(fleet) && due.unwrap_or(true)
}

pub(super) fn cut() -> Option<usize> {
    with(|case| case.cut.map(|(member, _)| member)).flatten()
}

pub(super) fn cut_due(fleet: &Fleet<'_>) -> bool {
    let due = with(|case| {
        let (_, after) = case.cut?;
        Some(fleet.round >= case.lost? + after)
    });
    due.flatten().unwrap_or(false)
}

pub(super) fn closed(serving: &super::Serving<'_>, authority: &crate::storage::AuthorityReport) {
    if authority.flip.is_none() {
        return;
    }
    with(|case| {
        case.retired.push(format!(
            "shard {} tenure {:?} state {:?} withdrawal {:?} registrants {:?} bring-up {:?}",
            serving.shard.get(),
            serving.tenure,
            authority.state,
            authority.withdrawal,
            authority.registrants,
            serving.risen,
        ));
    });
}

impl Fleet<'_> {
    pub(super) fn unattached_open(&self) -> bool {
        let open = with(|case| match (case.armed, case.done) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(_), Some(done)) => self.round < done,
        });
        open.unwrap_or(false)
    }

    pub(super) fn unattached_round(&mut self, live: &mut Live<'_>) {
        let Some((at, member)) = with(|case| (case.cell, case.member)) else {
            return;
        };
        let round = self.round;
        let unarmed = with(|case| case.armed.is_none()) == Some(true);
        let arming = unarmed && !self.hosts.is_empty() && super::hosts::booted(self);
        if unarmed && !arming {
            return;
        }
        let volume = self.cells[at].placement.volume;
        let of = self.topology.members[member];
        let zone = self.zone_of(at);
        if arming {
            let cells = self.cells.len();
            let drops = with(|case| {
                case.armed = Some(round);
                case.target = Some((volume, of.host));
                case.not_live = vec![0; cells];
                case.drops
            });
            if drops == Some(true) {
                let double = self.double(zone).expect("the case's zone double");
                let before = double.breaks.len();
                let reply = double.detached(volume, of.instance);
                let breaks = double.breaks[before..].to_vec();
                with(|case| {
                    case.dropped = Some(round);
                    case.trace
                        .push(format!("round {round}: dropped, reply {reply:?}"));
                    case.breaks = breaks;
                });
            }
        }
        let period = with(|case| {
            let period = case.sync?;
            (round - case.armed?).is_multiple_of(period).then_some(())
        });
        if period.flatten().is_some() {
            for cell in 0..self.cells.len() {
                self.reread_hosts(cell);
            }
            with(|case| case.synced += 1);
        }
        let due = with(|case| {
            let due = case.lost?.saturating_add(case.relist?);
            (case.dropped.is_some() && case.relisted.is_none() && round >= due).then_some(())
        });
        if due.flatten().is_some() {
            let double = self.double(zone).expect("the case's zone double");
            double.attach(volume, of.instance);
            let holding: Vec<usize> = (self.cells[at].held.iter())
                .map(|(member, _)| *member)
                .collect();
            let reruns = with(|case| case.reruns) == Some(true);
            if reruns {
                self.rerun_held(at);
            }
            with(|case| {
                case.relisted = Some(round);
                case.rerun = if reruns { holding.clone() } else { Vec::new() };
                case.trace.push(format!(
                    "round {round}: listed again, holding {holding:?}, rerun {reruns}"
                ));
            });
        }
        let double = self.double(zone).expect("the case's zone double");
        let listed = (double.volumes.iter()).find(|listed| listed.volume == volume);
        let shown = listed.is_some_and(|listed| {
            let mut names = listed.attachments.iter();
            names.any(|name| name == of.instance.as_str())
        });
        let down = self.hosts[self.cells[at].placement.owner].up != Up::Running;
        let (_, events) = self.volume_read(at);
        let kind = events.latest(of.host).map(|(_, event)| event.kind);
        let enrolled = events.enrolled(of.host).is_some();
        let ups: String = (self.hosts.iter())
            .map(|host| match host.up {
                Up::Running => 'r',
                Up::Paused => 'p',
                Up::Down => 'd',
            })
            .collect();
        // Each cell's record, tenure and endpoint as this round reads them.
        let mut cells = Vec::new();
        let mut parts = Vec::new();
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
            parts.push(format!(
                "s{cell} {}/{}/{:?}/{flips}/{state}",
                record.owner.get(),
                record.attempts,
                record.standby.map(Host::get),
            ));
            let live = stands && ready;
            cells.push((record.owner.get(), record.attempts, by, live, flips));
        }
        let line = format!(
            "listed {shown} entry {kind:?} enrolled {enrolled} hosts {ups} | {}",
            parts.join(" ")
        );
        with(|case| {
            case.absent = case.dropped.is_some() && !shown;
            if case.lost.is_none() && down {
                case.lost = Some(round);
                case.done = Some(round + case.observe);
            }
            let behind = case.lost.is_some() && case.done.is_some_and(|done| round < done);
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
                case.flips.resize(cells.len(), 0);
                case.flips[cell] = flips;
                if live && new(&case.lives, by) {
                    case.lives.push((cell, by, tries, round));
                }
            }
            if case.last != line {
                case.trace.push(format!("round {round}: {line}"));
                case.last = line;
            }
        });
        let down = with(|case| {
            let (after, rounds) = case.loop_down?;
            let due = case.lost?.saturating_add(after);
            (case.stopped.is_none() && round >= due).then_some(rounds)
        });
        if let Some(rounds) = down.flatten() {
            for actor in &mut self.reconcilers {
                actor.zone_loop = None;
                actor.status = super::reconcile::Status::Down {
                    until: round.saturating_add(rounds),
                };
            }
            with(|case| {
                case.stopped = Some(round);
                case.trace.push(format!(
                    "round {round}: every zone loop down for {rounds} rounds"
                ));
            });
        }
    }
}
