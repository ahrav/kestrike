//! Recipe-free cases search the reachable states of `quint/payload.qnt`. Each control's recipe ends in the violation of
//! one conjunct of the model's `safety`.
//!
//! Invariants:
//!
//! - WHOLE-SEARCH: a case with no recipe binds `BOUND` to 0. The model then counts no step, and the search ends once it
//!   has visited every reachable state.
//! - LAST-STEP: a control's recipe reaches its violation at its last action, and its case holds that trace's length.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "payload_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "payload";
/// With `BESIDE` set to `false`, the model sends the first page after all body checks finish.
const CONSTANTS: &[(&str, &str)] = &[("BOUND", "0"), ("TENURES", "3"), ("BESIDE", "false")];
const BESIDE: &[(&str, &str)] = &[("TENURES", "2"), ("BESIDE", "true")];
const TWO_TENURES: &[(&str, &str)] = &[("TENURES", "2")];

const WITNESSES: [&str; 12] = [
    "witnessPublished",
    "witnessRecovered",
    "witnessLandedUnchecked",
    "witnessAlteredGivenBack",
    "witnessRepeatAltered",
    "witnessPassOutlivesUpload",
    "witnessRekeyedBetweenTags",
    "witnessLostBetweenTags",
    "witnessCancelledBetweenTags",
    "witnessHeadedUncleared",
    "witnessOmittedInstalled",
    "witnessHeadedUnsettled",
];

const EVICTED: &[&str] = &[
    "evict(OLD)",
    "recordRemoval(OLD)",
    "flush(OLD)",
    "certify(OLD)",
    "reuse(OLD)",
];
const ONE: &[&str] = &["begin(1, 0)"];
const ONE_APART: &[&str] = &["begin(1, 1)"];
const TWO: &[&str] = &["begin(2, 0)"];
const LOST: &[&str] = &["crash", "cease(Set(), Set(), Set())"];
const FOUND: &[&str] = &["recover(Set(), Set())"];
/// Recovery treats the record of `OLD` as damaged and skips its installation.
const OMITTED: &[&str] = &["recover(Set(OLD), Set())"];

const HIT: &str = "HitReturnsItsOwnBytes";
const ACK: &str = "AckBehindBodyTag";
const ONCE: &str = "OneCommandAClaim";
const PLACE: &str = "PlaceWaitsForTerminals";
const MOVED: &str = "MovedSessionEndsUpload";
const CHECKED: &str = "FirstPageBehindBodyTag";
const ENTRY: &str = "EntryHoldsCheckedBytes";

