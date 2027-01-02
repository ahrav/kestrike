//! The cases of the PUT, fill and read lifecycle model.

use super::case::{Case, Settings, mutation, pairs, violation, with};

#[rustfmt::skip]
pub(super) const PUT_ACTIONS: &[&str] = &["CBegin", "CAuthority", "CPrepare", "CReady", "CSupply", "CSend", "CNicReturn",
               "CAck", "CResult", "CClose", "OBegin", "OPrepare", "OData", "OSubmit", "OPublish",
               "DTerminal", "Done"];
#[rustfmt::skip]
pub(super) const ENDING_ACTIONS: &[&str] = &["CCancel", "CExpire", "CError", "CAbandon", "OFail", "OTimeout", "ODrain"];
const CLAIM: &[&str] = &["OClaim"];
const LEAVE: &[&str] = &["CLeave"];
#[rustfmt::skip]
pub(super) const READ_ACTIONS: &[&str] = &["RAdmit", "RIssue", "RTerminal", "RChunk", "RDone"];

pub(super) fn lifecycle(
    name: &str,
    settings: &[(String, String)],
    also: &[&str],
    coverage: Option<&[&str]>,
) -> Case {
    let mut covered = coverage.map_or_else(
        || [PUT_ACTIONS, ENDING_ACTIONS, CLAIM, LEAVE].concat(),
        <[&str]>::to_vec,
    );
    covered.extend_from_slice(also);
    Case {
        settings: settings.to_vec(),
        ..Case::new(
            name,
            "Lifecycle.cfg",
            "LifecycleMC",
            "Lifecycle.tla",
            &covered,
        )
    }
}

