//! The rules over the warm-recovery measurement records.

mod floors;
mod patterns;
mod records;
#[cfg(test)]
pub(crate) mod records_support;
#[cfg(test)]
pub(crate) mod test_support;
mod values;
mod vocabulary;

pub use crate::hit_gate::{Kind, Refusal};
pub use floors::floor_kind;
pub use patterns::{BytesPattern, COMMIT, DECLARATION, PATHED, Pattern, SNAKE, TICKET, VARIANT};
pub use records::{
    Record, RecordKind, Records, canonical, evidence_problem, fixed, load, pin, repository_path,
    retired,
};
pub use values::{
    VALUES, ValueTest, Values, digest, fraction, is_pin, is_ref, malformed, text, texts,
};
pub use vocabulary::{
    ARRIVAL_KEYS, CAMPAIGN_KEYS, CLASSES, COLD, COLUMNS, COMPARISON_KEYS, CONTRASTS, CONTROLS,
    DERIVED, ENVELOPE, ENVELOPE_KEYS, EVIDENCE, F, FAMILY, FIELD_KEYS, FIXED, FLOOR_EXAMPLE,
    FLOORS, FRAME_KEYS, GATE_PROVENANCE, H, HANDOFF, HEADER, IDENTITY, KEYWORD, KINDS, LABELS,
    MAX_CELLS, MAX_HOSTS, MEASURED, NO_PATCH, ORDERS, PARENTS, PASS, POLICY_KEYS, PROPERTIES,
    PROSE, PROVISIONAL, R6, READERS, READINESS, RECORDS_PATH, REGRESSION, RETAINED, RETIRED, RULES,
    SETS, SIZING, SOURCES, STAGES, STATISTICS_KEYS, TAIL, TIMING, UNDECIDED, UNITS, VERDICT_NAMES,
    VERDICTS, WARM, WARM_ONLY,
};
