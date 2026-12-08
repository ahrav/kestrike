//! The fill authority family checks `quint/fill.qnt`.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::dispatch::{Family, InputTexts, Module};
use super::{Case, CaseFields, Command, Expected, Refusal, Traces, forms};
use crate::fixtures::case;

#[cfg(test)]
#[path = "fill_put_tests.rs"]
mod tests;

pub const BOUND: &str = "8";

pub(super) type Mutation = (&'static str, &'static str);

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
const MUTANTS: [(&str, &[&str], Mutation); 6] = [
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
    inputs: |case, source| inputs("fill", BOUND, case, source),
    argv: |case, quint, directory, port, _| argv("fill", case, quint, directory, port),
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
        cases.push(mutant("fill", invariant, invariant, recipe, mutation)?);
    }
    Ok(cases)
}

/// `recipe` must expose a violation of `invariant` after the model edit replaces `old` with `new`.
pub(super) fn mutant(
    family: &str,
    name: &str,
    invariant: &str,
    recipe: &[&str],
    (old, new): Mutation,
) -> Result<Case, Refusal> {
    let mut f = CaseFields {
        family: family.into(),
        invariant: Some(invariant.into()),
        expected: Expected::Violation,
        recipe: recipe.iter().map(|&action| action.into()).collect(),
        mutations: vec![(old.into(), new.into())],
        ..CaseFields::new(format!("{family}-mutant-{name}"))
    };
    f.settings.insert("BOUND".into(), recipe.len().to_string());
    Case::try_from(f)
}

/// `inputs` normalizes `\r\n` and `\r` to `\n` before applying case mutations. On an open, read, or close
/// error, `inputs` reports `<path>: <error>`. An explicit `BOUND` setting overrides `default`.
pub(super) fn inputs(
    model: &str,
    default: &str,
    case: &Case,
    source: &Path,
) -> Result<InputTexts, Refusal> {
    forms::instance(case, source, model, default, case::grouped)
}

/// Typechecking targets the model module; verification checks the named invariant in the generated case
/// module. Verification requires the case to name an invariant.
pub(super) fn argv(
    model: &str,
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    if f.command == Command::Typecheck {
        return Ok(forms::typecheck_argv(quint, &format!("{model}.qnt")));
    }
    let invariant = f.invariant.as_deref().ok_or_else(|| {
        Refusal(format!(
            "{}: the {} command checks an invariant, and the case names none",
            f.name, f.family
        ))
    })?;
    let step = (!f.recipe.is_empty()).then_some("recipe");
    let main = format!("{model}Case");
    Ok(forms::verify_argv(
        quint, directory, port, &main, invariant, step,
    ))
}
