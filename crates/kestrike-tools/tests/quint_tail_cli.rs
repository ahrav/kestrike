#![cfg(target_os = "linux")]

use std::fs;

use crate::quint_check::tree;
use crate::quint_endbind_cli::{listed_as_registered, verify};
use crate::quint_starting_cli::{SILENT, run};

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_instance_invariant_and_model() {
    let tracked = fs::read_to_string(tree().join("quint/tail.qnt")).expect("the model reads");
    let violation = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    let temporal = "expected 'Error: Temporal property q_temporalProps was violated.' (exit 0)";
    let default = r#"TENURES = 2, FILLS = 1, SHARED = 2, SPARE = 0, AGAIN = false, NAMED = "row", MIXED = false, HITS = 0, AHEAD = false, MOVES = 0, TWICE = false"#;
    let third = default.replace("TENURES = 2", "TENURES = 3");
    let read = default.replace("HITS = 0", "HITS = 1");
    let ahead = default.replace("AHEAD = false", "AHEAD = true");
    let ahead_again = ahead.replace("AGAIN = false", "AGAIN = true");
    let chain = ahead_again
        .replace("FILLS = 1", "FILLS = 2")
        .replace("SHARED = 2, SPARE = 0", "SHARED = 1, SPARE = 1");
    let doubled = default.replace("MOVES = 0, TWICE = false", "MOVES = 1, TWICE = true");
    let misread = third.replace("row", "block");
    let broad = misread.replace("HITS = 0", "HITS = 1");
    let any_role = default
        .replace("FILLS = 1", "FILLS = 2")
        .replace("MIXED = false", "MIXED = true");
    let versions = default
        .replace("FILLS = 1", "FILLS = 2")
        .replace("AGAIN = false", "AGAIN = true");
    let superseded = default.replace("row", "both");
    let owners = default.replace("SHARED = 2", "SHARED = 3");
    let own = "HitServesItsOwnBytes";
    let unnamed = "HandedOutIsUnnamed";
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, usize, &str, usize); 18] = [
        ("tail-safety", completed, "safety", 0, default, 0),
        ("tail-hit-safety", completed, "safety", 0, &read, 0),
        ("tail-names-alone", completed, own, 0, &read, 5),
        ("tail-three-owners-safety", completed, "safety", 0, &owners, 0),
        ("tail-broad-block-third-tenure-safety", completed, "safety", 0, &broad, 0),
        ("tail-broad-any-role-two-fills-safety", completed, "safety", 0, &any_role, 0),
        ("tail-progress", completed, "progress", 0, default, 0),
        ("tail-answered-first-three-versions-safety", completed, "safety", 0, &chain, 0),
        ("tail-reach-start-loses-one-page-and-serves-the-other", violation, "unreached", 12, default, 0),
        ("tail-control-owner-of-a-misread-INSERT-forgotten", violation, unnamed, 4, &misread, 1),
        ("tail-control-page-count-from-the-installed-owners-alone", violation, unnamed, 11, &third, 1),
        ("tail-control-row-s-allocation-word-not-compared", violation, own, 12, default, 2),
        ("tail-control-two-versions-on-one-page-counted-once", violation, "PoolIsFree", 21, &versions, 1),
        ("tail-control-replaced-owner-s-units-back-at-the-append", violation, unnamed, 10, &versions, 1),
        ("tail-control-version-that-a-later-one-supersedes-not-held", violation, unnamed, 1, &superseded, 1),
        ("tail-control-page-waits-for-a-second-fill", temporal, "progress", 0, &ahead, 1),
        ("tail-control-REMOVE-behind-the-tail-page-s-end", violation, "ReplacedVersionStaysOut", 10, &ahead_again, 2),
        ("tail-control-moving-record-installs-its-object", violation, "OtherOwnersStand", 14, &doubled, 2),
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
        let mut words = verify("tail", case, invariant, step);
        if invariant == "progress" {
            let at = words.iter().position(|word| word == "--invariant");
            words[at.expect("a search names its property")] = "--temporal".into();
        }
        assert_eq!(argv, Some(words), "{case}");
        let text = &run.files[&format!("out/{case}/case.qnt")];
        let import = format!("import tail(BOUND = {steps}, {instance}).* from \"./tail\"");
        assert!(text.contains(&import), "{case}: {text}");
        let checked = &run.files[&format!("out/{case}/tail.qnt")];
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
    listed_as_registered("tail", &CASES, "rewrite-", Some("displaced-typecheck"));
}

