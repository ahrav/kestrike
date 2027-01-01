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
    let small = "TENURES = 2, FILLS = 1, BESIDE = false, LAYOUT = \"partial\", NAMED = \"row\", KEYED = false";
    let beside = "TENURES = 2, FILLS = 1, BESIDE = true, LAYOUT = \"partial\", NAMED = \"row\", KEYED = false";
    let broad = "TENURES = 3, FILLS = 2, BESIDE = false, LAYOUT = \"whole\", NAMED = \"row\", KEYED = false";
    let inherited = "TENURES = 3, FILLS = 1, BESIDE = false, LAYOUT = \"whole\", NAMED = \"row\", KEYED = false";
    let misread = "TENURES = 3, FILLS = 1, BESIDE = false, LAYOUT = \"whole\", NAMED = \"block\", KEYED = false";
    let keyed = "TENURES = 3, FILLS = 1, BESIDE = false, LAYOUT = \"whole\", NAMED = \"block\", KEYED = true";
    let own = "HitReturnsItsOwnBytes";
    let word = "payload-control-beside-word-uncompared-behind-its-check";
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, usize, &str, usize); 11] = [
        ("payload-small-safety", completed, "safety", 0, small, 0),
        ("payload-small-beside-safety", completed, "safety", 0, beside, 0),
        ("payload-safety", completed, "safety", 0, broad, 0),
        ("payload-misread-block-safety", completed, "safety", 0, misread, 0),
        ("payload-keyed-read-alone", completed, own, 0, keyed, 3),
        ("payload-reach-witnessHeadedInherited", violation, "unreached", 0, inherited, 0),
        ("payload-run-misread-block-behind-the-closed-end", completed, "runSafety", 17, misread, 0),
        ("payload-control-fill-ahead-of-the-closed-end", violation, own, 15, misread, 1),
        ("payload-control-misread-row-behind-the-own-suffix-alone", violation, own, 17, inherited, 1),
        ("payload-control-places-back-at-a-deadline", violation, "PlaceWaitsForTerminals", 11, small, 1),
        (word, violation, "ListedIsProven", 19, beside, 1),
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
fn the_tool_lists_the_family_s_cases_with_the_outcomes_the_registry_pins() {
    listed_as_registered("payload", &CASES, "reopen-", Some("rewrite-typecheck"));
}

const CASES: [(&str, &str); 121] = [
    ("payload-typecheck", "ok"),
    ("payload-small-safety", "ok safety"),
    ("payload-small-beside-safety", "ok safety"),
    ("payload-inherited-safety", "ok safety"),
    ("payload-inherited-beside-safety", "ok safety"),
    ("payload-misread-block-safety", "ok safety"),
    ("payload-misread-block-beside-safety", "ok safety"),
    ("payload-replace-safety", "ok safety"),
    ("payload-safety", "ok safety"),
    ("payload-beside-safety", "ok safety"),
    ("payload-keyed-read-alone", "ok HitReturnsItsOwnBytes"),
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
    (
        "payload-reach-witnessRekeyedBetweenTags",
        "violation unreached",
    ),
    (
        "payload-reach-witnessRevokedBetweenTags",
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
        "payload-reach-witnessMovedBeforeRepeat",
        "violation unreached",
    ),
    (
        "payload-reach-witnessHeldForItsSuffix",
        "violation unreached",
    ),
    (
        "payload-reach-witnessHeldForItsPublish",
        "violation unreached",
    ),
    ("payload-reach-witnessHeldForTheEnd", "violation unreached"),
    (
        "payload-reach-witnessBesideUnchecked",
        "violation unreached",
    ),
    ("payload-reach-witnessBesideFellBack", "violation unreached"),
    (
        "payload-reach-witnessPassOutlivesUpload",
        "violation unreached",
    ),
    (
        "payload-reach-witnessHeadedInherited",
        "violation unreached",
    ),
    (
        "payload-reach-witnessPublishKeepsASuffix",
        "violation unreached",
    ),
    (
        "payload-reach-witnessOpenedBehindARaise",
        "violation unreached",
    ),
    ("payload-run-fill-ends-well", "ok runSafety"),
    ("payload-run-fill-ends-well-reached", "violation runWitness"),
    ("payload-run-fill-recovered", "ok runSafety"),
    ("payload-run-fill-recovered-reached", "violation runWitness"),
    (
        "payload-run-first-page-lands-behind-a-cancel",
        "ok runSafety",
    ),
    (
        "payload-run-first-page-lands-behind-a-cancel-reached",
        "violation runWitness",
    ),
    (
        "payload-run-place-freed-by-a-false-tag-taken-again",
        "ok runSafety",
    ),
    (
        "payload-run-place-freed-by-a-false-tag-taken-again-reached",
        "violation runWitness",
    ),
    (
        "payload-run-second-copy-passes-ahead-of-the-first",
        "ok runSafety",
    ),
    (
        "payload-run-second-copy-passes-ahead-of-the-first-reached",
        "violation runWitness",
    ),
    (
        "payload-run-piece-passes-behind-a-revocation",
        "ok runSafety",
    ),
    (
        "payload-run-piece-passes-behind-a-revocation-reached",
        "violation runWitness",
    ),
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
    ("payload-run-one-place-of-two-used-again", "ok runSafety"),
    (
        "payload-run-one-place-of-two-used-again-reached",
        "violation runWitness",
    ),
    ("payload-run-both-halves-of-a-REPLACE-lost", "ok runSafety"),
    (
        "payload-run-both-halves-of-a-REPLACE-lost-reached",
        "violation runWitness",
    ),
    (
        "payload-run-removal-with-no-record-behind-the-Publish",
        "ok runSafety",
    ),
    (
        "payload-run-removal-with-no-record-behind-the-Publish-reached",
        "violation runWitness",
    ),
    (
        "payload-run-certified-end-taken-without-an-answer",
        "ok runSafety",
    ),
    (
        "payload-run-certified-end-taken-without-an-answer-reached",
        "violation runWitness",
    ),
    ("payload-run-misread-block-holds-every-unit", "ok runSafety"),
    (
        "payload-run-misread-block-holds-every-unit-reached",
        "violation runWitness",
    ),
    ("payload-run-misread-block-read-whole-again", "ok runSafety"),
    (
        "payload-run-misread-block-read-whole-again-reached",
        "violation runWitness",
    ),
    (
        "payload-run-misread-block-behind-the-closed-end",
        "ok runSafety",
    ),
    (
        "payload-run-misread-block-behind-the-closed-end-reached",
        "violation runWitness",
    ),
    ("payload-run-misread-row-behind-the-Publish", "ok runSafety"),
    (
        "payload-run-misread-row-behind-the-Publish-reached",
        "violation runWitness",
    ),
    (
        "payload-run-clean-start-behind-the-Publish-alone",
        "ok runSafety",
    ),
    (
        "payload-run-clean-start-behind-the-Publish-alone-reached",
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
        "violation FirstPageInOrder",
    ),
    (
        "payload-control-first-page-ahead-of-the-last-piece",
        "violation FirstPageInOrder",
    ),
    (
        "payload-control-checksum-taken-from-the-frame",
        "violation FirstPageInOrder",
    ),
    (
        "payload-control-header-s-word-uncompared",
        "violation ListedIsProven",
    ),
    (
        "payload-control-packet-back-at-the-body-s-check",
        "violation PacketWaitsForBothHands",
    ),
    (
        "payload-control-packet-back-at-the-terminal-alone",
        "violation PacketWaitsForBothHands",
    ),
    (
        "payload-control-packet-back-at-a-cancel",
        "violation PacketWaitsForBothHands",
    ),
    (
        "payload-control-failed-check-leaves-the-upload-open",
        "violation FailedCheckEndsUpload",
    ),
    (
        "payload-control-failed-upload-begins-again",
        "violation FailedCheckEndsUpload",
    ),
    (
        "payload-control-place-of-a-taken-piece-freed",
        "violation FailedCheckEndsUpload",
    ),
    (
        "payload-control-second-copy-taken-unchecked",
        "violation AckBehindBodyTag",
    ),
    (
        "payload-control-second-copy-over-a-taken-piece",
        "violation HitReturnsItsOwnBytes",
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
        "payload-control-submit-asks-no-authority",
        "violation AuthorityAtSubmit",
    ),
    (
        "payload-control-repeat-of-a-submit-asks-no-authority",
        "violation AuthorityAtSubmit",
    ),
    (
        "payload-control-first-page-asks-no-authority",
        "violation AuthorityAtSubmit",
    ),
    (
        "payload-control-listing-asks-no-authority",
        "violation AuthorityAtListing",
    ),
    (
        "payload-control-listing-asks-no-revocation",
        "violation AuthorityAtListing",
    ),
    (
        "payload-control-listing-asks-no-ownership",
        "violation AuthorityAtListing",
    ),
    (
        "payload-control-second-read-asks-no-session",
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
        "payload-control-listed-ahead-of-a-terminal",
        "violation EntryHoldsCheckedBytes",
    ),
    (
        "payload-control-fill-ahead-of-the-closed-end",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-own-suffix-asked-and-not-answered",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-own-suffix-ahead-of-the-raised-end",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-closed-suffix-read-past-its-end",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-empty-index-taken-for-a-closed-log",
        "violation HandedOutIsUnnamed",
    ),
    (
        "payload-control-misread-row-behind-the-own-suffix-alone",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-Publish-asked-and-not-answered",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-Publish-that-still-names-the-object",
        "violation HandedOutIsUnnamed",
    ),
    (
        "payload-control-eviction-freed-at-its-flush",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-REPLACE-s-old-half-freed-at-its-flush",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-removal-with-no-record-freed-at-once",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-entry-that-a-load-omits-freed-at-once",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-removal-that-the-start-misread-counted",
        "violation HandedOutIsUnnamed",
    ),
    (
        "payload-control-end-raised-by-an-unanswered-write",
        "violation HandedOutIsUnnamed",
    ),
    (
        "payload-control-damage-below-the-end-read-as-the-tail",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-start-finds-records-by-a-scan",
        "violation EntryIsNamed",
    ),
    (
        "payload-control-start-serves-a-made-first-page-by-a-scan",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-beside-failed-upload-listed-by-a-scan",
        "violation FailedCheckEndsUpload",
    ),
    (
        "payload-control-beside-published-by-the-terminals-alone",
        "violation ListedIsProven",
    ),
    (
        "payload-control-beside-altered-body-served-by-the-terminals-alone",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-control-beside-Publish-names-a-written-record",
        "violation ListedIsProven",
    ),
    (
        "payload-control-beside-word-uncompared-behind-its-check",
        "violation ListedIsProven",
    ),
    (
        "payload-control-beside-page-rides-in-a-fill-that-fell-back",
        "violation FirstPageInOrder",
    ),
    (
        "payload-control-beside-page-ahead-of-the-last-piece",
        "violation FirstPageInOrder",
    ),
    (
        "payload-control-beside-page-in-a-command-of-its-own",
        "violation FirstPageInOrder",
    ),
    (
        "payload-control-completed-write-lost-from-the-drive-s-cache",
        "violation HitReturnsItsOwnBytes",
    ),
];
