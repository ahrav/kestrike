//! `quint/rewrite.qnt` models in-place rewrites of published objects.
//!
//! WHOLE-SEARCH: search cases set `BOUND` to 0 to explore every reachable state.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "rewrite_tests.rs"]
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

const FAMILY_NAME: &str = "rewrite";
const CONSTANTS: Settings = &[
    ("BOUND", "0"),
    ("TENURES", "2"),
    ("FILLS", "0"),
    ("READ", "Set(1)"),
    ("HITS", "2"),
    ("LIMIT", "1"),
    ("CLOSES", "\"decision\""),
    ("DRIVE", "\"whole\""),
    ("DISABLE", "true"),
];
const BOTH: (&str, &str) = ("READ", "Set(1, 2)");
const BOTH_KEYS: Settings = &[BOTH];
const FILLED: Settings = &[("FILLS", "1")];
const THIRD: Settings = &[("TENURES", "3"), ("HITS", "1")];
const TORN: Settings = &[("DRIVE", "\"torn\"")];
const WIDE: Settings = &[("DRIVE", "\"wide\"")];
const FROM_THE_SUBMIT_ON: Settings = &[("CLOSES", "\"submit\"")];

#[rustfmt::skip]
const SEARCHES: [(&str, &str, Settings); 9] = [
    ("safety", "safety", &[]),
    ("third-tenure-safety", "safety", THIRD),
    ("fill-safety", "safety", &[("TENURES", "1"), ("FILLS", "1"), ("HITS", "1")]),
    ("both-keys-safety", "safety", &[BOTH, ("TENURES", "1"), ("HITS", "1")]),
    ("two-rewrites-safety", "safety", &[BOTH, ("TENURES", "1"), ("HITS", "1"), ("LIMIT", "2")]),
    ("torn-any-drive", "anyDrive", TORN),
    ("wide-any-drive", "anyDrive", WIDE),
    ("broad-third-tenure-safety", "safety", &[("TENURES", "3"), ("FILLS", "1"), ("HITS", "1")]),
    ("broad-both-keys-safety", "safety", &[BOTH, ("HITS", "1")]),
];

const ASKED: &[&str] = &["ask(1, 1)"];
const ASKED_TOO: &[&str] = &["ask(2, 1)"];
const HALF: &[&str] = &["read(1, false, false, false)"];
const DECIDED: &[&str] = &["read(1, true, true, true)"];
const OPEN: &[&str] = &["submit(1)"];
const GIVEN_UP: &[&str] = &["giveUp(1)"];
const SENT: &[&str] = &["ask(1, 1)", HALF[0], DECIDED[0], OPEN[0]];
const FIRST_HALF: &[&str] = &["land(1, 0)"];
const WELL: &[&str] = &["land(1, 0)", "land(1, 1)", "endWell(1)"];
const ERROR: &[&str] = &["endBadly(1, \"error\")"];
const SHORT: &[&str] = &["endBadly(1, \"short\")"];
const LATE: &[&str] = &["deadline(1)"];
const GONE: &[&str] = &["maintain(FIRST)"];
const BACK: &[&str] = &["flush", "giveBack(FIRST)"];
const SECOND_LEFT: &[&str] = &["evict(SECOND)", "flush", "giveBack(SECOND)"];
const FILLED_BEHIND: &[&str] = &["fill(2, 1, true)", "publish"];
const FILLED_BESIDE: &[&str] = &["fill(1, 2, true)", "publish"];
const RESET: &[&str] = &["stop(\"reset\", 0)"];
const KILL: &[&str] = &["stop(\"kill\", 0)"];
const WARM: &[&str] = &["open(\"warm\", Set())"];
const COLD: &[&str] = &["open(\"cold\", Set())"];
const OTHER_BYTES: &[&str] = &["alter(1, 1, JUNK)", "land(1, 1)"];
const GET: &[&str] = &["ask(1, 1)", HALF[0], "read(1, true, false, false)"];

const MISSED: &str = "st.index == Set(SECOND) and st.failed == Set(1)";
const REPLACED: &str =
    "st.index == Set(object(2, 3, 1)) and ListedObjectLiesWhole and st.doubted == Set()";
