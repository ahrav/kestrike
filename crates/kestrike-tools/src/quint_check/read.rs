//! Deep cases bind `DEEP` before `BOUND`.

use super::dispatch::{Family, Module};
use super::{Case, Refusal, Settings, Traces, forms};
use crate::fixtures::case;

#[cfg(test)]
#[path = "read_tests.rs"]
mod tests;

pub(super) const READ: Family = Family {
    constants: &CONSTANTS,
    module: &Module {
        witness_model: None,
        cases: |_| cases(),
    },
    inputs: |case, source| {
        let bindings = forms::bindings(&CONSTANTS, case);
        forms::framed(case, source, "read", &bindings, case::grouped)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, "read")
    },
    binds_traces: Traces::None,
};

pub(crate) const CONSTANTS: [(&str, &str); 3] =
    [("BOUND", "10"), ("COMMANDS", "3"), ("AHEAD", "1")];
pub(crate) const DEEP: [(&str, &str); 2] = [("COMMANDS", "9"), ("AHEAD", "7")];
const DEEP_BOUND: &str = "18";

#[rustfmt::skip]
const WITNESSES: [&str; 12] = [
    "witnessComplete", "witnessAheadFirst", "witnessKeptIssued", "witnessMerged", "witnessExhausted",
    "witnessStaleGrant", "witnessStaleCancel", "witnessCancelledTwoOut", "witnessDrainedAfterCancel",
    "witnessCurrentFailed", "witnessAheadFailed", "witnessFailedAheadWaits",
];
#[rustfmt::skip]
const DEEP_WITNESSES: [&str; 4] = ["witnessHeldFull", "witnessCancelledFull", "witnessHandedFull", "witnessComplete"];

/// A directed run: its name, its recipe and the outcome its last turn holds.
type Run = (&'static str, &'static [&'static str], &'static str);

#[rustfmt::skip]
pub(crate) const COMPLETE: &[&str] =
    &["admit", "grant", "terminal(1, true)", "grant", "terminal(2, true)", "terminal(3, true)"];
pub(crate) const FAILED_AHEAD: &[&str] =
    &["admit", "grant", "terminal(2, false)", "terminal(1, true)"];
#[rustfmt::skip]
pub(crate) const DEEP_COMPLETE: &[&str] = &[
    "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "terminal(1, true)", "grant",
    "terminal(2, true)", "terminal(3, true)", "terminal(4, true)", "terminal(5, true)", "terminal(6, true)",
    "terminal(7, true)", "terminal(8, true)", "terminal(9, true)",
];

#[rustfmt::skip]
const RUNS: [Run; 4] = [
    ("read-run-complete", COMPLETE, "witnessComplete and drained and st.chunks == 3"),
    ("read-run-ahead-first", &["admit", "grant", "grant", "terminal(2, true)", "terminal(1, true)", "terminal(3, true)"],
     "witnessComplete and drained"),
    ("read-run-cancel-two-out", &["admit", "grant", "cancel", "terminal(1, true)", "terminal(2, true)"],
     "witnessDrainedAfterCancel and st.chunks == 0"),
    ("read-run-failed-ahead", FAILED_AHEAD, "witnessAheadFailed and st.ev.handed == List(1) and drained"),
];

/// Each deep recipe opens with the admission and seven grants: eight commands outstanding.
#[rustfmt::skip]
const DEEP_RUNS: [Run; 5] = [
    ("read-deep-run-complete", DEEP_COMPLETE, "witnessComplete and drained and st.chunks == 9"),
    ("read-deep-run-handed-full", &[
        "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "terminal(8, true)",
        "terminal(7, true)", "terminal(6, true)", "terminal(5, true)", "terminal(4, true)", "terminal(3, true)",
        "terminal(2, true)", "terminal(1, true)",
    ], "witnessHandedFull and st.ev.issued == 1 and st.cmds == Set(9) and st.chunks == 8"),
    ("read-deep-run-cancel-full", &[
        "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "cancel", "terminal(1, true)",
        "terminal(2, true)", "terminal(3, true)", "terminal(4, true)", "terminal(5, true)", "terminal(6, true)",
        "terminal(7, true)", "terminal(8, true)",
    ], "witnessDrainedAfterCancel and st.chunks == 0"),
    ("read-deep-run-failed-ahead", &[
        "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "terminal(5, false)",
        "terminal(1, true)", "terminal(2, true)", "terminal(3, true)", "terminal(4, true)",
    ], "witnessAheadFailed and st.ev.handed == List(4) and st.cmds == Set(6, 7, 8)"),
    ("read-deep-run-kept-failed-ahead", &[
        "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "terminal(3, false)",
        "terminal(2, true)", "terminal(1, true)",
    ], "witnessAheadFailed and st.ev.handed == List(1, 2) and st.ev.issued == 1 and st.cmds == Set(4, 5, 6, 7, 8, 9)"),
];

const HELD_GRANT: (&str, &str) = (
    "else if (st.issued - st.chunks < 1 + AHEAD) {...st, issued: st.issued + 1",
    "else if (st.issued - st.chunks < 2 + AHEAD) {...st, issued: st.issued + 1",
);
const HELD_KEPT: (&str, &str) = (
    "s.kept and s.issued < COMMANDS and s.issued - s.chunks < 1 + AHEAD)",
    "s.kept and s.issued < COMMANDS and s.issued - s.chunks < 2 + AHEAD)",
);

/// A mutant: its name, the property it breaks, its recipe and its one mutation.
type Mutant = (
    &'static str,
    &'static str,
    &'static [&'static str],
    (&'static str, &'static str),
);

