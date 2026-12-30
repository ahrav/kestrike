//! The constants the measurement records' rules read.
//!
//! An array that stands for a set holds its texts in ascending order of code points. A decoded value
//! preserves insertion order and holds an [`Integer`] where the records write an integer and a float
//! where they write a float.

use std::sync::LazyLock;

use crate::hit_gate::MAX_RUNS;
use crate::json::{Integer, Object, Value};
use crate::text::Text;

/// The records' directory, relative to the checkout's top level that the caller passes.
pub const RECORDS_PATH: &str = "verification/measurement";

pub const KINDS: [&str; 3] = ["frame", "statistics", "policy"];

pub static ENVELOPE: LazyLock<Value> = LazyLock::new(|| {
    object([
        ("version", integer(1)),
        ("section", string("measurement-frame")),
    ])
});

pub const EVIDENCE: [&str; 4] = ["model", "simulation", "hardware", "store"];

pub const CLASSES: [(&str, &str); 3] = [
    ("warm-takeover", "treatment"),
    ("same-host-restart", "reported apart"),
    ("volume-loss-control", "control"),
];

pub const COLD: &str = "volume-loss-control";

pub const SOURCES: [&str; 4] = ["producer", "campaign", "ticket", "handoff"];

pub const HANDOFF: &str = "completion-plan U5";

pub const LABELS: [(&str, [&str; 2]); 2] = [
    ("state", ["published", "abandoned"]),
    ("bound", ["entries", "words"]),
];

pub const UNITS: [&str; 15] = [
    "attempts", "bytes", "bytes/s", "cpu-s", "entries", "gauge", "lsn", "ops/s", "passes", "ratio",
    "requests", "s", "suffixes", "units", "us",
];

pub const TIMING: [&str; 5] = ["bytes/s", "cpu-s", "ops/s", "s", "us"];

pub const H: &str = "hit_latency";

pub const F: &str = "fill_latency";

pub const RETAINED: &str = "retained_hit_recovery";

pub const TAIL: &str = "request_tail";

pub const READERS: [&str; 2] = [H, TAIL];

pub const FAMILY: [&str; 11] = [
    "first_safe_hit",
    RETAINED,
    "sustained_fill_readiness",
    "rto",
    TAIL,
    "origin_demand",
    "goodput",
    "held_capacity",
    "peak_ram",
    H,
    F,
];

pub const WARM: [&str; 8] = [
    "s_membership",
    "certified_cut",
    "certified_frontier",
    "eligible_exclusions",
    "fault_local_damage",
    "preserved_unaffected_bytes",
    "protected_history_pressure",
    "interruption_ancestry",
];

pub const STAGES: [&str; 7] = [
    "detection",
    "fresh_host_attachment",
    "authority",
    "coverage",
    "read_decode_install",
    "first_correct_recovered_hit",
    "full_load_readiness",
];

pub const CONTROLS: [(&str, &str); 6] = [
    ("aa", "null"),
    ("always-miss", "retention-fails"),
    ("leaked-capacity", "plateau-fails"),
    ("foreground-hog", "hit-gate-fails"),
    ("advertised-rate", "uncredited"),
    ("calibration-drift", "stable"),
];

pub const CONTRASTS: [&str; 2] = ["class", "revision"];

pub const SETS: [&str; 3] = ["null", "pilot", "held-out"];

pub const ORDERS: [&str; 2] = ["ABBA", "BAAB"];

pub const COLUMNS: [(&str, &str); 2] = [
    ("hardware", "Inconclusive: platform row unsupported"),
    (
        "store",
        "Conditional: no ST1 to ST8 store qualification is recorded",
    ),
];

pub const PASS: &str = "PASS";

pub const REGRESSION: &str = "UNACCEPTABLE_REGRESSION";

pub const UNDECIDED: &str = "INCONCLUSIVE";

pub const VERDICTS: [&str; 3] = [PASS, REGRESSION, UNDECIDED];

pub const VERDICT_NAMES: [&str; 4] = ["pass", "fail", "inconclusive", "handoff"];

pub const COMPARISON_KEYS: [&str; 9] = [
    "cells",
    "columns",
    "contrasts",
    "frozen",
    "requalification",
    "row_classes",
    "sets",
    "sizing",
    "verdicts",
];

pub const SIZING: &str = "shared-volume-sizing";

