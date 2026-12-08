//! Claims cases check two directed runs and add one mutant for each listed invariant, one of them
//! at its own `LIMIT` and `LEASES`. Each case binds every constant of [`CONSTANTS`].

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "claims_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "claims";
const CONSTANTS: [(&str, &str); 3] = [("BOUND", "8"), ("LIMIT", "2"), ("LEASES", "3")];

#[rustfmt::skip]
const WITNESSES: [&str; 21] = [
    "witnessReserved", "witnessInProgress", "witnessInProgressDeparted", "witnessIndexFull", "witnessReplacementFull",
    "witnessLeaseLimit", "witnessActivated", "witnessReplaced", "witnessExpired", "witnessExpiredBesideIncumbent",
    "witnessAborted", "witnessRefunded", "witnessUnblocked", "witnessIdle", "witnessRemoved", "witnessRevoked",
    "witnessRevokedDeparted", "witnessRemovedRevoked", "witnessNone", "witnessSuperseded", "witnessLeaseDropped",
];

#[rustfmt::skip]
const RUNS: [forms::Run; 2] = [
    (("refunds", &["reserve(0)", "abort(0)", "service", "reserve(0)", "publishFill(0, true)", "service"]),
        "st.p == 0 and st.c == 0 and st.v == 0 and st.ev.res == \"Idle\""),
    (("revoked", &["reserve(0)", "publishFill(0, false)", "reserve(0)", "invalidate(0)", "endRevoked(0)", "release(0)"]),
        "st.p == 0 and st.c == 0 and st.v == 0 and st.ev.res == \"LeaseDropped\""),
];

type Mutant = (
    &'static str,
    &'static [&'static str],
    forms::Mutation,
    &'static [(&'static str, &'static str)],
);

/// Each mutant entry lists the invariant that rejects it, the recipe that exposes the violation,
/// the mutation, and the case settings, in that order.
#[rustfmt::skip]
const MUTANTS: [Mutant; 4] = [
    ("UploadHoldsClaims", &["reserve(0)"], (
        "p: st.p + 1, c: st.c + 2,\n        ev: event(\"reserve\", \"Reserved\", key, 0)}",
        "p: st.p + 1, c: st.c + 1,\n        ev: event(\"reserve\", \"Reserved\", key, 0)}",
    ), &[]),
    ("ReadyNeverRefusesFull", &["reserve(0)", "reserve(1)", "publishFill(0, false)", "publishFill(1, false)"], (
        "{state: \"reserved\", place: true}), p: st.p + 1, c: st.c + 2,",
        "{state: \"reserved\", place: false}), c: st.c + 2,",
    ), &[("LIMIT", "1"), ("LEASES", "5")]),
    ("ClaimsReturnOnce", &["reserve(0)", "abort(0)"], (
        "c: st.c - 2,\n      ev: event(\"abort\", \"Aborted\", key, 0)}",
        "c: st.c - 2, p: st.p - 1,\n      ev: event(\"abort\", \"Aborted\", key, 0)}",
    ), &[]),
    ("RefusalKeepsIncumbent", &["reserve(0)", "publishFill(0, false)", "reserve(0)", "publishFill(0, true)"], (
        "refusal(st, {...st, rec: st.rec.set(key, NONE), p: st.p - spent, c: st.c - 2,\n            ev: event(\"publishFill\", \"Expired\", key, 1)})",
        "refusal(st, {...st, rec: st.rec.set(key, NONE), p: st.p - spent, c: st.c - 2, vis: st.vis.set(key, 0), v: st.v - 1,\n            ev: event(\"publishFill\", \"Expired\", key, 1)})",
    ), &[]),
];

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(FAMILY_NAME, WITNESSES, &RUNS)?;
    for (invariant, recipe, mutation, settings) in MUTANTS {
        let name = format!("{FAMILY_NAME}-mutant-{invariant}");
        let mutant = forms::mutant(FAMILY_NAME, name, invariant, &[recipe], mutation, None)?;
        cases.push(forms::settled(mutant, settings)?);
    }
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| {
        let bindings = forms::bindings(&CONSTANTS, case);
        forms::framed(case, source, FAMILY_NAME, &bindings, grouped)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