type Parts = &'static [&'static [&'static str]];
type Settings = &'static [(&'static str, &'static str)];

macro_rules! claimed {
    ($frame:literal) => {
        &[concat!("receive(", $frame, ")"), "claim"]
    };
}
macro_rules! written {
    ($u:literal, $f:literal) => {
        &[
            concat!("submit(", $u, ", ", $f, ")"),
            concat!("settle(", $u, ", ", $f, ", true)"),
            concat!("land(", $u, ", ", $f, ", false)"),
            concat!("terminal(", $u, ", ", $f, ")"),
        ]
    };
}
macro_rules! landed {
    ($f:literal) => {
        &[
            concat!("submit(1, ", $f, ")"),
            concat!("land(1, ", $f, ", false)"),
        ]
    };
}
macro_rules! listed {
    ($u:literal) => {
        &[
            concat!("firstPage(", $u, ")"),
            concat!("land(", $u, ", FIRST, false)"),
            concat!("terminal(", $u, ", FIRST)"),
            concat!("publish(", $u, ")"),
        ]
    };
}
const FIRST_ENDED: &[&str] = &["land(1, FIRST, false)", "terminal(1, FIRST)"];

#[rustfmt::skip]
const FILLED: Parts = &[
    EVICTED, ONE, claimed!("sentFrame(1, 0)"), written!("1", "0"), &["acknowledge(1, 0)"],
    claimed!("sentFrame(1, 1)"), written!("1", "1"), &["acknowledge(1, 1)"], listed!("1"), &["recordInsert(1)"],
];
#[rustfmt::skip]
const REFUSED: Parts = &[
    EVICTED, ONE, claimed!("alteredBody(1, 0)"), landed!("0"), &["settle(1, 0, false)", "terminal(1, 0)", "giveBack(1)"],
];
#[rustfmt::skip]
const REFILLED: Parts = &[
    TWO, claimed!("sentFrame(2, 0)"), written!("2", "0"), claimed!("sentFrame(2, 1)"),
    written!("2", "1"), listed!("2"),
];
/// The first recovery skips `OLD`. A checked piece overwrites one of the places of `OLD` before the second recovery
/// installs `OLD`.
#[rustfmt::skip]
const CHECKED_OVER_OMITTED: Parts = &[
    LOST, OMITTED, ONE, claimed!("sentFrame(1, 0)"), &["settle(1, 0, true)"], landed!("0"), LOST, FOUND,
];

/// Each row holds a directed run's name, settings, recipe and the outcome at the recipe's last step.
#[rustfmt::skip]
const RUNS: [(&str, Settings, &[Parts], &str); 7] = [
    ("fill-ends-well", &[], &[FILLED], "st.index == Set(1) and st.named.get(1) == \"durable\" and hit(1)"),
    ("fill-recovered", &[], &[FILLED, &[LOST, FOUND]], "st.tenure == 2 and st.index == Set(1) and hit(1)"),
    ("altered-body-landed", &[], &[REFUSED],
        "st.holder == FREE and upload(1).stage == \"gone\" and st.pages.get(place(0, 0)).body == MADE"),
    ("places-of-a-refused-upload-filled", &[], &[REFUSED, REFILLED], "st.index == Set(2) and hit(2)"),
    ("altered-body-landed-at-a-crash", &[],
        &[&[EVICTED, ONE, claimed!("alteredBody(1, 0)"), landed!("0"), LOST, FOUND]],
        "st.tenure == 2 and st.index == Set() and st.pages.get(place(0, 0)).body == MADE"),
    ("omitted-entry-read", &[], &[CHECKED_OVER_OMITTED],
        "st.tenure == 3 and st.index == Set(OLD) and not(hit(OLD)) and not(ownBytes(OLD))"),
    ("beside-first-page-landed-at-a-crash", BESIDE,
        &[&[EVICTED, ONE, claimed!("alteredBody(1, 0)"), landed!("0"), claimed!("alteredBody(1, 1)"), landed!("1"),
            &["land(1, FIRST, false)"], LOST, FOUND]],
        "st.index == Set() and st.pages.get(place(0, FIRST)).id == 1 and st.pages.get(place(0, 0)).body == MADE"),
];

const UNSUMMED: forms::Mutation = (
    "    body == MADE or Set(ANY, body).contains(pageOf(o, FIRST).sums.get(f))",
    "    true",
);
const UNIDENTIFIED: forms::Mutation = ("Set(ANY, o).contains(pageOf(o, FIRST).id)", "true");
/// `hit` accepts every page, and `recover` installs every entry that it finds.
const EXCLUSION_ALONE: &[forms::Mutation] = &[
    UNIDENTIFIED,
    UNSUMMED,
    (
        "nondet damaged = found.powerset().oneOf()",
        "nondet damaged = found.powerset().filter(d => d == Set()).oneOf()",
    ),
    (
        "nondet missed = buried.powerset().oneOf()",
        "nondet missed = buried.powerset().filter(m => m == Set()).oneOf()",
    ),
];
const CHECKSUM_ALONE: &[forms::Mutation] = &[
    QUEUED,
    AT_ONCE,
    (
        "  pure val ALTERED = MADE\n",
        "  pure val ALTERED = PLAIN\n",
    ),
];
const EXCLUDED: &str =
    "val excluded = st.removed.get(o) == \"durable\" or st.named.get(o) == \"none\"";
const QUEUED: forms::Mutation = (EXCLUDED, "val excluded = true");
const EARLY: &str = "val early = st.cleared and settled";
const UNCLEARED: forms::Mutation = (EARLY, "val early = settled");
const UNSETTLED: forms::Mutation = (
    "val settled = OBJECTS.forall(o => st.removed.get(o) == \"none\")",
    "val settled = true",
);
const AT_ONCE: forms::Mutation = (EARLY, "val early = true");
/// Each row holds a control's name, the property it breaks, its settings, its recipe and its text replacements.
type Control = (
    &'static str,
    &'static str,
    Settings,
    Parts,
    &'static [forms::Mutation],
);

#[rustfmt::skip]
const CONTROLS: [Control; 29] = [
    ("acknowledged-behind-the-header-alone", ACK, &[],
        &[EVICTED, ONE, claimed!("alteredBody(1, 0)"), &["acknowledge(1, 0)"]],
        &[("val checked = piece(u, f).passed", "val checked = piece(u, f).claimed")]),
    ("first-page-ahead-of-the-bodies-check", CHECKED, &[],
        &[EVICTED, ONE, claimed!("sentFrame(1, 0)"), &["submit(1, 0)"], claimed!("sentFrame(1, 1)"),
            &["submit(1, 1)", "firstPage(1)"]],
        &[("val checked = FRAGS.forall(f => piece(u, f).passed)", "val checked = true")]),
    ("checksum-taken-from-the-frame", CHECKED, &[],
        &[EVICTED, ONE, claimed!("wrongWord(1, 0)"), &["submit(1, 0)", "settle(1, 0, true)"],
            claimed!("sentFrame(1, 1)"), &["submit(1, 1)", "settle(1, 1, true)", "firstPage(1)"]],
        &[("passed: true, sum: g.body,", "passed: true, sum: g.word,")]),
    ("packet-back-at-the-body-s-check", HIT, &[],
        &[EVICTED, ONE, claimed!("sentFrame(1, 0)"), written!("1", "0"), claimed!("sentFrame(1, 1)"),
            written!("1", "1"), listed!("1")],
        &[("val over = not(pending(cs.get(f)))", "val over = true")]),
    ("packet-back-at-the-terminal-alone", ACK, &[],
        &[EVICTED, ONE, claimed!("alteredBody(1, 0)"), landed!("0"),
            &["terminal(1, 0)", "settle(1, 0, true)", "acknowledge(1, 0)"]],
        &[("(not(open) or (g.passed and g.due == 0))", "(not(open) or g.due == 0)")]),
    ("failed-check-leaves-the-upload-open", "FailedCheckEndsUpload", &[],
        &[EVICTED, ONE, claimed!("alteredBody(1, 0)"), &["submit(1, 0)", "settle(1, 0, false)"]],
        &[("        else ended(left, t)\n", "        else left\n")]),
    ("header-s-tag-unread", ONCE, &[],
        &[EVICTED, ONE, claimed!("alteredHeader(1, 0)"), &["submit(1, 1)"]],
        &[("val tagged = m.whole and upload(m.id).epoch == st.epoch", "val tagged = upload(m.id).epoch == st.epoch")]),
    ("repeat-admitted-on-a-claimed-place", ONCE, &[],
        &[EVICTED, ONE, claimed!("sentFrame(1, 0)"), &["submit(1, 0)"], claimed!("alteredBody(1, 0)"),
            &["submit(1, 0)"]],
        &[("val unclaimed = not(g.claimed)", "val unclaimed = true")]),
    ("place-claimed-behind-the-submit", ONCE, &[],
        &[EVICTED, ONE, claimed!("sentFrame(1, 0)"), claimed!("sentFrame(1, 0)"), &["submit(1, 0)", "submit(1, 0)"]],
        &[("{...g, claimed: true, due: g.due + 1,", "{...g, claimed: false, due: g.due + 1,")]),
    ("frame-of-another-upload-claimed", ACK, &[],
        &[EVICTED, ONE, &["end(1)", "giveBack(1)"], TWO, claimed!("sentFrame(1, 0)"),
            &["settle(2, 0, true)", "acknowledge(2, 0)"]],
        &[("val same = m.id == u", "val same = true")]),
    ("check-of-another-upload-taken", ACK, &[],
        &[EVICTED, ONE, claimed!("sentFrame(1, 0)"), &["end(1)", "giveBack(1)"], TWO, claimed!("alteredBody(2, 0)"),
            &["settle(1, 0, true)", "acknowledge(2, 0)"]],
        &[("val same = u == t", "val same = true")]),
    ("second-read-asks-no-session", MOVED, &[],
        &[EVICTED, ONE, claimed!("sentFrame(1, 0)"), &["submit(1, 0)", "rekey", "settle(1, 0, true)", "acknowledge(1, 0)"]],
        &[("val keyed = upload(t).epoch == st.epoch", "val keyed = true")]),
    ("second-read-asks-no-ownership", MOVED, &[],
        &[EVICTED, ONE, claimed!("sentFrame(1, 0)"), &["submit(1, 0)", "lose", "settle(1, 0, true)", "acknowledge(1, 0)"]],
        &[("val held = st.owned", "val held = true")]),
    ("second-read-asks-no-upload", MOVED, &[],
        &[EVICTED, ONE, claimed!("sentFrame(1, 0)"), &["submit(1, 0)", "end(1)", "settle(1, 0, true)", "acknowledge(1, 0)"]],
        &[("val open = isOpen(t)", "val open = true")]),
    ("places-back-at-a-deadline", PLACE, &[],
        &[EVICTED, ONE, claimed!("sentFrame(1, 0)"), &["submit(1, 0)", "end(1)", "giveBack(1)"]],
        &[("val quiet = PARTS.forall(p => not(pending(command(u, p))))", "val quiet = true")]),
    ("start-ahead-of-the-ended-owner-s-writes", PLACE, &[],
        &[EVICTED, ONE, claimed!("sentFrame(1, 0)"), &["submit(1, 0)", "crash"], FOUND],
        &[("tick, st.phase == \"ceased\", index.size()", "tick, Set(\"down\", \"ceased\").contains(st.phase), index.size()")]),
    ("eviction-queued-and-checksum-unasked", HIT, &[],
        &[&["evict(OLD)", "reuse(OLD)"], ONE, claimed!("sentFrame(1, 0)"), &["settle(1, 0, true)"], landed!("0"), LOST, FOUND],
        &[QUEUED, UNSUMMED]),
    ("eviction-in-the-drive-s-cache-and-checksum-unasked", HIT, &[],
        &[&["evict(OLD)", "recordRemoval(OLD)", "reuse(OLD)"], ONE, claimed!("sentFrame(1, 0)"), &["settle(1, 0, true)"],
            landed!("0"), LOST, FOUND],
        &[(EXCLUDED, "val excluded = Set(\"cached\", \"durable\").contains(st.removed.get(o)) or st.named.get(o) == \"none\""),
            UNSUMMED]),
    ("eviction-queued-under-a-body-made-to-match", HIT, &[],
        &[&["evict(OLD)", "reuse(OLD)"], ONE, claimed!("alteredBody(1, 0)"), landed!("0"), LOST, FOUND],
        &[QUEUED, UNSETTLED]),
    ("piece-ahead-over-an-uncertified-eviction", HIT, &[],
        &[&["evict(OLD)", "recordRemoval(OLD)", "flush(OLD)", "reuse(OLD)"], ONE, claimed!("alteredBody(1, 0)"), landed!("0"), LOST,
            &["recover(Set(), Set(OLD))"]],
        &[UNSETTLED]),
    ("piece-ahead-under-another-tenure-s-record", "UncheckedOverNoNamed", &[],
        &[LOST, OMITTED, ONE, claimed!("alteredBody(1, 0)"), &["submit(1, 0)"]],
        &[UNCLEARED]),
    ("omitted-entry-served-over-a-piece-ahead", HIT, &[],
        &[LOST, OMITTED, ONE, claimed!("alteredBody(1, 0)"), landed!("0"), LOST, FOUND],
        &[UNCLEARED]),
    ("reach-ended-by-the-first-Publish-alone", HIT, &[],
        &[LOST, OMITTED, &["capture(Set(OLD))"], ONE, claimed!("alteredBody(1, 0)"), landed!("0"), LOST, FOUND],
        &[("val cleared = st.cleared or kept == Set()", "val cleared = true")]),
    ("omitted-entry-read-with-checksum-unasked", HIT, &[], CHECKED_OVER_OMITTED, &[UNSUMMED]),
    ("start-finds-records-by-a-scan", HIT, &[],
        &[EVICTED, ONE_APART, claimed!("alteredBody(1, 0)"), landed!("0"), claimed!("alteredBody(1, 1)"), landed!("1"),
            LOST, &["recover(UPLOADS, Set())"]],
        &[("OBJECTS.filter(o => st.named.get(o) == \"durable\" and st.removed.get(o) != \"durable\")",
            "OBJECTS.filter(o => st.named.get(o) == \"durable\" or identified(o))")]),
    ("beside-published-by-the-terminals-alone", HIT, BESIDE,
        &[EVICTED, ONE, claimed!("alteredBody(1, 0)"), landed!("0"), &["terminal(1, 0)"], claimed!("sentFrame(1, 1)"),
            landed!("1"), &["terminal(1, 1)"], FIRST_ENDED, &["publish(1)"]],
        &[("val complete = FRAGS.forall(f => piece(u, f).passed)", "val complete = true")]),
    ("beside-header-s-word-uncompared", ENTRY, BESIDE,
        &[EVICTED, ONE, claimed!("wrongWord(1, 0)"), landed!("0"), &["terminal(1, 0)"], claimed!("sentFrame(1, 1)"),
            landed!("1"), &["terminal(1, 1)"], FIRST_ENDED, &["settle(1, 0, true)", "settle(1, 1, true)", "publish(1)"]],
        &[("val equal = command(t, FIRST).step == \"none\" or command(t, FIRST).page.sums.get(f) == g.body",
            "val equal = true")]),
    ("beside-Publish-names-a-written-record", HIT, BESIDE,
        &[EVICTED, ONE, claimed!("alteredBody(1, 0)"), landed!("0"), &["terminal(1, 0)"], claimed!("sentFrame(1, 1)"),
            landed!("1"), &["terminal(1, 1)"], FIRST_ENDED, &["capture(Set())"], LOST, FOUND],
        &[("if (st.index.contains(o)) \"durable\" else if (kept",
            "if (st.index.contains(o) or UPLOADS.contains(o) and PARTS.forall(p => command(o, p).step == \"done\")) \
             \"durable\" else if (kept")]),
    ("completed-write-lost-from-the-drive-s-cache", HIT, &[],
        &[EVICTED, ONE, claimed!("alteredBody(1, 0)"), landed!("0"),
            &["settle(1, 0, false)", "terminal(1, 0)", "giveBack(1)"], TWO, claimed!("sentFrame(2, 0)"),
            &["submit(2, 0)", "settle(2, 0, true)", "land(2, 0, true)", "terminal(2, 0)"], claimed!("sentFrame(2, 1)"), written!("2", "1"), listed!("2"),
            &["recordInsert(2)", "crash", "cease(Set(), Set(), Set(place(0, 0)))"], FOUND],
        &[]),
];

fn named(name: String) -> CaseFields {
    forms::declaration(FAMILY_NAME, name)
}

fn owned(mutations: &[forms::Mutation]) -> Vec<(String, String)> {
    let pair = |&(old, new): &forms::Mutation| (old.to_owned(), new.to_owned());
    mutations.iter().map(pair).collect()
}

fn searched(
    name: &str,
    invariant: &str,
    settings: Settings,
    mutations: &[forms::Mutation],
) -> Result<Case, Refusal> {
    let case = Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        mutations: owned(mutations),
        ..named(format!("{FAMILY_NAME}-{name}"))
    })?;
    forms::settled(case, settings)
}

