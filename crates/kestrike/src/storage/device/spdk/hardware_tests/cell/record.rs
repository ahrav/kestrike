//! The records of a measured run: the identity line, the mappings file's step, and the run's end with `RECORD`.

use serde_json::{Value, json};

use super::clocked::Note;
use super::inputs::{Base, Inputs};
use super::journal::{Journaled, Opening, Word};
use super::ops::{Drained, Written};
use super::owner::{Cpus, Cut, FORM, Opened};
use super::phases::{Busy, End, PHASES, Ran};
use super::seconds::Second;

pub(crate) const IDENTITY: &str = "cell-identity";
pub(crate) const SAMPLES: &str = "cell-samples";
pub(crate) const RECORD: &str = "cell-record";
pub(crate) const SHIPPED: &str = "cell-shipped";
pub(crate) const OWNER_CODE: &str = "of the product";
pub(crate) const LOAD_SOURCE: &str = "/proc/loadavg";
const UNSTOPPED_NOTE: &str = "a driver's stop is unproven and the device stays bound: \
                              reboot the host before the next bind";
const LIMIT_NOTE: &str = "the command passed its limit and ended in process with exit 1; a run the controller ends at its limit \
                          on a host with no IOMMU is a killed owner, and the host is rebooted before the next bind";
pub(crate) const JUDGE_LATE: &str = "the judge ended past the limit";
const SHAPE_SCOPE: &str = "the attach alone: the command table and its shares, the read-ahead, the storage poll, the buffers and the open writes; \
                           the requests and the fills in flight, the index, the storage's marks and the end of a fill refused for want of a run are the cell's own";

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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shipped {
    generator: Value,
    clock: Value,
    journal: Value,
    store: Value,
    late_ns: Value,
    compare: Value,
    turn: Value,
    bodies: Value,
    gets_left_out: Value,
    volume_full: Value,
    phases: Vec<Value>,
}

impl Shipped {
    pub(crate) fn generator() -> Value {
        json!({"share_ppm": 0, "threads": "the peer's"})
    }

