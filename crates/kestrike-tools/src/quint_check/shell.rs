//! The `shell` family checks `quint/shell.qnt`.
//!
//! Invariants:
//!
//! - EVERY-SCHEDULE-ENDS: the safety case's declared depth counts the initial state and the `LONGEST` steps
//!   of the model's longest schedule. `BOUND` admits one additional step.
//! - THE-CONTROL-FAILS: the mutant's stop and containment sections end no request. Their condition asks for
//!   a held request that no caller waits on, and with one entry a held request always has its waiter. Its
//!   recipe, a proven stop with one caller waiting, ends in a violation of `noWaiterAfterStop`.

use super::dispatch::Module;
use super::{Case, Depth, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "shell";
const BOUND: &str = "24";

/// The steps of the model's longest schedule: `submit`, `start`, `expire`, `take` and `publish` for each
/// of the four requests, then `close`, `leave` and `settle`.
const LONGEST: u64 = 23;

#[rustfmt::skip]
const WITNESSES: [&str; 16] = [
    "witnessTaken", "witnessBusy", "witnessRefusedStopped", "witnessRefusedContained", "witnessComplete",
    "witnessDropped", "witnessExpiredParked", "witnessExpiredEnded", "witnessStopped", "witnessUnproven",
    "witnessContained", "witnessContainedStalled", "witnessHeld", "witnessAnsweredContained",
    "witnessReadBehindContainment", "witnessAllComplete",
];

/// The mutant requires an empty waiter set before a stop or containment section can end the entry's request.
/// No state of the instance has one beside a held request, so the mutant's sections end none.
const SKIPS_THE_WAITERS: (&str, &str, &[&str], forms::Mutation) = (
    "shell-mutant-stop-skips-the-waiters",
    "noWaiterAfterStop",
    &["submit(0)", "close", "leave", "settle(true)"],
    (
        "if (s.holds != NO) ended(closed",
        "if (s.holds != NO and not(CALLERS.exists(c => waits(s, c)))) ended(closed",
    ),
);

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut safety = forms::safety(FAMILY_NAME)?.fields().clone();
    safety.depth = Some(Depth::after(&Integer::from(LONGEST)));
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, Case::try_from(safety)?];
    for witness in WITNESSES {
        cases.push(forms::reach(FAMILY_NAME, witness)?);
    }
    let (name, invariant, recipe, mutation) = SKIPS_THE_WAITERS;
    cases.push(forms::mutant(
        FAMILY_NAME,
        name.into(),
        invariant,
        &[recipe],
        mutation,
        None,
    )?);
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
