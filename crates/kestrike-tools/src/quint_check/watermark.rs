//! Watermark cases check safety, each invariant of `INVARIANTS`, the reach cases and seven directed
//! runs, then one mutant for each row of `MUTANTS` and three cases written out from those tables.

use super::dispatch::Module;
use super::{Case, Expected, Family, Refusal, forms};
use crate::fixtures::case::turned;
use crate::json::Integer;

#[cfg(test)]
#[path = "watermark_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "watermark";
const BOUND: &str = "9";

const INVARIANTS: [&str; 4] = [
    "NoAdoptionBelowMark",
    "RefusalWithdraws",
    "WithdrawnIsSilent",
    "MarkIsDurable",
];

#[rustfmt::skip]
const WITNESSES: [&str; 25] = [
    "witnessRead", "witnessStaleAdmitted", "witnessStaleRegression", "witnessUnavailable", "witnessBumped",
    "witnessRefused", "witnessLostAcknowledged", "witnessLostRegression", "witnessLostThenRead",
    "witnessDoubleWinRegression", "witnessDoubleWinCommitted", "witnessUnknownCommitted",
    "witnessUnknownUncommitted", "witnessOther", "witnessOtherKeeps", "witnessOtherFlips",
    "witnessReusedVersion", "witnessLowerVersion", "witnessLowerValue", "witnessLog",
    "witnessWithdrawn", "witnessRestartKeepsMark", "witnessRestartAboveStore", "witnessLogBreak",
    "witnessLogMend",
];

