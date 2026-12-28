//! The Quint family `freed` declares the cases of `quint/freed.qnt`.

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "freed_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "freed";
const BOUND: &str = "14";
const SLOTS: &str = "2";
const SHARE: &str = "1";
const EVEN_SHARE: &str = "2";

#[rustfmt::skip]
const WITNESSES: [&str; 25] = [
    "witnessAdmitted", "witnessStoodIn", "witnessStoodInUnsent", "witnessAckEnded", "witnessStaleAck",
    "witnessAckAhead", "witnessLoneAck", "witnessRefused", "witnessRefusedCalm", "witnessRefusedAgain",
    "witnessAdmittedBehindRefusal", "witnessOlder", "witnessDuplicate", "witnessEndedGet", "witnessKept",
    "witnessPressure", "witnessAnswered", "witnessDropped", "witnessResent", "witnessExpired", "witnessLost",
    "witnessPassed", "witnessRetried", "witnessReceiptDraws", "witnessOver",
];

const LANDS: &str = r#"arrive("lands")"#;
const RETIRED: &str = r#"take("lands", false)"#;
const KEPT: &str = r#"take("lands", true)"#;

const HIT: &[&str] = &["ask", "poll", LANDS, RETIRED];
const HIT_KEPT: &[&str] = &["ask", "poll", LANDS, KEPT];
const TWO_HITS: &[&str] = &["ask", "ask", "poll", LANDS, LANDS, RETIRED, RETIRED];
const NEXT: &[&str] = &["ask", "poll"];
#[rustfmt::skip]
const REFUSED: &[&str] = &["ask", "poll", LANDS, KEPT, "ask", "poll", r#"arrive("lost")"#, LANDS, RETIRED];
#[rustfmt::skip]
const LADDER: &[&str] = &["poll", "poll", "resend(1)", r#"take("lost", false)"#, "poll", "poll", "poll"];

type Parts = &'static [&'static [&'static str]];

/// Each row is a run's name, its share, its recipe in parts and the outcome at the recipe's last turn.
#[rustfmt::skip]
const RUNS: [(&str, &str, Parts, &str); 11] = [
    ("stands-in", SHARE, &[HIT, NEXT, &[LANDS]],
        r#"st.ev.res == "stoodIn" and st.acks == 0 and st.refused == 0 and st.recs.get(1).gen == 2"#),
    ("ack-ahead", SHARE, &[HIT_KEPT, NEXT, &[LANDS, LANDS]],
        r#"st.ev.res == "admitted" and st.acks == 1 and st.refused == 0 and st.recs.get(1).gen == 0 and st.recs.get(2).gen == 2"#),
    ("retired-between", SHARE, &[HIT_KEPT, &["ask", "retire(1)", "poll", LANDS, LANDS]],
        r#"st.ev.res == "admitted" and st.acks == 1 and st.refused == 0"#),
    ("waiting-receipt", SHARE, &[HIT_KEPT, NEXT, &[LANDS, LANDS, RETIRED, "retire(1)"], NEXT, &[LANDS]],
        r#"st.ev.res == "stoodIn" and st.refused == 0 and st.recs.get(2).gen == 3"#),
    ("passed-ack", SHARE, &[HIT_KEPT, NEXT, &[r#"arrive("passed")"#, LANDS, RETIRED], NEXT, &[LANDS]],
        r#"st.ev.res == "admitted" and st.refused == 1 and st.lost == 0 and st.swapped and st.now == 3"#),
    ("ladder", SHARE, &[REFUSED, LADDER, &["resend(1)"], NEXT, &[LANDS]],
        r#"st.ev.res == "admitted" and st.refused == 1 and st.now == 8 and st.lost == 2"#),
    ("earliest-receipt", EVEN_SHARE, &[TWO_HITS, NEXT, &[LANDS, RETIRED], NEXT],
        r#"st.ev.res == "gets" and st.acks == 0 and st.slots.get(2).gen == 4 and st.steady and st.prompt"#),
    ("receipt-alone", EVEN_SHARE, &[TWO_HITS, NEXT],
        r#"st.ev.res == "gets" and st.acks == 0 and st.slots.get(2).kept.ack == "waiting""#),
    ("later-get", EVEN_SHARE, &[&["ask", "poll", r#"arrive("doubled")"#, RETIRED], NEXT, &[r#"arrive("passed")"#, LANDS]],
        r#"st.ev.res == "older" and st.recs.get(1).gen == 2 and not(st.twice)"#),
    ("other-data", EVEN_SHARE, &[&["ask", "poll", LANDS, r#"take("doubled", false)"#], NEXT, &[RETIRED]],
        r#"st.ev.res == "dropped" and st.slots.get(1).req == "sent" and not(st.crossed)"#),
    ("lone-ack", EVEN_SHARE, &[HIT, &["poll", "poll", LANDS]],
        r#"st.ev.res == "ended" and st.acks == 1 and st.recs.get(1).gen == 0 and st.now == 3"#),
];

const HASTEN: &str = r#"else if (k.req != "free" and k.kept.ack == "waiting") {...k, kept: {...k.kept, ack: "due"}}"#;
const RIPE: &str = r#"if (k.kept.ack == "waiting" and k.kept.at + QUIET <= now) {...k, kept: {...k.kept, ack: "due"}} else k"#;
const RIPE_OR_HELD_AT_A_POLL_WITH_A_GET: &str = r#"if (k.kept.ack == "waiting" and (k.kept.at + QUIET <= now or (k.req != "free" and WIRES.exists(w => st.slots.get(w).req == "due")))) {...k, kept: {...k.kept, ack: "due"}} else k"#;

#[rustfmt::skip]
const MUTANTS: [(&str, &str, &str, Parts, &[forms::Mutation]); 9] = [
    ("no-ack-ahead-for-a-held-slot", "NoRefusalAtShare", SHARE, &[HIT_KEPT, NEXT, &[LANDS]],
        &[(HASTEN, "else if (false) k")]),
    ("the-ack-ahead-chosen-at-the-poll", "NoRefusalAtShare", SHARE,
        &[HIT_KEPT, &["ask", "retire(1)", "poll", LANDS]],
        &[(HASTEN, "else if (false) k"), (RIPE, RIPE_OR_HELD_AT_A_POLL_WITH_A_GET)]),
    ("a-receipt-whose-ack-left-draws-the-next-get", "NoRefusalAtShare", SHARE,
        &[HIT_KEPT, NEXT, &[LANDS, LANDS, RETIRED, "retire(1)"], NEXT, &[LANDS]],
        &[(r#"def waiting = free.filter(s => st.slots.get(s).kept.ack == "waiting")"#,
           "def waiting = free.filter(s => st.slots.get(s).kept.gen != 0)")]),
    ("the-ladder-s-end-ends-no-record", "RefusalEndsInLadder", SHARE, &[REFUSED, LADDER, &["resend(1)", "poll"]],
        &[("val last = r.rung == RUNGS", "val last = false")]),
    ("the-record-ended-by-a-doubled-get", "AnsweredByItsOwnRecord", EVEN_SHARE,
        &[&["ask", "poll", r#"arrive("doubled")"#, RETIRED], NEXT, &[r#"arrive("passed")"#, LANDS]],
        &[("val fresh = f.gen > mark", "val fresh = f.gen != mark")]),
    ("data-taken-by-wire-slot-alone", "AnsweredByItsOwnRecord", EVEN_SHARE,
        &[&["ask", "poll", LANDS, r#"take("doubled", false)"#], NEXT, &[RETIRED]],
        &[(r#"val names = k.req == "sent" and k.gen == f.gen"#, r#"val names = k.req == "sent""#)]),
    ("lowest-free-slot-first", "NoAckWhileGets", EVEN_SHARE, &[TWO_HITS, NEXT, &[LANDS, RETIRED], NEXT],
        &[("def chosen: int = if (waiting.size() > 0) earliest else lowest(free)", "def chosen: int = lowest(free)")]),
    ("an-ack-ahead-for-every-receipt", "NoAckWhileGets", EVEN_SHARE, &[TWO_HITS, NEXT],
        &[(HASTEN, r#"else if (k.kept.ack == "waiting") {...k, kept: {...k.kept, ack: "due"}}"#)]),
    ("no-lone-ack-behind-the-gap-wait", "NoSlotStaysUnusable", EVEN_SHARE, &[HIT, &["poll", "poll", "poll"]],
        &[(RIPE, "k")]),
];

fn shared(case: Case, share: &str) -> Result<Case, Refusal> {
    if share == SHARE {
        Ok(case)
    } else {
        forms::settled(case, &[("SHARE", share)])
    }
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    let mut even = cases[1].fields().clone();
    even.name.push_str("-share-2");
    cases.push(shared(Case::try_from(even)?, EVEN_SHARE)?);
    for witness in WITNESSES {
        cases.push(forms::reach(FAMILY_NAME, witness)?);
    }
    for (name, share, parts, outcome) in RUNS {
        let name = format!("{FAMILY_NAME}-run-{name}");
        for run in forms::directed(FAMILY_NAME, &name, &parts.concat(), outcome)? {
            cases.push(shared(run, share)?);
        }
    }
    for (name, invariant, share, parts, mutations) in MUTANTS {
        let name = format!("{FAMILY_NAME}-mutant-{name}");
        let mutant = forms::mutant(FAMILY_NAME, name, invariant, parts, mutations[0], None)?;
        let mut fields = mutant.fields().clone();
        fields.mutations = mutations
            .iter()
            .map(|&(old, new)| (old.into(), new.into()))
            .collect();
        cases.push(shared(Case::try_from(fields)?, share)?);
    }
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND), ("SLOTS", SLOTS), ("SHARE", SHARE)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| {
        let bindings = format!(
            "BOUND = {}, SLOTS = {}, SHARE = {}",
            forms::setting(case, "BOUND", BOUND),
            forms::setting(case, "SLOTS", SLOTS),
            forms::setting(case, "SHARE", SHARE)
        );
        forms::framed(case, source, FAMILY_NAME, &bindings, grouped)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
