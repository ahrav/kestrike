use super::case::{Case, mutation, owned, pairs, violation, with};

pub(super) const TARGET: &str = "Recovery.tla";

const COLD: &[(&str, &str)] = &[
    ("ColdOnly", "TRUE"),
    ("Stops", "1"),
    ("StoreFault", "FALSE"),
    ("Late", "FALSE"),
];
const SAFETY: &[(&str, &str)] = &[("RereadFault", "TRUE"), ("HeldName", "TRUE")];
const JOINT_ACTIONS: &[&str] = &[
    "Start",
    "Hold",
    "AckWrite",
    "StaleWrite",
    "LoseReply",
    "ThrottleWrite",
    "SilentWrite",
    "HealStore",
    "LandLate",
    "ReadConfirm",
    "ReadUnknown",
    "Release",
    "Inspect",
    "Warm",
    "Fallback",
    "OfferName",
    "IssueRead",
    "CompleteRead",
    "FailRead",
    "FinishSurvey",
    "IssueClear",
    "CompleteClear",
    "FailClear",
    "LoseClear",
    "EndClear",
    "RootWritten",
    "OpenCold",
    "Stop",
    "CutWrite",
    "CutRoot",
    "Rest",
];
const COLD_ACTIONS: &[&str] = &[
    "Start",
    "AckWrite",
    "Inspect",
    "IssueRead",
    "CompleteRead",
    "FailRead",
    "FinishSurvey",
    "IssueClear",
    "CompleteClear",
    "FailClear",
    "LoseClear",
    "EndClear",
    "RootWritten",
    "OpenCold",
    "Stop",
    "CutRoot",
];

fn case(name: &str, settings: &[(&str, &str)], coverage: &[&str]) -> Case {
    Case {
        settings: with(&pairs(&[("ReopenMode", "TRUE")]), settings),
        ..Case::new(name, "Recovery.cfg", "RecoveryMC", TARGET, coverage)
    }
}

fn live(name: &str, settings: &[(&str, &str)], coverage: &[&str]) -> Case {
    Case {
        spec: "FairSpec".to_owned(),
        extra: "PROPERTY AdmissionPath\nPROPERTY Reopens\n".to_owned(),
        liveness: true,
        ..case(name, settings, coverage)
    }
}

fn bad_live(name: &str, settings: &[(&str, &str)]) -> Case {
    Case {
        invariant: Some("TypeOK".to_owned()),
        extra: "PROPERTY Reopens\n".to_owned(),
        expected: "Error: Temporal property Reopens was violated.".to_owned(),
        ..live(name, settings, &[])
    }
}

