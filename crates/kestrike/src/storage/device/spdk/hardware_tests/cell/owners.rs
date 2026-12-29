use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::loads::{Answer, End, Flags, Planned, Times};
use super::ops::Op;
use super::shipped::{Control, Plan, Report};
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
    pub(super) device_refused: u64,
}

fn sum(parts: &[Part], of: impl Fn(&Served) -> u64) -> u64 {
    (parts.iter()).fold(0, |sum, part| sum.saturating_add(of(&part.served)))
}

pub(super) fn record(
    over: Over,
    shared_medium: &str,
    parts: &[Part],
    (seats, phases): (Option<&Value>, &[Value]),
) -> Result<Value, String> {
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
                "device_refused": part.device_refused,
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
        "seats": seats,
        "phases": phases,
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

pub(super) struct Offered<'p> {
    pub(super) begin: u64,
    pub(super) late_ns: u64,
    pub(super) lead: usize,
    pub(super) sends: &'p [Planned],
    pub(super) answers: &'p [Answer],
}

impl Offered<'_> {
    fn counted(&self) -> impl Iterator<Item = (&Planned, &Answer)> {
        self.sends.iter().zip(self.answers).skip(self.lead)
    }

    fn from(&self, paced: bool, send: &Planned, answer: &Answer) -> u64 {
        match paced {
            true => self.begin.saturating_add(send.at),
            false => answer.sent,
        }
    }

    fn span(&self, paced: bool) -> Option<(u64, u64)> {
        let began = |(send, answer)| self.from(paced, send, answer);
        let begin = self.counted().map(began).min()?;
        let end = self.counted().map(|(_, answer)| answer.end).max()?;
        Some((begin, end))
    }
}

fn ended(op: Op, answer: &Answer) -> bool {
    match op {
        Op::Get => answer.end_kind == End::Hit,
        Op::Fill => answer.end_kind == End::Stored,
        Op::Invalidate => false,
    }
}

fn figure(span_ns: u64, times: &mut Times) -> (u64, Value) {
    let ended = times.count() as u128 * 1_000_000_000 / u128::from(span_ns);
    let per_second = u64::try_from(ended).unwrap_or(u64::MAX);
    let stated = json!({
        "count": times.count(),
        "per_second": per_second,
        "p50_ns": times.quantile(500),
        "p90_ns": times.quantile(900),
        "p99_ns": times.quantile(990),
    });
    (per_second, stated)
}

fn fell(op: Op, paced: bool, owner: &Offered<'_>) -> (u64, u64) {
    let (mut refused, mut late) = (0, 0);
    for (send, answer) in owner.counted().filter(|(send, _)| send.op == op) {
        refused += u64::from(matches!(answer.end_kind, End::Refused(_)));
        let due = owner.begin.saturating_add(send.at);
        let behind = answer.sent.saturating_sub(due);
        late += u64::from(paced && answer.sent != 0 && behind > owner.late_ns);
    }
    (refused, late)
}