#[rustfmt::skip]
const MUTANTS: [Mutant; 6] = [
    ("HeldBound-third-command", "HeldBound", &["admit", "grant", "grant"], HELD_GRANT),
    ("HeldBound-kept-grant-early", "HeldBound", &["admit", "grant", "grant", "terminal(2, true)"], HELD_KEPT),
    ("OneDone-second-done", "OneDone", &["admit", "grant", "cancel", "cancel"], (
        "st' = if (st.phase == \"done\") {...st, ev: event(\"cancel\", 0, true, \"Stale\")}\n      else {...st, phase: \"done\", dones",
        "st' = {...st, phase: \"done\", dones",
    )),
    ("OneDone-chunk-after-done", "OneDone", &["admit", "grant", "cancel", "terminal(1, true)"], (
        "    if (s.phase != \"reading\") s\n    else if (s.done.contains(s.chunks + 1))",
        "    if (s.done.contains(s.chunks + 1))",
    )),
    ("ChunksVerified-ahead-before-current", "ChunksVerified", &["admit", "grant", "terminal(2, true)"], (
        "else if (s.done.contains(s.chunks + 1))",
        "else if (s.done.contains(s.chunks + 1) or s.done.contains(s.chunks + 2))",
    )),
    ("ChunksVerified-failed-command", "ChunksVerified", &["admit", "terminal(1, false)"], (
        "done: if (ok) st.done.union(Set(k)) else st.done,\n      failed: if (ok) st.failed else st.failed.union(Set(k)),",
        "done: if (ok) st.done.union(Set(k)) else st.done,\n      failed: st.failed, chunks: if (ok) st.chunks else st.chunks + 1,",
    )),
];

fn settings(pairs: &[(&str, &str)]) -> Settings {
    let mut settings = Settings::default();
    for &(name, value) in pairs {
        settings.insert(name.into(), value.into());
    }
    settings
}

/// `deep` gives `case` the settings of `DEEP` followed by `BOUND = bound`.
fn deep(case: &Case, name: Option<String>, bound: &str) -> Result<Case, Refusal> {
    let mut f = case.fields().clone();
    f.name = name.unwrap_or(f.name);
    f.settings = settings(&[DEEP[0], DEEP[1], ("BOUND", bound)]);
    Case::try_from(f)
}

fn cases() -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck("read")?, forms::safety("read")?];
    for witness in WITNESSES {
        cases.push(forms::reach("read", witness)?);
    }
    for (name, recipe, outcome) in RUNS {
        cases.extend(forms::directed("read", name, recipe, outcome)?);
    }
    for (name, property, recipe, mutation) in MUTANTS {
        cases.push(forms::mutant(
            "read",
            format!("read-mutant-{name}"),
            property,
            &[recipe],
            mutation,
            None,
        )?);
    }
    let safety = forms::safety("read")?;
    cases.push(deep(&safety, Some("read-deep-safety".into()), DEEP_BOUND)?);
    for witness in DEEP_WITNESSES {
        let reach = forms::reach("read", witness)?;
        let name = format!("read-deep-reach-{witness}");
        cases.push(deep(&reach, Some(name), DEEP_BOUND)?);
    }
    for (name, recipe, outcome) in DEEP_RUNS {
        let bound = recipe.len().to_string();
        for case in forms::directed("read", name, recipe, outcome)? {
            cases.push(deep(&case, None, &bound)?);
        }
    }
    let held = forms::mutant(
        "read",
        "read-deep-mutant-HeldBound-ninth-command".into(),
        "HeldBound",
        &[DEEP_HELD],
        HELD_GRANT,
        None,
    )?;
    cases.push(deep(&held, None, &DEEP_HELD.len().to_string())?);
    Ok(cases)
}

#[rustfmt::skip]
const DEEP_HELD: &[&str] = &["admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "grant"];

/// `instance` generates `case.qnt` from positional bindings in `CONSTANTS` order.
pub(crate) fn instance(values: [&str; 3], extra: &str, recipe: &[&str]) -> String {
    let bindings: Vec<String> = CONSTANTS
        .iter()
        .zip(values)
        .map(|((name, _), value)| format!("{name} = {value}"))
        .collect();
    let extra = format!("{extra}{}", case::grouped(Some(recipe)));
    case::module("readCase", "read", &bindings.join(", "), &extra)
}
