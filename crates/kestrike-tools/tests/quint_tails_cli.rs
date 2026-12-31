#![cfg(target_os = "linux")]

use std::fs;

use crate::quint_check::tree;
use crate::quint_endbind_cli::{listed_as_registered, verify};
use crate::quint_starting_cli::{SILENT, run};

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_instance_invariant_and_model() {
    let tracked = fs::read_to_string(tree().join("quint/tails.qnt")).expect("the model reads");
    let violation = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, usize, usize); 5] = [
        ("tails-safety", completed, "safety", 0, 0),
        ("tails-reach-cut-behind-an-answer-leaves-the-key-a-miss", violation, "unreached", 6, 0),
        ("tails-reach-replaced-version-read-again-where-the-cut-took-its-REMOVE", violation, "unreached", 14, 0),
        ("tails-control-row-asked-by-the-slot", violation, "HitServesItsOwnBytes", 9, 1),
        ("tails-control-stop-counts-no-answered-object", violation, "StopCountsItsLosses", 5, 1),
    ];
    for (case, wanted, invariant, steps, changes) in rows {
        let step: &[&str] = if steps > 0 {
            &["--step", "recipe"]
        } else {
            &[]
        };
        let (run, argv) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        assert_eq!(argv, Some(verify("tails", case, invariant, step)), "{case}");
        let text = &run.files[&format!("out/{case}/case.qnt")];
        let import =
            format!("import tails(BOUND = {steps}, HITS = 2, SLOTS = 2).* from \"./tails\"");
        assert!(text.contains(&import), "{case}: {text}");
        let checked = &run.files[&format!("out/{case}/tails.qnt")];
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
    listed_as_registered("tails", &CASES, "following-", Some("writer-typecheck"));
}

#[rustfmt::skip]
const CASES: [(&str, &str); 17] = [
    ("tails-typecheck", "ok"),
    ("tails-safety", "ok safety"),
    ("tails-reach-read-takes-the-row-from-the-list-ahead-of-the-page", "violation unreached"),
    ("tails-reach-read-takes-the-row-from-the-page-behind-the-record", "violation unreached"),
    ("tails-reach-read-across-an-INVALIDATE-takes-the-row-from-the-list", "violation unreached"),
    ("tails-reach-second-object-of-a-slot-takes-its-own-row", "violation unreached"),
    ("tails-reach-wait-for-the-INSERT-ends-and-the-object-leaves", "violation unreached"),
    ("tails-reach-object-of-a-failed-page-is-read-from-the-list-until-it-leaves", "violation unreached"),
    ("tails-reach-page-lands-for-the-answered-object-beside-a-fill-with-no-answer", "violation unreached"),
    ("tails-reach-stop-counts-the-answered-object-with-no-INSERT", "violation unreached"),
    ("tails-reach-cut-behind-an-answer-leaves-the-key-a-miss", "violation unreached"),
    ("tails-reach-replaced-version-read-again-where-the-cut-took-its-REMOVE", "violation unreached"),
    ("tails-control-row-asked-by-the-slot", "violation HitServesItsOwnBytes"),
    ("tails-control-row-asked-under-the-slot-s-mark", "violation SoundObjectIsServed"),
    ("tails-control-INVALIDATE-leaves-the-waiting-INSERT", "violation JournalNamesTheIndex"),
    ("tails-control-bad-end-keeps-its-objects-in-the-index", "violation LostIsAMiss"),
    ("tails-control-stop-counts-no-answered-object", "violation StopCountsItsLosses"),
];
