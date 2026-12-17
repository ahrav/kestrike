//! `Case` aims one earlier version of an active volume's record at one reader of the fleet: the store returns the
//! version before the last for that reader's next read of the record and retains the current version.

use std::cell::RefCell;

use crate::failover::records::{EventKind, Host, Record, VolumeId, VolumeRecord};
use crate::host::{Exit, Rerun};
use crate::storage::Readiness;
use crate::storage::store::sim::Shared;
use crate::storage::store::{Item, Key};

use super::hosts::Up;
use super::{Fleet, Live};

/// `(cell, host, attempts, round)`.
pub(crate) type Seen = Vec<(usize, u64, u32, u64)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reader {
    Owner,
    Standby,
}

/// Which earlier version of the record the aimed read returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Form {
    /// The version before the current one.
    #[default]
    Previous,
    /// The newest version that holds every live attach entry of the current one and lacks one of its pairs.
    BeforeEnrollment,
    /// The newest version that lacks a live attach entry of the current one.
    BeforeAttach,
}

impl Form {
    fn selects(self, earlier: &VolumeRecord, current: &VolumeRecord) -> bool {
        let live = |record: &VolumeRecord, seq: u32| {
            let mut events = record.events.iter();
            events.any(|event| event.seq == seq && event.kind == EventKind::Attach)
        };
        let mut attached = (current.events.iter())
            .filter(|event| event.kind == EventKind::Attach)
            .map(|event| event.seq);
        let entries = attached.all(|seq| live(earlier, seq));
        let mut pairs = current.pairs.iter();
        let enrolled = pairs.all(|pair| earlier.pairs.iter().any(|held| held.pair == pair.pair));
        match self {
            Self::Previous => true,
            Self::BeforeEnrollment => entries && !enrolled,
            Self::BeforeAttach => !entries,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Case {
    /// `(cell, lead, reader)`: the aim is set `lead` rounds behind the loss of member 0 for `reader` of the cell's
    /// shard.
    pub(crate) aim: Option<(usize, u64, Reader)>,
    pub(crate) form: Form,
    pub(crate) loss: Option<u64>,
    /// The aimed reads that found no version the form selects.
    pub(crate) short: u32,
    pub(crate) observe: u64,
    pub(crate) armed: Option<u64>,
    pub(crate) event: Option<u64>,
    pub(crate) done: Option<u64>,
    /// The volume and the host of the store the aim names. A standby's wait reads through a store with no host.
    pub(crate) target: Option<(VolumeId, Option<Host>)>,
    /// `(round, returned version, versions, returned pairs, current pairs, returned events, current events)` of the
    /// read served.
    pub(crate) served: Option<(u64, usize, usize, usize, usize, usize, usize)>,
    pub(crate) round: u64,
    /// `(cell, exit)`: the first exit of each cell's serving duties that a round's reading met behind the event. A
    /// tenure that ends and is torn down inside one round leaves no entry here, and the run's report holds its exit.
    pub(crate) exits: Vec<(usize, &'static str)>,
    pub(crate) owners: Seen,
    pub(crate) lives: Seen,
    pub(crate) not_live: Vec<u32>,
    pub(crate) flips: Vec<usize>,
    pub(crate) trace: Vec<String>,
    pub(crate) last: String,
}

fn exit_name(exit: &Exit) -> &'static str {
    match exit {
        Exit::Stopped => "stopped",
        Exit::Retire(_) => "retire",
        Exit::Rerun(Rerun::Withdrawn) => "rerun-withdrawn",
        Exit::Rerun(_) => "rerun",
        Exit::Deposed => "deposed",
        _ => "other",
    }
}

thread_local! {
    pub(crate) static CASE: RefCell<Option<Case>> = const { RefCell::new(None) };
}

fn with<T>(read: impl FnOnce(&mut Case) -> T) -> Option<T> {
    CASE.with(|case| case.borrow_mut().as_mut().map(read))
}

/// `served` returns the earlier version of `volume`'s record that `Case::form` selects for a read through the store
/// of `host` while the case aims at that volume and store, and clears the aim. The aim stays while the record
/// holds no version the form selects.
pub(super) fn served(store: &Shared, volume: VolumeId, host: Option<Host>) -> Option<Item> {
    let aimed = with(|case| {
        let target = case.target.filter(|_| case.served.is_none())?;
        (target == (volume, host)).then_some(case.form)
    });
    let form = aimed.flatten()?;
    let store = store.0.borrow();
    let versions = store.versions(&Key::Volume(volume));
    let decode = |item: &Item| VolumeRecord::decode(&item.value).expect("a stored volume record");
    let (current, earlier) = versions.split_last()?;
    let held = decode(current);
    let found = (earlier.iter().enumerate().rev())
        .map(|(at, item)| (at, item, decode(item)))
        .find(|(_, _, record)| form.selects(record, &held));
    let Some((at, item, returned)) = found else {
        with(|case| case.short += 1);
        return None;
    };
    with(|case| {
        case.served = Some((
            case.round,
            at + 1,
            versions.len(),
            returned.pairs.len(),
            held.pairs.len(),
            returned.events.len(),
            held.events.len(),
        ));
        case.trace.push(format!(
            "round {}: host {host:?} read version {} of {} of the volume record",
            case.round,
            at + 1,
            versions.len()
        ));
    });
    Some(item.clone())
}

impl Fleet<'_> {
    pub(super) fn earlier_open(&self) -> bool {
        let open = with(|case| match (case.armed, case.done) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(_), Some(done)) => self.round < done,
        });
        open.unwrap_or(false)
    }