    pub(crate) fn of(lives: &[Value]) -> Self {
        let agreed = |name: &str| {
            let stated = lives.first().map(|life| &life[name]);
            let stated = stated.filter(|stated| lives.iter().all(|life| life[name] == **stated));
            stated.cloned().unwrap_or_default()
        };
        let phased = |name: &str| {
            let phases = lives.iter().map(|life| life[name].as_array().cloned());
            let phases: Option<Vec<Vec<Value>>> = phases.collect();
            phases.unwrap_or_default().concat()
        };
        let phases = phased("journal");
        let ends = (phases.iter()).flat_map(|phase| [&phase["begin"], &phase["end"]]);
        let ends: Option<Vec<bool>> = ends.map(|end| end["open"].as_bool()).collect();
        let ends = ends.unwrap_or_default();
        let journal = match (ends.contains(&true), ends.contains(&false)) {
            (true, false) => json!(Word::Plan.word()),
            (false, true) => json!(Word::Closed.word()),
            _ => Value::Null,
        };
        let bounds = phased("phases");
        let mut bounds = bounds.iter().map(|phase| &phase["late_ns"]);
        let late = bounds
            .next()
            .filter(|first| bounds.all(|bound| bound == *first));
        let full: Option<Vec<bool>> = lives
            .iter()
            .map(|life| life["volume_full"].as_bool())
            .collect();
        let full = full
            .filter(|full| !full.is_empty())
            .map(|full| full.contains(&true));
        let kept = |life: &Value| -> Vec<Value> {
            let phases = life["phases"].as_array().into_iter().flatten();
            let kept = phases.map(|phase| {
                json!({
                    "life": life["life"],
                    "phase": phase["phase"],
                    "evicted": phase["evicted"],
                    "standing_missed": phase["standing_missed"],
                    "set_read": phase["set_read"],
                })
            });
            kept.collect()
        };
        Self {
            phases: lives.iter().flat_map(kept).collect(),
            generator: agreed("generator"),
            clock: agreed("clock"),
            journal,
            store: (lives.last()).map_or(Value::Null, |life| life["store"].clone()),
            late_ns: late.cloned().unwrap_or_default(),
            compare: agreed("compare"),
            turn: json!({"word": agreed("turn")}),
            bodies: json!({
                "word": agreed("bodies"),
                "begins": agreed("begins"),
                "arrival": agreed("arrival"),
            }),
            gets_left_out: agreed("gets_left_out"),
            volume_full: full.map_or(Value::Null, Value::from),
        }
    }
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

pub(crate) fn same_volume(held: &[u8], line: &str) -> bool {
    let parsed = |text: &str| serde_json::from_str::<Value>(text).ok();
    let stood = std::str::from_utf8(held).ok().and_then(parsed);
    let (Some(mut stood), Some(ours)) = (stood, parsed(line)) else {
        return false;
    };
    let canonical = format!("{stood}\n").as_bytes() == held;
    let Some(named) = stood.get_mut("namespace").filter(|name| name.is_string()) else {
        return false;
    };
    *named = ours["namespace"].clone();
    canonical && stood == ours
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

pub(crate) struct Attached {
    pub(crate) compare: &'static str,
    pub(crate) end: End,
    pub(crate) clock: &'static str,
    pub(crate) clock_cause: Option<String>,
    pub(crate) shape_selected: Option<bool>,
    pub(crate) compared: Option<(Value, Value)>,
    pub(crate) notes: Vec<Note>,
    /// The record's member `serving`, which a run whose owner served a Report window on a running clock states: the clock, the Report period and deadline, the Reports' counts and the answer times its turns observed.
    pub(crate) serving: Option<Value>,
    pub(crate) pool_bytes: Option<u64>,
    pub(crate) concurrency: Option<u32>,
    pub(crate) fills_in_flight: Option<u32>,
    pub(crate) gets_in_flight: Option<u32>,
    pub(crate) journal: Word,
    /// The bodies' word as the run was asked, and the `bodies` and `fragments` members of a run that laid its fragments.
    pub(crate) bodies: (super::arrival::Word, Option<(Value, Value)>),
    /// The record includes the plan's recovery I/O share when the share exists and at least one entry in `ran.opens` has `open != Opened::Refused`.
    pub(crate) recovery_share: Option<crate::storage::HostShare>,
}

impl Attached {
    #[cfg(test)]
    pub(crate) fn scripted() -> Self {
        Self {
            compare: super::ops::Compare::Whole.word(),
            end: End::Refill,
            clock: "scripted",
            clock_cause: None,
            shape_selected: None,
            compared: None,
            notes: Vec::new(),
            serving: None,
            pool_bytes: None,
            concurrency: None,
            fills_in_flight: None,
            gets_in_flight: None,
            journal: Word::Closed,
            bodies: (super::arrival::Word::Whole, None),
            recovery_share: None,
        }
    }

    fn listed(&self) -> &'static [&'static str] {
        match self.end {
            End::Refill => &PHASES,
            End::Saturation => &PHASES[..3],
        }
    }
}

/// A judge error with `late: true` sets `limit_reached` even when `provenance.limit_reached` is false.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unjudged {
    pub(crate) why: String,
    pub(crate) late: bool,
}

/// The serialized `busy_ns` member equals `turns.busy_us * 1000` where the product fits `u64`, and is JSON `null` otherwise.
pub(crate) fn busy_text(busy: &Busy) -> String {
    let mut stated = turned("saturation", busy);
    stated["hits"] = busy.turns.hits.into();
    stated.to_string()
}

/// `busy_ns` represents `turns.busy_us` in nanoseconds; `made_ns` represents `made_us` in nanoseconds. Each field is JSON `null` if its own conversion overflows `u64`, and `made_ns` is also `null` where `made_us` is `None`.
pub(crate) fn fill_busy_text(busy: &Busy, made_us: Option<u64>) -> String {
    let mut stated = turned("load", busy);
    stated["fills"] = busy.turns.fills.into();
    stated["made_ns"] = made_us.and_then(|us| us.checked_mul(1_000)).into();
    stated.to_string()
}

fn turned(phase: &str, busy: &Busy) -> Value {
    let Busy {
        turns,
        span_us,
        cpu_ns,
        owner_cpu_ns,
    } = busy;
    json!({
        "phase": phase,
        "busy_ns": turns.busy_us.checked_mul(1_000),
        "busy_turns": turns.busy,
        "idle_turns": turns.idle,
        "span_us": span_us,
        "cpu_ns": cpu_ns,
        "owner_cpu_ns": owner_cpu_ns,
    })
}

pub(crate) fn busy_relayed(ended: Ended, ran: Option<&Ran>) -> Ended {
    relayed(ended, ran, |busy| Some(busy.turns.made_us))
}

#[cfg(test)]
pub(crate) fn composed_busy_relayed(ended: Ended, ran: Option<&Ran>) -> Ended {
    relayed(ended, ran, |_| None)
}

