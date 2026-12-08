//! Escrow cases check `RECIPES[0]` to `RECIPES[3]` as directed runs, each at its row's volume, and
//! add one mutant for each listed invariant. The volume-315 safety and `witnessPromiseShortByReserve`
//! reach cases precede the cases from `WITNESSES`, and one mutant at volume 315 follows the listed
//! mutants. Each case binds `BOUND` and `VOLUME`.

use super::dispatch::Module;
use super::{Case, Family, Refusal, forms};
use crate::fixtures::case::grouped;
use crate::tools::escrow_fixtures::RECIPES;

#[cfg(test)]
#[path = "escrow_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "escrow";
const BOUND: &str = "12";
const VOLUME: &str = "316";
const RESERVE_VOLUME: &str = "315";

#[rustfmt::skip]
const WITNESSES: [&str; 22] = [
    "witnessPromiseTwo", "witnessPromiseThree", "witnessPromiseExact", "witnessPromiseShort",
    "witnessPromiseRefusedBeside", "witnessPlacePartial", "witnessPlaceComplete", "witnessCancelUnplaced",
    "witnessCancelPartial", "witnessCancelComplete", "witnessDropUnplaced", "witnessDropPartial",
    "witnessDropComplete", "witnessServiceIdle", "witnessServicePartial", "witnessServiceLast",
    "witnessServiceEmpty", "witnessClaim", "witnessClaimBesidePromise", "witnessClaimRefused",
    "witnessUnclaim", "witnessTwoBuilders",
];

/// A fixture row's name, recipe and volume, paired with the outcome that holds at the recipe's last
/// turn.
type Run = ((&'static str, &'static [&'static str], u64), &'static str);

#[rustfmt::skip]
const RUNS: [Run; 4] = [
    (RECIPES[0],
        "st.u == 2 * 63 and st.free == 316 - 3 * 63 and pre.u == 3 * 63 and st.b.get(2).phase == \"none\""),
    (RECIPES[1],
        "st.u == 0 and st.direct == 1 and st.free == 316 - 63 and not(st.parked) and ev.res == \"serviced\""),
    (RECIPES[2], "st.u == 0 and st.free == 316 and not(st.parked) and ev.res == \"idle\""),
    (RECIPES[3], "st.u == 3 * 63 and pre.u == 0 and st.free == 315 - 63 and st.direct == 1"),
];

/// Each mutant's first field is the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, &[&str], forms::Mutation); 8] = [
    ("PromiseNeedsAllocatable", &["promise(1, 3)", "claim", "promise(2, 2)"], (
        "if (st.free - st.u >= charge + R) all {",
        "if (st.free - st.u >= charge - E + R) all {",
    )),
    ("RefusalChangesNothing", &["claim", "claim", "promise(1, 2)", "promise(2, 2)"], (
        "        st' = st,\n        ev' = event(\"promise\", k, \"clean_reserve\", st, 0, charge)",
        "        st' = {...st, u: st.u + charge},\n        ev' = event(\"promise\", k, \"clean_reserve\", st, 0, charge)",
    )),
    ("EscrowIsRemaining", &["promise(1, 2)", "place(1)"], (
        "free: st.free - E, u: st.u - E, b:",
        "free: st.free - E, u: st.u, b:",
    )),
    ("EscrowWithinFree", &["promise(1, 3)", "promise(2, 3)"], (
        "if (st.free - st.u >= charge + R) all {",
        "if (st.free >= charge + R) all {",
    )),
    ("Conservation", &["claim", "unclaim"], (
        "st' = {...st, free: st.free + E, direct: st.direct - 1},",
        "st' = {...st, free: st.free + E + E, direct: st.direct - 1},",
    )),
    ("ClaimSparesPromised", &["promise(1, 2)", "promise(2, 2)", "claim", "claim"], (
        "    if (st.free - st.u >= E + R) all {",
        "    if (st.free >= E + R) all {",
    )),
    ("RefundOnce", &["promise(1, 2)", "place(1)", "cancel(1)"], (
        "u: st.u - x.rem, b: st.b.set(k, IDLE)},\n      ev' = event(\"cancel\"",
        "u: st.u - x.rem - x.rem, b: st.b.set(k, IDLE)},\n      ev' = event(\"cancel\"",
    )),
    ("CompleteAtLast", &["promise(1, 3)", "place(1)", "place(1)"], (
        "if (placed == x.extents) \"complete\"",
        "if (placed + 1 >= x.extents) \"complete\"",
    )),
];

/// At volume 315 the allocatable units can equal a charge exactly, so only the clean reserve refuses
/// the promise that ends this recipe, the first three turns of `RECIPES[3]`.
const RESERVE_MUTANT: (&[&str], forms::Mutation) = (
    RECIPES[3].1.split_at(3).0,
    (
        "if (st.free - st.u >= charge + R) all {",
        "if (st.free - st.u >= charge) all {",
    ),
);

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let reserve = [("VOLUME", RESERVE_VOLUME)];
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    let mut safety = forms::safety(FAMILY_NAME)?.fields().clone();
    safety.name.push_str("-volume-315");
    cases.push(forms::settled(Case::try_from(safety)?, &reserve)?);
    let mut short = forms::reach(FAMILY_NAME, "witnessPromiseShortByReserve")?
        .fields()
        .clone();
    short.name.push_str("-volume-315");
    cases.push(forms::settled(Case::try_from(short)?, &reserve)?);
    for witness in WITNESSES {
        cases.push(forms::reach(FAMILY_NAME, witness)?);
    }
    for ((row, recipe, volume), outcome) in RUNS {
        let name = format!("{FAMILY_NAME}-run-{}", row.replace('_', "-"));
        let volume = volume.to_string();
        for run in forms::directed(FAMILY_NAME, &name, recipe, outcome)? {
            cases.push(forms::settled(run, &[("VOLUME", &volume)])?);
        }
    }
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
    let (recipe, mutation) = RESERVE_MUTANT;
    let invariant = "PromiseNeedsAllocatable";
    let name = format!("{FAMILY_NAME}-mutant-{invariant}-reserve-volume-315");
    let mutant = forms::mutant(FAMILY_NAME, name, invariant, &[recipe], mutation, None)?;
    cases.push(forms::settled(mutant, &reserve)?);
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND), ("VOLUME", VOLUME)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| {
        let bindings = format!(
            "BOUND = {}, VOLUME = {}",
            forms::setting(case, "BOUND", BOUND),
            forms::setting(case, "VOLUME", VOLUME)
        );
        forms::framed(case, source, FAMILY_NAME, &bindings, grouped)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: false,
};