pub(super) fn cases() -> Vec<Case> {
    let verify_fault = [COLD, &[("ReadFaultAt", "\"verify\"")]].concat();
    let safety_actions = [JOINT_ACTIONS, &["RereadRefused", "PollPark"]].concat();
    let mut all = vec![
        Case {
            extra: "PROPERTY AdmissionPath\nPROPERTY NameKept\nPROPERTY Reopens\n".to_owned(),
            ..live("reopen-live", &[], JOINT_ACTIONS)
        },
        Case {
            extra: "PROPERTY AdmissionPath\nPROPERTY NameKept\nPROPERTY MovedByAnother\nPROPERTY GoesOnByOwnWrite\n"
                .to_owned(),
            ..case("reopen-safety", SAFETY, &safety_actions)
        },
        bad_live("reopen-held-name-stays", &[("HeldName", "TRUE")]),
        case("cold-reset", COLD, COLD_ACTIONS),
        case("cold-reset-verify-fault", &verify_fault, COLD_ACTIONS),
        live("cold-reset-live", COLD, COLD_ACTIONS),
    ];
    for (name, old, new) in [
        (
            "reopen-hold-until-named",
            "DelayRelease == FALSE",
            "DelayRelease == TRUE",
        ),
        (
            "reopen-torn-as-foreign",
            "TornIsForeign == FALSE",
            "TornIsForeign == TRUE",
        ),
        (
            "reopen-fallback-keeps-name",
            "CanDrop == TRUE",
            "CanDrop == FALSE",
        ),
        (
            "reopen-confirm-reread-parks",
            "ParkUnread == FALSE",
            "ParkUnread == TRUE",
        ),
        (
            "reopen-skips-label-commit",
            "SkipCommit == FALSE",
            "SkipCommit == TRUE",
        ),
    ] {
        all.push(Case {
            mutation: mutation(old, new),
            ..bad_live(name, &[])
        });
    }
    let commits = owned(&["AckWrite", "CutWrite", "LandLate", "LoseReply"]);
    all.push(Case {
        invariant: Some("TypeOK".to_owned()),
        extra: "PROPERTY NameKept\n".to_owned(),
        expected: "Error: Action property NameKept is violated.".to_owned(),
        mutation: mutation(
            "r.named = \"verifies\" -> \"warm\"",
            "r.named = \"verifies\" -> \"fallback\"",
        ),
        ends: commits.clone(),
        ..case("reopen-drops-verifying-name", SAFETY, &[])
    });
    all.push(Case {
        invariant: Some("NamedBehindRelease".to_owned()),
        expected: violation("NamedBehindRelease"),
        mutation: mutation("DelayRelease == FALSE", "DelayRelease == TRUE"),
        ends: commits,
        ..case("reopen-names-under-hold", SAFETY, &[])
    });
    for (name, property, end, old, new) in [
        (
            "reopen-later-refusal-reads-moved",
            "MovedByAnother",
            "StaleWrite",
            "RefusalIsFinal == p.sent = {}",
            "RefusalIsFinal == TRUE",
        ),
        (
            "reopen-goes-on-by-a-read-between-asks",
            "GoesOnByOwnWrite",
            "StaleWrite",
            "GoesOnByRead == FALSE",
            "GoesOnByRead == TRUE",
        ),
        (
            "reopen-confirms-with-no-commit",
            "GoesOnByOwnWrite",
            "AckWrite",
            "    /\\ owed' = [owed EXCEPT !.valid = FALSE]\n    /\\ At(After(p.pc))",
            "    /\\ owed' = IF p.pc = \"confirm\" THEN owed ELSE [owed EXCEPT !.valid = FALSE]\n    /\\ At(After(p.pc))",
        ),
        (
            "reopen-goes-on-by-the-reread-of-a-confirm",
            "GoesOnByOwnWrite",
            "ReadConfirm",
            "    /\\ p.pc = \"recheck\"\n    /\\ At(\"down\")",
            "    /\\ p.pc = \"recheck\"\n    /\\ At(IF p.current THEN NeedRelease ELSE \"down\")",
        ),
    ] {
        all.push(Case {
            invariant: Some("TypeOK".to_owned()),
            extra: format!("PROPERTY {property}\n"),
            expected: format!("Error: Action property {property} is violated."),
            mutation: mutation(old, new),
            ends: owned(&[end]),
            ..case(name, SAFETY, &[])
        });
    }
    for (name, property, ends, old, new) in [
        (
            "reopen-third-ask-behind-silence",
            "OneAskBehindSilence",
            &["ThrottleWrite"][..],
            "AsksOn == p.ask # \"last\"",
            "AsksOn == TRUE",
        ),
        (
            "reopen-later-ask-encoded-anew",
            "AsksHoldOneWrite",
            &["ThrottleWrite", "SilentWrite"][..],
            "Further(id) == id",
            "Further(id) == IF id = \"a\" THEN \"b\" ELSE \"a\"",
        ),
    ] {
        all.push(Case {
            invariant: Some(property.to_owned()),
            expected: violation(property),
            mutation: mutation(old, new),
            ends: owned(ends),
            ..case(name, SAFETY, &[])
        });
    }
    for (name, property, end, settings, old, new) in [
        (
            "cold-reset-skips-verification",
            "ResetAfterSurvey",
            "CompleteClear",
            COLD,
            "SkipVerification == FALSE",
            "SkipVerification == TRUE",
        ),
        (
            "cold-reset-skips-failing-verification",
            "ResetAfterSurvey",
            "CompleteClear",
            verify_fault.as_slice(),
            "SkipVerification == FALSE",
            "SkipVerification == TRUE",
        ),
        (
            "cold-reset-skips-second-survey",
            "ResetAfterSurvey",
            "FinishSurvey",
            COLD,
            "SkipSecondSurvey == FALSE",
            "SkipSecondSurvey == TRUE",
        ),
        (
            "cold-reset-overruns-clear",
            "ClearWithinJournal",
            "IssueClear",
            COLD,
            "ELSE {lo}",
            "ELSE IF lo = 3 THEN lo..(lo + 1) ELSE {lo}",
        ),
        (
            "cold-reset-opens-after-one-root",
            "OrderedReset",
            "RootWritten",
            COLD,
            "AfterFirst == \"second\"",
            "AfterFirst == \"opened\"",
        ),
    ] {
        all.push(Case {
            invariant: Some(property.to_owned()),
            expected: violation(property),
            mutation: mutation(old, new),
            ends: owned(&[end]),
            ..case(name, settings, &[])
        });
    }
    for (name, property, ends, settings) in [
        (
            "ReopenNoThreeStops",
            "NoThreeStops",
            &["AckWrite", "OpenCold"][..],
            &[][..],
        ),
        (
            "ColdNoFailedVerify",
            "NoFailedVerify",
            &["FinishSurvey"][..],
            verify_fault.as_slice(),
        ),
        (
            "ColdNoCleanVerify",
            "NoCleanVerify",
            &["FinishSurvey"][..],
            COLD,
        ),
        (
            "ColdNoReopenAfterCut",
            "NoReopenAfterCut",
            &["RootWritten"][..],
            COLD,
        ),
    ] {
        all.push(Case {
            extra: format!("INVARIANT {property}\n"),
            expected: violation(property),
            ends: owned(ends),
            ..case(name, settings, &[])
        });
    }
    for (name, property, end, settings) in [
        ("ReopenNoLateCommit", "NoLateCommit", "LandLate", &[][..]),
        ("ReopenNoLateRefusal", "NoLateRefusal", "LandLate", &[][..]),
        (
            "ReopenNoAckBehindDoubt",
            "NoAckBehindDoubt",
            "AckWrite",
            &[][..],
        ),
        ("ReopenNoSecondCopy", "NoSecondCopy", "LandLate", &[][..]),
        (
            "ColdNoFirstReadWins",
            "NoFirstReadWins",
            "CompleteRead",
            COLD,
        ),
        (
            "ColdNoSecondReadWins",
            "NoSecondReadWins",
            "CompleteRead",
            COLD,
        ),
        ("ColdNoInterruptedClear", "NoInterruptedClear", "Stop", COLD),
    ] {
        all.push(Case {
            extra: format!("PROPERTY {property}\n"),
            expected: format!("Error: Action property {property} is violated."),
            ends: owned(&[end]),
            ..case(name, settings, &[])
        });
    }
    all
}
