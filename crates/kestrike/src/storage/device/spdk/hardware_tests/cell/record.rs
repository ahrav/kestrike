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

impl Ended {
    pub(crate) fn lines(&self) -> Vec<(&'static str, String)> {
        match &self.record {
            Value::Array(lives) => (lives.iter())
                .map(|life| (SHIPPED, life.to_string()))
                .collect(),
            record => vec![("RECORD", record.to_string())],
        }
    }

    pub(crate) fn text(&self) -> String {
        let lines = self.lines().into_iter();
        lines.map(|(_, line)| line + "\n").collect()
    }

    pub(crate) fn unsynced(&mut self, kind: std::io::ErrorKind) {
        self.exit = 1;
        self.measures.clear();
        let record = match &mut self.record {
            Value::Array(lives) => lives.last_mut(),
            record => {
                record["measures"] = 0.into();
                record["verdict"] = Value::Null;
                Some(record)
            }
        };
        if let Some(record) = record {
            record["exit"] = 1.into();
            record["unsynced"] = format!("{kind:?}").into();
        }
    }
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
    if let Some(ran) = ran.as_ref().ok().filter(|ran| !ran.lives.is_empty()) {
        return lived(&ran.lives, (inputs, kind), &provenance, &released, sets);
    }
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

fn stood(
    (inputs, kind): (&Inputs, &str),
    provenance: &Provenance,
    released: &Released,
    (install_patches, commit_patches): (Option<&str>, &str),
    limit_reached: bool,
) -> serde_json::Map<String, Value> {
    let stood = json!({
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
        "cpus": {
            "owner": provenance.cpus.owner(),
            "recovery": provenance.cpus.recovery().len(),
            "node": provenance.cpus.node(),
            "arena_node": provenance.cpus.memory_node(),
            "storage_node": provenance.cpus.memory_node(),
        },
        "warm": {"install_run": provenance.install_run},
        "hugepages": provenance.hugepages,
        "teardown": provenance.teardown.as_deref().map(clipped),
        "unstopped": if provenance.unstopped { Some(UNSTOPPED_NOTE) } else { None },
        "release": released.as_deref().err().map(|refused| clipped(refused)),
        "kernel_read": released.as_deref().ok().map(clipped),
        "limit": if limit_reached { Some(LIMIT_NOTE) } else { None },
    });
    match stood {
        Value::Object(stood) => stood,
        _ => serde_json::Map::new(),
    }
}

pub(crate) fn lived(
    lives: &[Value],
    (inputs, kind): (&Inputs, &str),
    provenance: &Provenance,
    released: &Released,
    sets: (Option<&str>, &str),
) -> Ended {
    let late = provenance.limit_reached;
    let mut stood = stood((inputs, kind), provenance, released, sets, late);
    // A life states the pages of its owner's arena under this name.
    if let Some(share) = stood.remove("hugepages") {
        stood.insert("unit_hugepages".to_owned(), share);
    }
    let mut lives = lives.to_vec();
    for life in lives.iter_mut().filter_map(Value::as_object_mut) {
        life.extend(stood.clone());
    }
    let teardown = (provenance.teardown.as_ref()).map(|why| format!("teardown: {why}"));
    let behind = teardown
        .or_else(|| (released.as_ref().err()).map(|why| format!("release: {why}")))
        .or_else(|| late.then(|| "limit".to_owned()))
        .or_else(|| {
            provenance
                .samples_sha256
                .is_none()
                .then(|| super::measure::UNPUBLISHED.to_owned())
        });
    if let Some((why, last)) = behind.zip(lives.last_mut()) {
        if last["cut"].is_null() {
            last["cut"] = clipped(&why).into();
        }
        last["exit"] = 1.into();
    }
    let failed = lives.iter().any(|life| life["exit"] != 0);
    Ended {
        exit: i32::from(failed),
        measures: Vec::new(),
        record: Value::Array(lives),
    }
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
    let sets = (install_patches, commit_patches);
    let stood = stood((inputs, kind), &provenance, &released, sets, limit_reached);
    let mut record = json!({
        "form": FORM,
        "targets_sha256": provenance.targets_sha256,
        "io": provenance.io,
        "shape": provenance.shape,
        "generator": provenance.generator,
        "opens": opens,
        "gets_reported_from_draining": drained,
        "payload_writes": written,
        "restart_wait_us": ran.and_then(|ran| ran.restart_wait_us),
        "cut": cut.as_deref().map(clipped),
        "judge": judged.as_ref().map(|cut| clipped(&cut.why)),
        "measures": measures.len(),
        "verdict": if exit == 0 && measures.is_empty() { Some("none") } else { None },
        "authority": "fixture",
        "coverage": "harness",
        "exit": exit,
    });
    if let Some(members) = record.as_object_mut() {
        members.extend(stood);
    }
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
    if attached.journal == Word::Plan {
        let read = ran.map(|ran| &ran.journal);
        record["store"] = json!("memory");
        record["journal_opening"] = json!(read.and_then(|read| read.opening).map(opening));
        record["journal_phases"] = json!(read.map_or_else(Default::default, Journaled::phased));
    }
    let (word, laid) = &attached.bodies;
    let (bodies, fragments) = laid.clone().unzip();
    record["bodies"] = bodies.unwrap_or_else(|| json!({"word": word.word()}));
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