pub const DERIVED: [&str; 2] = ["aa", "calibration-drift"];

pub const WARM_ONLY: [&str; 2] = [RETAINED, "held_capacity"];

pub const PROPERTIES: [&str; 3] = ["P-N-341", "P-N-343", "P-N-344"];

pub const IDENTITY: [&str; 11] = [
    "campaign",
    "commit",
    "patch_sha256",
    "cpu_family",
    "class",
    "field",
    "stratum",
    "evidence",
    "host",
    "samples_sha256",
    "n_max",
];

pub const ENVELOPE_KEYS: [&str; 8] = [
    "n_max",
    "e_max",
    "volume_size_bytes",
    "iops",
    "host_sharing",
    "platform_row",
    "cpu_family",
    "workload_sha256",
];

pub const MEASURED: [&str; 2] = ["hardware", "simulation"];

pub static HEADER: LazyLock<Value> = LazyLock::new(|| {
    let all = ["model", "hardware", "simulation"];
    object([
        ("rate", strings(&MEASURED)),
        ("locality", strings(&MEASURED)),
        ("ticks_per_second", strings(&["simulation"])),
        ("b_pages", strings(&all)),
        ("k_slots", strings(&all)),
        ("s_units_per_slot", strings(&all)),
        ("n_max", strings(&MEASURED)),
        ("e_max", strings(&MEASURED)),
        ("device_model", strings(&["hardware"])),
        ("cpu_family", strings(&["hardware"])),
        ("objects_measured", strings(&MEASURED)),
        ("always_miss_saturates", strings(&MEASURED)),
        ("volume_size_bytes", strings(&["hardware"])),
        ("iops", strings(&["hardware"])),
        ("host_sharing", strings(&["hardware"])),
        ("platform_row", strings(&["hardware"])),
        ("workload_sha256", strings(&MEASURED)),
        ("c_page", strings(&["store"])),
    ])
});

/// The floor kind and the fewest expected exceedances that report a quantile as its value.
pub(super) const QUANTILE_FLOOR: (&str, u64) = ("quantile", 10);

/// The floor kind and the fewest expected exceedances that report a quantile as an edge rate.
pub(super) const EDGE_FLOOR: (&str, u64) = ("edge", 1);

/// Quantiles with fewer than one expected exceedance use this floor kind.
pub(super) const BEYOND: &str = "beyond the sample";

pub static FLOORS: LazyLock<Value> = LazyLock::new(|| {
    object([
        (QUANTILE_FLOOR.0, integer(QUANTILE_FLOOR.1)),
        (EDGE_FLOOR.0, integer(EDGE_FLOOR.1)),
    ])
});

/// The SHA-256 of no bytes, in lower-case hexadecimal.
pub const NO_PATCH: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// The last policy version whose campaigns leave the target out of their id and cite a cell on its
/// entry's verdict and the equality of the key's campaign with the receipt's. A campaign whose own
/// policy pin names a later version derives its id from its target's class, field and projected
/// stratum as well, and its target resolves only on an entry that holds an evidence kind, under a
/// key that names a campaign as a nonempty text, whose field the judging frame defines as a field
/// or as a stage, and whose class that frame does not exclude for the field: the frame's row
/// classes do not name the field without the class, and the field is no warm-only one under the
/// cold class. The frame's term of that name must also admit the entry's kind and the key's
/// evidence word, as [`cited`](super::cited) states. Such a campaign that names a target stands
/// only where its measured commit registers the target's term at [`CLAIMED_IMPROVEMENT`], as
/// [`unregistered`](super::campaign::unregistered) states.
pub(super) const LAST_TARGETLESS: u64 = 6;

/// The repository path at which a commit can register a term: one JSON object of exactly the
/// members `class`, `field` and `stratum`. A commit registers at most one term, and none where it
/// holds no such file or one off that form. The term is the one whose improvement a campaign that
/// measures the commit may claim where the campaign names a target under a policy pin above
/// [`LAST_TARGETLESS`]; no other campaign reads the file. It is no record of [`KINDS`]: no pin
/// names it, the revision log holds no entry for it, and [`load`](super::load) and
/// [`check`](super::check()) do not read it.
pub(super) const CLAIMED_IMPROVEMENT: &str = "verification/measurement/claimed-improvement.json";

pub const GATE_PROVENANCE: [&str; 8] = [
    "manifest_sha256",
    "judge_sha256",
    "campaign",
    "main",
    "candidate",
    "seed",
    "open",
    "reasons",
];

