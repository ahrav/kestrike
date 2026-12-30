//! Each case of the device identity model checks `DeviceMC` against a configuration generated from
//! `Device.cfg`.

use super::case::{Case, Settings, mutation, owned, pairs, violation};

#[rustfmt::skip]
pub(super) const DEVICE_ACTIONS: &[&str] = &["Attach", "Draw", "Resume", "Format", "Commit", "Admit", "RefuseOther", "RefuseBlank",
                  "Save", "Serve", "Stop", "OldFormat", "OldSave", "LateFormat", "Substitute", "Return",
                  "Decide", "Succeed", "Lose", "Done"];
#[rustfmt::skip]
pub(super) const DEVICE_PARTS: &str = concat!("INVARIANTS EnrollsOneDevice RecordNotBelowEnrolled BlankNeverServed LowerRootsNeverServed\n",
                "INVARIANT LabelRootNeverRefused\n",
                "PROPERTY CommitAfterBothRoots\n");

pub(super) fn device(name: &str, settings: &[(String, String)], coverage: Option<&[&str]>) -> Case {
    Case {
        settings: settings.to_vec(),
        ..Case::new(
            name,
            "Device.cfg",
            "DeviceMC",
            "Device.tla",
            coverage.unwrap_or(DEVICE_ACTIONS),
        )
    }
}

/// Each violation case names in `ends` the action that takes its counterexample's last step. The kept
/// label and the dropped version condition each run twice, against two invariants their mutant
/// violates by different traces.
#[rustfmt::skip]
pub(super) fn cases() -> Vec<Case> {
    let none = Settings::new();
    let mut all = vec![
        Case { extra: DEVICE_PARTS.to_owned(), ..device("device", &none, None) },
        Case { invariant: Some("TypeOK".to_owned()),
               ..device("device-old-serve", &pairs(&[("PredecessorEnded", "FALSE")]), Some(&[DEVICE_ACTIONS, &["OldServe"]].concat())) },
    ];
    for (case, last) in [("DevNoOtherUnderPending", "RefuseOther"), ("DevNoOtherUnderCommitted", "RefuseOther"),
                         ("DevNoBlankDevice", "RefuseBlank"), ("DevNoReplacementServed", "Serve"),
                         ("DevNoSupersededRefusal", "RefuseOther"), ("DevNoRedrawnLabel", "Draw"),
                         ("DevNoLastGeneration", "Succeed")] {
        all.push(Case { extra: format!("INVARIANT {case}\n"), expected: violation(case), ends: owned(&[last]),
                        ..device(case, &none, Some(&[])) });
    }
    for (case, last) in [("DevNoOtherUnderNoLabel", "RefuseOther"), ("DevNoRaceLoss", "Lose"),
                         ("DevNoLateRootAdmitted", "Admit")] {
        all.push(Case { extra: format!("PROPERTY {case}\n"),
                        expected: format!("Error: Action property {case} is violated."), ends: owned(&[last]),
                        ..device(case, &none, Some(&[])) });
    }
    let compare = "    /\\ rec.label = \"committed\" /\\ Carries(own.dev)\n";
    let kept_label = ("label |-> \"none\", id |-> 0, ver |-> rec.ver + 1]", "label |-> rec.label, id |-> rec.id, ver |-> rec.ver + 1]");
    let whole_label = ("    /\\ rec' = [gen |-> dec[k].gen + 1, label |-> \"none\", id |-> 0, ver |-> rec.ver + 1]",
                       "    /\\ rec' = [gen |-> dec[k].gen + 1, label |-> rec.label, id |-> rec.id, ver |-> rec.ver + 1]");
    let no_version = ("    /\\ dec[k].on\n    /\\ dec[k].ver = rec.ver\n", "    /\\ dec[k].on\n");
    let mutations: [(&str, &str, &str, (&str, &str)); 9] = [
        ("open-skips-label-compare", "SupersededNeverServed", "Serve",
         (compare, "    /\\ rec.label = \"committed\" /\\ Valid(own.dev) # {}\n")),
        ("open-admits-blank-device", "BlankNeverServed", "Serve",
         (compare, "    /\\ rec.label = \"committed\" /\\ (Carries(own.dev) \\/ Valid(own.dev) = {})\n")),
        ("open-refuses-late-root", "LabelRootNeverRefused", "RefuseOther",
         ("Carries(d) == Valid(d) = {rec.id} \\/ Outranks(d)\n", "Carries(d) == Valid(d) = {rec.id}\n")),
        ("successor-keeps-label", "ReplacementIsNewGeneration", "Serve", kept_label),
        ("kept-label-serves-old-state", "ServedWhereWritten", "Serve", whole_label),
        ("successor-without-version", "RecordNotBelowEnrolled", "Succeed", no_version),
        ("stale-successor-enrolls-twice", "EnrollsOneDevice", "Commit", no_version),
        ("attach-keeps-old-tenure", "LowerRootsNeverServed", "Serve",
         ("    /\\ old' = {t \\in old : t.dev # mount}\n", "    /\\ old' = old\n")),
        ("provider-statement-false", "ServedWhereWritten", "OldServe", ("    /\\ ~PredecessorEnded\n", "")),
    ];
    for (name, invariant, last, (old, new)) in mutations {
        all.push(Case { invariant: Some(invariant.to_owned()), mutation: mutation(old, new), expected: violation(invariant),
                        ends: owned(&[last]), ..device(name, &none, Some(&[])) });
    }
    all.push(Case { invariant: Some("TypeOK".to_owned()), extra: "PROPERTY CommitAfterBothRoots\n".to_owned(),
                    mutation: mutation("    /\\ own.stage = \"drawn\" /\\ own.wrote = 2\n", "    /\\ own.stage = \"drawn\" /\\ own.wrote >= 1\n"),
                    expected: "Error: Action property CommitAfterBothRoots is violated.".to_owned(), ends: owned(&["Commit"]),
                    ..device("commit-after-one-root", &none, Some(&[])) });
    all
}

