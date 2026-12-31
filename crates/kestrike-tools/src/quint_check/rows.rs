//! `quint/rows.qnt` models a block log whose rows state an insert and a removal in a short form.
//!
//! The search case sets `BOUND` to 0 to explore every reachable state.

use super::dispatch::Module;
use super::{Case, CaseFields, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;

type Run = (&'static str, &'static [&'static str], &'static str);
type Control = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [forms::Mutation],
);

const FAMILY_NAME: &str = "rows";
const CONSTANTS: &[(&str, &str)] = &[
    ("BOUND", "0"),
    ("KEYS", "Set(1, 2)"),
    ("OBJECTS", "3"),
    ("BLOCKS", "3"),
];

#[rustfmt::skip]
const RUNS: [Run; 9] = [
    ("pair-takes-the-next-block-where-one-row-is-left",
     &["insert(1, Set())", "insert(2, Set())", "replace(1, Set(), false)"],
     "st.blocks[0].rows.length() == 2 and st.blocks[1].rows.length() == 2"),
    ("old-object-stands-where-both-rows-are-lost",
     &["insert(1, Set())", "seal", "pass", "replace(1, Set(), false)", "seal"],
     "given(st).objects == Set(object(1, 1)) and today(st).objects == Set(object(1, 1))"),
    ("new-object-stands-where-both-rows-passed",
     &["insert(1, Set())", "replace(1, Set(), true)", "seal", "pass"],
     "given(st).objects == Set(object(1, 2)) and given(st).removed == Set((1, \"replaced\"))"),
    ("wrong-base-refuses-behind-a-last-row-with-its-own-value",
     &["insert(1, Set())", "insert(2, Set(\"version\"))", "seal", "pass", "skew(0, \"version\")"],
     "given(st).refused and today(st).objects == Set(object(1, 1), object(2, 2))"),
    ("wrong-base-that-no-row-takes-changes-nothing",
     &["insert(1, BASES)", "seal", "pass", "skew(0, \"version\")"],
     "given(st) == today(st) and given(st).objects == Set(object(1, 1))"),
    ("damage-ahead-of-a-passed-block-refuses",
     &["insert(1, Set())", "seal", "pass", "remove(1, false)", "seal", "pass", "damage(0)"],
     "given(st).refused and today(st).refused"),
    ("damage-below-the-certified-end-refuses",
     &["insert(1, Set())", "seal", "pass", "certify", "damage(0)"], "given(st).refused and today(st).refused"),
    ("damage-of-the-last-block-ends-the-log",
     &["insert(1, Set())", "seal", "pass", "remove(1, false)", "seal", "pass", "damage(1)"],
     "given(st).objects == Set(object(1, 1)) and today(st).objects == Set(object(1, 1))"),
    ("start-over-a-checkpoint",
     &["insert(1, Set())", "capture", "replace(1, Set(), false)", "seal", "publish", "pass", "pass"],
     "st.stored.held.get(1) == 1 and given(st).objects == Set(object(1, 2))"),
];

const AS_TODAY: &str = "startsAsToday";
const NO_MORE: &str = "givesNoMore";
const CHECKED: &str = "start(s, passed, checks,";
const EACH_ROW: &str = "pure def checks(b: Block): bool = b.rows.indices().forall(i => {";
const LAID_BY_ONE: &str = "moved(laid({ ...st, index: st.index.set(k, n), last: n },\n        List({ kind: \"remove\", cause: \"replaced\", key: k, n: old, own: if (far) Set(\"allocation\") else Set() },\n          { kind: \"insert\", cause: \"\", key: k, n: n, own: own }),\n        List({ old: old, cause: \"replaced\", key: k, new: n }))) }";
/// The removal's row and the insert's row, each by a call of its own in one step.
const LAID_BY_TWO: &str = "moved(laid(laid({ ...st, index: st.index.set(k, n), last: n },\n        List({ kind: \"remove\", cause: \"replaced\", key: k, n: old, own: if (far) Set(\"allocation\") else Set() }), List()),\n        List({ kind: \"insert\", cause: \"\", key: k, n: n, own: own }),\n        List({ old: old, cause: \"replaced\", key: k, new: n }))) }";
/// The removal's row alone, and `complete`, a later step that lays the insert's row and changes the index.
const LAID_IN_TWO_STEPS: &str = "moved(laid(st,\n        List({ kind: \"remove\", cause: \"replaced\", key: k, n: old, own: if (far) Set(\"allocation\") else Set() }), List())) }\n  }\n  action complete(k: int, own: Set[str]): bool = {\n    val n = st.last + 1\n    val old = st.index.get(k)\n    all { n <= OBJECTS, old != 0,\n      moved(laid({ ...st, index: st.index.set(k, n), last: n },\n        List({ kind: \"insert\", cause: \"\", key: k, n: n, own: own }),\n        List({ old: old, cause: \"replaced\", key: k, new: n }))) }";

#[rustfmt::skip]
const CONTROLS: [Control; 7] = [
    ("pair-over-two-blocks", AS_TODAY,
     &["insert(1, Set())", "insert(2, Set())", "replace(1, Set(), false)", "pass"], &[(LAID_BY_ONE, LAID_BY_TWO)]),
    ("pair-over-two-blocks-with-a-capture-between", NO_MORE,
     &["insert(1, Set())", "replace(1, Set(), false)", "capture", "complete(1, Set())", "remove(1, false)", "seal", "publish",
       "pass", "pass"],
     &[(LAID_BY_ONE, LAID_IN_TWO_STEPS)]),
    ("removal-of-a-pair-with-another-cause", AS_TODAY,
     &["insert(1, Set())", "replace(1, Set(), false)", "seal", "pass"],
     &[("kind: \"remove\", cause: \"replaced\"", "kind: \"remove\", cause: \"removed\"")]),
    ("no-check-of-a-wrong-base", AS_TODAY, &["insert(1, Set())", "seal", "pass", "skew(0, \"version\")"],
     &[(CHECKED, "start(s, passed, _ => true,")]),
    ("check-of-the-last-insert-alone", AS_TODAY,
     &["insert(1, Set())", "insert(2, Set(\"version\"))", "seal", "pass", "skew(0, \"version\")"],
     &[(EACH_ROW, "pure def checks(b: Block): bool = b.rows.indices().filter(i => i == b.rows.length() - 1).forall(i => {")]),
    ("failed-check-ends-the-log", NO_MORE,
     &["insert(1, Set())", "seal", "pass", "remove(1, false)", "seal", "pass", "skew(1, \"allocation\")"],
     &[(CHECKED, "start(s, b => passed(b) and checks(b), _ => true,")]),
    ("check-of-the-bases", "refusesForACause", &["insert(1, BASES)", "seal", "pass", "skew(0, \"version\")"],
     &[(CHECKED, "start(s, passed, b => b.off == \"none\",")]),
];

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for (name, recipe, outcome) in RUNS {
        let name = format!("{FAMILY_NAME}-reach-{name}");
        let run = forms::stepped(FAMILY_NAME, name, "unreached", &[], &[recipe])?;
        let turn = run.recipe.len();
        cases.push(Case::try_from(CaseFields {
            extra: format!("  val unreached = not(turn == {turn} and {outcome})\n"),
            ..run
        })?);
    }
    for (name, invariant, recipe, mutations) in CONTROLS {
        let name = format!("{FAMILY_NAME}-control-{name}");
        cases.push(Case::try_from(CaseFields {
            mutations: forms::owned(mutations),
            ..forms::stepped(FAMILY_NAME, name, invariant, &[], &[recipe])?
        })?);
    }
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| {
        let bindings = forms::bindings(CONSTANTS, case);
        forms::framed(case, source, FAMILY_NAME, &bindings, grouped)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
