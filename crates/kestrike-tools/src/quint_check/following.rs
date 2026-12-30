//! `quint/following.qnt` models one volume that a leading shard and its followers share.
//!
//! Search cases set `BOUND` to 0 to explore every reachable state.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "following_tests.rs"]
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

const FAMILY_NAME: &str = "following";
const CONSTANTS: Settings = &[
    ("BOUND", "0"),
    ("SHARDS", "Set(1)"),
    ("ENDS", "Set()"),
    ("RELISTS", "false"),
];
const LATE_ATTACH: Settings = &[("RELISTS", "true")];
const LATE_ATTACH_ENDED: Settings = &[("ENDS", "Set(1)"), ("RELISTS", "true")];
const ONE_OWNER: Settings = &[
    ("SHARDS", "Set(0)"),
    ("ENDS", "Set(0)"),
    ("RELISTS", "true"),
];

#[rustfmt::skip]
const SEARCHES: [(&str, &str, Settings); 3] = [
    ("safety", "safety", &[]),
    ("leading-shard-safety", "safety", &[("SHARDS", "Set(0)")]),
    ("late-attach-ended-by-the-preempt", "hitReadsItsOwnWrite", LATE_ATTACH_ENDED),
];

const REPORTS: &[&str] = &["report(\"a\", 1)"];
const READS: &[&str] = &["read(\"a\", 1)"];
const FOLLOWS: &[&str] = &["follow(\"a\", 1, true)"];
const UNANSWERED: &[&str] = &["follow(\"a\", 1, false)"];
const LOADS: &[&str] = &["load(\"a\", 1)"];
const SERVES: &[&str] = &[
    "report(\"a\", 1)",
    "read(\"a\", 1)",
    "follow(\"a\", 1, true)",
    "load(\"a\", 1)",
];
const SENDS: &[&str] = &["publish(\"a\", 1)"];
const FILLS: &[&str] = &["publish(\"a\", 1)", "land(\"a\", 1)"];
const LANDS: &[&str] = &["land(\"a\", 1)"];
const CERTIFIES: &[&str] = &["certify(\"a\", 1)"];
const REMOVES: &[&str] = &["invalidate(\"a\", 1)"];
const STOPS: &[&str] = &["stop(\"a\", 1)"];
const STARTS_AGAIN: &[&str] = &["restart(\"a\")", "preempt(\"a\")"];
const MARKED: &[&str] = &["mark(\"a\")"];
const TAKEN_OVER: &[&str] = &["takeover(\"b\")", "preempt(\"b\")"];
const BACK_AGAIN: &[&str] = &["takeover(\"b\")", "relist(\"a\")"];
const PREEMPTS: &[&str] = &["preempt(\"b\")"];
const EXITS: &[&str] = &["leave(\"a\", \"transfer\")"];
const ASKS: &[&str] = &["leave(\"a\", \"flip\")"];
const HANDED_OVER: &[&str] = &["transfer", "restart(\"b\")", "preempt(\"b\")"];
const FLIPPED: &[&str] = &["flip", "restart(\"b\")", "preempt(\"b\")"];
const HEIR_READS: &[&str] = &["report(\"b\", 1)", "read(\"b\", 1)"];
const HEIR_FOLLOWS: &[&str] = &["follow(\"b\", 1, true)"];
const HEIR_LOADS: &[&str] = &["load(\"b\", 1)"];
const HEIR_SERVES: &[&str] = &[
    "report(\"b\", 1)",
    "read(\"b\", 1)",
    "follow(\"b\", 1, true)",
    "load(\"b\", 1)",
];
const HEIR_FILLS: &[&str] = &["publish(\"b\", 1)", "land(\"b\", 1)"];
const HEIR_REMOVES: &[&str] = &["invalidate(\"b\", 1)"];