fn relayed(mut ended: Ended, ran: Option<&Ran>, made_us: fn(&Busy) -> Option<u64>) -> Ended {
    let Some(ran) = ran.filter(|_| ended.exit == 0) else {
        return ended;
    };
    let hits = ran.busy_in("saturation");
    let hits = hits.map(|busy| format!("BUSY {}", busy_text(&busy)));
    let fills = ran.busy_in("load");
    let fills = fills.map(|busy| format!("FILL-BUSY {}", fill_busy_text(&busy, made_us(&busy))));
    ended.measures.extend(hits.into_iter().chain(fills));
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
    let sets = super::binding::patch_sets();
    ended_on(sets, (inputs, kind), ran, released, judge, provenance)
}

/// Tests supply the native library's patch sets as `sets = (install_patches, commit_patches)`.
#[cfg(test)]
pub(crate) fn ended_on(
    sets: (Option<&str>, &str),
    (inputs, kind): (&Inputs, &str),
    ran: Result<&Ran, String>,
    released: Released,
    judge: impl FnOnce() -> Result<Vec<String>, Unjudged>,
    provenance: Provenance,
) -> Ended {
    let rows = |ran: &Ran| ran.opens.iter().map(|open| open.json()).collect();
    ended_with(
        (inputs, kind),
        ran,
        released,
        judge,
        (provenance, Attached::scripted()),
        rows,
        sets,
    )
}

#[cfg(test)]
pub(crate) fn ended_attached(
    sets: (Option<&str>, &str),
    (inputs, kind): (&Inputs, &str),
    ran: &Ran,
    released: Released,
    (provenance, attached): (Provenance, Attached),
) -> Ended {
    let unjudged = || Ok::<_, Unjudged>(Vec::new());
    let run = (inputs, kind);
    ended_with(
        run,
        Ok(ran),
        released,
        unjudged,
        (provenance, attached),
        Ran::rows,
        sets,
    )
}

pub(crate) fn cell_ended(
    (inputs, kind): (&Inputs, &str),
    ran: Result<&Ran, String>,
    released: Released,
    judge: impl FnOnce() -> Result<Vec<String>, Unjudged>,
    provenance: Provenance,
    attached: Attached,
) -> Ended {
    let sets = super::binding::patch_sets();
    ended_with(
        (inputs, kind),
        ran,
        released,
        judge,
        (provenance, attached),
        Ran::rows,
        sets,
    )
}

