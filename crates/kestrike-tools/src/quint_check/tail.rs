//! `quint/tail.qnt` models tail pages that several objects share.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "tail_tests.rs"]
mod tests;

type Settings = &'static [(&'static str, &'static str)];
type Parts = &'static [&'static [&'static str]];
type Control = (
    &'static str,
    &'static str,
    Settings,
    Parts,
    &'static [forms::Mutation],
);

const FAMILY_NAME: &str = "tail";
const CONSTANTS: Settings = &[
    ("BOUND", "0"),
    ("TENURES", "2"),
    ("FILLS", "1"),
    ("NAMED", "\"row\""),
    ("MIXED", "false"),
    ("HITS", "0"),
    ("TURNS", "false"),
];
const PAIR: (&str, &str) = ("FILLS", "2");
const LATER: (&str, &str) = ("TENURES", "3");
const BLOCK: (&str, &str) = ("NAMED", "\"block\"");
const ANY_ROLE: (&str, &str) = ("MIXED", "true");
const READ: (&str, &str) = ("HITS", "1");
const BY_TURNS: (&str, &str) = ("TURNS", "true");
const TURNS: Settings = &[BY_TURNS];
const TWO: Settings = &[PAIR];
const THIRD: Settings = &[LATER];
const UNDER_A_HIT: Settings = &[READ];

#[rustfmt::skip]
const SEARCHES: [(&str, &str, Settings, &[forms::Mutation]); 12] = [
    ("safety", "safety", &[], &[]),
    ("block-safety", "safety", &[BLOCK], &[]),
    ("hit-safety", "safety", UNDER_A_HIT, &[]),
    ("two-fills-safety", "safety", TWO, &[]),
    ("turns-safety", "safety", TURNS, &[]),
    ("third-tenure-safety", "safety", THIRD, &[]),
    ("names-alone", HIT, UNDER_A_HIT, EVERY_WAIT_OFF),
    ("broad-two-fills-hit-safety", "safety", &[PAIR, READ], &[]),
    ("broad-two-fills-turns-safety", "safety", &[PAIR, BY_TURNS], &[]),
    ("broad-block-third-tenure-safety", "safety", &[LATER, BLOCK, READ], &[]),
    ("broad-any-role-two-fills-safety", "safety", &[PAIR, ANY_ROLE], &[]),
    ("broad-any-role-third-tenure-safety", "safety", &[LATER, ANY_ROLE], &[]),
];

const REPUBLISHED: &[&str] = &["askPublish(Set())", "answer"];
const CERTIFIED: &[&str] = &["flush", "askEnd", "answer"];
const FIRST_LEFT: &[&str] = &["evict(1)"];
const SECOND_LEFT: &[&str] = &["evict(2)"];
const FIRST_BACK: &[&str] = &["reuse(1)"];
const SECOND_BACK: &[&str] = &["reuse(2)"];
const FILL: &[&str] = &["begin(3, 2, 1)"];
const FILL_TOO: &[&str] = &["begin(4, 3, 1)"];
const FIRST_WRITTEN: &[&str] = &["endFirst(3, true)"];
const PAGE_WRITTEN: &[&str] = &["send(1, false)", "endTail(1, true)"];
const PAGE_FAILED: &[&str] = &["send(1, false)", "endTail(1, false)"];
const PUBLISHED: &[&str] = &["publish(3)"];
const STOPPED: &[&str] = &["crash", "cease(0, false)"];
const WHOLE: &[&str] = &["recover(Set(), 0, 0, Set(), Set())"];
const LOST: &[&str] = &["recover(Set(), 0, 0, Set(0), Set())"];
const OMITTED: &[&str] = &["recover(Set(), 0, 0, Set(), Set(1))"];
const HOLED: &[&str] = &["recover(Set(2), 0, 0, Set(), Set())"];
const OPENED: &[&str] = &["openLog", "answer"];
const ONE_OF_TWO_LOST: &[&str] = &[
    "evict(2)",
    "askPublish(Set())",
    "answer",
    "reuse(2)",
    "begin(3, 3, 1)",
    "endFirst(3, true)",
    "send(1, false)",
    "endTail(1, true)",
    "publish(3)",
    "crash",
    "cease(2, false)",
    "recover(Set(), 2, 0, Set(1), Set())",
];

#[rustfmt::skip]
const RUNS: [(&str, Settings, Parts, &str); 13] = [
    ("lone-fill-on-an-idle-device-leaves-with-its-turn", TURNS,
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, &["turnEnds(false)", "endTail(1, true)"], FIRST_WRITTEN, PUBLISHED],
     "st.index == Set(2, 3) and own(3) and page(1).rows == Set(3)"),
    ("page-waits-one-turn-and-takes-the-next-turn-s-fill", &[PAIR, BY_TURNS],
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, &["turnEnds(true)"], FILL_TOO,
       &["turnEnds(true)"]],
     "tailAt(1).step == \"sent\" and tailAt(1).sent == Set(3, 4)"),
    ("one-owner-left-and-the-other-is-hit", UNDER_A_HIT,
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, FIRST_WRITTEN, &["ask(2)"]],
     "st.hits == Set(2) and served(2) and own(2) and page(2).first == 3 and page(0).rows == LAID"),
    ("page-back-behind-both-owners", &[],
     &[FIRST_LEFT, SECOND_LEFT, &["flush"], CERTIFIED, FIRST_BACK, SECOND_BACK,
       &["begin(3, 2, 0)", "send(0, false)", "endTail(0, true)", "endFirst(3, true)"], PUBLISHED],
     "st.index == Set(3) and own(3) and page(0).rows == Set(3)"),
    ("start-loses-one-page-and-serves-the-other", &[], &[ONE_OF_TWO_LOST],
     "st.index == Set(1) and own(1) and st.lost == Set(3)"),
    ("lost-page-read-whole-at-the-next-start", THIRD, &[STOPPED, LOST, STOPPED, WHOLE],
     "st.index == LAID and own(1) and own(2) and st.lost == Set()"),
    ("lost-page-used-again-behind-its-owners-removals", THIRD,
     &[STOPPED, LOST, OPENED, FIRST_LEFT, SECOND_LEFT, &["flush"], CERTIFIED, FIRST_BACK, SECOND_BACK,
       &["begin(3, 2, 0)"]],
     "object(3).stage == \"open\" and tailAt(0).rows == Set(3) and nameables == Set()"),
    ("omitted-owner-s-page-used-again-behind-the-Publish", THIRD,
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, &["begin(3, 2, 0)"]],
     "object(3).stage == \"open\" and tailAt(0).rows == Set(3) and nameables == Set()"),
    ("page-under-a-damaged-checkpoint-unit-used-again-behind-the-Publish", THIRD,
     &[STOPPED, HOLED, OPENED, FIRST_LEFT, REPUBLISHED, FIRST_BACK, &["begin(3, 2, 0)"]],
     "object(3).stage == \"open\" and tailAt(0).rows == Set(3) and nameables == Set()"),
    ("first-page-used-again-beside-the-open-tail-page", TWO,
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, FIRST_WRITTEN, &["end(3)", "giveBack(3)", "begin(4, 2, 1)"],
       &["send(1, true)", "endFirst(4, true)", "endTail(1, true)", "publish(4)"]],
     "st.index == Set(2, 4) and own(2) and own(4) and page(1).rows == Set(3, 4)"),
    ("open-tail-page-never-leaves", &[],
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, FIRST_WRITTEN,
       &["crash", "cease(1, false)", "recover(Set(), 1, 0, Set(), Set())"]],
     "st.index == Set(2) and own(2) and page(1) == TORN and page(2).first == 3"),
    ("one-first-page-fails-and-the-other-owner-is-published", TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, FILL_TOO,
       &["endFirst(3, false)", "endFirst(4, true)"], PAGE_WRITTEN, &["publish(4)"]],
     "st.index == Set(4) and own(4) and st.failed == Set(2)"),
    ("failed-page-lands-in-part-and-the-next-tenure-uses-it", &[LATER, PAIR],
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, PAGE_FAILED,
       &["land({unit: 1, page: tailPage(Set(3))}, false)", "crash", "cease(1, false)", "recover(Set(), 1, 0, Set(), Set())"],
       OPENED, &["begin(4, 2, 1)"]],
     "st.index == Set(2) and own(2) and page(1) == TORN and tailAt(1).rows == Set(4)"),
];