pub static FLOOR_EXAMPLE: LazyLock<Value> = LazyLock::new(|| {
    let quantile = || string(QUANTILE_FLOOR.0);
    object([
        ("requests", integer(4000)),
        (
            "kinds",
            object([
                ("p50", quantile()),
                ("p90", quantile()),
                ("p99", quantile()),
                ("p999", string(EDGE_FLOOR.0)),
            ]),
        ),
    ])
});

pub static RETIRED: LazyLock<Value> = LazyLock::new(|| {
    object([
        ("names", strings(&["c7", "mq-3", "tau"])),
        ("prefixes", strings(&["bind", "currency"])),
    ])
});

pub static R6: LazyLock<Value> = LazyLock::new(|| {
    let ceilings = |p90: f64, p99: f64| object([("p90_ms", float(p90)), ("p99_ms", float(p99))]);
    object([
        ("nominal", ceilings(1.0, 3.0)),
        ("large_object", ceilings(1.0, 5.0)),
    ])
});

pub static PROVISIONAL: LazyLock<Value> =
    LazyLock::new(|| object([("familywise_alpha", float(0.05)), ("power", float(0.9))]));

/// The statistics record's rule texts other than `bounds`, each held word for word.
const RULE_TEXTS: [(&str, &str); 8] = [
    (
        "edge_interval",
        "Wilson score interval at the per-tail level; descriptive, its nominal coverage assumes \
         independent requests",
    ),
    (
        "censoring",
        "a timeout is censored at its deadline and ranks above every completed latency; the hit \
         gate's samples format records no timeout or deadline, so each outcome's tail holds its \
         completed latencies uncensored and a cell holding errors reads inconclusive",
    ),
    (
        "hit_latency",
        "the hit gate's protocol: its A/A band, ABBA and BAAB block contrasts, ceilings and hit \
         floor",
    ),
    (
        "block_contrast",
        "per complete block and member, d = (ln B1 + ln B2 - ln A1 - ln A2) / 2 over the block's \
         four positions, signed so that a positive d is worse in the member's direction; a member \
         with levels takes one contrast per level, and a block with a position off its seeded \
         order, on an unadmitted host, naming no class or, in a class contrast, running the cold \
         class outside the null set, or holding a missing or non-positive value is missing for \
         that member",
    ),
    (
        "order_bound",
        "a distribution-free bound on the median contrast: the k-th smallest and k-th largest of \
         n contrasts, k the largest count with P(Binomial(n, 1/2) < k) at most the per-tail \
         level, which a member with L levels divides by L and S declared class and posture \
         comparison strata divide by S; with no such k the bound is unbounded, and a censored \
         contrast bounds only the side its censoring keeps",
    ),
    (
        "pilot_floor",
        "held-out blocks per class and posture stratum and member: the fewest n at which the \
         order bound's upper side is at most the tolerance with at least the power's probability \
         when the contrasts are normal with median zero and the pilot contrasts' standard \
         deviation, a planning power the fixed horizon must also reach; the tolerance is ln(1 + \
         smallest effect / the pilot's arm A median) for a lower-is-better member and -ln(1 - \
         smallest effect / that median) for a higher-is-better one, and a censored pilot value \
         leaves both unsized. The floor sizes the non-inferiority side alone and gives no power \
         to the target's improvement",
    ),
    (
        "bound_verdict",
        "PASS when the campaign stands, every control's outcome and the block and calibration \
         values are derived from their evidence, the frame's envelope and population are frozen, \
         alpha and power are accepted, every family member's upper bound is at most its tolerance \
         and the cited target's member holds an upper bound below zero under its posture; \
         UNACCEPTABLE_REGRESSION when the campaign stands, its controls standing or underived, \
         and any member's lower bound exceeds its tolerance; INCONCLUSIVE otherwise, which never \
         merges as a performance change. H takes the hit gate's verdict between the unpatched \
         baseline and the candidate; the request tail takes none, the hit gate bounding hit \
         latency alone",
    ),
    (
        "drift",
        "a calibration quantity's uncertainty is the half-width, in its unit, of the interval the \
         driver declares to hold it; its relative drift ranges from max(0, |end - start| - both \
         half-widths) / (start + its half-width) to (|end - start| + both half-widths) / (start - \
         its half-width), and it is stable when the largest is at most the drift band, drifted \
         when the smallest exceeds it, and unresolved otherwise or when the start's half-width \
         reaches the start",
    ),
];

