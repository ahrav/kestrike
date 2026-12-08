//! Gate cases check `RECIPES[0]` to `RECIPES[3]` as directed runs and add one mutant for each
//! listed invariant.

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::tools::gate_fixtures::{RECIPES, REPORTED, SUBMIT};

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "gate";
const BOUND: &str = "8";

#[rustfmt::skip]
const WITNESSES: [&str; 24] = [
    "witnessSubmitted", "witnessBusy", "witnessLost", "witnessIdle", "witnessIdleAfterThePass", "witnessSubmitRefused",
    "witnessRegistered", "witnessRegisterConflict", "witnessAcquired", "witnessAcquireConflict", "witnessFenced",
    "witnessForeignRegistrant", "witnessForeignHolder", "witnessOtherType", "witnessDuplicate", "witnessNotHolder",
    "witnessWithheld", "witnessReportFailed", "witnessReportDeposed", "witnessExpired", "witnessExpiredUnderACommand",
    "witnessWithdrawn", "witnessClosed", "witnessTimedOut",
];

#[rustfmt::skip]
const RUNS: [forms::Run; 4] = [
    (RECIPES[0],
        "st.outcome == \"fenced\" and st.admissions == 1 and st.medium and st.sent == 3 and witnessIdleAfterThePass",
    ),
    (RECIPES[1], "st.outcome == \"registrant\" and st.flip and st.admissions == 0 and not(st.medium) and st.sent == 3"),
    (RECIPES[2],
        "st.outcome == \"command\" and st.failed == 1 and st.machine == \"withdrawn\" and not(st.flip) and st.sent == 2",
    ),
    (RECIPES[3], "st.outcome == \"authority\" and st.machine == \"pre\" and st.admissions == 0 and st.sent == 3"),
];

/// Each mutant's first field is the invariant that rejects it, and its recipe is the
/// concatenation of its second field's parts.
#[rustfmt::skip]
const MUTANTS: [(&str, &[&[&str]], forms::Mutation); 5] = [
    ("NoMediumBeforeTheGate", &[REPORTED], (
        "{...st, pending: true, sent: st.sent + 1, ev: event(\"tick\", \"submitted\")}",
        "{...st, pending: true, sent: st.sent + 1, medium: st.step == REPORT, ev: event(\"tick\", \"submitted\")}",
    )),
    ("PassNeedsTheSoleReport", &[&[SUBMIT, "register(true)", SUBMIT, "acquire(true)"]], (
        "{...st, step: REPORT, pending: false, ev: event(\"acquire\", \"ok\")}",
        "{...st, step: REPORT, pending: false, outcome: \"fenced\", admissions: 1, ready: \"loading\", ev: event(\"acquire\", \"ok\")}",
    )),
    ("AdmitsExactlyOnce", &[REPORTED, &["report(\"duplicate\")"]], (
        "else if (view == \"duplicate\") refused(st, \"duplicate\", \"report\")",
        "else if (view == \"duplicate\") {...refused(st, \"duplicate\", \"report\"), admissions: 1}",
    )),
    ("RefusalEndsWithNoMedium", &[REPORTED, &["report(\"registrant\")"]], (
        "else {...refused(st, view, \"report\"), machine: \"withdrawn\", flip: true}",
        "else {...refused(st, view, \"report\"), machine: \"withdrawn\", flip: true, medium: true}",
    )),
    ("LoadingOnlyAfterTheGate", &[&[SUBMIT]], (
        "{...st, pending: true, sent: st.sent + 1, ev: event(\"tick\", \"submitted\")}",
        "{...st, pending: true, sent: st.sent + 1, ready: \"loading\", ev: event(\"tick\", \"submitted\")}",
    )),
];

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(FAMILY_NAME, WITNESSES, &RUNS)?;
    for (invariant, recipe, mutation) in MUTANTS {
        let name = format!("{FAMILY_NAME}-mutant-{invariant}");
        cases.push(forms::mutant(
            FAMILY_NAME,
            name,
            invariant,
            recipe,
            mutation,
            None,
        )?);
    }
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
