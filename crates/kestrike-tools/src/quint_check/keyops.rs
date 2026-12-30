//! Key-operation cases check the free scheduler and directed recipes. Each replay trace
//! declaration records the action sequence of its corresponding directed case.

use super::dispatch::{DETECT_WITNESS_REPLAY, Module};
use super::{Case, CaseFields, Command, Declaration, Family, Refusal, Trace, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::{Integer, Object, Value};

#[cfg(test)]
#[path = "keyops_tests.rs"]
pub(super) mod tests;

const FAMILY_NAME: &str = "keyops";
const MODEL: &str = "keyops.qnt";
const CONSTANTS: [(&str, &str); 2] = [("BOUND", "16"), ("UNITS", "3")];
const TWO: &[(&str, &str)] = &[("UNITS", "2")];
const SHORT: &[(&str, &str)] = &[("BOUND", "12")];
const FIXTURES: &str = "crates/kestrike/src/storage/keyops_fixtures";
const REPLAY_TEST: &str = "storage::keyops_replay_tests::generated_keyops_traces_replay";

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut safety_two = forms::safety(FAMILY_NAME)?.fields().clone();
    safety_two.name.push_str("-two-units");
    let replay = CaseFields {
        command: Command::Replay,
        family: FAMILY_NAME.into(),
        ..CaseFields::new("keyops-replay")
    };
    let mut cases = vec![
        forms::typecheck(FAMILY_NAME)?,
        forms::safety(FAMILY_NAME)?,
        forms::settled(Case::try_from(safety_two)?, TWO)?,
        Case::try_from(replay)?,
    ];
    for &invariant in INVARIANTS {
        let case = CaseFields {
            family: FAMILY_NAME.into(),
            invariant: Some(invariant.into()),
            ..CaseFields::new(format!("keyops-{invariant}"))
        };
        cases.push(forms::settled(Case::try_from(case)?, SHORT)?);
    }
    for &witness in WITNESSES {
        let case = forms::settled(forms::reach(FAMILY_NAME, witness)?, SHORT)?;
        cases.push(if witness == "witnessCleanReserve" {
            forms::settled(case, TWO)?
        } else {
            case
        });
    }
    for &((name, recipe), outcome) in RUNS {
        let [run, reached] =
            forms::directed(FAMILY_NAME, &format!("keyops-run-{name}"), recipe, outcome)?;
        let mut reached = reached.fields().clone();
        reached.invariant = Some("unreached".into());
        reached.extra = format!(
            "  val unreached = not(turn == {} and ({outcome}))\n",
            recipe.len()
        );
        cases.push(forms::settled(run, TWO)?);
        cases.push(forms::settled(Case::try_from(reached)?, TWO)?);
    }
    for &(name, invariant, recipe, mutation) in MUTANTS {
        let states = recipe.len() + 1;
        let case = forms::mutant(
            FAMILY_NAME,
            format!("keyops-mutant-{name}"),
            invariant,
            &[recipe],
            mutation,
            Some(Integer::from(states)),
        )?;
        cases.push(forms::settled(case, TWO)?);
    }
    cases.extend(spared()?);
    Ok(cases)
}

