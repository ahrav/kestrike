//! Window cases bound each reach case at sixteen actions, check twelve directed runs and add one
//! mutant for each listed invariant. The cases of a caller that lends its memory search the model's
//! `stepInto`, check one more run and add the four mutants of [`LENT_MUTANTS`]. The cases of an object
//! of no byte search the model's `stepEmpty`, check [`EMPTY_RUN`] and add [`EMPTY_MUTANT`].

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "window";
const BOUND: &str = "16";

#[rustfmt::skip]
const WITNESSES: [&str; 60] = [
    "witnessGet", "witnessAck", "witnessCancelFrame", "witnessRefused", "witnessNothingDue", "witnessGrantAck",
    "witnessFinalAck", "witnessFinalAckRefused", "witnessFinalAckHeld", "witnessGapWait", "witnessFinalAckAtOnce",
    "witnessFinalAckAgain", "witnessUnnamed", "witnessOpen", "witnessHandOverDropsAck",
    "witnessHandOverDropsRecord", "witnessNextGet", "witnessNextGetRefused", "witnessNextGetHeld",
    "witnessSuperseded", "witnessLateAck", "witnessOlderAck", "witnessReplayedAck", "witnessResend",
    "witnessResendLost", "witnessResendUnnamed",
    "witnessSecondRung", "witnessExpired", "witnessBound", "witnessBoundAboveBase",
    "witnessTooLarge", "witnessHeld", "witnessGap", "witnessDuplicate", "witnessBelowBase", "witnessAtGrant",
    "witnessOtherManifest", "witnessHeldBack", "witnessComplete", "witnessMissing", "witnessPressure",
    "witnessFailed", "witnessIncomplete", "witnessErrorIgnored", "witnessCancelled", "witnessCancelledExposed",
    "witnessTaken", "witnessTakeNone", "witnessTakenAfterComplete", "witnessRelease",
    "witnessReleaseAfterClose", "witnessClosed", "witnessCloseWaitsForCancel", "witnessClosedOwing",
    "witnessRetryGet", "witnessRetryAck", "witnessDeadline", "witnessDeadlineExposed", "witnessSessionEnd",
    "witnessSessionEndKeeps",
];

/// The step of a caller that lends its memory, and the bound of the safety search under it.
const INTO: &str = "stepInto";
const INTO_BOUND: &str = "14";

/// Each witness is reached under [`INTO`].
#[rustfmt::skip]
const LENT_WITNESSES: [&str; 5] = [
    "witnessCopied", "witnessCleared", "witnessDroppedCleared", "witnessPairAimed", "witnessCopiedTaken",
];

/// Two frames are checked together: fragment 0 binds `A` and is held as copied, and the frame of fragment 1
/// fails its check. A second frame of fragment 1 passes, and the application takes both fragments.
const LENT_RUN: (&str, &[&str], &str) = (
    "window-run-copied",
    &[
        "poll(true)",
        r#"copy(0, "A", true)"#,
        r#"copy(1, "A", false)"#,
        r#"verdict(0, "A", true)"#,
        r#"verdict(1, "A", false)"#,
        r#"copy(1, "A", true)"#,
        r#"verdict(1, "A", true)"#,
        "take",
        "take",
    ],
    r#"r.handed == 2 and r.copied == Set(0, 1) and r.aimed == Set() and r.dest.get(0) == "A" and r.dest.get(1) == "A" and r.dest.get(2) == """#,
);

/// The step that adds the answer to the GET of an object of no byte.
const EMPTY: &str = "stepEmpty";

/// Each witness is reached under [`EMPTY`].
const EMPTY_WITNESSES: [&str; 3] = ["witnessEmpty", "witnessEmptyDropped", "witnessEmptyAgain"];

/// The GET leaves and a frame of no fragment completes the request with nothing held. A second such frame
/// names the kept record, whose final ACK then reaches the owner.
const EMPTY_RUN: (&str, &[&str], &str) = (
    "window-run-empty",
    &["poll(true)", "empty", "empty", "poll(true)"],
    r#"r.outcome == "Complete" and r.manifest == "Empty" and r.base == 0 and r.held.keys() == Set() and w.kept == "sent" and w.record == "ack""#,
);

