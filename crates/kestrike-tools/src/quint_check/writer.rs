//! `quint/writer.qnt` models one owner whose fill threads hand every command to one writer thread.
//!
//! Search cases set `BOUND` to 0 to explore every reachable state.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "writer_tests.rs"]
mod tests;

type Settings = &'static [(&'static str, &'static str)];
type Parts = &'static [&'static [&'static str]];
type Run = (&'static str, Settings, Parts, &'static str);
type Control = (
    &'static str,
    &'static str,
    Parts,
    &'static [forms::Mutation],
);

const FAMILY_NAME: &str = "writer";
const CONSTANTS: Settings = &[
    ("BOUND", "0"),
    ("THREADS", "Set(1, 2)"),
    ("ORDERS", "Set(1)"),
];
const TWO_ORDERS: Settings = &[("ORDERS", "Set(1, 2)")];
const ONE_THREAD: Settings = &[("THREADS", "Set(1)")];

#[rustfmt::skip]
const SEARCHES: [(&str, Settings); 2] = [
    ("safety", &[]),
    ("two-orders-safety", &[ONE_THREAD[0], TWO_ORDERS[0]]),
];

const OPENS: &[&str] = &["report", "renew"];
const BEGINS: &[&str] = &["enter(1)", "begin(1)"];
const OTHER_BEGINS: &[&str] = &["enter(2)", "begin(2)"];
const PICKS: &[&str] = &["pick(1, 1)"];
const SENDS: &[&str] = &["pick(1, 1)", "submit"];
const SUBMITS: &[&str] = &["submit"];
const LANDS: &[&str] = &["land(1, 1, true)"];
const TAKES: &[&str] = &["take(1)"];
const CHECKS: &[&str] = &["check(1, true)"];
const LOOKS: &[&str] = &["look(1)"];
const GIVES_UP: &[&str] = &["giveUp(1)"];
const RESTS: &[&str] = &["publish(1, true)"];
const PUBLISHES: &[&str] = &["publish(1, false)"];
const HANDS_BLOCK: &[&str] = &["handBlock(1)"];
const SENDS_BLOCK: &[&str] = &["pickBlock(1)", "submit"];
const BLOCK_PASSES: &[&str] = &["landBlock(1, true)"];
const TAKES_BLOCK: &[&str] = &["takeBlock(1)"];
const ANSWERS: &[&str] = &["answer(1)"];
const CLOSES: &[&str] = &["close"];
const WITHDRAWS: &[&str] = &["withdraw"];
const STILL: &[&str] = &["still(1)"];
const OTHER_STILL: &[&str] = &["still(2)"];
const FINISHES: &[&str] = &["finish"];
const MARKED: &[&str] = &["mark"];
const SUCCEEDED: &[&str] = &["preempt", "succeed"];
const UPLOADS: &[&str] = &[
    "enter(1)",
    "begin(1)",
    "check(1, true)",
    "pick(1, 1)",
    "submit",
    "land(1, 1, true)",
    "take(1)",
];
const OTHER_PUBLISHES: &[&str] = &[
    "enter(2)",
    "begin(2)",
    "check(2, true)",
    "pick(2, 1)",
    "submit",
    "land(2, 1, true)",
    "take(2)",
    "look(2)",
    "publish(2, true)",
];
const OTHER_BLOCK_PASSES: &[&str] = &["pickBlock(2)", "submit", "landBlock(2, true)"];

#[rustfmt::skip]
const RUNS: [Run; 14] = [
    ("answer-rests-on-its-block", &[],
     &[OPENS, UPLOADS, LOOKS, RESTS, HANDS_BLOCK, SENDS_BLOCK, BLOCK_PASSES, TAKES_BLOCK, ANSWERS],
     "canHit(1) and st.uploads.get(1) == IDLE and st.owes.get(1) == 0"),
    ("earlier-end-meets-the-set-s-next-upload", &[],
     &[OPENS, BEGINS, SENDS, GIVES_UP, LANDS, BEGINS],
     "st.uploads.get(1).ph == \"taking\" and st.ends.get(1) == Set({ order: 1, own: false, passed: true }) and st.owes.get(1) == 2"),
    ("later-block-waits-for-the-earlier-one", &[],
     &[OPENS, UPLOADS, LOOKS, RESTS, OTHER_PUBLISHES, &["handBlock(2)"], HANDS_BLOCK, SENDS_BLOCK, BLOCK_PASSES,
       OTHER_BLOCK_PASSES],
     "THREADS.forall(t => st.blocks.get(t) == { at: \"passed\", n: 0 })"),
    ("failed-block-is-written-again-under-its-number", &[],
     &[OPENS, UPLOADS, LOOKS, PUBLISHES, HANDS_BLOCK, SENDS_BLOCK, &["landBlock(1, false)"]],
     "canHit(1) and st.blocks.get(1) == { at: \"ring\", n: 1 }"),
    ("order-goes-out-behind-the-withdrawal-and-the-drain-waits", &[],
     &[OPENS, BEGINS, PICKS, WITHDRAWS, OTHER_STILL, SUBMITS, GIVES_UP, LANDS, TAKES, STILL, FINISHES],
     "st.ph == \"ended\""),
    ("publication-behind-the-withdrawal-and-the-drain-waits", &[],
     &[OPENS, UPLOADS, LOOKS, WITHDRAWS, OTHER_STILL, RESTS, HANDS_BLOCK, &["pickBlock(1)"], TAKES_BLOCK, STILL, FINISHES],
     "st.ph == \"ended\" and st.entries.get(1) == \"held\""),
    ("volume-handed-over-behind-the-drain", &[],
     &[OPENS, UPLOADS, LOOKS, CLOSES, OTHER_STILL, PUBLISHES, HANDS_BLOCK, SENDS_BLOCK, BLOCK_PASSES, TAKES_BLOCK, STILL,
       FINISHES, &["handOver(false)"], SUCCEEDED, &["heirWrites(1)", "heirRemoves"]],
     "st.heir == \"serving\" and not(st.holds) and st.entries.get(1) == \"removed\""),
    ("flip-that-the-host-asked-for", &[],
     &[OPENS, CLOSES, STILL, OTHER_STILL, FINISHES, &["handOver(true)"], SUCCEEDED],
     "st.heir == \"serving\" and st.holds"),
    ("next-tenure-serves-behind-the-drain", &[],
     &[OPENS, WITHDRAWS, STILL, OTHER_STILL, FINISHES, &["reopen"], OPENS, UPLOADS, LOOKS, PUBLISHES], "canHit(1)"),
    ("detached-host-s-orders-reach-no-device", &[],
     &[OPENS, BEGINS, PICKS, OTHER_BEGINS, MARKED, SUBMITS, &["pick(2, 1)"], SUCCEEDED],
     "THREADS.forall(t => st.ends.get(t) == Set({ order: 1, own: true, passed: false }))"),
    ("order-goes-out-behind-a-thread-s-end", &[],
     &[OPENS, BEGINS, PICKS, &["fault(\"thread\")"], SUBMITS],
     "st.failed == \"thread\" and st.writes.get((1, 1)).at == \"device\""),
    ("INVALIDATE-on-the-way-ends-the-upload", &[],
     &[OPENS, UPLOADS, LOOKS, &["invalidate"], GIVES_UP], "st.uploads.get(1) == IDLE and st.entries.get(1) == \"none\""),
    ("window-ends-and-a-Report-opens-it", &[],
     &[OPENS, UPLOADS, LOOKS, PUBLISHES, &["lapse"], OPENS], "canHit(1)"),
    ("publication-behind-both-orders", TWO_ORDERS,
     &[OPENS, BEGINS, &["hand(1)"], CHECKS, SENDS, &["pick(1, 2)", "submit", "land(1, 2, true)"], LANDS, TAKES, TAKES,
       LOOKS, PUBLISHES],
     "canHit(1)"),
];

const DRAINED: &str = "drainedHoldsNothing";
const WHOLE: &str = "publishedIsWhole";
const ORDERED: &str = "journalInItsOrder";
const SHARED: &str = "fateIsShared";
const BYTES: &str = "hitReadsItsOwnWrite";
const QUIET: &str = "val quiet = st.uploads.get(t) == IDLE and st.blocks.get(t).at != \"appended\" and st.owes.get(t) == 0";
const NO_UPLOAD: &str = "val quiet = st.blocks.get(t).at != \"appended\" and st.owes.get(t) == 0";
const ENTERED_IS_QUIET: &str =
    "val quiet = Set(\"none\", \"entered\").contains(st.uploads.get(t).ph) and st.owes.get(t) == 0";
const AT_THE_DEVICE: &str =
    "val quiet = st.writes.get((t, 1)).at != \"device\" and st.blocks.get(t).at != \"device\"";
const FINDS_OPEN: &str = "st.ph == \"serving\", admits(st), st.uploads";
const PICKED: &str = "val goes = admits(st)\n    all { well(st), handEmpty(st), st.writes";
const WORD: &str = "val word = admits(st)";
const PUBLISHED: &str = "u.ph == \"cleared\", u.body != \"removed\",";

#[rustfmt::skip]
const CONTROLS: [Control; 22] = [
    ("word-read-at-the-hand-over", "sentUnderItsWord", &[OPENS, BEGINS, WITHDRAWS, PICKS],
     &[(PICKED, "val goes = true\n    all { well(st), handEmpty(st), st.writes")]),
    ("drain-counts-the-device-alone", DRAINED, &[OPENS, BEGINS, CLOSES, STILL, OTHER_STILL, FINISHES],
     &[(QUIET, AT_THE_DEVICE)]),
    ("drain-forgets-one-ring", DRAINED, &[OPENS, OTHER_BEGINS, CLOSES, STILL, FINISHES],
     &[("THREADS.subseteq(st.still)", "Set(1).subseteq(st.still)")]),
    ("drain-forgets-the-Report", DRAINED, &[&["report"], CLOSES, STILL, OTHER_STILL, FINISHES],
     &[("THREADS.subseteq(st.still), st.report == \"none\",", "THREADS.subseteq(st.still),")]),
    ("intake-open-behind-the-count", DRAINED, &[OPENS, CLOSES, STILL, OTHER_STILL, BEGINS, FINISHES],
     &[(FINDS_OPEN, "admits(st), st.uploads"), ("not(st.still.contains(t)), moved({ ...st, uploads", "moved({ ...st, uploads")]),
    ("drain-counts-no-upload", DRAINED, &[OPENS, UPLOADS, LOOKS, CLOSES, STILL, OTHER_STILL, FINISHES],
     &[(QUIET, NO_UPLOAD)]),
    ("count-raised-behind-the-look-at-the-intake", BYTES,
     &[OPENS, &["enter(1)"], CLOSES, STILL, &["begin(1)"], OTHER_STILL, SENDS, FINISHES, &["handOver(false)"], SUCCEEDED,
       &["heirWrites(1)"], LANDS],
     &[(QUIET, ENTERED_IS_QUIET), (FINDS_OPEN, "admits(st), st.uploads")]),
    ("count-falls-at-the-submit", "countIsTrue", &[OPENS, BEGINS, SENDS],
     &[("writes: st.writes.setBy(w, x => { ...x, at: \"device\" }) }",
        "writes: st.writes.setBy(w, x => { ...x, at: \"device\" }), owes: st.owes.setBy(w._1, n => n - 1) }")]),
    ("end-without-its-generation", "endsGoHome", &[OPENS, BEGINS, SENDS, GIVES_UP, LANDS, BEGINS, TAKES], ANY_END),
    ("upload-published-by-an-earlier-one-s-end", BYTES,
     &[OPENS, BEGINS, SENDS, GIVES_UP, LANDS, BEGINS, TAKES, CHECKS, LOOKS, PUBLISHES], ANY_END),
    ("next-upload-beside-an-order-at-the-device", WHOLE,
     &[OPENS, BEGINS, SENDS, GIVES_UP, UPLOADS, LOOKS, PUBLISHES, &["land(1, 0, true)"]], EARLIER_ORDER),
    ("ends-counted-by-their-number", WHOLE,
     &[OPENS, BEGINS, CHECKS, SENDS, &["land(1, 1, false)"], TAKES, LOOKS, PUBLISHES],
     &[("val told = if (e.passed)", "val told = if (true)")]),
    ("publication-by-a-word-ahead-of-the-last-end", WHOLE, &[OPENS, BEGINS, CHECKS, LOOKS],
     &[("val whole = u.passed == ORDERS", "val whole = true"),
       (PUBLISHED, "u.ph == \"cleared\", u.passed == ORDERS, u.body == \"good\",")]),
    ("publication-ahead-of-the-body-s-check", WHOLE, &[OPENS, BEGINS, SENDS, LANDS, TAKES, LOOKS],
     &[("whole, u.body == \"good\", word", "whole, u.body != \"void\", word")]),
    ("publication-behind-an-INVALIDATE", "removedStaysRemoved", &[OPENS, UPLOADS, LOOKS, &["invalidate"], PUBLISHES],
     &[(PUBLISHED, "u.ph == \"cleared\",")]),
    ("blocks-leave-as-they-come", ORDERED,
     &[OPENS, UPLOADS, LOOKS, RESTS, OTHER_PUBLISHES, &["handBlock(2)"], OTHER_BLOCK_PASSES],
     &[("if (goes) inTurn else", "if (goes) true else")]),
    ("answer-ahead-of-its-block", ORDERED, &[OPENS, UPLOADS, LOOKS, RESTS, ANSWERS],
     &[("all { u.ph == \"due\", admits(st),", "all { Set(\"due\", \"waits\").contains(u.ph), admits(st),")]),
    ("thread-publishes-behind-a-failure", SHARED, &[OPENS, UPLOADS, &["fault(\"pair\")"], LOOKS],
     &[(WORD, "val word = admits({ ...st, failed: \"no\" })")]),
    ("writer-goes-on-by-the-other-pair", SHARED, &[OPENS, BEGINS, &["fault(\"pair\")"], PICKS],
     &[(PICKED, "val goes = admits({ ...st, failed: \"no\" })\n    all { handEmpty(st), st.writes")]),
    ("thread-serves-behind-a-failure", SHARED, &[OPENS, UPLOADS, LOOKS, PUBLISHES, &["fault(\"thread\")"]],
     &[("def canHit(t: int): bool = admits(st)", "def canHit(t: int): bool = admits({ ...st, failed: \"no\" })")]),
    ("window-counts-from-the-answer-s-arrival", "oneHostServes", &[&["report"], MARKED, SUCCEEDED, &["renew"]], LATE_REPORT),
    ("INVALIDATE-passed-over-in-such-a-window", "removedStaysRemoved",
     &[OPENS, UPLOADS, LOOKS, PUBLISHES, &["report"], MARKED, SUCCEEDED, &["heirRemoves", "renew"]], LATE_REPORT),
];

/// Order 0 of a thread is the one that an earlier upload left at the device, on the place of order 1.
const EARLIER_ORDER: &[forms::Mutation] = &[
    (
        "writes: WRITES.mapBy(_ => CLEAR), ends",
        "writes: tuples(THREADS, Set(0, 1)).mapBy(_ => CLEAR), ends",
    ),
    (
        "orders(st, t) == Set(),\n    not(st.still.contains(t)), moved({ ...st, uploads",
        "Set(\"none\", \"device\").contains(st.writes.get((t, 1)).at),\n    not(st.still.contains(t)), moved({ ...st, writes: st.writes.set((t, 0), st.writes.get((t, 1))).set((t, 1), CLEAR), uploads",
    ),
    (
        "media: st.media.set((t, i), if",
        "media: st.media.set((t, 1), if",
    ),
];
const ANY_END: &[forms::Mutation] = &[("val mine = e.own", "val mine = true")];
const LATE_REPORT: &[forms::Mutation] = &[(
    "report: if (st.report == \"none\") \"none\" else \"refused\",",
    "report: st.report,",
)];

fn withdrawal_ends(name: &str) -> Result<CaseFields, Refusal> {
    let case = Case::try_from(CaseFields {
        temporal: Some("withdrawalEnds".into()),
        ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
    })?;
    Ok(forms::settled(case, ONE_THREAD)?.fields().clone())
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?];
    for (name, settings) in SEARCHES {
        let search = Case::try_from(CaseFields {
            invariant: Some("safety".into()),
            ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
        })?;
        cases.push(forms::settled(search, settings)?);
    }
    cases.push(Case::try_from(withdrawal_ends("withdrawal-ends")?)?);
    for (name, settings, parts, outcome) in RUNS {
        let name = format!("{FAMILY_NAME}-reach-{name}");
        let run = forms::stepped(FAMILY_NAME, name, "unreached", settings, parts)?;
        let turn = run.recipe.len();
        cases.push(Case::try_from(CaseFields {
            extra: format!("  val unreached = not(turn == {turn} and {outcome})\n"),
            ..run
        })?);
    }
    for (name, invariant, parts, mutations) in CONTROLS {
        let name = format!("{FAMILY_NAME}-control-{name}");
        cases.push(Case::try_from(CaseFields {
            mutations: forms::owned(mutations),
            ..forms::stepped(FAMILY_NAME, name, invariant, &[], parts)?
        })?);
    }
    cases.push(Case::try_from(CaseFields {
        expected: Expected::Violation,
        mutations: forms::owned(&[("if (goes) inTurn else not(live(st))", "goes, inTurn")]),
        ..withdrawal_ends("control-block-of-a-withdrawn-tenure-stays-in-its-ring")?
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
