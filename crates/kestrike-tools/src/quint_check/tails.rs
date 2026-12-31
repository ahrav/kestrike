//! `cases` returns the typecheck, the `safety` search, one reach case for each `RUNS` row and one control for each
//! `CONTROLS` row, in that order. A reach case and a control bind `BOUND` to the length of their recipe.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "tails_tests.rs"]
mod tests;

type Settings = &'static [(&'static str, &'static str)];
type Parts = &'static [&'static [&'static str]];
type Control = (&'static str, &'static str, Parts, forms::Mutation);

const FAMILY_NAME: &str = "tails";
const CONSTANTS: Settings = &[("BOUND", "0"), ("HITS", "2"), ("SLOTS", "2")];

const ANSWERED: &[&str] = &["begin(1, 1)", "endOwn(1, true)", "answer(1)"];
const PAGE_WRITTEN: &[&str] = &["send(1)", "endPage(1, \"good\")"];
const RECORDED: &[&str] = &["record(1)"];
const LATER_VERSION: &[&str] = &["begin(2, 1)", "endOwn(2, true)", "answer(2)"];
const READ: &[&str] = &["beginHit(1)", "endHit(1)"];
const COVERED: &[&str] = &["invalidate(1)"];

#[rustfmt::skip]
const RUNS: [(&str, Parts, &str); 10] = [
    ("read-takes-the-row-from-the-list-ahead-of-the-page", &[ANSWERED, READ],
     "st.hits == Set() and st.broken == Set() and st.rows == Set(1) and st.drive.get(1) == \"none\""),
    ("read-takes-the-row-from-the-page-behind-the-record", &[ANSWERED, PAGE_WRITTEN, RECORDED, READ],
     "st.hits == Set() and st.broken == Set() and st.rows == Set() and st.drive.get(1) == \"whole\""),
    ("read-across-an-INVALIDATE-takes-the-row-from-the-list", &[ANSWERED, &["beginHit(1)"], COVERED, &["endHit(1)"]],
     "st.hits == Set() and st.broken == Set() and fill(1).stage == \"dropped\" and st.rows == Set(1)"),
    ("second-object-of-a-slot-takes-its-own-row", &[ANSWERED, COVERED, LATER_VERSION, &["beginHit(1)", "endHit(2)"]],
     "st.hits == Set() and st.broken == Set() and fill(1).slot == fill(2).slot and st.rows == Set(1, 2)"),
    ("wait-for-the-INSERT-ends-and-the-object-leaves", &[ANSWERED, PAGE_WRITTEN, &["expire(1)", "leave(1)"]],
     "st.index.get(1) == NONE and fill(1).stage == \"out\" and st.log == List() and st.drive.get(1) == \"whole\""),
    ("object-of-a-failed-page-is-read-from-the-list-until-it-leaves",
     &[ANSWERED, &["send(1)", "endPage(1, \"part\")"], READ, &["leave(1)"]],
     "st.index.get(1) == NONE and fill(1).stage == \"out\" and st.hits == Set() and st.broken == Set() \
      and st.log == List() and st.drive.get(1) == \"part\""),
    ("page-lands-for-the-answered-object-beside-a-fill-with-no-answer",
     &[ANSWERED, &["begin(2, 2)", "endOwn(2, true)", "abandon(2)"], PAGE_WRITTEN, RECORDED, READ],
     "fill(1).stage == \"recorded\" and fill(2).stage == \"failed\" and page(1).rows == Set(1, 2) \
      and st.hits == Set() and st.broken == Set() and st.drive.get(1) == \"whole\""),
    ("stop-counts-the-answered-object-with-no-INSERT",
     &[ANSWERED, &["begin(2, 2)", "endOwn(2, true)", "answer(2)", "stop", "endPage(1, \"good\")"], RECORDED,
       &["endStop"]],
     "st.phase == \"stopped\" and st.lost == 1 and inserted(1) and not(inserted(2))"),
    ("cut-behind-an-answer-leaves-the-key-a-miss", &[ANSWERED, &["send(1)", "cut(\"whole\", \"none\")", "recover"]],
     "st.phase == \"reading\" and st.index.get(1) == NONE and st.acked == Set(1) and st.drive.get(1) == \"whole\""),
    ("replaced-version-read-again-where-the-cut-took-its-REMOVE",
     &[ANSWERED, PAGE_WRITTEN, RECORDED, &["flush"], LATER_VERSION, &["cut(\"none\", \"none\")", "recover"], READ],
     "st.index.get(1) == 1 and st.acked == Set(1, 2) and st.log.length() == 1 and st.hits == Set() \
      and st.broken == Set()"),
];

const LISTED: &str = "if (s.rows.contains(f)) f else NONE";

#[rustfmt::skip]
const CONTROLS: [Control; 5] = [
    ("row-asked-by-the-slot", "HitServesItsOwnBytes",
     &[ANSWERED, COVERED, LATER_VERSION, &["beginHit(1)", "endHit(2)"]],
     (LISTED, "lowest(s.rows.filter(g => s.fills.get(g).slot == s.fills.get(f).slot))")),
    ("row-asked-under-the-slot-s-mark", "SoundObjectIsServed", &[ANSWERED, &["beginHit(1)"], COVERED, &["endHit(1)"]],
     (LISTED, "if (s.rows.contains(f) and PENDING.contains(s.fills.get(f).stage)) f else NONE")),
    ("INVALIDATE-leaves-the-waiting-INSERT", "JournalNamesTheIndex", &[ANSWERED, COVERED, PAGE_WRITTEN, RECORDED],
     ("val cleared = if (old == NONE) st else vacated(st, old)", "val cleared = st")),
    ("bad-end-keeps-its-objects-in-the-index", "LostIsAMiss", &[ANSWERED, &["send(1)", "endPage(1, \"none\")"]],
     ("val gone = on.filter(f => fill(f).stage == \"dropped\")",
      "val gone = if (well) on.filter(f => fill(f).stage == \"dropped\") else on")),
    ("stop-counts-no-answered-object", "StopCountsItsLosses", &[ANSWERED, &["stop", "endStop"]],
     ("lost: FILLS.filter(f => pends(f)).size()", "lost: 0")),
];

fn stepped(name: String, invariant: &str, parts: Parts) -> Result<CaseFields, Refusal> {
    let recipe: Vec<String> = parts.concat().into_iter().map(String::from).collect();
    let bound = recipe.len().to_string();
    let case = Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        expected: Expected::Violation,
        trace: Some(Integer::from(recipe.len() + 1)),
        recipe,
        ..forms::declaration(FAMILY_NAME, name)
    })?;
    Ok(forms::settled(case, &[("BOUND", &bound)])?.fields().clone())
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for (name, parts, outcome) in RUNS {
        let run = stepped(format!("{FAMILY_NAME}-reach-{name}"), "unreached", parts)?;
        let turn = run.recipe.len();
        cases.push(Case::try_from(CaseFields {
            extra: format!("  val unreached = not(turn == {turn} and {outcome})\n"),
            ..run
        })?);
    }
    for (name, invariant, parts, (old, new)) in CONTROLS {
        let name = format!("{FAMILY_NAME}-control-{name}");
        cases.push(Case::try_from(CaseFields {
            mutations: vec![(old.to_owned(), new.to_owned())],
            ..stepped(name, invariant, parts)?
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