const UNNAMED: &str = "HandedOutIsUnnamed";
const HIT: &str = "HitServesItsOwnBytes";
const WRITTEN: &str = "ListedIsWritten";
const KEPT: &str = "FailedPageIsKept";
const ONCE: &str = "TailIsWrittenOnce";
const EXACT: &str = "LostPageLosesItsOwnersAlone";
const OTHERS: &str = "OtherOwnersStand";

const AT_ITS_FLUSH: forms::Mutation = (
    "val certified = end > 0 and end <= certain",
    "val certified = end > 0 and end <= st.flushed",
);
const HANDS_OUT: &str = "def handsOut: bool = opened and not(st.holed)";
const STAY: &str = "val stay = ready.filter(t => busy and tailAt(t).waits == 0)";
const UNREAD: forms::Mutation = ("val unread = not(st.hits.contains(o))", "val unread = true");
const EVERY_WAIT_OFF: &[forms::Mutation] = &[
    (HANDS_OUT, "def handsOut: bool = true"),
    (
        "val certified = end > 0 and end <= certain",
        "val certified = true",
    ),
    UNREAD,
];
const HELD: &str = "val held = Set(t).union(owners.map(o => object(o).place.first))";

#[rustfmt::skip]
const CONTROLS: [Control; 22] = [
    ("unit-freed-at-the-first-member-s-removal", UNNAMED, &[],
     &[FIRST_LEFT, CERTIFIED, FIRST_BACK, &["begin(3, 2, 0)"]],
     &[("val stands = ownersOf(s, u) != Set()",
        "val stands = ownersOf(s, u) != Set() and ownersOf(s, u) == s.tails.get(u).rows")]),
    ("unit-freed-at-the-last-removal-s-flush", UNNAMED, &[],
     &[FIRST_LEFT, CERTIFIED, FIRST_BACK, SECOND_LEFT, &["flush"], SECOND_BACK, &["begin(3, 2, 0)"]],
     &[AT_ITS_FLUSH]),
    ("page-count-from-the-installed-owners-alone", UNNAMED, THIRD,
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, CERTIFIED, SECOND_BACK, &["begin(3, 3, 0)"]],
     &[("val counted = held", "val counted = index")]),
    ("last-owner-s-wait-taken-for-every-owner", UNNAMED, THIRD,
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, CERTIFIED, SECOND_BACK, &["begin(3, 3, 0)"]],
     &[("val left = Set(o)",
        "val left = ownersOf(st, object(o).place.tail).filter(v => not(st.index.contains(v)) and removalEnd(v) <= end)")]),
    ("owner-of-a-misread-INSERT-forgotten", UNNAMED, &[LATER, BLOCK],
     &[&["crash", "cease(2, false)", "recover(Set(), 1, 0, Set(), Set())", "begin(3, 3, 1)"]],
     &[(HANDS_OUT, "def handsOut: bool = not(st.holed)")]),
    ("count-at-zero-behind-a-damaged-checkpoint-unit", UNNAMED, THIRD,
     &[STOPPED, HOLED, OPENED, FIRST_LEFT, CERTIFIED, FIRST_BACK,
       &["begin(3, 2, 0)"]],
     &[(HANDS_OUT, "def handsOut: bool = opened")]),
    ("header-s-name-not-compared", HIT, &[],
     &[FIRST_LEFT, &["flush"], FIRST_BACK, FILL, FIRST_WRITTEN, &["crash", "cease(1, false)"], WHOLE],
     &[AT_ITS_FLUSH, ("val headed = first.first == o", "val headed = first != TORN")]),
    ("row-s-allocation-word-not-compared", HIT, &[],
     &[FIRST_LEFT, SECOND_LEFT, &["flush", "flush"], FIRST_BACK, SECOND_BACK,
       &["begin(3, 3, 0)", "send(0, false)", "endTail(0, true)", "crash", "cease(2, false)"], WHOLE],
     &[AT_ITS_FLUSH, ("val worded = row.rows.contains(o)", "val worded = row != TORN")]),
    ("early-publication-behind-the-first-page-alone", WRITTEN, &[],
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, FIRST_WRITTEN, PUBLISHED],
     &[("val row = tailAt(t).step == \"done\"", "val row = true")]),
    ("early-publication-behind-the-tail-page-alone", WRITTEN, &[],
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, PAGE_WRITTEN, PUBLISHED],
     &[("val first = object(o).write == \"done\"", "val first = true")]),
    ("ended-fill-published", "EndedFillIsUnlisted", TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, FILL_TOO, FIRST_WRITTEN, PAGE_WRITTEN,
       &["end(3)"], PUBLISHED],
     &[("val stands = object(o).stage == \"open\"", "val stands = object(o).stage != \"none\"")]),
    ("failed-tail-page-given-back", KEPT, TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, PAGE_FAILED, FILL_TOO],
     &[(HELD, "val held = owners.map(o => object(o).place.first)")]),
    ("failed-tail-page-s-first-pages-given-back", KEPT, TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, FIRST_WRITTEN, PAGE_FAILED,
       &["giveBack(3)", "begin(4, 2, 0)"]],
     &[(HELD, "val held = Set(t)")]),
    ("ended-fill-s-first-page-back-ahead-of-its-terminal", "UnitWaitsForItsWrites", TWO,
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, &["end(3)", "giveBack(3)", "begin(4, 2, 1)"]],
     &[("val quiet = object(o).write != \"sent\"", "val quiet = true")]),
    ("row-added-behind-the-seal", ONCE, TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, &["send(1, false)"], FILL_TOO],
     &[("val joins = page.step == \"open\"", "val joins = Set(\"open\", \"sent\").contains(page.step)")]),
    ("tail-page-written-again-for-an-owner-that-left", ONCE, &[], &[FIRST_LEFT],
     &[("st' = noted({...st, index: index, log:",
        "st' = noted({...withTail(st, object(o).place.tail, {step: \"sent\", rows: index, sent: index, sends: 2, waits: 0}), \
         index: index, log:")]),
    ("lost-page-s-first-pages-handed-out", "LostPageIsHeld", THIRD, &[STOPPED, LOST, OPENED, FILL],
     &[("val held = found", "val held = index")]),
    ("lost-page-takes-another-page-s-owners", EXACT, &[], &[ONE_OF_TWO_LOST],
     &[("val lost = found.filter(o => unread.contains(object(o).place.tail))",
        "val lost = found.filter(_ => unread != Set())")]),
    ("lost-page-s-owners-stay-listed", EXACT, &[], &[STOPPED, LOST],
     &[("val index = found.exclude(lost).exclude(omitted)", "val index = found.exclude(omitted)")]),
    ("removal-takes-the-page-s-other-owners", OTHERS, &[], &[FIRST_LEFT],
     &[("val gone = Set(o)", "val gone = tailAt(object(o).place.tail).rows")]),
    ("page-waits-as-long-as-the-device-is-busy", "PageWaitsOneTurnAtMost", TURNS,
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, &["turnEnds(true)", "turnEnds(true)"]],
     &[(STAY, "val stay = ready.filter(t => busy)")]),
    ("units-back-under-an-open-hit", OTHERS, UNDER_A_HIT,
     &[&["ask(1)"], FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, FIRST_WRITTEN], &[UNREAD]),
];