#[rustfmt::skip]
const RUNS: [(&str, Parts, &str); 13] = [
    ("takeover-serves-what-the-displaced-thread-certified",
     &[SERVES, FILLS, CERTIFIES, MARKED, TAKEN_OVER, HEIR_SERVES],
     "canHit(\"b\", 1) and not(serves(\"a\", 1)) and st.records.get(1) == { g: 1, owner: \"b\", under: 2, e: 2, named: 1 }"),
    ("displaced-thread-removes-ahead-of-the-follow",
     &[SERVES, FILLS, CERTIFIES, MARKED, TAKEN_OVER, REMOVES, HEIR_SERVES],
     "serves(\"b\", 1) and not(canHit(\"b\", 1)) and st.pages.get(1).removed == 1 and st.records.get(1).named == 1"),
    ("certify-behind-the-read-refuses-the-follow",
     &[SERVES, FILLS, MARKED, TAKEN_OVER, HEIR_READS, CERTIFIES],
     "st.threads.get((\"b\", 1)).ph == \"reported\" and st.threads.get((\"b\", 1)).open and st.records.get(1).named == 1"),
    ("unanswered-follow-lands-and-the-thread-follows-again",
     &[REPORTS, READS, UNANSWERED, READS, &["landFollow(1, { owner: \"a\", g: 1, under: 1 })"], READS, FOLLOWS, LOADS],
     "serves(\"a\", 1) and st.records.get(1).e == 2 and st.records.get(1).under == 1"),
    ("older-process-s-follow-lands-ahead-of-the-new-one-s",
     &[REPORTS, READS, UNANSWERED, &["kill(\"a\")"], STARTS_AGAIN,
       &["landFollow(1, { owner: \"a\", g: 1, under: 1 })"], SERVES],
     "serves(\"a\", 1) and st.records.get(1).e == 2 and st.records.get(1).under == 2"),
    ("range-starts-again-behind-its-last-write",
     &[SERVES, SENDS, STOPS, LANDS, SERVES],
     "serves(\"a\", 1) and st.records.get(1).e == 2 and st.records.get(1).under == 1"),
    ("window-ends-and-a-Report-opens-it",
     &[SERVES, FILLS, &["lapse(\"a\", 1)"], REPORTS], "canHit(\"a\", 1)"),
    ("host-starts-again-warm",
     &[SERVES, FILLS, CERTIFIES, &["kill(\"a\")"], STARTS_AGAIN, SERVES],
     "canHit(\"a\", 1) and st.records.get(1) == { g: 1, owner: \"a\", under: 2, e: 2, named: 1 }"),
    ("transfer-keeps-the-follower-warm",
     &[SERVES, FILLS, CERTIFIES, STOPS, EXITS, HANDED_OVER, HEIR_SERVES],
     "canHit(\"b\", 1) and st.records.get(1) == { g: 1, owner: \"b\", under: 3, e: 2, named: 1 }"),
    ("owner-starts-again-behind-a-transfer-that-did-not-land",
     &[EXITS, STARTS_AGAIN], "leads(st, \"a\") and st.sent == \"\" and st.records.get(0).e == 2"),
    ("flip-behind-the-mark-starts-cold",
     &[SERVES, FILLS, CERTIFIES, MARKED, FLIPPED, HEIR_SERVES],
     "serves(\"b\", 1) and st.records.get(1) == { g: 2, owner: \"b\", under: 1, e: 1, named: 0 }"),
    ("flip-that-the-host-asked-for",
     &[SERVES, FILLS, STOPS, ASKS, FLIPPED, HEIR_SERVES, HEIR_FILLS],
     "canHit(\"b\", 1) and st.holder == Map(1 -> \"a\", 2 -> \"b\")"),
    ("displaced-host-takes-the-volume-back",
     &[MARKED, TAKEN_OVER, HEIR_SERVES, &["kill(\"a\")", "attach(\"a\")", "mark(\"b\")", "takeover(\"a\")", "preempt(\"a\")"], SERVES],
     "serves(\"a\", 1) and st.records.get(1) == { g: 1, owner: \"a\", under: 3, e: 2, named: 0 }"),
];

const PASSES: &str = "      holds(st, h),\n      moved({ ...st, threads: st.threads.set((h, k),";
const OPENS: &str = "ph: if (starts) \"reported\" else t.ph, open: true";
const READ: &str = "IDLE else { ...t, ph: \"read\" }";
const WITHDRAWN: &str = "st.records.get(0).g == 1, withdrawn(st, h),";
const DRAINED: &str = "(drained(st, h) and st.marked == Set())";
const REMOVED: &str = "removedStaysRemoved";
const BYTES: &str = "hitReadsItsOwnWrite";

