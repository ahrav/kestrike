#![cfg(target_os = "linux")]

use std::fs;

use crate::quint_check::tree;
use crate::quint_endbind_cli::{listed_as_registered, verify};
use crate::quint_starting_cli::{SILENT, run};

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_instance_invariant_and_model() {
    let tracked = fs::read_to_string(tree().join("quint/payload.qnt")).expect("the model reads");
    let violation = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    let last = "TENURES = 3, BESIDE = false";
    let beside = "TENURES = 2, BESIDE = true";
    let two = "TENURES = 2, BESIDE = false";
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, usize, &str, usize); 7] = [
        ("payload-safety", completed, "safety", 0, last, 0),
        ("payload-beside-safety", completed, "safety", 0, beside, 0),
        ("payload-exclusion-alone", completed, "HitReturnsItsOwnBytes", 0, two, 4),
        ("payload-reach-witnessRecovered", violation, "unreached", 0, last, 0),
        ("payload-run-omitted-entry-read", completed, "runSafety", 12, last, 0),
        ("payload-control-places-back-at-a-deadline", violation, "PlaceWaitsForTerminals", 11, last, 1),
        ("payload-control-beside-header-s-word-uncompared", violation, "EntryHoldsCheckedBytes", 21, beside, 1),
    ];
    for (case, wanted, invariant, steps, instance, changes) in rows {
        let step: &[&str] = if steps > 0 {
            &["--step", "recipe"]
        } else {
            &[]
        };
        let (run, argv) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        assert_eq!(
            argv,
            Some(verify("payload", case, invariant, step)),
            "{case}"
        );
        let text = &run.files[&format!("out/{case}/case.qnt")];
        let import = format!("import payload(BOUND = {steps}, {instance}).* from \"./payload\"");
        assert!(text.contains(&import), "{case}: {text}");
        let checked = &run.files[&format!("out/{case}/payload.qnt")];
        assert_eq!(tracked.lines().count(), checked.lines().count(), "{case}");
        let lines = tracked.lines().zip(checked.lines());
        assert_eq!(
            lines.filter(|(was, is)| was != is).count(),
            changes,
            "{case}"
        );
    }
}

#[test]
fn the_tool_lists_the_family_s_cases_last_with_the_outcomes_the_registry_pins() {
    listed_as_registered("payload", &CASES, "starting-", None);
}

const CASES: [(&str, &str); 60] = [
    ("payload-typecheck", "ok"),
    ("payload-safety", "ok safety"),
    ("payload-beside-safety", "ok safety"),
    ("payload-exclusion-alone", "ok HitReturnsItsOwnBytes"),
    ("payload-checksum-alone", "ok HitReturnsItsOwnBytes"),
    ("payload-reach-witnessPublished", "violation unreached"),
    ("payload-reach-witnessRecovered", "violation unreached"),
    (
        "payload-reach-witnessLandedUnchecked",
        "violation unreached",
    ),
    (
        "payload-reach-witnessAlteredGivenBack",
        "violation unreached",
    ),
    ("payload-reach-witnessRepeatAltered", "violation unreached"),
    (
        "payload-reach-witnessPassOutlivesUpload",
        "violation unreached",
    ),
    (
        "payload-reach-witnessRekeyedBetweenTags",
        "violation unreached",
    ),
    (
        "payload-reach-witnessLostBetweenTags",
        "violation unreached",
    ),
    (
        "payload-reach-witnessCancelledBetweenTags",
        "violation unreached",
    ),
    (
        "payload-reach-witnessHeadedUncleared",
        "violation unreached",
    ),
    (
        "payload-reach-witnessOmittedInstalled",
        "violation unreached",
    ),
    (
        "payload-reach-witnessHeadedUnsettled",
        "violation unreached",
    ),
    ("payload-run-fill-ends-well", "ok runSafety"),
    ("payload-run-fill-ends-well-reached", "violation runWitness"),
    ("payload-run-fill-recovered", "ok runSafety"),
    ("payload-run-fill-recovered-reached", "violation runWitness"),
    ("payload-run-altered-body-landed", "ok runSafety"),
    (
        "payload-run-altered-body-landed-reached",
        "violation runWitness",
    ),
    (
        "payload-run-places-of-a-refused-upload-filled",
        "ok runSafety",
    ),
    (
        "payload-run-places-of-a-refused-upload-filled-reached",
        "violation runWitness",
    ),
    ("payload-run-altered-body-landed-at-a-crash", "ok runSafety"),
    (
        "payload-run-altered-body-landed-at-a-crash-reached",
        "violation runWitness",
    ),
    ("payload-run-omitted-entry-read", "ok runSafety"),
    (
        "payload-run-omitted-entry-read-reached",
        "violation runWitness",
    ),
    (
        "payload-run-beside-first-page-landed-at-a-crash",
        "ok runSafety",
    ),
    (
        "payload-run-beside-first-page-landed-at-a-crash-reached",
        "violation runWitness",
    ),
    (
        "payload-control-acknowledged-behind-the-header-alone",
        "violation AckBehindBodyTag",
    ),
    (
        "payload-control-first-page-ahead-of-the-bodies-check",
        "violation FirstPageBehindBodyTag",
    ),
    (
        "payload-control-checksum-taken-from-the-frame",
        "violation FirstPageBehindBodyTag",
    ),
    (
        "payload-control-packet-back-at-the-body-s-check",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-packet-back-at-the-terminal-alone",
        "violation AckBehindBodyTag",
    ),
    (
        "payload-control-failed-check-leaves-the-upload-open",
        "violation FailedCheckEndsUpload",
    ),
    (
        "payload-control-header-s-tag-unread",
        "violation OneCommandAClaim",
    ),
    (
        "payload-control-repeat-admitted-on-a-claimed-place",
        "violation OneCommandAClaim",
    ),
    (
        "payload-control-place-claimed-behind-the-submit",
        "violation OneCommandAClaim",
    ),
    (
        "payload-control-frame-of-another-upload-claimed",
        "violation AckBehindBodyTag",
    ),
    (
        "payload-control-check-of-another-upload-taken",
        "violation AckBehindBodyTag",
    ),
    (
        "payload-control-second-read-asks-no-session",
        "violation MovedSessionEndsUpload",
    ),
    (
        "payload-control-second-read-asks-no-ownership",
        "violation MovedSessionEndsUpload",
    ),
    (
        "payload-control-second-read-asks-no-upload",
        "violation MovedSessionEndsUpload",
    ),
    (
        "payload-control-places-back-at-a-deadline",
        "violation PlaceWaitsForTerminals",
    ),
    (
        "payload-control-start-ahead-of-the-ended-owner-s-writes",
        "violation PlaceWaitsForTerminals",
    ),
    (
        "payload-control-eviction-queued-and-checksum-unasked",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-eviction-in-the-drive-s-cache-and-checksum-unasked",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-eviction-queued-under-a-body-made-to-match",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-piece-ahead-over-an-uncertified-eviction",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-piece-ahead-under-another-tenure-s-record",
        "violation UncheckedOverNoNamed",
    ),
    (
        "payload-control-omitted-entry-served-over-a-piece-ahead",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-reach-ended-by-the-first-Publish-alone",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-omitted-entry-read-with-checksum-unasked",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-start-finds-records-by-a-scan",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-beside-published-by-the-terminals-alone",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-beside-header-s-word-uncompared",
        "violation EntryHoldsCheckedBytes",
    ),
    (
        "payload-control-beside-Publish-names-a-written-record",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-completed-write-lost-from-the-drive-s-cache",
        "violation HitReturnsItsOwnBytes",
    ),
];