fn stepped(
    name: String,
    invariant: &str,
    settings: Settings,
    parts: Parts,
) -> Result<CaseFields, Refusal> {
    let recipe: Vec<String> = parts.concat().into_iter().map(String::from).collect();
    let bound = recipe.len().to_string();
    let mut settings = settings.to_vec();
    settings.push(("BOUND", &bound));
    let case = Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        expected: Expected::Violation,
        trace: Some(Integer::from(recipe.len() + 1)),
        recipe,
        ..forms::declaration(FAMILY_NAME, name)
    })?;
    Ok(forms::settled(case, &settings)?.fields().clone())
}

fn owned(mutations: &[forms::Mutation]) -> Vec<(String, String)> {
    let pair = |&(old, new): &forms::Mutation| (old.to_owned(), new.to_owned());
    mutations.iter().map(pair).collect()
}

fn progress(name: &str) -> CaseFields {
    CaseFields {
        temporal: Some("progress".into()),
        ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
    }
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?];
    for (name, invariant, settings, mutations) in SEARCHES {
        let search = Case::try_from(CaseFields {
            invariant: Some(invariant.into()),
            mutations: owned(mutations),
            ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
        })?;
        cases.push(forms::settled(search, settings)?);
    }
    cases.push(forms::settled(
        Case::try_from(progress("progress"))?,
        TURNS,
    )?);
    for (name, settings, parts, outcome) in RUNS {
        let name = format!("{FAMILY_NAME}-reach-{name}");
        let run = stepped(name, "unreached", settings, parts)?;
        let turn = run.recipe.len();
        cases.push(Case::try_from(CaseFields {
            extra: format!("  val unreached = not(turn == {turn} and {outcome})\n"),
            ..run
        })?);
    }
    for (name, invariant, settings, parts, mutations) in CONTROLS {
        let name = format!("{FAMILY_NAME}-control-{name}");
        cases.push(Case::try_from(CaseFields {
            mutations: owned(mutations),
            ..stepped(name, invariant, settings, parts)?
        })?);
    }
    let starved = Case::try_from(CaseFields {
        expected: Expected::Violation,
        mutations: owned(&[(
            STAY,
            "val stay = ready.filter(t => ownersOf(st, t).size() < 2)",
        )]),
        ..progress("control-page-waits-for-a-second-fill")
    })?;
    cases.push(forms::settled(starved, TURNS)?);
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
    argv: |case, quint, directory, port, _| match case.fields().temporal.as_deref() {
        Some(property) => {
            let main = format!("{FAMILY_NAME}Case");
            Ok(forms::temporal_argv(
                quint, directory, port, &main, property, None,
            ))
        }
        None => forms::instance_argv(case, quint, directory, port, FAMILY_NAME),
    },
    binds_traces: Traces::None,
};