const STANDS: &str =
    "st.index == Set(FIRST, SECOND) and ListedObjectLiesWhole and st.doubted == Set()";

#[rustfmt::skip]
const RUNS: [(&str, Settings, Parts, &str); 21] = [
    ("ends-well", &[], &[SENT, WELL],
     "st.index == Set(FIRST, SECOND) and st.ended == Set() and rewrite(1) == NO_REWRITE"),
    ("open-read-ends-first", &[],
     &[ASKED, ASKED_TOO, HALF, DECIDED, ASKED, &["read(2, true, false, false)"], OPEN],
     "rewrite(1).stage == \"open\" and hit(1).stage == \"waiting\" and hit(1).waited == 1"),
    ("given-up-beside-an-open-read-then-the-held-hit-reads", &[],
     &[ASKED, ASKED_TOO, HALF, DECIDED, ASKED, GIVEN_UP, &["release(1)"]],
     "hit(1).stage == \"reading\" and hit(2).stage == \"reading\" and rewrite(1) == NO_REWRITE and st.flying == Set()"),
    ("decided-again-behind-a-give-up", &[],
     &[ASKED, ASKED_TOO, HALF, DECIDED, ASKED, GIVEN_UP, &["release(1)"], HALF, DECIDED],
     "rewrite(1).stage == \"decided\" and rewrite(1).slot"),
    ("held-hit-goes-on", &[], &[SENT, ASKED, WELL, &["release(1)"]], "hit(1).stage == \"reading\""),
    ("reset-between-two-blocks-then-warm", &[], &[SENT, FIRST_HALF, RESET, WARM], STANDS),
    ("reset-between-two-blocks-then-cold", FILLED, &[SENT, FIRST_HALF, RESET, COLD, FILLED_BEHIND], REPLACED),
    ("object-of-an-earlier-tenure", THIRD, &[RESET, WARM, SENT, FIRST_HALF, RESET, WARM],
     "st.tenure == 3 and st.index == Set(FIRST, SECOND) and ListedObjectLiesWhole and st.doubted == Set()"),
    ("kill-puts-other-bytes-on-the-second-block", &[], &[SENT, FIRST_HALF, KILL, OTHER_BYTES, WARM, GET, GONE], MISSED),
    ("kill-puts-another-record-on-the-place", &[],
     &[SENT, KILL, &["alter(1, 0, 2)", "alter(1, 1, 2)", "land(1, 0)", "land(1, 1)"], WARM, ASKED, HALF, GONE], MISSED),
    ("error-lands-late-and-its-removal-is-lost", &[], &[SENT, ERROR, GONE, OTHER_BYTES, RESET, WARM, GET, GONE], MISSED),
    ("failed-record-is-read-ahead-of-its-removal", &[], &[SENT, ERROR, GET],
     "hit(1) == NO_HIT and st.index.contains(FIRST) and st.due == Set(FIRST) and st.failed == Set(1)"),
    ("held-hit-ends-behind-the-deadline", &[], &[SENT, ASKED, LATE, GONE, &["release(1)"]],
     "hit(1) == NO_HIT and rewrite(1).stage == \"overdue\""),
    ("short-end-then-the-place-used-behind-the-next-start", FILLED,
     &[SENT, FIRST_HALF, SHORT, GONE, &["flush"], RESET, WARM, FILLED_BEHIND],
     "st.index == Set(object(2, 3, 1)) and ListedObjectLiesWhole"),
    ("INVALIDATE-meanwhile-then-the-place-used-again", FILLED,
     &[SENT, &["invalidate(FIRST)", "flush"], WELL, &["giveBack(FIRST)"], FILLED_BEHIND], REPLACED),
    ("eviction-meanwhile-then-an-error", &[], &[SENT, &["evict(FIRST)", "flush"], ERROR],
     "st.leaving == Set(FIRST) and st.failed == Set(1)"),
    ("authority-lost-meanwhile", &[], &[SENT, &["lose(\"authority\")"], WELL, RESET, WARM], STANDS),
    ("success-behind-the-deadline-beside-a-successor", FILLED,
     &[SENT, LATE, GONE, &["flush"], SECOND_LEFT, FILLED_BESIDE, WELL],
     "st.index == Set(object(1, 3, 2)) and st.failed == Set(1) and st.leaving == Set(FIRST)"),
    ("torn-first-block-is-missed", TORN,
     &[SENT, RESET, &["open(\"warm\", st.flying.filter(a => a.block == 0))"], ASKED, HALF, GONE], MISSED),
    ("torn-second-block-is-missed", TORN,
     &[SENT, RESET, &["open(\"warm\", st.flying.filter(a => a.block == 1))"], GET, GONE], MISSED),
    ("unit-across-two-places-costs-the-neighbour", &[WIDE[0], BOTH],
     &[SENT, FIRST_HALF, RESET, &["open(\"warm\", st.flying)", "ask(1, 2)"], HALF, &["maintain(SECOND)"]],
     "st.index == Set(FIRST) and st.failed == Set(2)"),
];