pub static RULES: LazyLock<Value> = LazyLock::new(|| {
    let bounds = object([
        ("method", string("Bonferroni")),
        (
            "per_tail",
            string("familywise_alpha / (2 m), m the policy family's member count"),
        ),
    ]);
    let mut rules = Object::new();
    rules.insert("bounds", bounds);
    for (name, rule) in RULE_TEXTS {
        rules.insert(name, string(rule));
    }
    Value::Object(rules)
});

pub const PROSE: [&str; 8] = [
    "units",
    "contrast",
    "slopes",
    "strata",
    "pilot",
    "aa",
    "attempts",
    "repeatability",
];

pub const READINESS: [&str; 4] = [
    "fill_band",
    "fill_window_s",
    "full_load_window_s",
    "request_deadline_ms",
];

pub const FRAME_KEYS: [&str; 18] = [
    "arrival",
    "calibration",
    "classes",
    "comparison",
    "controls",
    "discipline",
    "envelope",
    "evidence",
    "fields",
    "floors",
    "header",
    "hit_gate",
    "population",
    "properties",
    "record",
    "retired",
    "stages",
    "version",
];

pub const ARRIVAL_KEYS: [&str; 7] = [
    "attempts",
    "buckets",
    "censoring",
    "intended_send_us",
    "seed",
    "tape",
    "terminal",
];

/// The statistics record's keys: `record`, `version`, each of [`PROSE`], each key of [`RULES`] and
/// eight more.
pub const STATISTICS_KEYS: [&str; 27] = [
    "aa",
    "attempts",
    "block_contrast",
    "bound_verdict",
    "bounds",
    "budget_bound",
    "censoring",
    "comparison_strata",
    "contrast",
    "drift",
    "drift_band",
    "edge_interval",
    "familywise_alpha",
    "hit_latency",
    "horizon",
    "order_bound",
    "pilot",
    "pilot_floor",
    "plateau_bands",
    "power",
    "record",
    "repeatability",
    "sample_size",
    "slopes",
    "strata",
    "units",
    "version",
];

pub const POLICY_KEYS: [&str; 16] = [
    "budgets",
    "campaign_authority",
    "class_list",
    "cold_retained_hits",
    "counted_by",
    "f",
    "family",
    "foreground_reservation",
    "frame",
    "h",
    "outcomes",
    "readiness",
    "record",
    "request_tail_edge_ms",
    "statistics",
    "version",
];

pub const CAMPAIGN_KEYS: [&str; 16] = [
    "baseline",
    "blocks",
    "calibration",
    "campaign",
    "cells",
    "contrast",
    "controls",
    "frame",
    "header",
    "hit_gate",
    "hosts",
    "policy",
    "revision",
    "safety",
    "statistics",
    "target",
];

pub const FIELD_KEYS: [&str; 7] = [
    "direction",
    "estimand",
    "evidence",
    "levels",
    "samples",
    "sources",
    "unit",
];

/// Each of [`KINDS`] with the SHA-256, in lower-case hexadecimal, of its record's fixed content.
pub const FIXED: [(&str, &str); 3] = [
    (
        "frame",
        "7478bf5cff14aa613718d74223dd02c151f63c2c8e75dbf221c7be19435692fe",
    ),
    (
        "statistics",
        "48308613b41895c3e24e44fa4503bf63665a2af325c8af31be224069f99a0d29",
    ),
    (
        "policy",
        "ff2181a0c27d637833be3b99702733026ad45c253ee00368986837265d1809f9",
    ),
];

/// The words that open a declaration, in the order of the declaration pattern's alternatives.
pub const KEYWORD: [&str; 10] = [
    "fn", "struct", "enum", "const", "static", "type", "trait", "mod", "def", "class",
];

pub const MAX_HOSTS: u64 = MAX_RUNS;

pub const MAX_CELLS: u64 = MAX_RUNS;

fn integer(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn float(value: f64) -> Value {
    Value::Float(value)
}

pub(super) fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn strings(texts: &[&str]) -> Value {
    Value::Array(texts.iter().map(|text| string(text)).collect())
}

fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

#[cfg(test)]
#[path = "vocabulary_tests.rs"]
mod tests;
