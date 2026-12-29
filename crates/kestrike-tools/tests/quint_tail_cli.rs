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
    let default =
        r#"TENURES = 2, FILLS = 1, NAMED = "row", MIXED = false, HITS = 0, TURNS = false"#;
    let third = default.replace("TENURES = 2", "TENURES = 3");
    let read = default.replace("HITS = 0", "HITS = 1");
    let turns = default.replace("TURNS = false", "TURNS = true");
    let misread = third.replace("row", "block");
    let broad = misread.replace("HITS = 0", "HITS = 1");
    let any_role = default
        .replace("FILLS = 1", "FILLS = 2")
        .replace("MIXED = false", "MIXED = true");
    let own = "HitServesItsOwnBytes";
    let unnamed = "HandedOutIsUnnamed";
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, usize, &str, usize); 11] = [
        ("tail-safety", completed, "safety", 0, default, 0),
        ("tail-hit-safety", completed, "safety", 0, &read, 0),
        ("tail-names-alone", completed, own, 0, &read, 3),
        ("tail-broad-block-third-tenure-safety", completed, "safety", 0, &broad, 0),
        ("tail-broad-any-role-two-fills-safety", completed, "safety", 0, &any_role, 0),
        ("tail-progress", completed, "progress", 0, &turns, 0),
        ("tail-reach-start-loses-one-page-and-serves-the-other", violation, "unreached", 12, default, 0),
        ("tail-control-owner-of-a-misread-INSERT-forgotten", violation, unnamed, 4, &misread, 1),
        ("tail-control-page-count-from-the-installed-owners-alone", violation, unnamed, 11, &third, 1),
        ("tail-control-row-s-allocation-word-not-compared", violation, own, 12, default, 2),
        ("tail-control-page-waits-for-a-second-fill", temporal, "progress", 0, &turns, 1),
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
    listed_as_registered("tail", &CASES, "payload-", Some("displaced-typecheck"));
}

const CASES: [(&str, &str); 50] = [
    ("tail-typecheck", "ok"),
    ("tail-safety", "ok safety"),
    ("tail-block-safety", "ok safety"),
    ("tail-hit-safety", "ok safety"),
    ("tail-two-fills-safety", "ok safety"),
    ("tail-turns-safety", "ok safety"),
    ("tail-third-tenure-safety", "ok safety"),
    ("tail-names-alone", "ok HitServesItsOwnBytes"),
    ("tail-broad-two-fills-hit-safety", "ok safety"),
    ("tail-broad-two-fills-turns-safety", "ok safety"),
    ("tail-broad-block-third-tenure-safety", "ok safety"),
    ("tail-broad-any-role-two-fills-safety", "ok safety"),
    ("tail-broad-any-role-third-tenure-safety", "ok safety"),
    ("tail-progress", "ok progress"),
    (
        "tail-reach-lone-fill-on-an-idle-device-leaves-with-its-turn",
        "violation unreached",
    ),
    (
        "tail-reach-page-waits-one-turn-and-takes-the-next-turn-s-fill",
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
        "tail-control-count-at-zero-behind-a-damaged-checkpoint-unit",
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
        "tail-control-lost-page-s-owners-stay-listed",
        "violation LostPageLosesItsOwnersAlone",
    ),
    (
        "tail-control-removal-takes-the-page-s-other-owners",
        "violation OtherOwnersStand",
    ),
    (
        "tail-control-page-waits-as-long-as-the-device-is-busy",
        "violation PageWaitsOneTurnAtMost",
    ),
    (
        "tail-control-units-back-under-an-open-hit",
        "violation OtherOwnersStand",
    ),
    (
        "tail-control-page-waits-for-a-second-fill",
        "violation progress",
    ),
];