#[rustfmt::skip]
const CONTROLS: [Control; 18] = [
    ("follower-serves-under-an-older-leader", REMOVED, &[],
     &[REPORTS, READS, LOADS, MARKED, TAKEN_OVER, HEIR_READS, HEIR_LOADS, &["publish(\"b\", 1)"], REMOVES,
       &["land(\"b\", 1)"]],
     &[(READ, "IDLE else { ...t, ph: \"followed\", e: r.e, entry: r.named }")]),
    ("window-opens-with-no-Report", REMOVED, &[],
     &[SERVES, FILLS, MARKED, TAKEN_OVER, REPORTS, HEIR_SERVES, HEIR_REMOVES],
     &[(PASSES, "      starts implies holds(st, h),\n      moved({ ...st, threads: st.threads.set((h, k),")]),
    ("follow-over-a-newer-leader", "followsNeverFall", &[],
     &[REPORTS, MARKED, TAKEN_OVER, HEIR_READS, HEIR_FOLLOWS, READS, FOLLOWS],
     &[("if (above(r, st.processes.get(h))) IDLE", "if (false) IDLE")]),
    ("under-alone-lets-a-former-generation-follow", "followsNeverFall", &[],
     &[REPORTS, MARKED, FLIPPED, HEIR_READS, HEIR_FOLLOWS, READS, FOLLOWS], &[(ABOVE, UNDER_ALONE)]),
    ("under-alone-shuts-a-new-generation-out", "leaderMayFollow", &[],
     &[&["kill(\"a\")"], STARTS_AGAIN, REPORTS, READS, FOLLOWS, MARKED, &["flip", "restart(\"b\")"]],
     &[(ABOVE, UNDER_ALONE)]),
    ("two-leaders-of-one-tenure", "equalPairIsOwn", &[],
     &[REPORTS, READS, FOLLOWS, MARKED, &["takeover(\"b\")"]], &[("val e = lead.e + 1", "val e = lead.e")]),
    ("thread-takes-a-tenure-that-it-did-not-write", "tenureTakenOnce", &[],
     &[SERVES, STOPS, REPORTS, READS, UNANSWERED, READS], &[(READ, ADOPTS)]),
    ("transfer-ahead-of-a-follower-s-withdrawal", REMOVED, &[],
     &[SERVES, FILLS, EXITS, HANDED_OVER, HEIR_SERVES, HEIR_REMOVES],
     &[(WITHDRAWN, "st.records.get(0).g == 1, what == \"transfer\" or withdrawn(st, h),")]),
    ("two-hosts-serve-behind-such-a-transfer", "oneHostServes", &[],
     &[SERVES, EXITS, HANDED_OVER, HEIR_SERVES],
     &[(WITHDRAWN, "st.records.get(0).g == 1, what == \"transfer\" or withdrawn(st, h),")]),
    ("range-starts-again-behind-the-exit", REMOVED, &[],
     &[SERVES, FILLS, CERTIFIES, STOPS, EXITS, SERVES, HANDED_OVER, HEIR_SERVES, HEIR_REMOVES],
     &[("if (starts) st.processes.get(h).ph == \"fenced\"",
        "if (starts) Set(\"fenced\", \"left\").contains(st.processes.get(h).ph)")]),
    ("flip-asked-for-ahead-of-a-follower-s-withdrawal", REMOVED, &[],
     &[SERVES, FILLS, ASKS, FLIPPED, HEIR_SERVES, HEIR_REMOVES],
     &[(WITHDRAWN, "st.records.get(0).g == 1, what == \"flip\" or withdrawn(st, h),")]),
    ("range-read-ahead-of-its-follow", REMOVED, &[],
     &[SERVES, FILLS, CERTIFIES, MARKED, TAKEN_OVER, HEIR_READS, REMOVES, HEIR_FOLLOWS, HEIR_LOADS],
     &[(READ, "IDLE else { ...t, ph: \"read\", entry: if (r.named > st.pages.get(k).removed) r.named else 0 }"),
       ("e: r.e, entry: r.named }", "e: r.e }"),
       ("if (mine.entry > page.removed) mine.entry else 0", "mine.entry")]),
    ("transfer-ahead-of-a-follower-s-drain", BYTES, &[],
     &[SERVES, SENDS, STOPS, EXITS, HANDED_OVER, HEIR_SERVES, HEIR_FILLS, LANDS],
     &[(DRAINED, "st.marked == Set()")]),
    ("detach-leaves-a-write-open", BYTES, &[],
     &[SERVES, SENDS, MARKED, TAKEN_OVER, HEIR_SERVES, HEIR_FILLS, LANDS],
     &[("moved(ended(shut, h, SHARDS))", "moved(shut)")]),
    ("late-attach-lands-a-write", BYTES, LATE_ATTACH,
     &[SERVES, MARKED, BACK_AGAIN, REPORTS, SENDS, PREEMPTS, HEIR_SERVES, HEIR_FILLS, LANDS], &[]),
    ("late-attach-passes-over-an-INVALIDATE", REMOVED, LATE_ATTACH_ENDED,
     &[SERVES, FILLS, MARKED, BACK_AGAIN, REPORTS, PREEMPTS, HEIR_SERVES, HEIR_REMOVES], &[]),
    ("late-attach-with-one-owner", REMOVED, ONE_OWNER,
     &[&["load(\"a\", 0)", "report(\"a\", 0)", "publish(\"a\", 0)", "land(\"a\", 0)"], MARKED, BACK_AGAIN,
       &["report(\"a\", 0)"], PREEMPTS, &["load(\"b\", 0)", "report(\"b\", 0)", "invalidate(\"b\", 0)"]], &[]),
    ("late-attach-lands-a-write-with-one-owner", BYTES,
     &[("SHARDS", "Set(0)"), ("RELISTS", "true")],
     &[&["load(\"a\", 0)", "report(\"a\", 0)"], MARKED, BACK_AGAIN, &["report(\"a\", 0)", "publish(\"a\", 0)"],
       PREEMPTS, &["load(\"b\", 0)", "report(\"b\", 0)", "publish(\"b\", 0)", "land(\"b\", 0)", "land(\"a\", 0)"]], &[]),
];

