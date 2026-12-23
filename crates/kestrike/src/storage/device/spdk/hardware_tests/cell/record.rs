//! The records of a measured run: the identity line, the mappings file's step, and the run's end with `RECORD`.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::inputs::{Base, Inputs};
use super::ops::{Drained, Op, Outcome, Written};
use super::owner::{Cpus, Cut, FORM};
use super::phases::{Busy, Composed, PHASES, Phased, Ran};

pub(crate) const IDENTITY: &str = "cell-identity";
pub(crate) const SAMPLES: &str = "cell-samples";
pub(crate) const RECORD: &str = "cell-record";
pub(crate) const LOAD_SOURCE: &str = "/proc/loadavg";
const UNSTOPPED_NOTE: &str = "a driver's stop is unproven and the device stays bound: \
                              reboot the host before the next bind";
const LIMIT_NOTE: &str = "the command passed its limit and ended in process with exit 1; a run the controller ends at its limit \
                          on a host with no IOMMU is a killed owner, and the host is rebooted before the next bind";
pub(crate) const JUDGE_LATE: &str = "the judge ended past the limit";

const TEXT_LIMIT: usize = 256;

const GENERATOR: [&str; 6] = [
    "pattern_bytes",
    "pattern_us",
    "hit_bytes",
    "compared_bytes",
    "span_us",
    "share_ppm",
];

fn probe_form(generator: &Value) -> bool {
    generator.as_object().is_some_and(|members| {
        members.len() == GENERATOR.len()
            && (GENERATOR.iter()).all(|name| members.get(*name).is_some_and(Value::is_u64))
    })
}

/// `width` counts the bytes `serde_json` writes for `one` inside a string.
fn width(one: char) -> usize {
    match one {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        one if one < ' ' => 6,
        one => one.len_utf8(),
    }
}

/// `clipped` returns the longest prefix of `text` whose JSON string body holds at most `TEXT_LIMIT` bytes.
fn clipped(text: &str) -> &str {
    let mut left = TEXT_LIMIT;
    for (at, one) in text.char_indices() {
        match left.checked_sub(width(one)) {
            Some(rest) => left = rest,
            None => return &text[..at],
        }
    }
    text
}