    pub(super) fn earlier_round(&mut self, live: &mut Live<'_>) {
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
                if case.aim.is_none() {
                    case.event = Some(round);
                    case.done = Some(round + case.observe);
                }
            });
        }
        let lost = self.hosts[0].up != Up::Running;
        let due = with(|case| {
            if lost && case.loss.is_none() {
                case.loss = Some(round);
                case.trace.push(format!("round {round}: member 0 lost"));
            }
            let (cell, lead, reader) = case.aim?;
            let due = case.event.is_none() && case.loss.is_some_and(|loss| round >= loss + lead);
            due.then_some((cell, reader))
        });
        if let Some((cell, reader)) = due.flatten() {
            let record = self.record_now(cell);
            let host = match reader {
                Reader::Owner => Some(record.owner),
                Reader::Standby => None,
            };
            let volume = self.cells[cell].placement.volume;
            with(|case| {
                case.trace.push(format!(
                    "round {round}: aimed at {reader:?} of cell {cell}, owner {} standby {:?}",
                    record.owner.get(),
                    record.standby.map(Host::get)
                ));
                case.target = Some((volume, host));
                case.event = Some(round);
                case.done = Some(round + case.observe);
            });
        }
        let ups: String = (self.hosts.iter())
            .map(|host| match host.up {
                Up::Running => 'r',
                Up::Paused => 'p',
                Up::Down => 'd',
            })
            .collect();
        let mut cells = Vec::new();
        let mut parts = Vec::new();
        for (cell, serving) in live.iter().enumerate() {
            let record = self.record_now(cell);
            let by = self.topology.members[self.cells[cell].holder].host.get();
            let serving = serving.as_ref();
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
            let exit = serving.and_then(|serving| serving.duty_exit.as_ref());
            cells.push((
                record.owner.get(),
                record.attempts,
                by,
                stands && ready,
                flips,
                exit.map(exit_name),
            ));
        }
        let line = format!("hosts {ups} | {}", parts.join(" "));
        with(|case| {
            case.round = round + 1;
            let behind = case.event.is_some() && case.done.is_some_and(|done| round < done);
            for (cell, &(owner, tries, by, live, flips, exit)) in cells.iter().enumerate() {
                if !behind {
                    continue;
                }
                if let Some(exit) = exit
                    && case.exits.iter().all(|(of, _)| *of != cell)
                {
                    case.exits.push((cell, exit));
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
            if case.last != line {
                case.trace.push(format!("round {round}: {line}"));
                case.last = line;
            }
        });
    }
}