/// The cases of the two versions: `safety` under [`VERSIONS`] over three units and over two, `SparedLiesAbove`
/// alone and each witness under that step, the run and each mutant, in the forms of the cases above.
fn spared() -> Result<Vec<Case>, Refusal> {
    let stepped = |case: Case, settings: &[(&str, &str)]| {
        let mut f = case.fields().clone();
        f.step = Some(VERSIONS.into());
        forms::settled(Case::try_from(f)?, settings)
    };
    let mut safety = forms::safety(FAMILY_NAME)?.fields().clone();
    safety.name.push_str("-versions");
    let mut safety_two = safety.clone();
    safety_two.name.push_str("-two-units");
    let alone = CaseFields {
        family: FAMILY_NAME.into(),
        invariant: Some(SPARED.into()),
        ..CaseFields::new(format!("keyops-{SPARED}"))
    };
    let mut cases = vec![
        stepped(Case::try_from(safety)?, VERSIONS_BOUND)?,
        stepped(
            forms::settled(Case::try_from(safety_two)?, TWO)?,
            VERSIONS_BOUND,
        )?,
        stepped(Case::try_from(alone)?, SHORT)?,
    ];
    for witness in SPARED_WITNESSES {
        cases.push(stepped(forms::reach(FAMILY_NAME, witness)?, SHORT)?);
    }
    let ((name, recipe), outcome) = SPARED_RUN;
    let [run, reached] =
        forms::directed(FAMILY_NAME, &format!("keyops-run-{name}"), recipe, outcome)?;
    let mut reached = reached.fields().clone();
    reached.invariant = Some("unreached".into());
    reached.extra = format!(
        "  val unreached = not(turn == {} and ({outcome}))\n",
        recipe.len()
    );
    cases.push(forms::settled(run, TWO)?);
    cases.push(forms::settled(Case::try_from(reached)?, TWO)?);
    for &(name, invariant, recipe, mutation) in SPARED_MUTANTS {
        let states = recipe.len() + 1;
        let case = forms::mutant(
            FAMILY_NAME,
            format!("keyops-mutant-{name}"),
            invariant,
            &[recipe],
            mutation,
            Some(Integer::from(states)),
        )?;
        cases.push(forms::settled(case, TWO)?);
    }
    Ok(cases)
}

pub(crate) fn writer_traces() -> Vec<crate::fixtures::Trace> {
    RUNS.iter()
        .map(|&((name, recipe), _)| {
            crate::fixtures::Trace::new(
                name.into(),
                0x1169,
                Some(recipe),
                recipe.len(),
                |steps, recipe| {
                    crate::fixtures::case::module(
                        "keyopsCase",
                        FAMILY_NAME,
                        &format!("BOUND = {steps}, UNITS = {}", TWO[0].1),
                        &grouped(recipe),
                    )
                },
                Vec::new(),
            )
        })
        .collect()
}