const BYTES: &str = "RewriteChangesNoByte";
const NAMES: &str = "RewriteNamesNothingAnew";
const PLACE: &str = "OpenPlaceGoesToNobody";
const LEAVES: &str = "FailedRecordLeaves";
const DEADLINE: &str = "DeadlineIsNoEnd";
const WHOLE: &str = "ListedObjectLiesWhole";
const AGAIN: &str = "AuthorityIsReadAgain";
const ALONE: &str = "RewriteIsAlone";

const BAD: &str = "val bad = true";
const HELD: &str = "failed: s.failed.union(Set(e.place))";
const UNHELD: &str = "failed: s.failed";
const OVERDUE: &str = "quiet({...lost(over, e), out:";
const RULED: &str = "val ruled = st.lost == \"none\"";
const GOES_ON: &str = "val goesOn = st.lost == \"none\"";
const UNSENT: &str = "val unsent = rewrite(p).stage == \"decided\"";
const LISTED: &str = "val listed = st.index.contains(e)";

macro_rules! unread {
    ($rule:literal, $what:literal) => {
        concat!(
            "val ",
            $rule,
            " = Set(\"none\", \"",
            $what,
            "\").contains(st.lost)"
        )
    };
}

#[rustfmt::skip]
const CONTROLS: [Control; 39] = [
    ("source-read-in-part", BYTES, &[], &[ASKED, DECIDED, OPEN], &[("val whole = at == 1", "val whole = true")]),
    ("buffer-back-ahead-of-the-terminal", BYTES, &[], &[SENT, &["alter(1, 1, JUNK)"]],
     &[("val loose = false", "val loose = true")]),
    ("rewrite-takes-an-identity-of-its-own", NAMES, &[], &[SENT],
     &[("{...withRewrite(st, p, {...r, stage: \"open\"}), out:",
        "{...withRewrite(st, p, {...r, stage: \"open\"}), issued: st.issued + 1, out:")]),
    ("rewrite-journals-its-record-anew", NAMES, &[], &[SENT, WELL],
     &[("quiet(closedOut(withRewrite(st, p, NO_REWRITE), e,",
        "quiet(closedOut(withRewrite({...st, queue: st.queue.append({gone: Set(), new: Set(e)})}, p, NO_REWRITE), e,")]),
    ("place-freed-at-an-INVALIDATE", PLACE, &[], &[SENT, &["invalidate(FIRST)"], BACK],
     &[("val idle = not(atDrive(rewrite(e.place)))",
        "val idle = not(atDrive(rewrite(e.place))) or st.barred.contains(e.id)")]),
    ("place-freed-at-an-eviction", PLACE, &[], &[SENT, &["evict(FIRST)"], BACK],
     &[("st.index.contains(e), st' = left(st, e)}",
        "st.index.contains(e), st' = withRewrite(left(st, e), e.place, NO_REWRITE)}")]),
    ("place-freed-at-a-loss-of-the-authority", PLACE, &[],
     &[SENT, &["evict(FIRST)", "flush", "lose(\"authority\")", "giveBack(FIRST)"]],
     &[("st' = {...st, lost: what}", "st' = {...st, lost: what, rewrites: PLACES.mapBy(_ => NO_REWRITE)}")]),
    ("failed-record-stays-listed", LEAVES, &[], &[SENT, ERROR], &[(BAD, "val bad = false")]),
    ("failed-record-leaves-the-index-alone", LEAVES, &[], &[SENT, ERROR, GONE],
     &[("val gone = left(st, e)", "val gone = {...left(st, e), queue: st.queue}")]),
    ("short-end-taken-for-a-success", LEAVES, &[], &[SENT, FIRST_HALF, SHORT],
     &[(BAD, "val bad = end != \"short\"")]),
    ("failed-place-given-out-again", "FailedPlaceStaysHeld", &[], &[SENT, ERROR, GONE, BACK], &[(HELD, UNHELD)]),
    ("failed-rewrite-lands-over-a-successor", WHOLE, FILLED,
     &[SENT, ERROR, GONE, BACK, FILLED_BEHIND, &["land(1, 1)"]], &[(HELD, UNHELD)]),
    ("failed-record-decided-again", "FailedRecordIsNoSource", &[], &[SENT, ERROR, ASKED, HALF, DECIDED],
     &[("val unmarked = not(st.failed.contains(e.place))", "val unmarked = true")]),
    ("late-completion-removes-the-successor", "SuccessorIsUntouched", FILLED,
     &[SENT, SECOND_LEFT, FILLED_BESIDE, ERROR, GONE],
     &[("val exact = s.index.filter(x => x == e)", "val exact = s.index.filter(x => x.key == e.key)")]),
    ("deadline-taken-for-an-end", DEADLINE, &[], &[SENT, LATE, BACK],
     &[(OVERDUE, "quiet({...left(withRewrite(st, p, NO_REWRITE), e), out:")]),
    ("buffer-back-at-the-deadline", DEADLINE, &[], &[SENT, LATE],
     &[(OVERDUE, "quiet({...loosened(lost(over, e), e), out:")]),
    ("decided-ahead-of-the-slot", "NoHitWaitsForASlot", &[],
     &[ASKED, HALF, &["read(1, true, true, false)"], ASKED], &[("val decides = asks and room", "val decides = asks")]),
    ("give-up-keeps-its-slot", "SlotGoesBack", &[], &[ASKED, HALF, DECIDED, GIVEN_UP],
     &[("val kept = false", "val kept = true")]),
    ("given-up-behind-the-submit", ALONE, &[], &[SENT, GIVEN_UP, ASKED],
     &[(UNSENT, "val unsent = Set(\"decided\", \"open\").contains(rewrite(p).stage)")]),
    ("decided-again-while-a-hit-waits", "HitWaitsForOneRewrite", &[],
     &[SENT, ASKED, WELL, ASKED_TOO, &["read(2, false, false, false)", "read(2, true, true, true)"]],
     &[("val unawaited = waitsFor(e.place) == Set()", "val unawaited = true")]),
    ("hits-wait-from-the-submit-on", "NoReadStartsBehindTheDecision", FROM_THE_SUBMIT_ON,
     &[ASKED, HALF, DECIDED, ASKED], &[]),
    ("submit-ahead-of-an-open-read-s-end", ALONE, &[], &[ASKED, ASKED_TOO, HALF, DECIDED, OPEN],
     &[("val alone = readsOf(p) == Set()", "val alone = true")]),
    ("hit-reads-beside-the-rewrite", ALONE, &[], &[SENT, ASKED],
     &[("Set(\"decided\", \"open\", \"overdue\") else", "Set(\"decided\") else")]),
    ("submit-asks-no-close", AGAIN, &[], &[ASKED, HALF, DECIDED, &["lose(\"close\")"], OPEN],
     &[(RULED, unread!("ruled", "close"))]),
    ("submit-asks-no-authority", AGAIN, &[], &[ASKED, HALF, DECIDED, &["lose(\"authority\")"], OPEN],
     &[(RULED, unread!("ruled", "authority"))]),
    ("submit-asks-no-grant", AGAIN, &[], &[ASKED, HALF, DECIDED, &["lose(\"grant\")"], OPEN],
     &[(RULED, unread!("ruled", "grant"))]),
    ("submit-asks-no-revocation", AGAIN, &[], &[ASKED, HALF, DECIDED, &["invalidate(FIRST)"], OPEN],
     &[(LISTED, "val listed = true")]),
    ("rewrite-lands-over-a-successor", WHOLE, FILLED,
     &[ASKED, HALF, DECIDED, &["evict(FIRST)"], BACK, FILLED_BEHIND, OPEN, &["land(1, 1)"]],
     &[(LISTED, "val listed = true")]),
    ("held-hit-asks-no-close", AGAIN, &[], &[SENT, ASKED, &["lose(\"close\")"], WELL, &["release(1)"]],
     &[(GOES_ON, unread!("goesOn", "close"))]),
    ("held-hit-asks-no-authority", AGAIN, &[], &[SENT, ASKED, &["lose(\"authority\")"], WELL, &["release(1)"]],
     &[(GOES_ON, unread!("goesOn", "authority"))]),
    ("held-hit-asks-no-grant", AGAIN, &[], &[SENT, ASKED, &["lose(\"grant\")"], WELL, &["release(1)"]],
     &[(GOES_ON, unread!("goesOn", "grant"))]),
    ("held-hit-asks-no-revocation", AGAIN, &[], &[SENT, ASKED, &["invalidate(FIRST)"], WELL, &["release(1)"]],
     &[("val still = st.index.contains(e)", "val still = true")]),
    ("rewrites-past-their-limit", "RewritesAreFew", BOTH_KEYS,
     &[ASKED, HALF, DECIDED, &["ask(1, 2)"], HALF, DECIDED],
     &[("val few = PLACES.filter(p => rewrite(p).stage != \"none\").size() < LIMIT", "val few = true")]),
    ("rewrite-ahead-of-a-waiting-fill", "RewriteYieldsToFills", FILLED,
     &[SECOND_LEFT, &["fill(2, 2, false)"], ASKED, HALF, DECIDED],
     &[("val yields = st.filling.stage != \"waits\"", "val yields = true")]),
    ("record-s-identity-unasked", "HitReturnsItsOwnBytes", &[],
     &[SENT, KILL, &["alter(1, 0, 2)", "land(1, 0)"], WARM, ASKED, HALF],
     &[("val named = byte == e.id", "val named = true")]),
    ("block-s-checksum-unasked", "RestartServesWholeOrMisses", &[], &[SENT, KILL, OTHER_BYTES, WARM],
     &[("val summed = byte == e.id", "val summed = true")]),
    ("writes-outlive-the-next-connect", WHOLE, &[("FILLS", "1"), ("DISABLE", "false")],
     &[SENT, RESET, COLD, FILLED_BEHIND, &["land(1, 1)"]], &[]),
    ("drive-tears-a-block", WHOLE, TORN,
     &[SENT, RESET, &["open(\"warm\", st.flying.filter(a => a.block == 1))"]], &[]),
    ("drive-updates-two-places-as-one", WHOLE, WIDE, &[SENT, RESET, &["open(\"warm\", st.flying)"]], &[]),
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

fn temporal(name: &str, property: &str) -> CaseFields {
    CaseFields {
        temporal: Some(property.into()),
        ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
    }
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?];
    for (name, invariant, settings) in SEARCHES {
        let search = Case::try_from(CaseFields {
            invariant: Some(invariant.into()),
            ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
        })?;
        cases.push(forms::settled(search, settings)?);
    }
    cases.push(Case::try_from(temporal("progress", "progress"))?);
    cases.push(Case::try_from(temporal("hold-ends", "holdEnds"))?);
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
        let changed = |&(old, new): &forms::Mutation| (old.to_owned(), new.to_owned());
        cases.push(Case::try_from(CaseFields {
            mutations: mutations.iter().map(changed).collect(),
            ..stepped(name, invariant, settings, parts)?
        })?);
    }
    let starved = Case::try_from(CaseFields {
        expected: Expected::Violation,
        ..temporal(
            "control-most-read-object-is-never-written-again",
            "progress",
        )
    })?;
    cases.push(forms::settled(starved, FROM_THE_SUBMIT_ON)?);
    let unending = "val unsent = rewrite(p).stage == \"decided\" and readsOf(p) == Set()";
    cases.push(Case::try_from(CaseFields {
        expected: Expected::Violation,
        mutations: vec![(UNSENT.into(), unending.into())],
        ..temporal("control-no-count-ends-the-hold", "holdEnds")
    })?);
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