/// The record's `install_patches` is JSON `null` for an install patch set of `None`.
fn ended_with(
    (inputs, kind): (&Inputs, &str),
    ran: Result<&Ran, String>,
    released: Released,
    judge: impl FnOnce() -> Result<Vec<String>, Unjudged>,
    (provenance, attached): (Provenance, Attached),
    rows: impl Fn(&Ran) -> Vec<Value>,
    (install_patches, commit_patches): (Option<&str>, &str),
) -> Ended {
    let shipped = (ran.as_ref().ok()).and_then(|ran| ran.shipped.clone());
    let generated = match &shipped {
        Some(shipped) => shipped.generator == Shipped::generator(),
        None => probe_form(&provenance.generator),
    };
    let ungenerated = |ran: &Ran| ran.samples.whole() && !generated;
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
    let mut opens: Vec<Value> = ran.map_or(Vec::new(), rows);
    for (open, note) in opens.iter_mut().zip(&attached.notes) {
        open["clock_wait_us"] = json!(note.wait_us);
        open["label"] = json!(note.label);
    }
    let drained: serde_json::Map<String, Value> = (attached.listed().iter())
        .map(|&phase| {
            let counts = ran.map_or(Drained::default(), |ran| ran.drained_in(phase));
            let counts = json!({"hit": counts.hit, "other": counts.other});
            (phase.to_owned(), counts)
        })
        .collect();
    let written: serde_json::Map<String, Value> = (attached.listed().iter())
        .map(|&phase| {
            let counts = ran.map_or(Written::default(), |ran| ran.written_in(phase));
            let counts = json!({"commands": counts.commands, "members": counts.members});
            (phase.to_owned(), counts)
        })
        .collect();
    let mut seconds: serde_json::Map<String, Value> = (attached.listed().iter())
        .map(|&phase| (phase.to_owned(), json!([])))
        .collect();
    for (phase, phased) in ran.map_or(&[][..], |ran| &ran.drive_seconds) {
        let stated = phased.iter().map(Second::stated).collect();
        seconds.insert((*phase).to_owned(), Value::Array(stated));
    }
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
        "install_patches": install_patches,
        "commit_patches": commit_patches,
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
            "node": provenance.cpus.node(),
            "arena_node": provenance.cpus.memory_node(),
            "storage_node": provenance.cpus.memory_node(),
        },
        "warm": {"install_run": provenance.install_run},
        "generator": shipped.as_ref().map_or(&provenance.generator, |said| &said.generator),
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
    record["drive_seconds"] = json!(seconds);
    record["clock"] = json!(attached.clock);
    record["clock_cause"] = json!(attached.clock_cause.as_deref().map(clipped));
    record["shape_selected"] = json!(attached.shape_selected);
    // A run writes the two members together where it states the rates of its volume, and neither where it states none.
    if let Some((operations, bytes)) = inputs.volume_rates {
        record["shape_scope"] = json!(SHAPE_SCOPE);
        record["volume_rates"] = json!({"operations": operations, "bytes_per_s": bytes});
    }
    let (shape_run, shape_product) = attached.compared.clone().unzip();
    record["shape_run"] = json!(shape_run);
    record["shape_product"] = json!(shape_product);
    record["compare"] = json!(attached.compare);
    record["pool_bytes"] = json!(attached.pool_bytes);
    let slots = ran.map(|ran| ran.concurrency).or(attached.concurrency);
    record["concurrency"] = json!(slots);
    let fills = ran.map(|ran| ran.fills).or(attached.fills_in_flight);
    record["fills_in_flight"] = json!(fills);
    let attach = |ran: &Ran| ran.opens.iter().any(|open| open.open != Opened::Refused);
    if let Some(share) = attached.recovery_share.filter(|_| ran.is_some_and(attach)) {
        record["recovery_share"] = super::shape::share_json(share);
    }
    if let Some(gets) = attached.gets_in_flight {
        record["bounds"] = json!({"gets": gets, "fills": fills});
        record["in_flight"] = json!(ran.map_or_else(Default::default, placed));
    }
    record["journal"] = json!(attached.journal.word());
    if attached.journal == Word::Plan && shipped.is_none() {
        let read = ran.map(|ran| &ran.journal);
        record["store"] = json!("memory");
        record["journal_opening"] = json!(read.and_then(|read| read.opening).map(opening));
        record["journal_phases"] = json!(read.map_or_else(Default::default, Journaled::phased));
    }
    let (word, laid) = &attached.bodies;
    let (bodies, fragments) = laid.clone().unzip();
    record["bodies"] = bodies.unwrap_or_else(|| json!({"word": word.word()}));
    if let Some(shipped) = shipped {
        record["owner_code"] = json!(OWNER_CODE);
        record["owner_record"] = json!(SHIPPED);
        record["clock"] = shipped.clock;
        record["clock_cause"] = Value::Null;
        record["journal"] = shipped.journal;
        record["store"] = shipped.store;
        record["late_ns"] = shipped.late_ns;
        record["compare"] = shipped.compare;
        record["turn"] = shipped.turn;
        record["bodies"] = shipped.bodies;
        record["owner_phases"] = json!(shipped.phases);
        record["volume_full"] = shipped.volume_full;
        if !shipped.gets_left_out.is_null() {
            record["gets_left_out"] = shipped.gets_left_out;
        }
    }
    if let Some(fragments) = fragments {
        record["fragments"] = fragments;
    }
    if let Some(serving) = attached.serving {
        record["serving"] = serving;
    }
    let closed: Vec<&str> = ran.map_or(Vec::new(), |ran| {
        ran.busy.iter().map(|(phase, _)| *phase).collect()
    });
    record["phases"] = json!(closed);
    // A run states the member only where a phase grew the samples' store inside its span, behind the room it was given.
    let grown = ran.map_or(Vec::new(), |ran| ran.samples.grown());
    if !grown.is_empty() {
        let grown: serde_json::Map<String, Value> = (grown.into_iter())
            .map(|(phase, times)| (phase.to_owned(), json!(times)))
            .collect();
        record["samples_grown"] = json!(grown);
    }
    Ended {
        exit,
        measures,
        record,
    }
}

fn placed(ran: &Ran) -> serde_json::Map<String, Value> {
    let kind = |places: &super::timed::Places| {
        json!({
            "most": places.most,
            "waited": places.waited,
            "wait_p99_us": places.wait_p99_us,
        })
    };
    let phased = |(phase, busy): &(&str, Busy)| {
        let [gets, fills] = busy.turns.apart.as_ref()?;
        let places = json!({"gets": kind(gets), "fills": kind(fills)});
        Some(((*phase).to_owned(), places))
    };
    ran.busy.iter().filter_map(phased).collect()
}

fn opening(opening: Opening) -> Value {
    json!({
        "region_blocks": opening.region,
        "share_bytes": opening.share_bytes,
        "share_interval_us": opening.share_interval,
        "pass_unit_ns": opening.pass_unit_ns,
        "pass_run_units": opening.pass_run_units,
    })
}
