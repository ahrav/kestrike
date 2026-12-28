//! `quint/displaced.qnt` models a takeover and a restart over a journal region that has turned, with an earlier
//! tenure's write still open.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Settings, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "displaced_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "displaced";
type Pairs = &'static [(&'static str, &'static str)];
type Recipe = &'static [&'static [&'static str]];

const CONSTANTS: Pairs = &[
    ("END_SELF", "false"),
    ("END_FOREIGN", "true"),
    ("DETACH", "true"),
    ("DISABLE", "true"),
    ("STAYS_LANDED", "true"),
    ("TENURES", "2"),
    ("BLOCKS", "3"),
    ("ENTRIES", "2"),
    ("STAGES", "1"),
    ("COUNTED", "false"),
];
const RECIPE_BOUNDS: Pairs = &[
    ("TENURES", "4"),
    ("BLOCKS", "9"),
    ("ENTRIES", "5"),
    ("STAGES", "4"),
    ("COUNTED", "true"),
];
const ONE_ENTRY: Pairs = &[("ENTRIES", "1")];
const THREE_TENURES: Pairs = &[("TENURES", "3"), ("BLOCKS", "2"), ("ENTRIES", "1")];

const NO_END_FOREIGN: Pairs = &[("END_FOREIGN", "false"), ("DETACH", "false")];
const NO_DISABLE: Pairs = &[("DISABLE", "false")];
const NOTHING_ENDS: Pairs = &[
    ("END_FOREIGN", "false"),
    ("DETACH", "false"),
    ("DISABLE", "false"),
    ("STAYS_LANDED", "false"),
];

#[rustfmt::skip]
const SEARCHES: &[(&str, &str, &[Pairs])] = &[
    ("safety", "safety", &[]),
    ("safety-three-tenures", "safety", &[THREE_TENURES]),
    ("safety-detach-for-end-foreign", "safety", &[ONE_ENTRY, &[("END_FOREIGN", "false")]]),
    ("safety-end-self-for-disable", "safety", &[ONE_ENTRY, NO_DISABLE, &[("END_SELF", "true")]]),
    ("checks-hold-alone", "checksHold", &[NOTHING_ENDS]),
    ("checks-hold-alone-three-tenures", "checksHold", &[NOTHING_ENDS, THREE_TENURES]),
];

#[rustfmt::skip]
const WITNESSES: &[(&str, &[Pairs])] = &[
    ("witnessSlotTwice", &[&[("TENURES", "1"), ("BLOCKS", "1"), ("ENTRIES", "0"), ("STAGES", "3")]]),
    ("witnessLateReturn", &[NO_END_FOREIGN, THREE_TENURES, &[("STAGES", "0")]]),
    ("witnessLateReturnMisses", &[NO_END_FOREIGN, THREE_TENURES, &[("ENTRIES", "2"), ("STAGES", "0")]]),
];

const TAKEOVER: &str = r#"starts("takeover")"#;
const RESTART: &str = r#"starts("restart")"#;
const BLOCK: &str = r#"succeeds("block", 1)"#;
const FILL_1: &[&str] = &["startFill(1)", r#"succeeds("payload", 1)"#, "insert"];
const FILL_2: &[&str] = &["startFill(2)", r#"succeeds("payload", 1)"#, "insert"];
const DURABLE: &[&str] = &[BLOCK];
const REMOVED_1: &[&str] = &[
    "nondet e = live.filter(x => x.id == 1).oneOf() remove(e)",
    BLOCK,
];
#[rustfmt::skip]
const STAGED: &[&str] = &["startPass(1)", r#"succeeds("slot", 1)"#, r#"succeeds("slot", 2)"#];
const ANSWERED: &[&str] = &[r#"publish("answered")"#];
const TAKEN_OVER: &[&str] = &["ends", TAKEOVER];
const RESTARTED: &[&str] = &["ends", RESTART];
const OPENED: &[&str] = &["opens"];

const TURNED: Recipe = &[
    FILL_1, DURABLE, STAGED, ANSWERED, REMOVED_1, FILL_1, DURABLE, TAKEN_OVER,
];

const PLACE: &str = "PlaceHasNoEarlierWrite";
const HISTORY: &str = "HistoryStands";
const RECORDS: &str = "LoadKeepsRecords";
const OWN: &str = "LoadTakesItsOwn";
const FILL_OUT: &[&str] = &["startFill(1)"];
const PASS_OUT: &[&str] = &["startPass(1)"];
const CERTIFIED: &[&str] = &["certify"];
const BLOCK_LANDS: &[&str] = &[r#"lands("block", 0, 1)"#];
const SLOT_LANDS: &[&str] = &[r#"lands("slot", 1, 1)"#];
const PAYLOAD_LANDS: &[&str] = &[r#"lands("payload", 1, 1)"#];

#[rustfmt::skip]
const BROKEN: &[(&str, &str, Pairs, Recipe)] = &[
    ("no-end-foreign-place", PLACE, NO_END_FOREIGN, &[FILL_OUT, TAKEN_OVER, FILL_OUT]),
    ("no-end-foreign-place-behind-a-restart", PLACE, NO_END_FOREIGN, &[FILL_OUT, TAKEN_OVER, RESTARTED, FILL_OUT]),
    ("no-end-foreign-history", HISTORY, NO_END_FOREIGN,
     &[FILL_1, STAGED, ANSWERED, TAKEN_OVER, OPENED, FILL_2, DURABLE, REMOVED_1, BLOCK_LANDS]),
    ("no-end-foreign-lost-remove", RECORDS, NO_END_FOREIGN,
     &[FILL_1, STAGED, ANSWERED, TAKEN_OVER, OPENED, FILL_2, DURABLE, REMOVED_1, BLOCK_LANDS, RESTARTED]),
    ("no-end-foreign-refused-load", "LoadIsWhole", NO_END_FOREIGN,
     &[FILL_1, STAGED, ANSWERED, TAKEN_OVER, OPENED, FILL_2, DURABLE, REMOVED_1, CERTIFIED, BLOCK_LANDS, RESTARTED]),
    ("no-end-foreign-slot", "NamedSlotStands", NO_END_FOREIGN, &[PASS_OUT, TAKEN_OVER, STAGED, ANSWERED, SLOT_LANDS]),
    ("no-end-foreign-payload", "PayloadStands", NO_END_FOREIGN, &[FILL_OUT, TAKEN_OVER, OPENED, FILL_1, PAYLOAD_LANDS]),
    ("no-disable-place", PLACE, NO_DISABLE, &[FILL_OUT, RESTARTED, FILL_OUT]),
    ("no-disable-history", HISTORY, NO_DISABLE,
     &[FILL_1, STAGED, ANSWERED, RESTARTED, OPENED, FILL_2, DURABLE, REMOVED_1, BLOCK_LANDS]),
    ("no-disable-lost-remove", RECORDS, NO_DISABLE,
     &[FILL_1, STAGED, ANSWERED, RESTARTED, OPENED, FILL_2, DURABLE, REMOVED_1, BLOCK_LANDS, RESTARTED]),
    ("no-disable-refused-load", "LoadIsWhole", NO_DISABLE,
     &[FILL_1, STAGED, ANSWERED, RESTARTED, OPENED, FILL_2, DURABLE, REMOVED_1, CERTIFIED, BLOCK_LANDS, RESTARTED]),
    ("no-disable-slot", "NamedSlotStands", NO_DISABLE, &[PASS_OUT, RESTARTED, STAGED, ANSWERED, SLOT_LANDS]),
    ("no-disable-payload", "PayloadStands", NO_DISABLE, &[FILL_OUT, RESTARTED, OPENED, FILL_1, PAYLOAD_LANDS]),
];

const STOPS: &str = "pure def stopsReuse(end: str): bool = true";
const READ_END: &str = "if (k < count) x.certified else x.end";
const MADE_UP: &[&str] = &[r#"fails("payload", 1, "made up")"#];
const ERROR: &[&str] = &[r#"fails("payload", 1, "error")"#];
#[rustfmt::skip]
const ONE_CHILD: &[&str] = &["startPass(1)", r#"succeeds("slot", 1)"#, "abandonPass", "startPass(1)"];
const NEVER_TAKEN: &[&str] = &[r#"publish("never taken")"#];
const INVALIDATED: &[&str] = &["invalidate(1)"];

#[rustfmt::skip]
const MUTANTS: &[(&str, &str, Pairs, Recipe, forms::Mutation)] = &[
    ("reuse-behind-a-made-up-completion", PLACE, &[], &[FILL_OUT, MADE_UP, FILL_OUT],
     (STOPS, r#"pure def stopsReuse(end: str): bool = end != "made up""#)),
    ("reuse-behind-an-error-status", PLACE, &[], &[FILL_OUT, ERROR, FILL_OUT],
     (STOPS, r#"pure def stopsReuse(end: str): bool = end != "error""#)),
    ("reuse-with-a-child-open", PLACE, &[], &[ONE_CHILD],
     (r#"not(outOn("slot", s))"#, "out.forall(w => w.place != slotAt(s, 1))")),
    ("reuse-ahead-of-the-cut", HISTORY, &[], &[FILL_1, DURABLE, REMOVED_1, FILL_1, DURABLE],
     ("greater(given, lesser(cut, if (turning) end else start) + J)", "greater(given, (if (turning) end else start) + J)")),
    ("unanswered-publication-settles", HISTORY, &[], &[FILL_1, DURABLE, STAGED, NEVER_TAKEN, REMOVED_1, FILL_1, DURABLE],
     (r#"val cut = if (end == "answered") pass.cut else settled"#, "val cut = pass.cut")),
    ("late-block-taken-for-the-later-one", OWN, NOTHING_ENDS,
     &[FILL_1, STAGED, ANSWERED, TAKEN_OVER, OPENED, FILL_2, DURABLE, REMOVED_1, BLOCK_LANDS, RESTARTED],
     ("pure val CHECKS_BLOCK = true", "pure val CHECKS_BLOCK = false")),
    ("block-of-the-turn-before-taken", OWN, &[], &[FILL_1, DURABLE, STAGED, ANSWERED, REMOVED_1, FILL_1, TAKEN_OVER],
     ("if (CHECKS_BLOCK) rightBlock(x.tenure, l) else", "if (CHECKS_BLOCK) medium.get(blockAt(l)).tenure == x.tenure else")),
    ("late-unit-taken-for-the-later-one", OWN, NOTHING_ENDS,
     &[PASS_OUT, TAKEN_OVER, STAGED, ANSWERED, SLOT_LANDS, RESTARTED],
     ("pure val CHECKS_SLOT = true", "pure val CHECKS_SLOT = false")),
    ("late-payload-served", "HitIsOwn", NOTHING_ENDS, &[FILL_OUT, TAKEN_OVER, OPENED, FILL_1, PAYLOAD_LANDS],
     ("pure val CHECKS_PAYLOAD = true", "pure val CHECKS_PAYLOAD = false")),
    ("page-unread-at-the-load", "InvalidationHolds", &[], &[FILL_1, DURABLE, INVALIDATED, TAKEN_OVER],
     ("pure val READS_PAGES = true", "pure val READS_PAGES = false")),
    ("closed-journal-takes-a-fill", RECORDS, &[], &[TAKEN_OVER, FILL_1, DURABLE, RESTARTED],
     (r#"def takesRecords: bool = phase == "open""#, "def takesRecords: bool = running")),
    ("earlier-suffix-read-past-its-end", "BarredStaysOut", NOTHING_ENDS,
     &[FILL_1, TAKEN_OVER, OPENED, BLOCK_LANDS, RESTARTED], (READ_END, "x.end")),
    ("last-suffix-read-to-its-certified-end", RECORDS, &[], &[FILL_1, DURABLE, TAKEN_OVER], (READ_END, "x.certified")),
    ("publication-keeps-the-earlier-suffix", "PublicationDropsEarlier", &[],
     &[FILL_1, DURABLE, TAKEN_OVER, STAGED, ANSWERED],
     ("chain' = if (taken) behindCut(pass.cut) else chain", "chain' = chain")),
];

fn settings(laid: &[Pairs]) -> Settings {
    let mut settings = Settings::default();
    for &(name, value) in laid.iter().copied().flatten() {
        settings.insert(name.into(), value.into());
    }
    settings
}

fn directed(name: &str, invariant: &str, held: Pairs, recipe: Recipe) -> CaseFields {
    CaseFields {
        invariant: Some(invariant.into()),
        settings: settings(&[RECIPE_BOUNDS, held]),
        recipe: recipe.concat().into_iter().map(String::from).collect(),
        ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
    }
}

fn broken(fields: CaseFields) -> CaseFields {
    CaseFields {
        expected: Expected::Violation,
        trace: Some(Integer::from(fields.recipe.len() + 1)),
        ..fields
    }
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?];
    for &(name, invariant, laid) in SEARCHES {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(invariant.into()),
            settings: settings(laid),
            ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
        })?);
    }
    for &(witness, laid) in WITNESSES {
        let reach = forms::reach(FAMILY_NAME, witness)?.fields().clone();
        cases.push(Case::try_from(CaseFields {
            settings: settings(laid),
            ..reach
        })?);
    }
    let turned = directed("run-turned", "safety", &[], TURNED);
    let reached = CaseFields {
        extra: "  val unreached = not(witnessTurned)\n".into(),
        ..directed("reach-witnessTurned", "unreached", &[], TURNED)
    };
    cases.push(Case::try_from(turned)?);
    cases.push(Case::try_from(broken(reached))?);
    for &(name, invariant, held, recipe) in BROKEN {
        cases.push(Case::try_from(broken(directed(
            name, invariant, held, recipe,
        )))?);
    }
    for &(name, invariant, held, recipe, (old, new)) in MUTANTS {
        let mutant = directed(&format!("mutant-{name}"), invariant, held, recipe);
        cases.push(Case::try_from(broken(CaseFields {
            mutations: vec![(old.into(), new.into())],
            ..mutant
        }))?);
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