const ABOVE: &str = "r.g > p.g or (r.g == p.g and r.under > p.e)";
const UNDER_ALONE: &str = "r.under > p.e";
/// A thread with an unanswered follow takes the recorded tenure when the record names its host and leader.
const ADOPTS: &str = "IDLE else {\n        val p = st.processes.get(h)\n        val own: Follow = { owner: h, g: p.g, under: p.e }\n        val doubts = st.late.get(k).contains(own)\n        if (doubts and r.owner == h and r.g == p.g and r.under == p.e) { ...t, ph: \"followed\", e: r.e, entry: r.named }\n        else { ...t, ph: \"read\" }\n      }";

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

fn progress(name: &str) -> CaseFields {
    CaseFields {
        temporal: Some("progress".into()),
        ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
    }
}

fn changed(mutations: &[forms::Mutation]) -> Vec<(String, String)> {
    mutations
        .iter()
        .map(|&(old, new)| (old.to_owned(), new.to_owned()))
        .collect()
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
    cases.push(Case::try_from(progress("progress"))?);
    for (name, parts, outcome) in RUNS {
        let name = format!("{FAMILY_NAME}-reach-{name}");
        let run = stepped(name, "unreached", &[], parts)?;
        let turn = run.recipe.len();
        cases.push(Case::try_from(CaseFields {
            extra: format!("  val unreached = not(turn == {turn} and {outcome})\n"),
            ..run
        })?);
    }
    for (name, invariant, settings, parts, mutations) in CONTROLS {
        let name = format!("{FAMILY_NAME}-control-{name}");
        cases.push(Case::try_from(CaseFields {
            mutations: changed(mutations),
            ..stepped(name, invariant, settings, parts)?
        })?);
    }
    cases.push(Case::try_from(CaseFields {
        expected: Expected::Violation,
        mutations: changed(&[
            (PASSES, "      starts or holds(st, h),\n      moved({ ...st, threads: st.threads.set((h, k),"),
            (OPENS, "ph: if (starts) \"reported\" else t.ph, open: holds(st, h)"),
        ]),
        ..progress("control-follow-with-no-Report")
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
                quint,
                directory,
                port,
                &main,
                property,
                Some("calmStep"),
            ))
        }
        None => forms::instance_argv(case, quint, directory, port, FAMILY_NAME),
    },
    binds_traces: Traces::None,
};