fn control(&(name, invariant, settings, parts, mutations): &Control) -> Result<Case, Refusal> {
    let recipe: Vec<String> = parts.concat().into_iter().map(String::from).collect();
    let steps = recipe.len();
    let mut settings = settings.to_vec();
    let bound = steps.to_string();
    settings.push(("BOUND", &bound));
    let case = Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        expected: Expected::Violation,
        trace: Some(Integer::from(steps + 1)),
        mutations: owned(mutations),
        recipe,
        ..named(format!("{FAMILY_NAME}-control-{name}"))
    })?;
    forms::settled(case, &settings)
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![
        forms::typecheck(FAMILY_NAME)?,
        searched("safety", "safety", &[], &[])?,
        searched("beside-safety", "safety", BESIDE, &[])?,
        searched("exclusion-alone", HIT, TWO_TENURES, EXCLUSION_ALONE)?,
        searched("checksum-alone", HIT, TWO_TENURES, CHECKSUM_ALONE)?,
    ];
    for witness in WITNESSES {
        cases.push(forms::reach(FAMILY_NAME, witness)?);
    }
    for (name, settings, parts, outcome) in RUNS {
        let recipe = parts.concat().concat();
        let name = format!("{FAMILY_NAME}-run-{name}");
        for case in forms::directed(FAMILY_NAME, &name, &recipe, outcome)? {
            cases.push(forms::settled(case, settings)?);
        }
    }
    for row in &CONTROLS {
        cases.push(control(row)?);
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
