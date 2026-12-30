//! A sealed run uses one volume and one boot across three owner lives.

super::super::binding::head_form! {
use std::path::Path;

use serde_json::{Map, Value, json};

use super::super::inputs::Reader;
use super::super::loads::{Ask, Load, Rows, Sealed, Tenure};
use super::super::loads_tape::{LOAD, Round, SATURATION, STEADY, Section, taken, written};
use super::super::measure::regular;
use super::super::ops::Class;
use super::super::phases::Plan as Phases;
use super::super::samples::Samples;
use super::super::shipped::{Control, Report};
use super::super::tape::{Header, Tape};
use super::super::timed::Row;
use super::super::tools::sha256_of;

pub(in super::super) const RESTART: &str = "restart";
const REFILL: &str = "refill";
const SECOND_NS: u64 = 1_000_000_000;
pub(in super::super) const UNREAD: &str = "not read on the owner that ships";
const RULES: &str = "verification/measurement/targets/value-rules.md";
const PAIRED: &str = "verification/measurement/targets/value-rules-paired.md";
/// `VOID` and `READING` quote [`RULES`].
pub(in super::super) const VOID: &str =
    "A run that reads `void` by the seal's gates is ordered again with its seed.";
pub(in super::super) const READING: &str = "Each row takes 5 runs and the rule `median`.";
const CLEARED: &str =
    "the product's writer cleared the checkpoint's name from the shard record ahead of life 3";
const UNZEROED: &str = "a zeroed root area makes the owner of a volume that one host reaches refuse its start as BlankDevice, and an owner of ebs starts cold with the units as they stand";

/// `STARTS` lists `Report::start` values in owner-life order.
const STARTS: [&str; 3] = ["fresh", "warm", "cold"];

pub(in super::super) struct Order<'t> {
    tape: &'t Tape,
    steady: usize,
    restart: usize,
    most: u32,
    gets: u64,
    saturation_ns: u64,
    restart_ns: u64,
    refill_ns: u64,
    ttl_ms: u32,
}

impl<'t> Order<'t> {
    pub(in super::super) fn of(
        phases: &Phases,
        tape: &'t Tape,
        gets_a_second: u64,
        ttl_ms: u32,
    ) -> Result<Self, String> {
        if phases.full {
            return Err("the sealed order: the workload holds a member composition".to_owned());
        }
        let span = |seconds: u64| seconds.checked_mul(SECOND_NS).filter(|&span| span > 0);
        let spans = [
            phases.saturation_s,
            phases.restart_span_s,
            phases.refill_cap_s,
        ];
        let [Some(saturation_ns), Some(restart_ns), Some(refill_ns)] = spans.map(span) else {
            return Err("the sealed order: a span of 0 or past the clock".to_owned());
        };
        let steady = phases.rate.checked_mul(phases.steady_s);
        let steady = steady.and_then(|rows| usize::try_from(rows).ok());
        let steady = steady.filter(|rows| (1..=tape.open().len()).contains(rows));
        let gets = gets_a_second.checked_mul(phases.saturation_s);
        let ahead = |row: &Row| {
            row.offset_us
                .is_some_and(|offset| offset < restart_ns / 1_000)
        };
        Ok(Self {
            tape,
            steady: steady.ok_or("the sealed order: the tape is shorter than the steady phase")?,
            restart: tape.open().partition_point(ahead),
            most: phases.shape.concurrency,
            gets: gets.ok_or("the sealed order: the saturation's gets pass u64")?,
            saturation_ns,
            restart_ns,
            refill_ns,
            ttl_ms,
        })
    }

    fn lives(&self) -> [Vec<Sealed<'t>>; 3] {
        let phase = |name, rows| Sealed {
            name,
            rows,
            most: self.most,
            span_ns: None,
            commanded: false,
            patience_ns: 0,
        };
        let rows = self.tape.open();
        let steady = &rows[..self.steady];
        let load = Sealed {
            patience_ns: self.refill_ns,
            ..phase(LOAD, Rows::Laid)
        };
        let steady = phase(STEADY, Rows::Open(steady));
        let saturation = Sealed {
            span_ns: Some(self.saturation_ns),
            ..phase(SATURATION, Rows::Cycled(self.gets))
        };
        let restart = Sealed {
            span_ns: Some(self.restart_ns),
            commanded: true,
            ..phase(RESTART, Rows::Open(&rows[..self.restart]))
        };
        let refill = Sealed {
            span_ns: Some(self.refill_ns),
            commanded: true,
            ..phase(REFILL, Rows::Laid)
        };
        [vec![load, steady, saturation], vec![restart], vec![refill]]
    }
}