#[rustfmt::skip]
pub(super) fn cases() -> Vec<Case> {
    let none = Settings::new();
    let three = pairs(&[("Ranges", "{0, 1, 2}"), ("Cover", "EachRange"), ("Conflicts", "TRUE")]);
    let zero = pairs(&[("Frags", "{}"), ("Ranges", "{0}"), ("Get", "TRUE")]);
    let revocation = pairs(&[("Successor", "TRUE")]);
    let loss = pairs(&[("Loss", "TRUE"), ("Stops", "TRUE"), ("Unproven", "TRUE")]);
    let read = pairs(&[("Get", "TRUE"), ("Successor", "TRUE")]);
    let expiry = pairs(&[("Expiry", "TRUE")]);
    let early = pairs(&[("Early", "1")]);
    let early_one = pairs(&[("Early", "1"), ("Frags", "{1}")]);
    let early_revocation = pairs(&[("Early", "1"), ("Successor", "TRUE")]);
    let mut all = vec![
        lifecycle("put", &none, &[], None),
        lifecycle("put-three-ranges", &three, &["NConflict"], None),
        lifecycle("put-zero-bytes", &zero, &[], Some(&[&["CBegin", "CPrepare", "CReady", "CResult",
                                                        "OClaim", "OPublish", "OSubmit", "DTerminal", "Done"][..],
                                                      READ_ACTIONS].concat())),
        lifecycle("put-revocation", &revocation, &["OInvalidate", "SBegin", "SFail", "SPublish"], None),
        lifecycle("put-loss-and-stop", &loss, &["OLose", "DStop"], None),
        lifecycle("put-and-get", &read, &[READ_ACTIONS, &["SPublish"]].concat(), None),
        lifecycle("put-result-expiry", &expiry, &["OExpire"], None),
        lifecycle("put-early", &early, &["OKeep", "OReturn"], None),
        lifecycle("put-early-one-fragment", &early_one, &["OKeep", "OReturn"], None),
        lifecycle("put-early-past-the-window", &pairs(&[("Early", "2")]), &["OKeep", "OReturn"], None),
        lifecycle("put-early-revocation", &early_revocation, &["OKeep", "OReturn", "OInvalidate", "SBegin", "SFail", "SPublish"], None),
    ];
    let violations: [(&str, &Settings); 22] = [
        ("NoPublication", &none), ("NoFailure", &none), ("NoUnknownPublication", &none),
        ("NoPublishedAfterCancel", &none), ("NoFullReceiptWithHeldWrite", &none), ("NoConflict", &three),
        ("NoLateOldWrite", &revocation), ("NoSuccessorPublication", &revocation),
        ("NoCancelWithTwoReads", &read), ("NoCompleteRead", &read), ("NoReadBesideUpload", &read),
        ("NoLossAfterSubmit", &loss), ("NoHeldStop", &loss), ("NoHeldUnknown", &none),
        ("NoLateCancel", &none), ("NoResultWithNoReady", &early_one), ("NoHeldAdmitted", &early),
        ("NoLateResultWithNoReady", &early_one), ("NoCancelledResultWithNoReady", &early_one),
        ("NoHeldTimeout", &early_one), ("NoHeldRevoked", &early_revocation),
        ("NoPublication-zero-bytes", &with(&zero, &[("Get", "FALSE")])),
    ];
    for (case, settings) in violations {
        let name = case.strip_suffix("-zero-bytes").unwrap_or(case);
        all.push(Case { extra: format!("INVARIANT {name}\n"), expected: violation(name), ..lifecycle(case, settings, &[], None) });
    }
    let deep = with(&zero, &[("Chunks", "9"), ("Ahead", "7")]);
    let read_only = [&["CBegin", "CPrepare", "CReady", "CResult", "OClaim", "OPublish", "OSubmit", "DTerminal", "Done"][..], READ_ACTIONS].concat();
    all.push(lifecycle("get-seven-ahead", &deep, &[], Some(&read_only)));
    for (case, name) in [("NoFullRead-seven-ahead", "NoFullRead"), ("NoCompleteRead-seven-ahead", "NoCompleteRead")] {
        all.push(Case { extra: format!("INVARIANT {name}\n"), expected: violation(name), ..lifecycle(case, &deep, &[], None) });
    }
    all.push(Case { invariant: Some("ReadHeld".to_owned()), expected: violation("ReadHeld"),
                    mutation: mutation("r.issued - r.chunks < 1 + Ahead", "r.issued - r.chunks < 2 + Ahead"),
                    ..lifecycle("ninth-command", &deep, &[], None) });
    all.push(Case { spec: "FairSpec".to_owned(), liveness: true, extra: "PROPERTIES Drains ReadDrains\n".to_owned(),
                    ..lifecycle("live-drain-seven-ahead", &with(&deep, &[("Stops", "TRUE")]), &[], Some(&[&read_only[..], &["DStop"]].concat())) });
    let drain = pairs(&[("Get", "TRUE"), ("Stops", "TRUE")]);
    let patient = pairs(&[("Deadlines", "FALSE"), ("WriteFaults", "FALSE")]);
    all.push(Case { spec: "FairSpec".to_owned(), liveness: true,
                    extra: "PROPERTIES Decides Drains ReadDrains Releases\n".to_owned(),
                    ..lifecycle("live-drain", &drain, &[READ_ACTIONS, &["DStop"]].concat(), None) });
    all.push(Case { spec: "FairSpec".to_owned(), liveness: true,
                    extra: "PROPERTY Publishes\n".to_owned(), ..lifecycle("live-publish", &patient, CLAIM, Some(PUT_ACTIONS)) });
    all.push(Case { spec: "FairSpec".to_owned(), liveness: true, extra: "PROPERTY Publishes\n".to_owned(),
                    ..lifecycle("live-publish-early", &with(&patient, &[("Early", "1")]), &["OClaim", "OKeep", "OReturn"], Some(PUT_ACTIONS)) });
    let temporal: [(&str, &Settings, &str, &str); 4] = [
        ("stalled-supplier", &patient, "StalledSpec", "Publishes"),
        ("result-expiry", &with(&patient, &[("Expiry", "TRUE")]), "FairSpec", "Publishes"),
        ("retained-unknown", &pairs(&[("Expiry", "TRUE")]), "NoAbandonSpec", "Releases"),
        ("unproven-stop", &pairs(&[("Stops", "TRUE"), ("Unproven", "TRUE")]), "FairSpec", "Drains"),
    ];
    for (name, settings, spec, prop) in temporal {
        all.push(Case { spec: spec.to_owned(), liveness: true, extra: format!("PROPERTY {prop}\n"),
                        expected: format!("Error: Temporal property {prop} was violated."),
                        ..lifecycle(name, settings, &[], None) });
    }
    let mutations: [(&str, &Settings, &str, &str, &str); 16] = [
        ("publish-missing-range", &none, "PublishedComplete",
         "Complete == \\A w \\in Ranges : ws[1][w] = \"written\"", "Complete == ws[1][0] = \"written\""),
        ("duplicate-credit", &none, "PublishedComplete",
         "ELSE /\\ o.data[m.i] # m.v /\\ ~o.conflict /\\ o' = [o EXCEPT !.conflict = TRUE]",
         "ELSE /\\ o' = [o EXCEPT !.credit[m.i] = 2]"),
        ("later-copy-replaces-bytes", &three, "PublishedClientBytes",
         "ELSE /\\ o.data[m.i] # m.v /\\ ~o.conflict /\\ o' = [o EXCEPT !.conflict = TRUE]",
         "ELSE /\\ o.data[m.i] # m.v /\\ ~o.conflict /\\ o' = [o EXCEPT !.data[m.i] = m.v]"),
        ("publish-revoked", &revocation, "PublishedComplete",
         "/\\ o.stage = \"ready\" /\\ Complete /\\ ~o.conflict /\\ ~o.revoked /\\ ~o.lost",
         "/\\ o.stage = \"ready\" /\\ Complete /\\ ~o.conflict /\\ ~o.lost"),
        ("publish-lost", &loss, "PublishedComplete",
         "/\\ o.stage = \"ready\" /\\ Complete /\\ ~o.conflict /\\ ~o.revoked /\\ ~o.lost",
         "/\\ o.stage = \"ready\" /\\ Complete /\\ ~o.conflict /\\ ~o.revoked"),
        ("unverified-chunk", &read, "ChunksVerified",
         "/\\ r.phase = \"reading\" /\\ (r.chunks + 1) \\in r.done",
         "/\\ r.phase = \"reading\" /\\ r.chunks < Chunks"),
        ("chunk-after-done", &read, "OneDone",
         "/\\ r.phase = \"reading\" /\\ (r.chunks + 1) \\in r.done",
         "/\\ r.phase # \"idle\" /\\ (r.chunks + 1) \\in r.done"),
        ("receipt-as-publication", &none, "PublishedNeedsResult",
         "!.phase = IF base = N THEN \"received\" ELSE @])",
         "!.phase = IF base = N THEN \"received\" ELSE @, !.outcome = IF base = N THEN \"Published\" ELSE @])"),
        ("unknown-as-failure", &none, "FailedMeansUnpublished",
         "!.outcome = IF c.handed THEN \"Unknown\" ELSE \"NotStarted\"",
         "!.outcome = IF c.handed THEN \"Failed\" ELSE \"NotStarted\""),
        ("early-source-reuse", &none, "SourceCustody",
         "/\\ ~Retained(u, i) /\\ i \\notin u.nic THEN", "/\\ ~Retained(u, i) THEN"),
        ("data-after-end", &none, "NoDataAfterEnd",
         "/\\ ~Retained(u, i) /\\ i \\notin u.nic THEN", "/\\ ~(i > u.base) /\\ i \\notin u.nic THEN"),
        ("early-write-release", &none, "WriteCustody",
         "/\\ o.stage = \"draining\" /\\ Writing(1) = {}", "/\\ o.stage = \"draining\""),
        ("credit-ahead-of-admission", &early, "CreditBehindAdmission",
         "OData ==\n    /\\ o.stage = \"ready\"", "OData ==\n    /\\ o.stage \\in {\"claiming\", \"ready\"}"),
        ("held-behind-the-end", &early, "HeldGoesBack",
         "\"draining\" ELSE \"ended\", !.kept = {}]", "\"draining\" ELSE \"ended\"]"),
        ("supply-past-the-count", &early, "SupplyWithinCount",
         "\\/ c.phase = \"prepared\" /\\ i <= Early", "\\/ c.phase = \"prepared\" /\\ Early > 0"),
        ("late-write-ends-successor", &revocation, "SuccessorIsolated",
         "/\\ dev' = dev \\ {x} /\\ ws' = [ws EXCEPT ![x.s][x.w] = res]",
         concat!("/\\ dev' = (dev \\ {x}) \\ {[s |-> 2, w |-> x.w]}\n",
         "        /\\ ws' = [ws EXCEPT ![x.s][x.w] = res, ![2][x.w] = IF o.succ # \"none\" THEN res ELSE @]")),
    ];
    for (name, settings, invariant, old, new) in mutations {
        all.push(Case { invariant: Some(invariant.to_owned()), mutation: mutation(old, new),
                        expected: violation(invariant), ..lifecycle(name, settings, &[], None) });
    }
    all.push(Case { expected: "Error: Action property ClosedIsFinal is violated.".to_owned(),
                    mutation: mutation("/\\ ~c.closed /\\ [t |-> \"RESULT\"] \\in net", "/\\ [t |-> \"RESULT\"] \\in net"),
                    ..lifecycle("result-after-close", &none, &[], None) });
    all.push(Case { invariant: Some("TypeOK".to_owned()), expected: violation("TypeOK"),
                    mutation: mutation("!.phase = \"reading\", !.ver = store.s]", "!.phase = \"reading\", !.ver = store.s + 7]"),
                    ..lifecycle("untyped-read-version", &read, &[], None) });
    all
}
