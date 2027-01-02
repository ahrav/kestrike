//! The PUT owner family checks `quint/put.qnt`. The cases of a publication that waits search the model's
//! `stepWaits`.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::dispatch::{Family, Module};
use super::{Case, CaseFields, Depth, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

pub const BOUND: &str = "10";

#[rustfmt::skip]
const WITNESSES: [&str; 17] = [
    "witnessPublished", "witnessOutOfOrder", "witnessDuplicate", "witnessConflictEnded", "witnessConflictDraining",
    "witnessCancelAtAuthority", "witnessCancelDraining", "witnessDrained", "witnessDeviceErrorDraining",
    "witnessDeviceErrorEnded", "witnessRevokedAtData", "witnessRevokedAtCompletion", "witnessSuccessorBesideOldWrite",
    "witnessLateTerminalAfterSuccessor", "witnessSuccessorFailed", "witnessRevokedBehindBase",
    "witnessSuccessorBesideWaiting",
];

/// The step that adds the end of an upload revoked ahead of its READY and a publication that waits behind
/// its last write's end.
const WAITS: &str = "stepWaits";

/// Each witness is reached under [`WAITS`].
const WAITS_WITNESSES: [&str; 3] = [
    "witnessRevokedAheadOfReady",
    "witnessPublishedLater",
    "witnessRevokedBeforePublication",
];

macro_rules! ready {
    ($($action:expr),* $(,)?) => {
        &["begin", "prepare", "data(0)", "data(1)", $($action),*]
    };
}
pub(crate) use ready;

/// `READY` leaves both ranges submitted.
pub const READY: &[&str] = ready![];

#[rustfmt::skip]
pub const SUCCESSOR: &[&str] = ready!["invalidate", "sbegin", "sterminal(true)", "terminal(1, true)", "terminal(0, true)"];
pub const FAILED_HEADER: &[&str] = ready!["terminal(1, true)", "terminal(0, false)"];

/// An INVALIDATE revokes the upload ahead of its READY, a successor begins beside it, the upload ends with no
/// write and the successor publishes.
#[rustfmt::skip]
pub const REVOKED_AHEAD: &[&str] = &["begin", "invalidate", "sbegin", "endRevoked", "sterminal(true)"];

/// Each entry pairs a case name and recipe with the predicate its final state must satisfy.
#[rustfmt::skip]
const RUNS: [(&str, &[&str], &str); 6] = [
    ("put-run-published", ready!["terminal(1, true)", "terminal(0, true)"],
     r#"witnessPublished and st.stage == "ended""#),
    ("put-run-late-write-beside-successor", SUCCESSOR,
     r#"witnessLateTerminalAfterSuccessor and st.ev.reply == "Contended" and st.stage == "ended""#),
    ("put-run-failed-header", FAILED_HEADER, "witnessDeviceErrorEnded and st.published == 0"),
    ("put-run-revoked-ahead-of-ready", REVOKED_AHEAD,
     r#"st.stage == "ended" and st.succ == "published" and st.published == 2 and st.credit.get(0) == 0 and not(outstanding(st.ws))"#),
    ("put-run-published-later", ready!["terminal(1, true)", "terminalWaits(0)", "publish"],
     r#"witnessPublishedLater and st.stage == "ended""#),
    ("put-run-revoked-before-publication", ready!["terminal(1, true)", "terminalWaits(0)", "invalidate", "publish"],
     r#"witnessRevokedBeforePublication and st.stage == "ended" and st.published == 0"#),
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
const MUTANTS: [(&str, &str, &[&str], forms::Mutation); 9] = [
    ("PublishedComplete-missing-range", "PublishedComplete", ready!["terminal(0, true)"], (
        r#"val complete = RANGES.forall(x => ws.get(x) == "written")"#,
        r#"val complete = ws.get(0) == "written""#,
    )),
    ("PublishedComplete-revoked-authority", "PublishedComplete",
     ready!["invalidate", "terminal(1, true)", "terminal(0, true)"], (
        "else if (st.revoked) {...st, ws: ws, stage: \"ended\", ev: event(\"terminal\", w, ok, \"Contended\", 0)}\n        else {",
        "else {",
    )),
    ("PublishedComplete-credits-duplicate", "PublishedComplete",
     ready!["data(0)", "terminal(1, true)", "terminal(0, true)"], (
        "if (st.credit.get(i) > 0) {...st, ev:",
        "if (st.credit.get(i) > 0) {...st, credit: st.credit.set(i, 2), ev:",
    )),
    ("PublishedClientBytes", "PublishedClientBytes", ready!["differ(0)", "terminal(1, true)", "terminal(0, true)"], (
        r#"st' = {...st, conflict: true, stage: ending(st.ws), ev: event("differ", i, true, "ConflictingData", 0)}"#,
        r#"st' = {...st, data: st.data.set(i, 2), ev: event("differ", i, true, "ACK", 0)}"#,
    )),
    ("HeaderLast", "HeaderLast", READY, ("order: List(1, 0), ev", "order: List(0, 1), ev")),
    ("WriteCustody", "WriteCustody", ready!["cancel"], (
        r#"st' = {...st, stage: ending(st.ws), cancelled: st.stage, ev: event("cancel", 0, true, "Cancelled", 0)}"#,
        r#"st' = {...st, stage: "ended", cancelled: st.stage, ev: event("cancel", 0, true, "Cancelled", 0)}"#,
    )),
    ("SuccessorIsolated", "SuccessorIsolated", ready!["invalidate", "sbegin"], (
        r#"st' = {...st, succ: "writing", ev: event("sbegin", 0, true, "ACK", 1)}"#,
        r#"st' = {...st, succ: "published", published: 2, ev: event("sbegin", 0, true, "ACK", 1)}"#,
    )),
    ("GrantNeedsStandingRecord", "GrantNeedsStandingRecord", &["begin", "invalidate", "prepare"], (
        r#"tick, st.stage == "authority", not(st.revoked),"#,
        r#"tick, st.stage == "authority","#,
    )),
    ("PublishedComplete-publishes-behind-a-revocation", "PublishedComplete",
     ready!["terminal(1, true)", "terminalWaits(0)", "invalidate", "publish"], (
        "st' = if (st.revoked) {...st, stage: \"ended\", ev: event(\"publish\", 0, true, \"Contended\", 0)}\n      else {...st, stage: \"ended\", published: 1,",
        "st' = {...st, stage: \"ended\", published: 1,",
    )),
];

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, "put", BOUND, grouped),
    argv: |case, quint, directory, port, _| argv(case, quint, directory, port),
    binds_traces: Traces::None,
};

/// A case that names [`WAITS`] searches it; every other case takes the family's command, which passes no
/// other step.
fn argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    match (f.step.as_deref(), f.invariant.as_deref()) {
        (Some(WAITS), Some(invariant)) => Ok(forms::verify_argv(
            quint,
            directory,
            port,
            "putCase",
            invariant,
            Some(WAITS),
        )),
        _ => forms::instance_argv(case, quint, directory, port, "put"),
    }
}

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
    let mut waits = forms::safety("put")?.fields().clone();
    waits.name.push_str("-waits");
    waits.step = Some(WAITS.into());
    cases.push(Case::try_from(waits)?);
    for witness in WAITS_WITNESSES {
        let mut f = forms::reach("put", witness)?.fields().clone();
        f.step = Some(WAITS.into());
        cases.push(Case::try_from(f)?);
    }
    Ok(cases)
}
