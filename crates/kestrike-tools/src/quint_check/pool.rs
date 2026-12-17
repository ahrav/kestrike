//! `cases` returns typecheck first, then `safety`, then one reach case per `pool.qnt` witness.
//! The two directed cases of each `RUNS` row follow, and the `MUTANTS` rows come last.

use super::dispatch::{Module, WitnessModel};
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "pool_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "pool";
const BOUND: &str = "11";

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: Some(WitnessModel {
            file: "pool.qnt",
            bare_names: false,
        }),
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};

#[rustfmt::skip]
const RUNS: [forms::Run; 5] = [
    (("heldThroughDrop",
      &["acquire", "give(0)", "give(0)", "drop(0)", "acquire", "ret(0, 0)", "ret(0, 0)", "acquire"]),
     "st.ev.res == \"\" and st.ev.buf == 0 and st.ev.inc == 1 and st.ended == 1 and st.mismatched == 0"),
    (("olderIncarnation",
      &["acquire", "give(0)", "drop(0)", "ret(0, 0)", "acquire", "give(0)", "ret(0, 0)", "view(0)"]),
     "st.ev.res == \"Refused\" and st.mismatched == 1 and st.bufs.get(0) == {set: \"App\", nic: 1, inc: 1}"),
    (("retire",
      &["acquire", "drop(0)", "acquire", "drop(0)", "acquire", "drop(0)", "acquire", "drop(0)", "acquire"]),
     "st.bufs.get(0) == {set: \"Retired\", nic: 0, inc: 3} and st.retired == 1 and st.ev.buf == 1 and \
      st.stack == []"),
    (("quarantine", &["acquire", "store(0)", "detach(0)", "discard(0)", "acquire"]),
     "st.ev.buf == 0 and st.ev.inc == 1 and st.bufs.get(0).set == \"App\""),
    (("posting", &["post", "complete(0)", "lend(0)", "drop(0)", "unlend(0)", "post", "unpost(0)"]),
     "st.stack == [1, 0] and st.bufs.get(0) == {set: \"Free\", nic: 0, inc: 2} and st.ended == 1"),
];

/// Each row holds a mutant's name, the invariant that rejects it and the recipe that reaches the violation.
/// The final pair specifies the model fragment to replace and its replacement.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&str], forms::Mutation); 5] = [
    ("pool-mutant-drop-frees-held", "HeldStaysOffStack", &["acquire", "give(0)", "drop(0)"],
     ("if (s.bufs.get(b).nic > 0) moved(s, b, \"Nic\") else freed(s, b)", "freed(s, b)")),
    ("pool-mutant-return-ignores-incarnation", "ReferencesCounted",
     &["acquire", "give(0)", "drop(0)", "ret(0, 0)", "acquire", "give(0)", "ret(0, 0)"],
     ("val hit = if (BUFS.contains(b)) s.bufs.get(b).inc == inc and s.bufs.get(b).nic > 0 else false",
      "val hit = if (BUFS.contains(b)) s.bufs.get(b).nic > 0 else false")),
    ("pool-mutant-view-ignores-references", "NoMutableViewWhileHeld", &["acquire", "lend(0)", "view(0)"],
     ("if (st.bufs.get(b).nic > 0) \"Refused\" else \"Viewed\"", "\"Viewed\"")),
    ("pool-mutant-free-loses-buffer", "Partition", &["acquire", "drop(0)"],
     ("stack: s.stack.append(b)}", "stack: s.stack}")),
    ("pool-mutant-free-keeps-incarnation", "IncarnationIssuedOnce", &["acquire", "drop(0)", "acquire"],
     ("{set: \"Free\", nic: 0, inc: r.inc + 1}", "{set: \"Free\", nic: 0, inc: r.inc}")),
];

#[rustfmt::skip]
const EXHAUSTED: &[&str] = &[
    "acquire", "post", "acquire", "post", "handoff(0)", "ret(2, 0)", "ret(0, 1)", "ret(0, 0)", "ret(0, 0)",
    "complete(1)", "store(1)", "restore(1)", "view(1)", "drop(1)",
];

pub(crate) fn recipes() -> Vec<(&'static str, &'static [&'static str])> {
    let runs = RUNS.iter().map(|&(row, _)| row);
    runs.chain([("exhausted", EXHAUSTED)]).collect()
}

fn cases(model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(
        FAMILY_NAME,
        forms::model_witnesses(FAMILY_NAME, model)?,
        &RUNS,
    )?;
    for (name, invariant, recipe, mutation) in MUTANTS {
        cases.push(forms::mutant(
            FAMILY_NAME,
            name.into(),
            invariant,
            &[recipe],
            mutation,
            None,
        )?);
    }
    Ok(cases)
}
