//! The fill authority family checks `quint/fill.qnt`.

use super::dispatch::{Family, Module};
use super::{Case, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "fill_put_tests.rs"]
mod tests;

pub const BOUND: &str = "8";

#[rustfmt::skip]
const WITNESSES: [&str; 12] = [
    "witnessGranted", "witnessInProgress", "witnessInProgressDeparted", "witnessFull", "witnessExhausted",
    "witnessRevoked", "witnessNoneRevoked", "witnessDeparted", "witnessDepartedRevoked", "witnessReleased",
    "witnessIdle", "witnessReplacement",
];

#[rustfmt::skip]
pub const REPLACEMENT: &[&str] = &["begin(0)", "revoke(0)", "begin(0)", "depart(1)", "service", "depart(2)", "service"];
#[rustfmt::skip]
pub const EXHAUSTED: &[&str] = &[
    "begin(0)", "begin(1)", "depart(1)", "service", "begin(0)", "begin(0)", "depart(2)", "depart(3)", "service",
];

/// Each entry pairs a case name and recipe with the predicate its final state must satisfy.
const RUNS: [(&str, &[&str], &str); 2] = [
    (
        "fill-run-replacement",
        REPLACEMENT,
        "st.recs.get(0) == FREE and st.recs.get(1) == FREE and st.next == 3",
    ),
    (
        "fill-run-exhausted",
        EXHAUSTED,
        "witnessReleased and st.next == 4 and st.live == Set()",
    ),
];

/// Each recipe exposes a violation of the named invariant after the model edit.
#[rustfmt::skip]
const MUTANTS: [(&str, &[&str], forms::Mutation); 6] = [
    ("OneCurrentPerKey", &["begin(0)", "begin(0)"], (
        "else if (current.size() > 0) {...st, ev: event(\"begin\", \"InProgress\", key, 0, 0)}\n        else if (free",
        "else if (free",
    )),
    ("SerialIssuedOnce", &["begin(0)", "begin(1)"], ("next: st.next + 1, live", "next: st.next, live")),
    ("SerialWithinMaximum", &[
        "begin(0)", "begin(1)", "depart(1)", "depart(2)", "service", "begin(0)", "depart(3)", "service", "begin(0)",
    ], ("if (st.next > MAX) {", "if (st.next > MAX + 1) {")),
    ("LiveOwnerKeepsRecord", &["begin(0)", "service"], (
        "val releasable = RECORDS.filter(r => st.recs.get(r).departed)",
        "val releasable = RECORDS.filter(r => occupied(st.recs.get(r)))",
    )),
    ("DepartsAfterOwnerEnded", &["begin(0)", "revoke(0)"], ("{...found, revoked: true}", "{...found, departed: true}")),
    ("WellFormed", &["begin(0)", "depart(1)", "service"], (
        "if (releasable.contains(r)) FREE else",
        "if (releasable.contains(r)) {...FREE, departed: true} else",
    )),
];

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, "fill", BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, "fill")
    },
    binds_traces: Traces::None,
};

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck("fill")?, forms::safety("fill")?];
    for witness in WITNESSES {
        cases.push(forms::reach("fill", witness)?);
    }
    for (name, recipe, outcome) in RUNS {
        cases.extend(forms::directed("fill", name, recipe, outcome)?);
    }
    for (invariant, recipe, mutation) in MUTANTS {
        let name = format!("fill-mutant-{invariant}");
        cases.push(forms::mutant(
            "fill",
            name,
            invariant,
            &[recipe],
            mutation,
            None,
        )?);
    }
    Ok(cases)
}
