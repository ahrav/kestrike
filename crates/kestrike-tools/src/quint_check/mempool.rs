//! Mempool cases check four directed runs and add one mutant for each listed invariant.

use super::dispatch::Module;
use super::{Case, Family, Refusal, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "mempool_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "mempool";
const BOUND: &str = "8";

#[rustfmt::skip]
const WITNESSES: [&str; 12] = [
    "witnessAcquired", "witnessReacquired", "witnessSent", "witnessFreed", "witnessHeld", "witnessTaken",
    "witnessRefused", "witnessAttached", "witnessHeaderReturned", "witnessDescReturned",
    "witnessDescReturnedFreed", "witnessDescUnarmed",
];

const SOURCE_FREED: &str =
    "st.bufs.get(\"s0\") == {owned: false, refs: 0, inc: 1, free: true} and st.stack == [0, 1]";

#[rustfmt::skip]
const RUNS: [forms::Run; 4] = [
    (("drop-then-return", &["acquire(\"s0\")", "take", "attach(1)", "drop(\"s0\")", "giveDesc(1)"]), SOURCE_FREED),
    (("return-then-drop", &["acquire(\"s0\")", "take", "attach(1)", "giveDesc(1)", "drop(\"s0\")"]), SOURCE_FREED),
    (("header-reuse", &[
        "acquire(\"h0\")", "send(\"h0\")", "giveHeader(\"h0\")", "acquire(\"h0\")", "send(\"h0\")",
    ]), "st.htok.get(\"h0\") == {armed: true, inc: 1} and st.returned == 1"),
    (("two-segments", &[
        "acquire(\"s0\")", "take", "take", "take", "attach(1)", "attach(0)", "drop(\"s0\")", "giveDesc(0)",
        "giveDesc(1)",
    ]), "st.bufs.get(\"s0\") == {owned: false, refs: 0, inc: 1, free: true} and st.stack == [0, 1] and st.refused == 1 and st.returned == 2"),
];

/// Each mutant's first field is the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, &[&str], forms::Mutation); 4] = [
    ("OutOnceBackOnce", &["take", "giveDesc(1)"], (
        "out: st.out.set(d, false), stack: st.stack.append(d)",
        "out: st.out.set(d, true), stack: st.stack.append(d)",
    )),
    ("NoStrayNoMismatch", &["acquire(\"s0\")", "take", "attach(1)", "giveDesc(1)"], (
        "dtok: st.dtok.set(d, {armed: true, inc: s.inc})",
        "dtok: st.dtok.set(d, {armed: true, inc: s.inc + 1})",
    )),
    ("TokenNamesLiveIncarnation", &["acquire(\"h0\")", "send(\"h0\")"], (
        "{...b, owned: false, refs: b.refs + 1}",
        "{...b, owned: false, refs: b.refs}",
    )),
    ("FreesOnlyWhenBothReleased", &["acquire(\"s0\")", "take", "attach(1)", "drop(\"s0\")"], (
        "{...found, owned: false}), ev: event(\"drop\", \"Held\"",
        "{...found, owned: false, free: true}), ev: event(\"drop\", \"Held\"",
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
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: false,
};