/// A frame of no fragment completes a request whose manifest a fragment bound.
const EMPTY_MUTANT: (&str, &str, &[&str], forms::Mutation) = (
    "window-mutant-empty-frame-completes-a-bound-request",
    "CompleteNeedsAll",
    &["poll(true)", r#"data(0, "A")"#, "empty"],
    (
        "val fits = live(r) and undecided(r) and not(bound(r))",
        "val fits = live(r) and undecided(r)",
    ),
);

/// Each mutant names the invariant that rejects it.
#[rustfmt::skip]
const LENT_MUTANTS: [(&str, &str, &[&str], forms::Mutation); 4] = [
    ("window-mutant-dropped-frame-leaves-its-bytes", "DroppedLeavesZeros",
        &[r#"copy(0, "A", false)"#, r#"verdict(0, "A", false)"#],
        (r#"else {...read, dest: s.dest.set(i, "")}"#, "else read")),
    ("window-mutant-copied-ahead-of-the-verdict", "CopiedHoldsItsManifest",
        &[r#"copy(0, "A", false)"#],
        ("aimed: r.aimed.union(Set({idx: i, tag: m, ok: ok})),",
         "aimed: r.aimed.union(Set({idx: i, tag: m, ok: ok})), copied: r.copied.union(Set(i)),")),
    ("window-mutant-range-of-a-held-fragment-lent", "GoodRangeStays",
        &[r#"copy(1, "A", true)"#, r#"verdict(1, "A", true)"#, r#"copy(1, "A", false)"#],
        ("all {tock, aims, not(has(r, i)), r.aimed.size() < 2,", "all {tock, aims, r.aimed.size() < 2,")),
    ("window-mutant-one-range-lent-to-two-frames", "CopiedHoldsItsManifest",
        &[r#"copy(0, "A", true)"#, r#"copy(0, "A", false)"#, r#"verdict(0, "A", true)"#],
        ("r.aimed.size() < 2, r.aimed.forall(a => a.idx != i), w' = w,", "r.aimed.size() < 2, w' = w,")),
];

/// The GET, then fragments 0 and 1 of manifest `A`, the first of which binds it.
const WINDOW_A: &[&str] = &["poll(true)", r#"data(0, "A")"#, r#"data(1, "A")"#];

/// The window of `A` released by one fragment, the raised grant sent and the last fragment received, which
/// decides `Complete`.
const LAST_A: &[&str] = &["take", "release(0)", "poll(true)", r#"data(2, "A")"#];

/// The first poll waits out the gap; the link holds the final ACK on the second.
const ACK_HELD: &[&str] = &["poll(true)", "pollHeld"];

/// The request retires, the client admits the slot's next request and a poll hands its GET over.
const NEXT_GET: &[&str] = &["close", "open", "poll(true)"];

/// Two polls find nothing due; the link loses the owner's retry frame.
const RUNG_LOST: &[&str] = &["poll(true)", "poll(true)", "resend(false)"];

/// A recipe is the concatenation of its parts.
type Parts = &'static [&'static [&'static str]];

#[rustfmt::skip]
const RUNS: [(&str, Parts, &str); 12] = [
    ("window-run-complete",
        &[WINDOW_A, LAST_A, &["take", "take", "release(1)", "release(2)", "close", "poll(true)", "poll(true)"]],
        r#"r.closed and r.outcome == "Complete" and r.handed == 3 and r.granted == 3 and w.record == "ack" and w.age == 2 and w.lost == 0"#),
    ("window-run-boundAboveBase",
        &[&["poll(true)", r#"data(1, "A")"#, r#"data(0, "B")"#, "take", r#"data(0, "A")"#, "take", "take"]],
        r#"r.handed == 2 and r.base == 2 and not(r.foreign) and r.seenTo == 2 and r.manifest == "A""#),
    ("window-run-incomplete",
        &[&["poll(true)", r#"data(0, "A")"#, "take", r#"error("Missing")"#, "close"]],
        r#"r.closed and r.outcome == "Incomplete" and r.handed == 1"#),
    ("window-run-cancel",
        &[&["poll(true)", r#"data(0, "A")"#, "cancel", "take", "close", "poll(true)", "close"]],
        r#"r.closed and r.outcome == "Failed" and r.handed == 0"#),
    ("window-run-otherManifest",
        &[&["poll(true)", r#"data(0, "A")"#, r#"data(1, "B")"#, r#"data(1, "Big")"#, r#"data(1, "A")"#, "take",
            "take", "release(0)", "release(1)", "poll(true)", r#"data(2, "A")"#]],
        r#"r.outcome == "Complete" and r.manifest == "A" and r.granted == 4 and r.base == 3"#),
    ("window-run-deadline",
        &[&["poll(true)", r#"data(1, "A")"#, "retry", "poll(true)", "deadline", "poll(true)", "close"]],
        r#"r.closed and r.outcome == "Failed" and r.ev.res == "true""#),
    ("window-run-finalAckRefused",
        &[WINDOW_A, LAST_A, &["poll(true)", "poll(false)", "close", "poll(true)"]],
        r#"r.closed and w.record == "ack" and w.kept == "sent" and w.lost == 1 and w.age == 3"#),
    ("window-run-nextGet",
        &[WINDOW_A, LAST_A, NEXT_GET],
        r#"w.record == "get" and w.kept == "" and w.next == "bound" and w.age == 1 and w.lost == 0"#),
    ("window-run-ackBetween",
        &[WINDOW_A, LAST_A, &["close", "open", "poll(false)", "poll(true)", "poll(true)"]],
        r#"w.record == "ack" and w.ack.reached == "former" and w.kept == "" and w.next == "bound" and w.age == 2 and w.lost == 1"#),
    ("window-run-ackLost",
        &[WINDOW_A, LAST_A, ACK_HELD, &["resend(true)", "poll(true)"]],
        r#"w.record == "ack" and w.rung == 1 and w.lost == 1 and w.age == 3"#),
    ("window-run-ladder",
        &[WINDOW_A, LAST_A, ACK_HELD, &["resend(false)"], RUNG_LOST, &["poll(true)", "poll(true)", "resend(true)"]],
        r#"r.ev.res == "expired" and w.record == "ladder" and w.rung == 2 and w.lost == 3 and w.age == 6"#),
    ("window-run-olderAck",
        &[WINDOW_A, LAST_A, ACK_HELD, NEXT_GET, &["arrive"]],
        r#"r.ev.res == "older" and w.record == "get" and w.next == "bound" and w.ack == {names: "former", reached: ""}"#),
];

/// Each mutant's first field is the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, Parts, forms::Mutation); 10] = [
    ("InWindow", &[&["poll(true)", r#"data(2, "A")"#]],
        ("val fits = undecided(r) and i >= r.base and i < r.granted and",
         "val fits = undecided(r) and i >= r.base and i <= r.granted and")),
    ("BoundManifest", &[&[r#"data(0, "A")"#, r#"data(1, "B")"#]],
        ("(not(bound(r)) or r.manifest == m)", "true")),
    ("InOrder", &[&[r#"data(0, "A")"#, "take"]],
        ("leases: r.leases.union(Set(r.handed)),", "leases: r.leases.union(Set(r.base)),")),
    ("CompleteNeedsAll", &[&[r#"data(0, "A")"#], LAST_A],
        ("if (undecided(s) and bound(s) and s.base == N)", "if (undecided(s) and bound(s) and s.seenTo == N)")),
    ("ExposedIsIncomplete", &[&[r#"data(0, "A")"#, "take", r#"error("Failed")"#]],
        (r#"outcome: if (s.handed > 0) "Incomplete" else outcome, cancelDue: cancel,"#,
         "outcome: outcome, cancelDue: cancel,")),
    ("SlotFreeAtOutcome", &[WINDOW_A, LAST_A, &["close"]],
        (r#"not(undecided(r)) and r.cancelDue == "")"#, r#"not(undecided(r)) and r.cancelDue == "" and not(owes(w)))"#)),
    ("ClosedOwesOneAck", &[WINDOW_A, LAST_A, NEXT_GET],
        (r#"{...k, next: "handed", kept: ""}"#, r#"{...k, next: "handed"}"#)),
    ("RecordEndsInBound", &[WINDOW_A, LAST_A, &["poll(true)", "poll(true)"]],
        (r#"kept: if (t.kept == "waiting") "due" else t.kept"#, "kept: t.kept")),
    ("RecordEndsInLadder", &[WINDOW_A, LAST_A, ACK_HELD, &["resend(true)", "poll(true)", "poll(true)", "resend(true)"]],
        (r#"if (k.kept == "") k else {...k, kept: "due"}"#, "k")),
    ("AckNamesItsGet", &[WINDOW_A, LAST_A, ACK_HELD, NEXT_GET, &["arrive"]],
        (r#"if (holder(k) == names) holder(k) else """#, "holder(k)")),
];

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for witness in WITNESSES {
        let mut f = forms::reach(FAMILY_NAME, witness)?.fields().clone();
        f.settings.insert("BOUND".into(), BOUND.into());
        cases.push(Case::try_from(f)?);
    }
    for (name, parts, outcome) in RUNS {
        cases.extend(forms::directed(
            FAMILY_NAME,
            name,
            &parts.concat(),
            outcome,
        )?);
    }
    for (invariant, parts, mutation) in MUTANTS {
        let name = format!("{FAMILY_NAME}-mutant-{invariant}");
        cases.push(forms::mutant(
            FAMILY_NAME,
            name,
            invariant,
            parts,
            mutation,
            None,
        )?);
    }
    let mut lent = forms::safety(FAMILY_NAME)?.fields().clone();
    lent.name.push_str("-lent");
    lent.step = Some(INTO.into());
    lent.settings.insert("BOUND".into(), INTO_BOUND.into());
    cases.push(Case::try_from(lent)?);
    for witness in LENT_WITNESSES {
        let mut f = forms::reach(FAMILY_NAME, witness)?.fields().clone();
        f.step = Some(INTO.into());
        f.settings.insert("BOUND".into(), BOUND.into());
        cases.push(Case::try_from(f)?);
    }
    let (name, recipe, outcome) = LENT_RUN;
    cases.extend(forms::directed(FAMILY_NAME, name, recipe, outcome)?);
    for (name, invariant, recipe, mutation) in LENT_MUTANTS {
        cases.push(forms::mutant(
            FAMILY_NAME,
            name.into(),
            invariant,
            &[recipe],
            mutation,
            None,
        )?);
    }
    let mut empty = forms::safety(FAMILY_NAME)?.fields().clone();
    empty.name.push_str("-empty");
    empty.step = Some(EMPTY.into());
    cases.push(Case::try_from(empty)?);
    for witness in EMPTY_WITNESSES {
        let mut f = forms::reach(FAMILY_NAME, witness)?.fields().clone();
        f.step = Some(EMPTY.into());
        cases.push(Case::try_from(f)?);
    }
    let (name, recipe, outcome) = EMPTY_RUN;
    cases.extend(forms::directed(FAMILY_NAME, name, recipe, outcome)?);
    let (name, invariant, recipe, mutation) = EMPTY_MUTANT;
    cases.push(forms::mutant(
        FAMILY_NAME,
        name.into(),
        invariant,
        &[recipe],
        mutation,
        None,
    )?);
    Ok(cases)
}

/// A case that names [`INTO`] or [`EMPTY`] searches it; every other case takes the family's command,
/// which passes no other step.
fn argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    match (f.step.as_deref(), f.invariant.as_deref()) {
        (Some(step), Some(invariant)) if step == INTO || step == EMPTY => {
            let main = format!("{FAMILY_NAME}Case");
            Ok(forms::verify_argv(
                quint,
                directory,
                port,
                &main,
                invariant,
                Some(step),
            ))
        }
        _ => forms::instance_argv(case, quint, directory, port, FAMILY_NAME),
    }
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| argv(case, quint, directory, port),
    binds_traces: Traces::None,
};