#[rustfmt::skip]
const RUNS: [(&str, &[&str], &str); 7] = [
    ("watermark-run-restart-keeps-the-mark", &["readPass", "bumpPass", "restart", "readStale", "readPass"],
        r#"ev.res == "Withdrawn" and withdrawn and mark == {ver: 2, e: 1}"#),
    ("watermark-run-lost-write", &["readPass", "bumpLost", "readPass", "restart", "readPass"],
        r#"ev.res == "Regression" and withdrawn and hist.length() == 1 and logMark.ver == 2"#),
    ("watermark-run-double-win", &["readPass", "other", "bumpDoubleWin", "bumpPass"],
        r#"ev.res == "Withdrawn" and hist.length() == 3 and late == 0"#),
    ("watermark-run-reused-version", &["readPass", "bumpLost", "otherFlips", "readPass"],
        r#"ev.res == "Regression" and hist.length() == 2 and mark == {ver: 2, e: 1}"#),
    ("watermark-run-lower-version", &["otherKeeps", "readPass", "readStale", "readPass"],
        r#"ev.res == "Withdrawn" and mark == {ver: 2, e: 0} and late == 0"#),
    ("watermark-run-log-failure", &["readPass", "logBreak", "bumpPass", "readPass", "logMend", "restart", "readPass"],
        r#"ev.res == "Ok" and mark == {ver: 2, e: 1} and logMark == mark"#),
    ("watermark-run-timeout-after-other", &["readPass", "other", "bumpTimeoutCommit"],
        concat!(r#"ev.res == "Unknown" and hist.length() == 2 and held.ver == 1 and late == 0 "#,
                "and not(witnessUnknownCommitted)")),
];

/// Each mutant holds its name, the invariant that rejects it and its one mutation.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, forms::Mutation); 8] = [
    ("observe-accepts-any-result", "NoAdoptionBelowMark", ("val regresses = below(r, mark)", "val regresses = false")),
    ("observe-ignores-version", "NoAdoptionBelowMark", ("r.ver < m.ver or r.e < m.e or reused", "r.e < m.e or reused")),
    ("observe-ignores-value", "NoAdoptionBelowMark", ("r.ver < m.ver or r.e < m.e or reused", "r.ver < m.ver or reused")),
    ("observe-ignores-reuse", "NoAdoptionBelowMark", ("val reused = r.ver == m.ver and r.e != m.e", "val reused = false")),
    ("refusal-keeps-serving", "RefusalWithdraws", ("val withdraws = refused", "val withdraws = false")),
    ("withdrawn-issues-request", "WithdrawnIsSilent",
        (r#"if (withdrawn) refuseWithdrawn("readPass") else all { take("readPass", current), unchangedStore }"#,
         r#"all { take("readPass", current), unchangedStore }"#)),
    ("raise-without-record", "MarkIsDurable", ("logMark' = if (raised and logged) r else logMark,", "logMark' = logMark,")),
    ("restart-from-empty-mark", "MarkIsDurable",
        ("mark' = logMark, withdrawn' = false, held' = NONE,", "mark' = NONE, withdrawn' = false, held' = NONE,")),
];

/// The mutation of `watermark-uncommitted-timeout-is-unwitnessed`: a timeout that never commits.
const UNCOMMITTED: forms::Mutation = (
    r#"bump("bumpTimeoutCommit", hist.length() == held.ver, false)"#,
    r#"bump("bumpTimeoutCommit", false, false)"#,
);

fn checking(name: String, invariant: &str) -> Result<Case, Refusal> {
    let mut f = forms::safety(FAMILY_NAME)?.fields().clone();
    f.name = name;
    f.invariant = Some(invariant.into());
    Case::try_from(f)
}

fn mutant(name: String, invariant: &str, (old, new): forms::Mutation) -> Result<Case, Refusal> {
    let mut f = checking(name, invariant)?.fields().clone();
    f.expected = Expected::Violation;
    f.mutations = vec![(old.into(), new.into())];
    Case::try_from(f)
}

fn mutation(name: &str) -> Result<forms::Mutation, Refusal> {
    let row = MUTANTS.iter().find(|(row, ..)| *row == name);
    row.map(|&(_, _, mutation)| mutation)
        .ok_or_else(|| Refusal(format!("{FAMILY_NAME}: no mutant is named {name}")))
}

/// The mutant of the restart run fails `runSafety` in the state that its recipe's first `restart`
/// makes, so its trace holds the initial state and one state for each action through that one.
fn restarted() -> Result<Case, Refusal> {
    let run = "watermark-run-restart-keeps-the-mark";
    let Some(&(_, recipe, _)) = RUNS.iter().find(|(row, ..)| *row == run) else {
        return Err(Refusal(format!("{FAMILY_NAME}: no run is named {run}")));
    };
    let name = format!("{run}-from-empty-mark");
    let Some(at) = recipe.iter().position(|step| *step == "restart") else {
        return Err(Refusal(format!("{name}: the recipe holds no restart")));
    };
    let [run, _] = forms::directed(FAMILY_NAME, &name, recipe, "true")?;
    let mut f = run.fields().clone();
    let (old, new) = mutation("restart-from-empty-mark")?;
    f.expected = Expected::Violation;
    f.mutations = vec![(old.into(), new.into())];
    f.trace = Some(Integer::from(at + 2));
    let len = recipe.len();
    f.extra = format!("  val runSafety = safety and (turn == {len} implies true)\n");
    Case::try_from(f)
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for invariant in INVARIANTS {
        cases.push(checking(format!("{FAMILY_NAME}-{invariant}"), invariant)?);
    }
    for witness in WITNESSES {
        cases.push(forms::reach(FAMILY_NAME, witness)?);
    }
    for (name, recipe, outcome) in RUNS {
        cases.extend(forms::directed(FAMILY_NAME, name, recipe, outcome)?);
    }
    for (name, invariant, mutation) in MUTANTS {
        cases.push(mutant(
            format!("{FAMILY_NAME}-mutant-{name}"),
            invariant,
            mutation,
        )?);
    }
    let name = "observe-accepts-any-result";
    let safety = format!("{FAMILY_NAME}-mutant-safety-{name}");
    cases.push(mutant(safety, "safety", mutation(name)?)?);
    let mut f = forms::reach(FAMILY_NAME, "witnessUnknownCommitted")?
        .fields()
        .clone();
    f.name = format!("{FAMILY_NAME}-uncommitted-timeout-is-unwitnessed");
    f.expected = Expected::Ok;
    f.mutations = vec![(UNCOMMITTED.0.into(), UNCOMMITTED.1.into())];
    cases.push(Case::try_from(f)?);
    cases.push(restarted()?);
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, turned),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: false,
};
