use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{Value, json};

use super::shipped::{Control, Report};
use crate::bind::supervise::POLICY;
use crate::failover::report::Ended;
use crate::host::link::StatusCell;
use crate::host::owners::{Body, Ending, Holding, Over, Owned, Owners, Ran};
use crate::host::time_namespace::Source;
use crate::storage::device::Slice;
use crate::storage::{BootClock, ServingClock};

const PARK: Duration = Duration::from_micros(200);

pub(super) struct Words {
    pub(super) owners: Box<[Control]>,
    pub(super) stop: AtomicBool,
    cells: Box<[StatusCell]>,
}

impl Words {
    pub(super) fn new(owners: usize) -> Self {
        Self {
            owners: (0..owners).map(|_| Control::default()).collect(),
            stop: AtomicBool::new(false),
            cells: (0..owners).map(|_| StatusCell::default()).collect(),
        }
    }
}

pub(super) fn run<H: Holding, E: Send>(
    holder: H,
    words: &Words,
    script: &mut dyn FnMut(),
    body: &Body<'_, H::Seat, E>,
) -> Result<Ran<H>, String> {
    let ranges: Vec<Owned<'_>> = (words.owners.iter().zip(&words.cells))
        .map(|(control, cell)| Owned {
            stop: &control.stop,
            cell,
        })
        .collect();
    let (boot, mut last) = (BootClock::default(), 0_u64);
    let mut now_us = || {
        last = boot.now_us().map_or(last, |now| now.max(last));
        last
    };
    let mut park = || {
        script();
        std::thread::sleep(PARK);
    };
    let time = Source::host();
    let owners = Owners {
        holder,
        ranges: &ranges,
        policy: POLICY,
        time: &time,
        stop: &words.stop,
        now_us: &mut now_us,
        park: &mut park,
    };
    crate::host::owners::run(owners, body).map_err(|refused| format!("the loop: {refused:?}"))
}

pub(super) fn ending<E>(report: &Report, asked: bool, entry: Option<E>) -> Ending<E> {
    let label = match report.closed_cleanly {
        true => Ended::Stopped,
        false => Ended::Fault,
    };
    Ending {
        label: Some(label),
        planned: asked && report.closed_cleanly,
        unpublished: None,
        entry,
        last: false,
        held: false,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Served {
    pub(super) fills: u64,
    pub(super) hits: u64,
    pub(super) refused: u64,
    pub(super) other: u64,
}

pub(super) struct Part {
    pub(super) range: String,
    pub(super) slice: Option<Slice>,
    pub(super) endpoint: u32,
    pub(super) plan: Value,
    pub(super) lives: Vec<Report>,
    pub(super) served: Served,
    pub(super) refused_as: BTreeMap<String, u64>,
}

fn sum(parts: &[Part], of: impl Fn(&Served) -> u64) -> u64 {
    (parts.iter()).fold(0, |sum, part| sum.saturating_add(of(&part.served)))
}

pub(super) fn record(over: Over, shared_medium: &str, parts: &[Part]) -> Result<Value, String> {
    let mut owners = Vec::with_capacity(parts.len());
    for part in parts {
        let lives: Result<Vec<Value>, _> = part.lives.iter().map(serde_json::to_value).collect();
        let lives = lives.map_err(|error| format!("the report of {}: {error}", part.range))?;
        owners.push(json!({
            "range": part.range,
            "base": part.slice.map(|slice| slice.base),
            "length": part.slice.map(|slice| slice.length),
            "endpoint": part.endpoint,
            "plan": part.plan,
            "lives": lives,
            "served": {
                "fills": part.served.fills,
                "hits": part.served.hits,
                "refused": part.served.refused,
                "refused_as": part.refused_as,
                "other": part.served.other,
            },
        }));
    }
    let selected = |part: &Part| part.lives.iter().all(|life| life.selected);
    let clean = |part: &Part| part.lives.iter().all(|life| life.closed_cleanly);
    Ok(json!({
        "owners_count": parts.len(),
        "over": format!("{over:?}"),
        "shared_medium": shared_medium,
        "selected": parts.iter().all(selected),
        "closed_cleanly": parts.iter().all(clean),
        "owners": owners,
        "sum": {
            "fills": sum(parts, |served| served.fills),
            "hits": sum(parts, |served| served.hits),
            "refused": sum(parts, |served| served.refused),
            "other": sum(parts, |served| served.other),
        },
    }))
}