pub(in super::super) fn readied(
    load: &mut Load,
    control: &Control,
    asks: &[Ask<'_>],
) -> Result<(), String> {
    if let [ask @ Ask::Sealed(sealed)] = asks
        && sealed.commanded
    {
        load.plan_ahead(*ask)?;
        let unjournaled = sealed.name == RESTART;
        let order = std::sync::atomic::Ordering::Release;
        control.unjournaled.store(unjournaled, order);
    }
    Ok(())
}

pub(in super::super) struct Lived {
    pub(in super::super) tenure: Tenure<Report>,
    pub(in super::super) rounds: Vec<Round>,
    pub(in super::super) ahead: u64,
    pub(in super::super) command: Option<u64>,
}

pub(in super::super) trait Cell {
    fn live(&mut self, life: u64, asks: &[Ask<'_>]) -> Result<Lived, String>;
    fn uncheckpointed(&mut self) -> Result<(), String>;
    fn stated(&self, life: u64, tenure: Tenure<Report>) -> Value;
    fn judged(&mut self, text: &str) -> Result<Vec<String>, String>;
}

pub(in super::super) struct Played {
    pub(in super::super) records: Vec<Value>,
    pub(in super::super) samples: Option<Samples>,
}

struct Kept {
    sections: Vec<Section>,
    rounds: Vec<Round>,
}

fn fault(record: &Value, sealed: &[Sealed<'_>], start: &str, behind: &str) -> Option<String> {
    let first = sealed.first().map_or("", |phase| phase.name);
    let why = [&record["cut"], &record["failed"]];
    let why = why.into_iter().find_map(Value::as_str);
    let why = why.unwrap_or("the record states no cause");
    match record["start"].as_str() {
        None => return Some(format!("{first}: {why}")),
        Some(started) if started != start => {
            return Some(format!(
                "{first}: the owner started {started}, and the order asks {start}: {why}"
            ));
        }
        Some(_) => {}
    }
    let loaded = &record["loaded"];
    if start == "cold" && *loaded != json!([0, 0]) {
        return Some(format!(
            "{first}: a cold owner holds and loads no object, and this one reads {loaded}"
        ));
    }
    let ran = record["phases"].as_array().map_or(&[][..], Vec::as_slice);
    for (at, phase) in sealed.iter().enumerate() {
        let name = phase.name;
        let Some(ran) = ran.get(at).filter(|ran| ran["phase"] == name) else {
            return Some(format!("{name}: the phase is missing: {why}"));
        };
        if let Some(failed) = ran["failed"].as_str() {
            return Some(format!("{name}: {failed}"));
        }
    }
    (record["exit"] != 0).then(|| format!("{behind}: {why}"))
}

fn lives(
    order: &Order<'_>,
    cell: &mut impl Cell,
    (records, kept, cleared): (&mut Vec<Value>, &mut Vec<Kept>, &mut bool),
) -> Result<(), String> {
    let lives = order.lives();
    let firsts = lives.each_ref().map(|sealed| sealed[0].name);
    for (at, (sealed, start)) in lives.iter().zip(STARTS).enumerate() {
        let (life, first) = (at as u64 + 1, firsts[at]);
        let named = |why: String| format!("{first}: {why}");
        if start == "cold" {
            let dropped = cell.uncheckpointed();
            dropped.map_err(|why| named(format!("the checkpoint's name stays: {why}")))?;
            *cleared = true;
        }
        let asks: Vec<Ask<'_>> = sealed.iter().copied().map(Ask::Sealed).collect();
        let lived = cell.live(life, &asks).map_err(named)?;
        let command = lived.command.map(|command| (lived.ahead, command));
        let section = |sealed: &Sealed<'_>| Section {
            name: sealed.name,
            due: matches!(sealed.rows, Rows::Open(_)),
            command: command.filter(|_| sealed.commanded),
            until: (sealed.span_ns).filter(|_| matches!(sealed.rows, Rows::Cycled(_))),
        };
        kept.push(Kept {
            sections: sealed.iter().map(section).collect(),
            rounds: lived.rounds,
        });
        let record = cell.stated(life, lived.tenure);
        let behind = firsts.get(at + 1).copied().unwrap_or(first);
        let fault = fault(&record, sealed, start, behind);
        records.push(record);
        fault.map_or(Ok(()), Err)?;
        if first == RESTART {
            aged(kept, order.ttl_ms)?;
        }
    }
    Ok(())
}

/// To rule out key expiry during `RESTART`, `aged` requires the last restart answer to end strictly less than `ttl_ms` after the first round begins.
fn aged(kept: &[Kept], ttl_ms: u32) -> Result<(), String> {
    let ttl_ns = u64::from(ttl_ms) * 1_000_000;
    let laid = kept.first().and_then(|life| life.rounds.first());
    let last = (kept.last().into_iter()).flat_map(|life| &life.rounds);
    let end = last
        .flat_map(|round| &round.answers)
        .map(|answer| answer.end);
    let ages = end
        .max()
        .zip(laid)
        .map(|(end, laid)| end.saturating_sub(laid.begin));
    match ages {
        Some(age) if age < ttl_ns => Ok(()),
        _ => Err(format!(
            "{RESTART}: the first key laid was {} ns old at its end, and a key lives {ttl_ns} ns",
            ages.unwrap_or(0)
        )),
    }
}

fn sampled(
    (header, run, limit): (&Header, &str, u64),
    classes: &[Class],
    kept: &[Kept],
) -> Result<Samples, String> {
    let writes = written(kept.iter().flat_map(|life| &life.rounds))?;
    let mut samples = Samples::bounded(limit);
    samples.header(header, run).map_err(|cut| cut.what)?;
    for life in kept {
        taken(
            &mut samples,
            &life.sections,
            (classes, &writes),
            &life.rounds,
        )?;
    }
    Ok(samples)
}

const HITS: &str =
    "steady, life 1: from the get's instant on the tape to the peer's reading of its last datagram";
const START: &str = "from the instant of the owner's start, read once its memory stands, behind the read of the host-local record, and ahead of that memory's registration and of the owner's first act on the volume";
const INSTANTS: [(&str, &str, &str); 10] = [
    ("hit-latency-p50", HITS, ""),
    ("hit-latency-p90", HITS, ""),
    ("hit-latency-p99", HITS, ""),
    ("hit-latency-large-p99", HITS, ""),
    (
        "fill-latency-p99",
        "steady, life 1: from the instant of the get that missed to the peer's reading of the owner's answer to the fill",
        "",
    ),
    (
        "hit-throughput",
        "saturation, life 1: from the phase's begin to the later of its span's end and its last answer",
        "",
    ),
    (
        "fill-throughput",
        "load, life 1: from the phase's begin to its last answer",
        "",
    ),
    ("first-recovered-hit", "restart, life 2: ", START),
    ("origin-load", "restart, life 2: ", START),
    ("refill-time", "refill, life 3: ", START),
];

const DIFFERS: [&str; 5] = [
    "a hit ends at the last datagram that the peer takes and a fill at the owner's answer, so each latency holds the owner's network turn; the owner's report states the busy time of its thread over a phase, in phases[i].thread, and no share of one latency",
    "the peer holds at most rates.concurrency requests at once in every phase, and fewer where the owner's plan has fewer places; phases[i].in_flight_most states a peak for each kind of request and not for their sum; a free place goes to a waiting get first, where the old cell starts a waiting fill ahead of the next row; the rows against the hardware limit fill every place of the owner",
    "of two misses of one key that overlap, the second sends no fill, where the old cell fills both, so origin-load can read lower than the old cell's by each such second miss",
    "command_us is the owner's start once its memory stands and ahead of that memory's registration, and begin_us is read ahead of that memory",
    "one peer thread carries both sessions and sends the first frame of each request ahead of the next request, send i on session i % 2 or on the other where that one has no place, since the judge holds the begins of a phase to the tape's order; the old cell starts each request by a call from the one thread that also turns its storage, with no session and no datagram; the rows against the hardware limit run one thread a session where the host has the processors",
];

pub(in super::super) fn targeted(text: &[u8], kind: &str) -> Result<Vec<String>, String> {
    let unread = || "the targets file states no list of ids".to_owned();
    let read: Value = serde_json::from_slice(text).map_err(|_| unread())?;
    let targets = read["targets"].as_array().ok_or_else(unread)?;
    let ids = targets.iter().map(|target| target["id"].as_str());
    let ids: Option<Vec<String>> = ids.map(|id| id.map(str::to_owned)).collect();
    let ids = ids.filter(|ids| !ids.is_empty()).ok_or_else(unread)?;
    let mut seen = std::collections::BTreeSet::new();
    let of_kind = |id: &str| {
        id.strip_prefix(kind)
            .is_some_and(|name| name.starts_with('.'))
    };
    match ids
        .iter()
        .find(|id| !of_kind(id) || !seen.insert(id.as_str()))
    {
        Some(id) => Err(format!(
            "the targets file: {id} stands twice or is of another kind than {kind}"
        )),
        None => Ok(ids),
    }
}

fn measures(
    (kind, targets): (&str, &[String]),
    lines: &[String],
    failed: Option<&str>,
) -> Result<Map<String, Value>, String> {
    let read = |line: &String| serde_json::from_str::<Value>(line.strip_prefix("MEASURE ")?).ok();
    let read: Option<Vec<Value>> = lines.iter().map(read).collect();
    let read = read.ok_or("a line of the judge does not read")?;
    let measure = |id: &String| {
        let name = id
            .strip_prefix(kind)
            .and_then(|name| name.strip_prefix('.'));
        let taken = INSTANTS.iter().find(|(known, ..)| Some(*known) == name);
        let line = read.iter().find(|line| line["target"] == id.as_str());
        let why = match (failed, taken) {
            (Some(why), _) => why.to_owned(),
            (None, None) => {
                "the sealed order takes no instants for a measure of this name".to_owned()
            }
            (None, Some(_)) => "measure-judge printed no line for it".to_owned(),
        };
        let stated = match (taken, line) {
            (Some((_, phase, from)), Some(line)) => json!({
                "value": line["value"],
                "low": line["low"],
                "high": line["high"],
                "instants": format!("{phase}{from}"),
            }),
            _ => json!({"absent": UNREAD, "why": why}),
        };
        (id.clone(), stated)
    };
    Ok(targets.iter().map(measure).collect())
}

pub(in super::super) fn counted(
    header: &Header,
    seeds: &[u64],
    [tape, keys_max]: [u64; 2],
    (tools_sha256, targets_sha256): (&str, &str),
    build: Value,
    top: &Path,
) -> Result<Value, String> {
    let digest = |file: &str| {
        let path = top.join(file);
        let read = regular(&path).map(|bytes| sha256_of(&bytes));
        read.map_err(|error| {
            let name = Reader::name("TOP");
            format!("{name}: {}: {:?}", path.display(), error.kind())
        })
    };
    let (rules, paired) = (digest(RULES)?, digest(PAIRED)?);
    Ok(json!({
        "build": build,
        "workload_sha256": header.workload_sha256,
        "kind": header.kind,
        "seed": header.seed,
        "seeds": seeds,
        "keys": {"tape": tape, "above": keys_max.saturating_sub(tape), "keys_max": keys_max},
        "tools_sha256": tools_sha256,
        "targets_sha256": targets_sha256,
        "value_rules_sha256": rules,
        "value_rules_paired_sha256": paired,
        "void": VOID,
        "reading": READING,
    }))
}

pub(in super::super) fn played(
    order: &Order<'_>,
    (run, limit, classes): (&str, u64, &[Class]),
    (counted, targets): (Value, &[String]),
    cell: &mut impl Cell,
) -> Played {
    let (mut records, mut kept, mut cleared) = (Vec::new(), Vec::new(), false);
    let header = order.tape.header();
    let ran = lives(order, cell, (&mut records, &mut kept, &mut cleared));
    let samples = || sampled((header, run, limit), classes, &kept);
    let published = samples();
    let unwritten = published.as_ref().err().cloned();
    let judged = ran.and_then(|()| {
        let text = samples()?.taken_text();
        (cell.judged(&text)).map_err(|why| format!("the judge: {why}"))
    });
    let of = (header.kind.as_str(), targets);
    let (measures, failed) = match judged.and_then(|lines| measures(of, &lines, None)) {
        Ok(measures) => (measures, None),
        Err(why) => {
            let absent = measures(of, &[], Some(&why)).unwrap_or_default();
            (absent, Some(why))
        }
    };
    records.push(json!({
        "life": "the sealed order",
        "counted": counted,
        "measures": measures,
        "differs": DIFFERS,
        "cold_start": {
            "by": cleared.then_some(CLEARED),
            "metadata_zeroed": false,
            "why": UNZEROED,
        },
        "samples_unwritten": unwritten,
        "failed": failed,
        "cut": null,
        "exit": i32::from(failed.is_some()),
    }));
    Played {
        records,
        samples: published.ok(),
    }
}
}