fn shared(op: Op, paced: bool, (begin, end): (u64, u64), owners: &[Offered<'_>]) -> Option<Value> {
    let mut each = Vec::with_capacity(owners.len());
    let mut pooled = Times::default();
    for owner in owners {
        let mut times = Times::default();
        let inside = |(send, answer): &(&Planned, &Answer)| {
            send.op == op && ended(op, answer) && (begin..=end).contains(&answer.end)
        };
        for (send, answer) in owner.counted().filter(inside) {
            let from = owner.from(paced, send, answer);
            let ns = answer.end.saturating_sub(from);
            (times.take(ns) && pooled.take(ns)).then_some(())?;
        }
        each.push(times);
    }
    let span = end - begin;
    let (mut refused, mut late) = (0_u64, 0_u64);
    let mut stated = Vec::with_capacity(owners.len());
    for (owner, times) in owners.iter().zip(each.iter_mut()) {
        let (rate, mut figure) = figure(span, times);
        let fell = fell(op, paced, owner);
        (figure["refused"], figure["late"]) = (json!(fell.0), json!(fell.1));
        (refused, late) = (refused.saturating_add(fell.0), late.saturating_add(fell.1));
        stated.push((rate, figure));
    }
    let least = (stated.iter().enumerate()).min_by_key(|(_, (rate, _))| *rate);
    let least = least.map(|(owner, (rate, stated))| {
        json!({"owner": owner, "per_second": rate, "p99_ns": stated["p99_ns"]})
    });
    let mut sum = figure(span, &mut pooled).1;
    (sum["refused"], sum["late"]) = (json!(refused), json!(late));
    Some(json!({
        "owners": stated.iter().map(|(_, stated)| stated).collect::<Vec<_>>(),
        "sum": sum,
        "least": least,
    }))
}

pub(super) fn phase(name: &str, paced: bool, owners: &[Offered<'_>]) -> Result<Value, String> {
    let mut spans = Vec::with_capacity(owners.len());
    for (owner, offered) in owners.iter().enumerate() {
        if offered.answers.len() != offered.sends.len() {
            return Err(format!(
                "{name}: owner {owner} holds {} answers to {} sends",
                offered.answers.len(),
                offered.sends.len()
            ));
        }
        let span = offered.span(paced);
        spans.push(span.ok_or_else(|| format!("{name}: owner {owner} counted no send"))?);
    }
    let begin = spans.iter().map(|span| span.0).max();
    let end = spans.iter().map(|span| span.1).min();
    let window = begin.zip(end).filter(|(begin, end)| begin < end);
    let window = window.ok_or_else(|| format!("{name}: the owners share no window"))?;
    let unheld = || format!("{name}: no memory for the phase's times");
    Ok(json!({
        "phase": name,
        "window": {"begin_ns": window.0, "end_ns": window.1},
        "hits": shared(Op::Get, paced, window, owners).ok_or_else(unheld)?,
        "fills": shared(Op::Fill, paced, window, owners).ok_or_else(unheld)?,
    }))
}

pub(super) fn seated(owners: &[&Plan], custody: u32) -> Result<Value, String> {
    let limit = spdk_sys::RTE_MAX_LCORE;
    let mut named = BTreeMap::<usize, String>::new();
    let mut name = |processor: usize, thread: String| match named.get(&processor) {
        Some(first) => Err(format!(
            "processor {processor} is named for {first} and for {thread}"
        )),
        None => {
            named.insert(processor, thread);
            Ok(())
        }
    };
    if custody >= limit {
        return Err(format!(
            "the custody thread stands on processor {custody}, and the environment's core lies below {limit}"
        ));
    }
    name(custody as usize, "the custody thread".to_owned())?;
    let mut stated = Vec::with_capacity(owners.len());
    for (owner, plan) in owners.iter().enumerate() {
        let seats = plan.seats();
        let turn = seats.owner.filter(|turn| *turn < limit);
        let turn =
            turn.ok_or_else(|| format!("owner {owner} names no turn below processor {limit}"))?;
        name(turn as usize, format!("the turn of owner {owner}"))?;
        let checks = plan.product().body_check_cpus();
        let lane: Vec<usize> = (seats.recovery.cpus())
            .filter(|processor| !checks.contains(processor))
            .collect();
        if lane.is_empty() || seats.peers.is_empty() {
            return Err(format!(
                "owner {owner} names no processor for its lane or for a peer"
            ));
        }
        for (role, processors) in [
            ("lane", &lane[..]),
            ("checks", checks),
            ("peers", &seats.peers[..]),
        ] {
            for processor in processors {
                name(*processor, format!("the {role} of owner {owner}"))?;
            }
        }
        stated.push(json!({
            "turn": turn,
            "lane": lane,
            "checks": checks,
            "peers": seats.peers,
            "node": seats.node,
        }));
    }
    Ok(json!({
        "custody": custody,
        "processors": named.len(),
        "owners": stated,
    }))
}

struct Reached {
    said: Vec<u32>,
    ended: Vec<bool>,
    short: Option<usize>,
}

pub(super) struct Gate {
    reached: Mutex<Reached>,
    wait: Duration,
}

impl Gate {
    pub(super) fn new(owners: usize, wait: Duration) -> Self {
        let reached = Reached {
            said: vec![0; owners],
            ended: vec![false; owners],
            short: None,
        };
        Self {
            reached: Mutex::new(reached),
            wait,
        }
    }

    fn reached(&self) -> MutexGuard<'_, Reached> {
        self.reached.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn said(&self) -> Vec<u32> {
        self.reached().said.clone()
    }

    pub(super) fn short(&self) -> Option<usize> {
        self.reached().short
    }

    pub(super) fn passes(&self, owner: usize, index: u32, late: bool) -> bool {
        let mut reached = self.reached();
        reached.said[owner] = reached.said[owner].max(index);
        let below = |at: &usize| reached.said[*at] < index;
        let Some(behind) = (0..reached.said.len()).find(below) else {
            return true;
        };
        let freed = late || reached.ended[behind];
        if freed {
            reached.short.get_or_insert(behind);
        }
        freed
    }

    fn ends(&self, owner: usize) {
        self.reached().ended[owner] = true;
    }
}

pub(super) struct Gated<'g, F> {
    pub(super) gate: &'g Gate,
    pub(super) owner: usize,
    pub(super) flags: &'g F,
}

impl<F: Flags> Flags for Gated<'_, F> {
    fn live(&self) -> bool {
        self.flags.live()
    }

    fn phase(&self, index: u32) {
        let began = Instant::now();
        while index != 0 && !(self.gate).passes(self.owner, index, began.elapsed() > self.gate.wait)
        {
            std::thread::sleep(PARK);
        }
        self.flags.phase(index);
    }

    fn stop(&self) {
        self.gate.ends(self.owner);
        self.flags.stop();
    }
}