/// `line` is a judge line whose JSON object ends with its last character, `}`.
pub(crate) fn membered(line: &str, install_run: usize) -> String {
    let body = line.strip_suffix('}').unwrap_or(line);
    let comma = if body.ends_with('{') { "" } else { ", " };
    format!("{body}{comma}\"members\": {{\"warm_install_run\": {install_run}}}}}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Binding {
    Bind,
    Reuse,
    RemoveThenBind,
    Refuse,
}

pub(crate) fn identity(inputs: &Base, serial: &str, namespace: &str) -> String {
    let value = json!({
        "form": FORM,
        "run": inputs.run,
        "cycle": inputs.cycle,
        "bytes": inputs.bytes,
        "serial": serial,
        "namespace": namespace,
    });
    format!("{value}\n")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Provenance {
    pub(crate) executable_sha256: Option<String>,
    pub(crate) tools_sha256: Option<String>,
    pub(crate) workload_sha256: String,
    pub(crate) wc_manifest_sha256: Option<String>,
    pub(crate) samples_sha256: Option<String>,
    pub(crate) targets_sha256: Option<String>,
    pub(crate) load_start: Option<String>,
    pub(crate) load_end: Option<String>,
    pub(crate) limit_reached: bool,
    pub(crate) teardown: Option<String>,
    pub(crate) unstopped: bool,
    pub(crate) io: Option<Value>,
    pub(crate) shape: Option<Value>,
    pub(crate) cpus: Cpus,
    pub(crate) install_run: usize,
    pub(crate) generator: Value,
    pub(crate) hugepages: Option<Value>,
}

/// `Ok` contains the post-release kernel read's label; `Err` contains the reason for failure.
pub(crate) type Released = Result<String, String>;

/// A judge error with `late: true` sets `limit_reached` even when `provenance.limit_reached` is false.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unjudged {
    pub(crate) why: String,
    pub(crate) late: bool,
}

/// The serialized `busy_ns` member equals `turns.busy_us * 1000` where the product fits `u64`, and is JSON `null` otherwise.
pub(crate) fn busy_text(busy: &Busy) -> String {
    let Busy {
        turns,
        span_us,
        cpu_ns,
        owner_cpu_ns,
    } = busy;
    json!({
        "phase": "saturation",
        "busy_ns": turns.busy_us.checked_mul(1_000),
        "busy_turns": turns.busy,
        "idle_turns": turns.idle,
        "hits": turns.hits,
        "span_us": span_us,
        "cpu_ns": cpu_ns,
        "owner_cpu_ns": owner_cpu_ns,
    })
    .to_string()
}

pub(crate) fn busy_relayed(mut ended: Ended, ran: Option<&Ran>) -> Ended {
    let busy = ran.and_then(|ran| ran.busy_in("saturation"));
    if let (0, Some(busy)) = (ended.exit, busy) {
        ended.measures.push(format!("BUSY {}", busy_text(&busy)));
    }
    ended
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ended {
    pub(crate) exit: i32,
    pub(crate) measures: Vec<String>,
    pub(crate) record: Value,
}

#[cfg(test)]
pub(crate) fn ended(
    (inputs, kind): (&Inputs, &str),
    ran: Result<&Ran, String>,
    released: Released,
    judge: impl FnOnce() -> Result<Vec<String>, Unjudged>,
    provenance: Provenance,
) -> Ended {
    let rows = |ran: &Ran| ran.opens.iter().map(|open| open.json()).collect();
    ended_with((inputs, kind), ran, released, judge, provenance, rows)
}

pub(crate) fn cell_ended(
    (inputs, kind): (&Inputs, &str),
    ran: Result<&Ran, String>,
    released: Released,
    judge: impl FnOnce() -> Result<Vec<String>, Unjudged>,
    provenance: Provenance,
) -> Ended {
    ended_with((inputs, kind), ran, released, judge, provenance, Ran::rows)
}

fn ended_with(
    (inputs, kind): (&Inputs, &str),
    ran: Result<&Ran, String>,
    released: Released,
    judge: impl FnOnce() -> Result<Vec<String>, Unjudged>,
    provenance: Provenance,
    rows: impl Fn(&Ran) -> Vec<Value>,
) -> Ended {
    let ungenerated = |ran: &Ran| ran.samples.whole() && !probe_form(&provenance.generator);
    let cut = match &ran {
        Err(refused) => Some(refused.clone()),
        Ok(ran) => (ran.cut.clone().or_else(|| ran.drained_hit()))
            .or_else(|| ungenerated(ran).then(|| Cut::new("generator")))
            .map(|cut| cut.what),
    };
    let ran = ran.ok();
    let whole = ran.filter(|ran| cut.is_none() && ran.samples.whole());
    let verdict = match (whole, &released) {
        (Some(_), Ok(_))
            if !provenance.limit_reached
                && provenance.teardown.is_none()
                && !provenance.unstopped =>
        {
            Some(judge())
        }
        _ => None,
    };
    let measures = match &verdict {
        Some(Ok(lines)) => (lines.iter())
            .map(|line| membered(line, provenance.install_run))
            .collect(),
        _ => Vec::new(),
    };
    let exit = i32::from(!matches!(verdict, Some(Ok(_))));
    let opens: Vec<Value> = ran.map_or(Vec::new(), rows);
    let drained: serde_json::Map<String, Value> = (PHASES.iter())
        .map(|&phase| {
            let counts = ran.map_or(Drained::default(), |ran| ran.drained_in(phase));
            let counts = json!({"hit": counts.hit, "other": counts.other});
            (phase.to_owned(), counts)
        })
        .collect();
    let written: serde_json::Map<String, Value> = (PHASES.iter())
        .map(|&phase| {
            let counts = ran.map_or(Written::default(), |ran| ran.written_in(phase));
            let counts = json!({"commands": counts.commands, "members": counts.members});
            (phase.to_owned(), counts)
        })
        .collect();
    let judged: Option<Unjudged> = verdict.and_then(Result::err);
    let limit_reached = provenance.limit_reached || judged.as_ref().is_some_and(|cut| cut.late);
    let record = json!({
        "form": FORM,
        "run": inputs.run,
        "cycle": inputs.cycle,
        "kind": kind,
        "seed": inputs.seed,
        "class": inputs.class,
        "commit": inputs.commit,
        "executable_sha256": provenance.executable_sha256,
        "tools_sha256": provenance.tools_sha256,
        "rustc": env!("KESTRIKE_RUSTC_VERSION"),
        "load_source": LOAD_SOURCE,
        "load_start": provenance.load_start,
        "load_end": provenance.load_end,
        "workload_sha256": provenance.workload_sha256,
        "wc_manifest_sha256": provenance.wc_manifest_sha256,
        "samples_sha256": provenance.samples_sha256,
        "targets_sha256": provenance.targets_sha256,
        "io": provenance.io,
        "shape": provenance.shape,
        "cpus": {
            "owner": provenance.cpus.owner(),
            "recovery": provenance.cpus.recovery().len(),
        },
        "warm": {"install_run": provenance.install_run},
        "generator": provenance.generator,
        "hugepages": provenance.hugepages,
        "opens": opens,
        "gets_reported_from_draining": drained,
        "payload_writes": written,
        "restart_wait_us": ran.and_then(|ran| ran.restart_wait_us),
        "cut": cut.as_deref().map(clipped),
        "teardown": provenance.teardown.as_deref().map(clipped),
        "unstopped": if provenance.unstopped { Some(UNSTOPPED_NOTE) } else { None },
        "release": released.as_deref().err().map(|refused| clipped(refused)),
        "kernel_read": released.as_deref().ok().map(clipped),
        "judge": judged.as_ref().map(|cut| clipped(&cut.why)),
        "measures": measures.len(),
        "verdict": if exit == 0 && measures.is_empty() { Some("none") } else { None },
        "limit": if limit_reached { Some(LIMIT_NOTE) } else { None },
        "authority": "fixture",
        "coverage": "harness",
        "exit": exit,
    });
    let mut record = record;
    if let Some(composed) = ran.and_then(|ran| ran.composition.as_ref()) {
        record["composition"] = composition(composed);
    }
    Ended {
        exit,
        measures,
        record,
    }
}

fn composition(composed: &Composed) -> Value {
    let phase = |phased: &Phased| {
        let tally = &phased.tally;
        let counted = |counts: &[u64], words: &[&'static str]| -> BTreeMap<&'static str, u64> {
            let stated = words.iter().copied().zip(counts.iter().copied());
            stated.filter(|&(_, count)| count > 0).collect()
        };
        let ops = Op::ALL.map(Op::word);
        let ended = |op: &Op| {
            counted(
                &phased.outcomes[*op as usize],
                &Outcome::ALL.map(Outcome::word),
            )
        };
        let outcomes: BTreeMap<&str, BTreeMap<&str, u64>> = (Op::ALL.iter())
            .map(|op| (op.word(), ended(op)))
            .filter(|(_, ended)| !ended.is_empty())
            .collect();
        json!({
            "open": phased.open,
            "issued": counted(&tally.issued, &ops),
            "outcomes": outcomes,
            "refused": tally.refused,
            "history": tally.history,
            "absent": tally.absent,
            "evicted": tally.evicted,
            "maintained": tally.maintained,
            "maintain_us": phased.maintain_us,
            "elapsed_us": phased.elapsed_us,
        })
    };
    let phases: serde_json::Map<String, Value> = (composed.phases.iter())
        .map(|(name, phased)| ((*name).to_owned(), phase(phased)))
        .collect();
    json!({
        "retired_units": composed.retired_units,
        "reserve_units": composed.reserve_units,
        "low_units": composed.low_units,
        "attach_budget_bytes": composed.attach_budget,
        "phases": phases,
    })
}
