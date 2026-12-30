//! [`record`] writes one run as JSON: what the run states, each owner's figures over the phase's shared
//! window, and the owners' sum.

use serde_json::{Value, json};

use super::super::cell::ops::Op;
use super::super::cell::phases::{Busy, Ran};
use super::super::cell::timed::Row;
use super::owners::{Range, Void, apart};
use super::window::{Figures, Read, Span, Tally, Window};

pub(crate) const FORM: u64 = 1;
pub(crate) const MEASURED: [&str; 2] = ["steady", "saturation"];
pub(crate) const LEAD_US: u64 = 5_000_000;
pub(crate) const FILL_LEAD_US: u64 = 15_000_000;

pub(crate) fn lead_us(rows: &[Row]) -> u64 {
    match rows.iter().any(|row| row.request.op == Op::Fill) {
        true => FILL_LEAD_US,
        false => LEAD_US,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stated {
    pub(crate) commit: String,
    pub(crate) binary_sha256: String,
    pub(crate) serial: String,
    pub(crate) boot: String,
    pub(crate) condition: String,
    pub(crate) population: u64,
    pub(crate) sizes: Vec<u64>,
    pub(crate) in_flight: u32,
    pub(crate) hugepages: Value,
    pub(crate) journal: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Served {
    pub(crate) range: Range,
    pub(crate) processor: Option<usize>,
    pub(crate) phases: Vec<(&'static str, Span, Option<Busy>)>,
    pub(crate) samples: String,
}

impl Served {
    pub(crate) fn of(range: Range, processor: Option<usize>, mut ran: Ran) -> Self {
        let phase = |name: &'static str| {
            let spanned = ran.samples.spanned(name)?;
            let span = Span {
                begin_us: spanned.begin_us,
                end_us: spanned.end_us,
            };
            Some((name, span, ran.busy_in(name)))
        };
        let phases = MEASURED.into_iter().filter_map(phase).collect();
        Self {
            range,
            processor,
            phases,
            samples: ran.samples.taken_text(),
        }
    }

    fn phase(&self, name: &str) -> Option<(Span, Option<Busy>)> {
        let found = self.phases.iter().find(|(phase, ..)| *phase == name);
        found.map(|&(_, span, busy)| (span, busy))
    }
}

fn figures(figures: Figures) -> Value {
    json!({
        "count": figures.count,
        "per_second": figures.per_second,
        "p50_us": figures.p50_us,
        "p90_us": figures.p90_us,
        "p99_us": figures.p99_us,
    })
}

fn read(read: Read, thread_ns: Option<u64>, busy_us: Option<u64>) -> Value {
    json!({
        "thread_ns": thread_ns,
        "busy_us": busy_us,
        "hits": figures(read.hits),
        "largest_hits": figures(read.largest),
        "fills": figures(read.fills),
        "other": read.other,
    })
}

fn phase(served: &[Served], name: &'static str, lead_us: u64, largest: u64) -> Result<Value, Void> {
    let void = |owner: usize, what: String| Void::Owner {
        owner,
        range: served[owner].range.name.clone(),
        what,
        unproven: false,
    };
    let mut parts = Vec::with_capacity(served.len());
    for (owner, part) in served.iter().enumerate() {
        let part = part.phase(name);
        parts.push(part.ok_or_else(|| void(owner, format!("holds no {name} phase")))?);
    }
    let spans: Vec<Span> = parts.iter().map(|&(span, _)| span).collect();
    let window = Window::shared(&spans, lead_us).ok_or(Void::Window(name))?;
    let mut tallies = Vec::with_capacity(served.len());
    let mut owners = Vec::with_capacity(served.len());
    for (owner, part) in served.iter().enumerate() {
        let tally = Tally::over(&part.samples, window, largest);
        let mut tally = tally.map_err(|what| void(owner, what))?;
        let (span, busy) = parts[owner];
        let thread_ns = busy.and_then(|busy| busy.owner_cpu_ns);
        let mut one = read(
            tally.read(window),
            thread_ns,
            busy.map(|busy| busy.turns.busy_us),
        );
        one["span"] = json!({ "begin_us": span.begin_us, "end_us": span.end_us });
        owners.push(one);
        tallies.push(tally);
    }
    let busy = |of: fn(Busy) -> Option<u64>| {
        let mut each = parts.iter().map(|&(_, busy)| busy.and_then(of));
        each.try_fold(0u64, |sum, one| sum.checked_add(one?))
    };
    let sum = read(
        Tally::joined(&tallies).read(window),
        busy(|busy| busy.owner_cpu_ns),
        busy(|busy| Some(busy.turns.busy_us)),
    );
    let (begin_us, end_us) = window.bounds();
    Ok(json!({
        "phase": name,
        "lead_us": lead_us,
        "window": { "begin_us": begin_us, "end_us": end_us },
        "owners": owners,
        "sum": sum,
    }))
}

pub(crate) fn record(
    stated: &Stated,
    served: &[Served],
    leads_us: [u64; 2],
) -> Result<Value, Void> {
    let ranges: Vec<Range> = served.iter().map(|part| part.range.clone()).collect();
    apart(&ranges).map_err(Void::Ranges)?;
    let largest = stated.sizes.iter().copied().max().unwrap_or(0);
    let mut phases = Vec::with_capacity(MEASURED.len());
    for (name, lead_us) in MEASURED.into_iter().zip(leads_us) {
        phases.push(phase(served, name, lead_us, largest)?);
    }
    let owner = |part: &Served| {
        json!({
            "range": part.range.name,
            "base": part.range.base,
            "length": part.range.length,
            "processor": part.processor,
        })
    };
    Ok(json!({
        "form": FORM,
        "commit": stated.commit,
        "binary_sha256": stated.binary_sha256,
        "serial": stated.serial,
        "boot": stated.boot,
        "condition": stated.condition,
        "population": stated.population,
        "sizes": stated.sizes,
        "in_flight": stated.in_flight,
        "hugepages": stated.hugepages,
        "journal": stated.journal,
        "network": "none",
        "owners": served.iter().map(owner).collect::<Vec<Value>>(),
        "phases": phases,
    }))
}
