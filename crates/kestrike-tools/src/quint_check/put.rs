//! The PUT owner family checks `quint/put.qnt`.

use super::dispatch::{Family, Module};
use super::{Case, CaseFields, Depth, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

pub const BOUND: &str = "10";

#[rustfmt::skip]
const WITNESSES: [&str; 20] = [
    "witnessPublished", "witnessOutOfOrder", "witnessDuplicate", "witnessConflictEnded", "witnessConflictDraining",
    "witnessCancelAtAuthority", "witnessCancelDraining", "witnessDrained", "witnessDeviceErrorDraining",
    "witnessDeviceErrorEnded", "witnessRevokedAtData", "witnessRevokedAtCompletion", "witnessSuccessorBesideOldWrite",
    "witnessLateTerminalAfterSuccessor", "witnessSuccessorFailed", "witnessRevokedBehindBase",
    "witnessHeaderTerminalFirst", "witnessHeaderAtCheck", "witnessRefutedDraining", "witnessRefutedBehindWritten",
];

macro_rules! ready {
    ($($action:expr),* $(,)?) => {
        &["begin", "prepare", "data(0)", "data(1)", $($action),*]
    };
}
pub(crate) use ready;

/// `READY` leaves the three ranges submitted.
pub const READY: &[&str] = ready![];

/// `written!` marks payload ranges 1 and 2 as written before header range 0.
macro_rules! written {
    ($($action:expr),* $(,)?) => {
        ready![$($action,)* "terminal(1, true)", "terminal(2, true)", "terminal(0, true)"]
    };
}
pub(crate) use written;

/// Before the supplied actions run, both fragments have credit and owe checks, and payload ranges 1 and 2 are submitted.
macro_rules! lent {
    ($($action:expr),* $(,)?) => {
        &["begin", "prepare", "lend(0)", "lend(1)", $($action),*]
    };
}
pub(crate) use lent;

const HEADER_OWED: forms::Mutation = ("else if (whole and owing(st.owed)) {", "else if (false) {");
const REFUTED: &str =
    r#"{...st, refuted: true, stage: ending(st.ws), ev: event("check", i, ok, "Refuted", 0)}"#;

pub const SUCCESSOR: &[&str] = written!["invalidate", "sbegin", "sterminal(true)"];
#[rustfmt::skip]
pub const FAILED_HEADER: &[&str] = ready!["terminal(1, true)", "terminal(2, true)", "terminal(0, false)"];

/// Each entry pairs a case name and recipe with the predicate its final state must satisfy.
#[rustfmt::skip]
const RUNS: [(&str, &[&str], &str); 3] = [
    ("put-run-published", written![],
     r#"witnessPublished and st.stage == "ended""#),
    ("put-run-late-write-beside-successor", SUCCESSOR,
     r#"witnessLateTerminalAfterSuccessor and st.ev.reply == "Contended" and st.stage == "ended""#),
    ("put-run-failed-header", FAILED_HEADER, "witnessDeviceErrorEnded and st.published == 0"),
];

/// Each `BESIDE` recipe reaches the expected final state with the named witness false despite a matching
/// event.
#[rustfmt::skip]
const BESIDE: [(&str, &[&str], &str); 2] = [
    ("witnessDuplicate", READY, concat!(
        r#"st.ev.act == "data" and st.ev.arg == 1 and st.ev.base == 2 and not(st.repeated) and "#,
        r#"RANGES.forall(w => st.ws.get(w) == "submitted")"#,
    )),
    ("witnessCancelAtAuthority", &["begin", "prepare", "cancel"],
     r#"st.ev.reply == "Cancelled" and st.cancelled == "ready" and st.stage == "ended""#),
];

/// Each recipe exposes a violation of the named invariant after the model edit.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&str], forms::Mutation); 11] = [
    ("PublishedComplete-missing-range", "PublishedComplete", ready!["terminal(0, true)"], (
        r#"val complete = RANGES.forall(x => ws.get(x) == "written")"#,
        r#"val complete = ws.get(0) == "written""#,
    )),
    ("PublishedComplete-revoked-authority", "PublishedComplete", written!["invalidate"], (
        "else if (st.revoked) {...st, ws: ws, stage: \"ended\", ev: event(\"terminal\", w, ok, \"Contended\", 0)}\n        else {",
        "else {",
    )),
    ("PublishedComplete-credits-duplicate", "PublishedComplete", written!["data(0)"], (
        "if (st.credit.get(i) > 0) {...st, ev:",
        "if (st.credit.get(i) > 0) {...st, credit: st.credit.set(i, 2), ev:",
    )),
    ("PublishedClientBytes", "PublishedClientBytes", written!["differ(0)"], (
        r#"st' = {...st, conflict: true, stage: ending(st.ws), ev: event("differ", i, true, "ConflictingData", 0)}"#,
        r#"st' = {...st, data: st.data.set(i, 2), ev: event("differ", i, true, "ACK", 0)}"#,
    )),
    ("HeaderLast", "HeaderLast", READY, ("order: List(1, 2, 0), ev", "order: List(0, 1, 2), ev")),
    ("WriteCustody", "WriteCustody", ready!["cancel"], (
        r#"st' = {...st, stage: ending(st.ws), cancelled: st.stage, ev: event("cancel", 0, true, "Cancelled", 0)}"#,
        r#"st' = {...st, stage: "ended", cancelled: st.stage, ev: event("cancel", 0, true, "Cancelled", 0)}"#,
    )),
    ("SuccessorIsolated", "SuccessorIsolated", ready!["invalidate", "sbegin"], (
        r#"st' = {...st, succ: "writing", ev: event("sbegin", 0, true, "ACK", 1)}"#,
        r#"st' = {...st, succ: "published", published: 2, ev: event("sbegin", 0, true, "ACK", 1)}"#,
    )),
    ("HeaderLast-check-owed", "HeaderLast", &["begin", "prepare", "lend(0)", "data(1)"], HEADER_OWED),
    ("PublishedComplete-check-owed", "PublishedComplete", &[
        "begin", "prepare", "lend(0)", "data(1)", "terminal(1, true)", "terminal(2, true)", "terminal(0, true)",
    ], HEADER_OWED),
    ("PublishedComplete-refuted", "PublishedComplete", lent![
        "check(0, false)", "check(1, true)", "terminal(1, true)", "terminal(2, true)", "terminal(0, true)",
    ], (REFUTED, r#"{...st, refuted: true, owed: owed, ev: event("check", i, ok, "", 0)}"#)),
    ("WriteCustody-refuted", "WriteCustody", lent!["check(0, false)"], (
        REFUTED,
        r#"{...st, refuted: true, stage: "ended", ev: event("check", i, ok, "Refuted", 0)}"#,
    )),
];

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, "put", BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, "put")
    },
    binds_traces: Traces::None,
};

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck("put")?, forms::safety("put")?];
    for witness in WITNESSES {
        cases.push(forms::reach("put", witness)?);
    }
    for (witness, recipe, ending) in BESIDE {
        let len = recipe.len();
        let mut f = CaseFields {
            family: "put".into(),
            invariant: Some("beside".into()),
            recipe: recipe.iter().map(|&action| action.into()).collect(),
            depth: Some(Depth::from(Integer::from(len + 1))),
            extra: format!(
                "  val beside = not({witness}) and (turn == {len} implies ({ending}))\n"
            ),
            ..CaseFields::new(format!("put-beside-{witness}"))
        };
        f.settings.insert("BOUND".into(), len.to_string());
        cases.push(Case::try_from(f)?);
    }
    for (name, recipe, outcome) in RUNS {
        cases.extend(forms::directed("put", name, recipe, outcome)?);
    }
    for (name, invariant, recipe, mutation) in MUTANTS {
        let name = format!("put-mutant-{name}");
        cases.push(forms::mutant(
            "put",
            name,
            invariant,
            &[recipe],
            mutation,
            None,
        )?);
    }
    Ok(cases)
}