const LOSS_ACTIONS: &[&str] = &[
    "Swap",
    "StartOld",
    "LabelOld",
    "StopOld",
    "PowerChange",
    "SealReport",
    "ListInstance",
    "DiscardObservations",
    "ClaimOpened",
    "ClaimInstance",
    "ReadSuccessor",
    "CommitSuccessor",
    "DropSuccessor",
    "OldSend",
    "OldName",
    "OldOther",
    "OldUnread",
    "StartNew",
    "CrossNew",
    "NewSend",
    "NewName",
    "WritePending",
    "CommitLabel",
    "StopNew",
    "AckNew",
    "Tick",
    "Rest",
];

fn device_loss(name: &str, coverage: &[&str]) -> Case {
    Case {
        settings: pairs(&[("LossMode", "TRUE")]),
        ..Case::new(name, "Device.cfg", "Device", "Device.tla", coverage)
    }
}

pub(super) fn loss_cases() -> Vec<Case> {
    let instance = |name, coverage| Case {
        settings: pairs(&[("LossMode", "TRUE"), ("Reach", "\"instance\"")]),
        ..device_loss(name, coverage)
    };
    let dwelled = |name, coverage| Case {
        settings: pairs(&[
            ("LossMode", "TRUE"),
            ("Reach", "\"instance\""),
            ("Dwell", "2"),
        ]),
        ..device_loss(name, coverage)
    };
    let no_wait = mutation(
        "!.close = IF n.label = \"none\" THEN clock + Hold ELSE -1",
        "!.close = -1",
    );
    let mut all = vec![
        instance("device-loss-instance", LOSS_ACTIONS),
        Case {
            extra: "INVARIANT NoOldWindowBehindLabeledCommit\n".into(),
            ..dwelled("device-loss-dwelled", LOSS_ACTIONS)
        },
        Case {
            invariant: Some("NoConcurrentWindows".to_owned()),
            mutation: no_wait.clone(),
            expected: violation("NoConcurrentWindows"),
            ends: owned(&["NewName"]),
            ..dwelled("loss-crosses-without-wait-dwelled", &[])
        },
        Case {
            invariant: Some("NoConcurrentWindows".to_owned()),
            mutation: no_wait,
            expected: violation("NoConcurrentWindows"),
            ends: owned(&["NewName"]),
            ..instance("loss-crosses-without-wait", &[])
        },
    ];
    for (property, last) in [
        ("NoOpenedCommit", "CommitSuccessor"),
        ("NoInstanceCommit", "CommitSuccessor"),
        ("NoOldWindowBehindCommit", "CommitSuccessor"),
        ("NoOldReopen", "OldName"),
        ("NoCompetingRead", "CommitSuccessor"),
        ("NoAckAfterTwoStops", "AckNew"),
    ] {
        all.push(Case {
            extra: format!("INVARIANT {property}\n"),
            expected: violation(property),
            ends: owned(&[last]),
            ..device_loss(property, &[])
        });
    }
    for (name, property, last, anchor, replacement) in [
        (
            "loss-uses-earlier-park",
            "OpenedEndsRefusedAttempt",
            "CommitSuccessor",
            "    /\\ report.parked.e = r.e\n",
            "",
        ),
        (
            "loss-takes-stopped-instance",
            "InstanceEndsFormer",
            "CommitSuccessor",
            "    /\\ listing = \"terminated\"\n",
            "    /\\ listing \\in {\"stopped\", \"terminated\"}\n",
        ),
        (
            "loss-ignores-receipt-mark",
            "OpenedEndsRefusedAttempt",
            "CommitSuccessor",
            "    /\\ receipt.mark = MarkOf(r)\n",
            "",
        ),
        (
            "loss-successor-without-version",
            "SuccessorMatchesReceipt",
            "CommitSuccessor",
            "    /\\ reads[k].ver = r.ver\n",
            "",
        ),
        (
            "loss-names-old-after-commit",
            "OldWindowsUsePrecommitSends",
            "OldName",
            "!.named = NamesOld, !.preSend = r.g = 1",
            "!.named = r.e = former.e, !.preSend = r.g = 1",
        ),
        (
            "loss-writes-pending-before-wait",
            "AckAfterOldWindows",
            "AckNew",
            "    /\\ n.phase = \"gate\" /\\ r.label = \"none\"\n    /\\ NewOpen\n",
            "    /\\ n.phase = \"gate\" /\\ r.label = \"none\"\n",
        ),
    ] {
        all.push(Case {
            invariant: Some(property.to_owned()),
            mutation: mutation(anchor, replacement),
            expected: violation(property),
            ends: owned(&[last]),
            ..instance(name, &[])
        });
    }
    all
}