const CASES: [(&str, &str); 123] = [
    ("tail-typecheck", "ok"),
    ("tail-safety", "ok safety"),
    ("tail-block-safety", "ok safety"),
    ("tail-hit-safety", "ok safety"),
    ("tail-two-fills-safety", "ok safety"),
    ("tail-later-version-safety", "ok safety"),
    ("tail-omitted-version-safety", "ok safety"),
    ("tail-omitted-version-third-tenure-safety", "ok safety"),
    ("tail-three-owners-safety", "ok safety"),
    ("tail-three-owners-one-omitted-safety", "ok safety"),
    ("tail-third-tenure-safety", "ok safety"),
    ("tail-names-alone", "ok HitServesItsOwnBytes"),
    ("tail-broad-two-fills-hit-safety", "ok safety"),
    ("tail-broad-block-third-tenure-safety", "ok safety"),
    ("tail-broad-any-role-two-fills-safety", "ok safety"),
    ("tail-broad-any-role-third-tenure-safety", "ok safety"),
    ("tail-broad-two-later-versions-safety", "ok safety"),
    ("tail-broad-later-version-third-tenure-safety", "ok safety"),
    ("tail-answered-first-safety", "ok safety"),
    ("tail-answered-first-hit-safety", "ok safety"),
    ("tail-answered-first-later-version-safety", "ok safety"),
    ("tail-answered-first-two-fills-safety", "ok safety"),
    ("tail-answered-first-three-versions-safety", "ok safety"),
    (
        "tail-answered-first-versions-under-a-hit-safety",
        "ok safety",
    ),
    (
        "tail-broad-answered-first-three-versions-on-three-pages-safety",
        "ok safety",
    ),
    (
        "tail-broad-answered-first-block-third-tenure-safety",
        "ok safety",
    ),
    (
        "tail-broad-answered-first-later-version-third-tenure-safety",
        "ok safety",
    ),
    ("tail-answered-first-move-safety", "ok safety"),
    ("tail-move-doubled-record-safety", "ok safety"),
    ("tail-move-hit-safety", "ok safety"),
    ("tail-move-there-and-back-safety", "ok safety"),
    ("tail-move-doubled-record-third-tenure-safety", "ok safety"),
    ("tail-broad-move-two-owners-safety", "ok safety"),
    ("tail-progress", "ok progress"),
    ("tail-answered-first-progress", "ok progress"),
    (
        "tail-reach-later-version-on-another-page-and-the-old-page-back",
        "violation unreached",
    ),
    (
        "tail-reach-later-version-on-the-page-of-the-one-it-replaces",
        "violation unreached",
    ),
    (
        "tail-reach-later-version-with-no-row",
        "violation unreached",
    ),
    (
        "tail-reach-misread-REPLACE-brings-the-earlier-version-back",
        "violation unreached",
    ),
    (
        "tail-reach-covered-version-stays-out-behind-a-misread-REPLACE",
        "violation unreached",
    ),
    (
        "tail-reach-fill-takes-a-page-ahead-of-the-pass-s-last-unit",
        "violation unreached",
    ),
    (
        "tail-reach-one-owner-leaves-one-is-omitted-and-one-stays",
        "violation unreached",
    ),
    (
        "tail-reach-one-owner-left-and-the-other-is-hit",
        "violation unreached",
    ),
    (
        "tail-reach-page-back-behind-both-owners",
        "violation unreached",
    ),
    (
        "tail-reach-start-loses-one-page-and-serves-the-other",
        "violation unreached",
    ),
    (
        "tail-reach-start-loses-the-tail-page-and-installs-the-version-with-no-row",
        "violation unreached",
    ),
    (
        "tail-reach-lost-page-read-whole-at-the-next-start",
        "violation unreached",
    ),
    (
        "tail-reach-lost-page-used-again-behind-its-owners-removals",
        "violation unreached",
    ),
    (
        "tail-reach-omitted-owner-s-page-used-again-behind-the-Publish",
        "violation unreached",
    ),
    (
        "tail-reach-page-under-a-damaged-checkpoint-unit-used-again-behind-the-Publish",
        "violation unreached",
    ),
    (
        "tail-reach-first-page-used-again-beside-the-open-tail-page",
        "violation unreached",
    ),
    (
        "tail-reach-open-tail-page-never-leaves",
        "violation unreached",
    ),
    (
        "tail-reach-one-first-page-fails-and-the-other-owner-is-published",
        "violation unreached",
    ),
    (
        "tail-reach-failed-page-lands-in-part-and-the-next-tenure-uses-it",
        "violation unreached",
    ),
    (
        "tail-reach-lone-fill-answered-ahead-of-its-page-and-recorded-behind-it",
        "violation unreached",
    ),
    (
        "tail-reach-three-versions-of-a-key-the-second-dropped-while-its-page-waits",
        "violation unreached",
    ),
    (
        "tail-reach-replaced-version-s-units-used-again-while-the-new-page-waits",
        "violation unreached",
    ),
    (
        "tail-reach-replaced-version-s-units-used-again-behind-the-hit-s-answer",
        "violation unreached",
    ),
    (
        "tail-reach-older-version-back-where-the-cut-took-the-REMOVE",
        "violation unreached",
    ),
    (
        "tail-reach-older-version-out-behind-a-cut-between-REMOVE-and-INSERT",
        "violation unreached",
    ),
    (
        "tail-reach-INVALIDATE-between-the-answer-and-the-INSERT",
        "violation unreached",
    ),
    (
        "tail-reach-checkpoint-leaves-a-pending-fill-out-and-its-INSERT-follows",
        "violation unreached",
    ),
    (
        "tail-reach-failed-page-turns-its-answered-fill-into-a-miss",
        "violation unreached",
    ),
    (
        "tail-reach-page-held-to-its-end-with-every-fill-gone",
        "violation unreached",
    ),
    (
        "tail-reach-fill-that-left-behind-its-INSERT-gets-a-REMOVE",
        "violation unreached",
    ),
    (
        "tail-reach-planned-stop-keeps-each-answered-fill",
        "violation unreached",
    ),
    (
        "tail-reach-hit-from-memory-outlives-the-page-of-a-fill-that-left",
        "violation unreached",
    ),
    (
        "tail-reach-moving-record-lost-at-the-tail",
        "violation unreached",
    ),
    (
        "tail-reach-moving-record-under-a-REMOVE",
        "violation unreached",
    ),
    ("tail-reach-moving-record-doubled", "violation unreached"),
    (
        "tail-reach-old-page-back-behind-its-last-moved-owner",
        "violation unreached",
    ),
    (
        "tail-reach-failed-new-page-leaves-its-owner-at-the-old-one",
        "violation unreached",
    ),
    (
        "tail-control-replaced-owner-s-units-back-at-the-append",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-later-version-counted-on-the-earlier-one-s-page",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-two-versions-on-one-page-counted-once",
        "violation PoolIsFree",
    ),
    (
        "tail-control-version-that-a-later-one-supersedes-not-held",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-INVALIDATE-covers-the-installed-version-alone",
        "violation CoveredIsNotServed",
    ),
    (
        "tail-control-bit-cleared-at-the-Publish-s-submit",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-pass-ahead-of-the-Publish-s-answer",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-pass-behind-a-Publish-that-keeps-an-earlier-suffix",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-bit-left-out-beside-an-installed-owner",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-bit-on-every-unit-behind-a-damaged-checkpoint-unit",
        "violation PoolIsFree",
    ),
    (
        "tail-control-bit-stays-on-a-page-that-came-back",
        "violation PoolIsFree",
    ),
    (
        "tail-control-unit-freed-at-the-first-member-s-removal",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-unit-freed-at-the-last-removal-s-flush",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-page-count-from-the-installed-owners-alone",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-last-owner-s-wait-taken-for-every-owner",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-owner-of-a-misread-INSERT-forgotten",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-fill-ahead-of-the-Publish-behind-a-damaged-checkpoint-unit",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-header-s-name-not-compared",
        "violation HitServesItsOwnBytes",
    ),
    (
        "tail-control-row-s-allocation-word-not-compared",
        "violation HitServesItsOwnBytes",
    ),
    (
        "tail-control-early-publication-behind-the-first-page-alone",
        "violation ListedIsWritten",
    ),
    (
        "tail-control-early-publication-behind-the-tail-page-alone",
        "violation ListedIsWritten",
    ),
    (
        "tail-control-ended-fill-published",
        "violation EndedFillIsUnlisted",
    ),
    (
        "tail-control-failed-tail-page-given-back",
        "violation FailedPageIsKept",
    ),
    (
        "tail-control-failed-tail-page-s-first-pages-given-back",
        "violation FailedPageIsKept",
    ),
    (
        "tail-control-ended-fill-s-first-page-back-ahead-of-its-terminal",
        "violation UnitWaitsForItsWrites",
    ),
    (
        "tail-control-row-added-behind-the-seal",
        "violation TailIsWrittenOnce",
    ),
    (
        "tail-control-tail-page-written-again-for-an-owner-that-left",
        "violation TailIsWrittenOnce",
    ),
    (
        "tail-control-lost-page-s-first-pages-handed-out",
        "violation LostPageIsHeld",
    ),
    (
        "tail-control-lost-page-takes-another-page-s-owners",
        "violation LostPageLosesItsOwnersAlone",
    ),
    (
        "tail-control-object-with-no-row-lost-to-a-failed-read",
        "violation LostPageLosesItsOwnersAlone",
    ),
    (
        "tail-control-lost-page-s-owners-stay-listed",
        "violation LostPageLosesItsOwnersAlone",
    ),
    (
        "tail-control-removal-takes-the-page-s-other-owners",
        "violation OtherOwnersStand",
    ),
    (
        "tail-control-units-back-under-an-open-hit",
        "violation OtherOwnersStand",
    ),
    (
        "tail-control-replaced-version-s-units-back-under-an-open-hit",
        "violation OtherOwnersStand",
    ),
    (
        "tail-control-answer-ahead-of-the-first-page",
        "violation ListedIsWritten",
    ),
    (
        "tail-control-INSERT-ahead-of-the-tail-page-s-end",
        "violation ListedIsWritten",
    ),
    (
        "tail-control-REMOVE-behind-the-tail-page-s-end",
        "violation ReplacedVersionStaysOut",
    ),
    (
        "tail-control-dropped-INSERT-that-still-comes",
        "violation EndedFillIsUnlisted",
    ),
    (
        "tail-control-checkpoint-lists-a-pending-fill",
        "violation ListedIsWritten",
    ),
    (
        "tail-control-slot-used-again-ahead-of-the-tail-page-s-end",
        "violation ListedIsWritten",
    ),
    (
        "tail-control-replaced-version-s-units-back-ahead-of-the-certified-end",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-failed-page-s-answered-fills-stay-visible",
        "violation FailedPageIsKept",
    ),
    (
        "tail-control-planned-stop-with-a-page-open",
        "violation PlannedStopRecordsEach",
    ),
    (
        "tail-control-moved-row-s-old-page-back-at-the-durable-end",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-moved-row-s-old-page-back-behind-an-equal-earlier-record",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-control-moving-record-installs-its-object",
        "violation OtherOwnersStand",
    ),
    (
        "tail-control-skipped-moving-record-drops-the-rest-of-its-block",
        "violation OtherOwnersStand",
    ),
    (
        "tail-control-moving-record-ahead-of-the-new-page-s-end",
        "violation OtherOwnersStand",
    ),
    (
        "tail-control-old-page-back-under-a-hit-that-read-it",
        "violation OtherOwnersStand",
    ),
    (
        "tail-control-load-counts-a-moved-object-at-its-old-page",
        "violation PoolIsFree",
    ),
    (
        "tail-control-page-waits-for-a-second-fill",
        "violation progress",
    ),
];
