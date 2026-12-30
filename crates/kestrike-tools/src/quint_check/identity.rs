//! Identity cases bound each reach case at five actions, or six for `witnessStaleRelease`, check three
//! directed runs and add a mutant for each listed invariant, two for `OneBindingPerHandle`.

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::turned;

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "identity";
const BOUND: &str = "6";

#[rustfmt::skip]
const WITNESSES: [&str; 25] = [
    "witnessAdmitted", "witnessBusy", "witnessStale", "witnessExhausted", "witnessPeerPressure",
    "witnessTablePressure", "witnessEnded", "witnessEndedReplaced", "witnessUnbound", "witnessReleasedBound",
    "witnessReleasedBesideSuccessor", "witnessStaleRelease", "witnessReplaced",
    "witnessDrainingAfterReplacement", "witnessSuccessorBesideUnbound", "witnessReadmittedAfterReplacement",
    "witnessOlder", "witnessFresh", "witnessSame", "witnessWrongOperation", "witnessWrongOperationRow",
    "witnessSuperseded", "witnessBusyOnPut", "witnessGivenUp", "witnessAdmittedAgain",
];

#[rustfmt::skip]
const RUNS: [(&str, &[&str], &str); 4] = [
    ("identity-run-successor",
        &[r#"admit(1, 1, 1, "PUT", 1)"#, "end(1, 1)", "unbind(1, 1)", "refuse(1, 1, 1)",
          r#"admit(1, 1, 2, "GET", 2)"#, "release(1, 1, 1, 1)", "refuse(1, 1, 1)"],
        r#"st.ev.res == "Busy" and st.admits.get((1, 1, 1, 1)) == 1 and st.wire.get((1, 1)).active == 2 and st.tgen.get(1) == 2"#),
    ("identity-run-replacement",
        &[r#"admit(1, 1, 1, "GET", 1)"#, "replace(1)", "refuse(1, 1, 1)", "end(1, 1)",
          "release(1, 1, 1, 1)", r#"admit(1, 1, 1, "GET", 1)"#, "end(1, 1)", "release(1, 1, 1, 1)"],
        r#"st.ev.res == "StaleRelease" and st.admits.get((1, 1, 1, 1)) == 1 and st.admits.get((2, 1, 1, 1)) == 1 and st.wire.get((1, 1)).active == 1"#),
    ("identity-run-superseded",
        &[r#"admit(1, 1, 1, "GET", 1)"#, "supersede(1, 1, 2)", r#"admit(1, 1, 2, "PUT", 2)"#, "refuse(1, 1, 3)",
          "release(1, 1, 1, 1)"],
        r#"st.ev.res == "Released" and st.admits.get((1, 1, 1, 2)) == 1 and st.wire.get((1, 1)).active == 2 and st.table.get(2).op == "PUT""#),
    ("identity-run-given-up",
        &[r#"admit(1, 1, 1, "GET", 1)"#, "end(1, 1)", "giveUp(1, 1)", "release(1, 1, 1, 1)",
          r#"admit(1, 1, 1, "GET", 1)"#, "supersede(1, 1, 2)", "refuse(1, 1, 1)"],
        r#"st.ev.res == "Stale" and st.admits.get((1, 1, 1, 1)) == 2 and st.given.get((1, 1, 1, 1)) == 1"#),
];

/// Each mutant names its case and the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&str], forms::Mutation); 8] = [
    ("OneAdmission", "OneAdmission",
        &[r#"admit(1, 1, 1, "GET", 1)"#, "end(1, 1)", "release(1, 1, 1, 1)", r#"admit(1, 1, 1, "GET", 1)"#],
        ("else if (g <= w.mark) \"Stale\"\n", "")),
    ("OneBindingPerHandle", "OneBindingPerHandle", &[r#"admit(1, 1, 1, "GET", 1)"#, r#"admit(1, 1, 2, "GET", 2)"#],
        ("if (w.active != 0) \"Busy\"\n    else if (g <= w.mark)", "if (g <= w.mark)")),
    ("ExactBinding", "ExactBinding", &[r#"admit(1, 1, 1, "GET", 1)"#, "end(1, 1)", "release(1, 2, 1, 1)"],
        ("tick, w.active == h or (rec.unbound and rec.peer == p), rec.ended,", "tick, rec.ended,")),
    ("Capacity", "Capacity",
        &[r#"admit(1, 1, 1, "GET", 1)"#, "end(1, 1)", "unbind(1, 1)", r#"admit(1, 1, 2, "GET", 2)"#,
          r#"admit(1, 2, 1, "GET", 3)"#],
        ("else if (held(p).size() >= SHARE) \"PeerPressure\"\n", "")),
    ("ExactRelease", "ExactRelease",
        &[r#"admit(1, 1, 1, "GET", 1)"#, "end(1, 1)", "release(1, 1, 1, 1)", r#"admit(1, 1, 2, "GET", 1)"#,
          "end(1, 1)", "release(1, 1, 1, 1)"],
        ("val exact = tg == st.tgen.get(h)", "val exact = true")),
    ("give-up-of-a-put", "OneAdmission",
        &[r#"admit(1, 1, 1, "PUT", 1)"#, "end(1, 1)", "giveUp(1, 1)", "release(1, 1, 1, 1)",
          r#"admit(1, 1, 1, "PUT", 1)"#],
        ("st.table.get(h).ended, st.table.get(h).op == \"GET\",\n", "st.table.get(h).ended,\n")),
    ("give-up-ahead-of-the-end", "OneBindingPerHandle", &[r#"admit(1, 1, 1, "GET", 1)"#, "giveUp(1, 1)"],
        ("tick, h != 0, w.row != NOROW, st.table.get(h).ended, st.table.get(h).op == \"GET\",",
         "tick, h != 0, st.table.get(h).op == \"GET\",")),
    ("supersede-keeps-binding", "OneBindingPerHandle", &[r#"admit(1, 1, 1, "GET", 1)"#, "supersede(1, 1, 2)"],
        ("        wire: st.wire.set((p, s), {...w, active: 0}),\n        table: st.table.setBy(h, r => {...r, ended: true, unbound: true}),",
         "        table: st.table.setBy(h, r => {...r, ended: true, unbound: true}),")),
];

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for witness in WITNESSES {
        let mut f = forms::reach(FAMILY_NAME, witness)?.fields().clone();
        let bound = if witness == "witnessStaleRelease" {
            "6"
        } else {
            "5"
        };
        f.settings.insert("BOUND".into(), bound.into());
        cases.push(Case::try_from(f)?);
    }
    for (name, recipe, outcome) in RUNS {
        cases.extend(forms::directed(FAMILY_NAME, name, recipe, outcome)?);
    }
    for (label, invariant, recipe, mutation) in MUTANTS {
        let name = format!("{FAMILY_NAME}-mutant-{label}");
        cases.push(forms::mutant(
            FAMILY_NAME,
            name,
            invariant,
            &[recipe],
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
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, turned),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