fn declaration(case: &Case) -> Result<Declaration, Refusal> {
    if case.fields().name == DETECT_WITNESS_REPLAY {
        return Err(Refusal(format!(
            "{DETECT_WITNESS_REPLAY}: the {FAMILY_NAME} replay requires committed traces"
        )));
    }
    let traces = RUNS
        .iter()
        .map(|&((name, recipe), _)| {
            let mut metadata = Object::new();
            metadata.insert(
                "recipe",
                Value::Array(
                    recipe
                        .iter()
                        .map(|&action| Value::String(action.into()))
                        .collect(),
                ),
            );
            Trace::new(name, MODEL, metadata)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Declaration::new(FIXTURES, FAMILY_NAME, traces)
}

pub(super) const FAMILY: Family = Family {
    constants: &CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| {
        forms::framed(
            case,
            source,
            FAMILY_NAME,
            &forms::bindings(&CONSTANTS, case),
            grouped,
        )
    },
    argv: |case, quint, directory, port, _| {
        let f = case.fields();
        match (f.step.as_deref(), f.invariant.as_deref()) {
            _ if f.command == Command::Replay => Ok(forms::replay_argv(REPLAY_TEST)),
            (Some(VERSIONS), Some(invariant)) => {
                let main = format!("{FAMILY_NAME}Case");
                Ok(forms::verify_argv(
                    quint,
                    directory,
                    port,
                    &main,
                    invariant,
                    Some(VERSIONS),
                ))
            }
            _ => forms::instance_argv(case, quint, directory, port, FAMILY_NAME),
        }
    },
    binds_traces: Traces::Bound(declaration),
};

const INVARIANTS: &[&str] = &[
    "HitIsLive",
    "NoServeAtDeadline",
    "ExpiredIsLapsed",
    "PublishComplete",
    "RevokedNeverPublishes",
    "ReuseAtZero",
    "EvictNoReuse",
    "RejectOwnsNothing",
    "RefusalKeepsIncumbent",
    "OneMapping",
    "OneAttempt",
    "UnitsConserved",
    "RemovalLegal",
    "ClosedAdmitsNothing",
];

const WITNESSES: &[&str] = &[
    "witnessHit",
    "witnessExpired",
    "witnessReplaced",
    "witnessRevoked",
    "witnessSuperseded",
    "witnessIncomplete",
    "witnessLatePublish",
    "witnessSwept",
    "witnessEvicted",
    "witnessReplacing",
    "witnessHeld",
    "witnessLateTerminal",
    "witnessInProgress",
    "witnessFillSlotsFull",
    "witnessRetainLimit",
    "witnessClosedRefusal",
    "witnessCleanReserve",
];

macro_rules! published {
    ($($action:literal),* $(,)?) => {
        &["begin", "reserve(1)", "receive(1)", "writeDone(0, true)", "publish(1, 2)" $(, $action)*]
    };
}

#[rustfmt::skip]
const RUNS: &[forms::Run] = &[
    (("expiry", &["begin", "reserve(1)", "receive(1)", "writeDone(0, true)", "publish(1, 1)", "lookup", "lookup", "release(0)", "expire", "tick", "lookup", "expire", "release(0)", "expire", "service", "certify", "service", "begin", "reserve(2)", "receive(2)", "writeDone(0, true)", "publish(2, 2)", "lookup"]),
        r#"witnessReused and ev.res == "Hit" and ev.label == 2 and st.ended == Set(1)"#),
    (("replace", published!["begin", "reserve(2)", "receive(2)", "evict", "writeDone(1, true)", "publish(2, 2)", "lookup", "certify", "service", "serviceFills", "begin", "reserve(3)", "release(0)", "service", "release(1)", "release(1)"]),
        r#"ev.res == "Released" and st.ledger == { free: 1, reserved: 0, resident: 1, retired: 0 } and st.ended == Set(1) and st.pubs.size() == 2"#),
    (("revoke", published!["release(0)", "begin", "begin", "reserve(2)", "receive(2)", "writeDone(1, true)", "invalidate", "lookup", "begin", "serviceFills", "begin", "publish(2, 2)", "certify", "service"]),
        r#"ev.res == "Returned" and st.ledger.free == 2 and st.voided == Set(2) and st.pubs.size() == 1"#),
    (("refuse", &["begin", "reserve(1)", "invalidate", "receive(1)", "abort(1)", "lookup", "begin", "reserve(2)", "receive(2)", "writeDone(0, false)", "publish(2, 2)", "begin", "service", "serviceFills", "begin"]),
        r#"ev.res == "Granted" and st.ledger.free == 2 and st.voided == Set(1) and st.pubs.size() == 0"#),
    (("abandon", &["begin", "reserve(1)", "receive(1)", "abort(1)", "service", "begin", "serviceFills", "begin", "reserve(2)", "receive(2)", "writeDone(1, true)", "publish(2, 2)", "writeDone(0, true)", "service", "lookup"]),
        r#"ev.res == "Hit" and st.ledger == { free: 1, reserved: 0, resident: 1, retired: 0 }"#),
    (("evict", published!["evict", "release(0)", "begin", "evict", "reserve(2)", "receive(2)", "writeDone(1, true)", "tick", "publish(2, 1)", "lookup", "release(0)", "evict", "lookup", "certify", "service", "serviceFills", "begin", "close", "reserve(3)"]),
        r#"ev.res == "Closed" and st.ledger.free == 2 and st.ended == Set(1) and st.pubs.size() == 1"#),
    (("close", published!["lookup", "begin", "reserve(2)", "close", "receive(2)", "begin", "lookup", "invalidate", "publish(2, 2)", "closeService", "release(0)", "release(0)", "closeService"]),
        "witnessDrained"),
    (("shut", &["begin", "reserve(1)", "receive(1)", "writeDone(0, true)", "lookup", "close", "publish(1, 2)", "closeService"]),
        r#"ev.res == "Returned" and st.ledger.free == 2 and st.pubs.size() == 0 and st.fills.size() == 0"#),
];

type Mutant = (
    &'static str,
    &'static str,
    &'static [&'static str],
    forms::Mutation,
);

const SPARED: &str = "SparedLiesAbove";

/// The step of a storage whose attempts carry two versions, and the bound of the safety searches under it.
const VERSIONS: &str = "stepVersions";
const VERSIONS_BOUND: &[(&str, &str)] = &[("BOUND", "14")];

const SPARED_WITNESSES: [&str; 4] = [
    "witnessSparedResident",
    "witnessSparedAttempt",
    "witnessHistory",
    "witnessLeftUnderLease",
];

/// An INVALIDATE up to version 1 ends the resident of version 1 and leaves the attempt of version 2, which
/// publishes. Once service returned the first unit, a second such INVALIDATE leaves the new resident and
/// revokes an attempt of version 1 beside it, whose publication is refused. A third, behind which the
/// coverage does not admit the resident, ends it.
#[rustfmt::skip]
const SPARED_RUN: forms::Run = (
    ("spare", published!["release(0)", "beginAt(2)", "reserve(2)", "receive(2)", "writeDone(1, true)", "invalidateSparing(1, true)", "publish(2, 2)", "certify", "service", "serviceFills", "begin", "reserve(3)", "receive(3)", "writeDone(0, true)", "invalidateSparing(1, true)", "lookup", "publish(3, 2)", "invalidateSparing(1, false)", "lookup"]),
    r#"ev.res == "Missing" and st.ended == Set(1, 2) and st.voided == Set(3) and st.pubs.size() == 2"#,
);

#[rustfmt::skip]
const SPARED_MUTANTS: &[Mutant] = &[
    ("spare-judges-the-attempt-by-the-resident", SPARED, &["beginAt(2)", "reserve(1)", "receive(1)", "writeDone(0, true)", "publish(1, 2)", "release(0)", "begin", "invalidateSparing(1, true)"],
        ("val current = st.fills.filter(f => not(f.revoked) and not(f.version > high and admits))",
         "val current = st.fills.filter(f => not(f.revoked) and not(resident(st).exists(x => st.slots.get(x).version > high) and admits))")),
    ("refused-invalidate-ends-the-mapping", "RejectOwnsNothing", published!["invalidateRefused(1, false)"],
        ("if (st.closed) st else if (refused) { ...st, fills: voided.fills, voided: voided.voided } else ended) }",
         "if (st.closed) st else ended) }")),
    ("leave-frees-the-slot", "EvictNoReuse", published!["leave"],
        (r#"if (res != "Removed") st else unmap(st, v))"#,
         r#"if (res != "Removed") st else returned(unmap(st, v), v))"#)),
];

#[rustfmt::skip]
const MUTANTS: &[Mutant] = &[
    ("invalidate-keeps-mapping", "HitIsLive", published!["invalidate", "release(0)", "lookup"],
        ("val unmapped = found.fold(st, (acc, i) => unmap(acc, i))",
         "val unmapped = { ...st, ended: st.ended.union(found.map(i => st.slots.get(i).label)) }")),
    ("lookup-serves-at-deadline", "NoServeAtDeadline", &["begin", "reserve(1)", "receive(1)", "writeDone(0, true)", "publish(1, 1)", "release(0)", "tick", "lookup"],
        (r#"else if (st.clock >= st.slots.get(v).deadline) "Expired""#,
         r#"else if (st.clock > st.slots.get(v).deadline) "Expired""#)),
    ("publish-at-deadline", "NoServeAtDeadline", &["begin", "reserve(1)", "receive(1)", "writeDone(0, true)", "tick", "publish(1, 1)"],
        (r#"else if (st.clock >= d) "Expired""#,
         r#"else if (st.clock > d) "Expired""#)),
    ("expired-early", "ExpiredIsLapsed", &["begin", "reserve(1)", "receive(1)", "writeDone(0, true)", "publish(1, 1)", "lookup"],
        (r#"else if (st.clock >= st.slots.get(v).deadline) "Expired""#,
         r#"else if (st.clock + 1 >= st.slots.get(v).deadline) "Expired""#)),
    ("publish-before-terminal", "PublishComplete", &["begin", "reserve(1)", "receive(1)", "publish(1, 2)"],
        (r#"val res = if (slot.write != "ok") "Incomplete""#,
         r#"val res = if (slot.write == "none") "Incomplete""#)),
    ("publish-after-failure", "PublishComplete", &["begin", "reserve(1)", "receive(1)", "writeDone(0, false)", "publish(1, 2)"],
        (r#"val res = if (slot.write != "ok") "Incomplete""#,
         r#"val res = if (slot.write != "ok" and slot.write != "failed") "Incomplete""#)),
    ("publish-ignores-revocation", "RevokedNeverPublishes", &["begin", "reserve(1)", "receive(1)", "writeDone(0, true)", "invalidate", "publish(1, 2)"],
        ("else if (f.revoked) \"Superseded\"\n              else if (st.clock >= d)",
         "else if (st.clock >= d)")),
    ("service-ignores-count", "ReuseAtZero", published!["invalidate", "certify", "service"],
        ("else if (refs(unanchored, slot) == 0) returned(unanchored, slot) else unanchored",
         "else returned(unanchored, slot)")),
    ("service-skips-grace", "ReuseAtZero", published!["release(0)", "invalidate", "service"],
        ("val anchored = old.anchor and not(old.cert)",
         "val anchored = false")),
    ("replace-frees-incumbent", "EvictNoReuse", published!["begin", "reserve(2)", "receive(2)", "writeDone(1, true)", "publish(2, 2)"],
        ("val displaced = incumbents.fold(gone, (acc, i) => unmap(acc, i))",
         "val displaced = incumbents.fold(gone, (acc, i) => returned(unmap(acc, i), i))")),
    ("abort-cancels-written", "EvictNoReuse", &["begin", "reserve(1)", "receive(1)", "abort(1)"],
        (r#"if (f.slot < 0) gone else if (st.slots.get(f.slot).write == "none") returned(gone, f.slot)"#,
         "if (f.slot < 0) gone else if (true) returned(gone, f.slot)")),
    ("refused-reserve-keeps-slot", "RejectOwnsNothing", &["begin", "invalidate", "reserve(1)"],
        (r#"if (res == "Reserved") claimed else setFill(st, { ...f, departed: true })"#,
         r#"if (res == "Reserved" or res == "Superseded") claimed else setFill(st, { ...f, departed: true })"#)),
    ("refused-receive-submits", "RejectOwnsNothing", &["begin", "reserve(1)", "invalidate", "receive(1)"],
        (r#"        if (res == "Submitted") { ...st, slots: st.slots.set(f.slot,"#,
         r#"        if (res != "Closed") { ...st, slots: st.slots.set(f.slot,"#)),
    ("refused-publish-displaces", "RefusalKeepsIncumbent", published!["release(0)", "begin", "reserve(2)", "receive(2)", "writeDone(1, true)", "tick", "publish(2, 1)"],
        (r#"val disposed = if (slot.write == "none") returned(gone, f.slot) else retire(gone, f.slot)"#,
         r#"val disposed = if (slot.write == "none") returned(gone, f.slot) else retire(displaced, f.slot)"#)),
    ("publish-keeps-incumbent", "OneMapping", published!["begin", "reserve(2)", "receive(2)", "writeDone(1, true)", "publish(2, 2)"],
        ("val displaced = incumbents.fold(gone, (acc, i) => unmap(acc, i))",
         "val displaced = gone")),
    ("begin-ignores-current", "OneAttempt", &["begin", "begin"],
        (r#"else if (st.fills.exists(f => not(f.revoked))) "InProgress""#,
         r#"else if (false) "InProgress""#)),
    ("return-skips-ledger", "UnitsConserved", &["begin", "reserve(1)", "abort(1)"],
        (r#"ledger: move(s.ledger, term(old.state), "free") }"#,
         "ledger: s.ledger }")),
    ("expire-ignores-deadline", "RemovalLegal", published!["release(0)", "expire"],
        ("val due = resident(st).filter(x => refs(st, x) == 1 and st.clock >= st.slots.get(x).deadline)",
         "val due = resident(st).filter(x => refs(st, x) == 1)")),
    ("expire-removes-leased", "RemovalLegal", &["begin", "reserve(1)", "receive(1)", "writeDone(0, true)", "publish(1, 1)", "tick", "expire"],
        ("val due = resident(st).filter(x => refs(st, x) == 1 and st.clock >= st.slots.get(x).deadline)",
         "val due = resident(st).filter(x => st.clock >= st.slots.get(x).deadline)")),
    ("evict-ignores-attempt", "RemovalLegal", published!["release(0)", "begin", "evict"],
        (r#"else if (replacing) "Replacing""#,
         r#"else if (false) "Replacing""#)),
    ("lookup-ignores-close", "ClosedAdmitsNothing", published!["release(0)", "close", "lookup"],
        (r#"val res = if (st.closed) "Closed" else if (found.size() == 0) "Missing""#,
         r#"val res = if (false) "Closed" else if (found.size() == 0) "Missing""#)),
];
