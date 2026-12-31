#![cfg(target_os = "linux")]

use std::fs;

use crate::quint_check::tree;
use crate::quint_endbind_cli::{changed_lines, listed_as_registered, verify};
use crate::quint_starting_cli::{SILENT, run};

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_instance_property_and_model() {
    let tracked = fs::read_to_string(tree().join("quint/rows.qnt")).expect("the model reads");
    let invariant = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, usize, usize); 4] = [
        ("rows-safety", completed, "safety", 0, 0),
        ("rows-reach-start-over-a-checkpoint", invariant, "unreached", 7, 0),
        ("rows-control-no-check-of-a-wrong-base", invariant, "startsAsToday", 4, 1),
        ("rows-control-failed-check-ends-the-log", invariant, "givesNoMore", 7, 1),
    ];
    for (case, wanted, property, steps, changes) in rows {
        let step: &[&str] = if steps == 0 {
            &[]
        } else {
            &["--step", "recipe"]
        };
        let (run, argv) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        assert_eq!(argv, Some(verify("rows", case, property, step)), "{case}");
        let text = &run.files[&format!("out/{case}/case.qnt")];
        let import = format!(
            "import rows(BOUND = {steps}, KEYS = Set(1, 2), OBJECTS = 3, BLOCKS = 3).* from \"./rows\""
        );
        assert!(text.contains(&import), "{case}: {text}");
        let checked = &run.files[&format!("out/{case}/rows.qnt")];
        assert_eq!(changed_lines(&tracked, checked).len(), changes, "{case}");
    }
}

#[test]
fn the_tool_lists_the_family_s_cases_with_the_outcomes_the_registry_pins() {
    listed_as_registered("rows", &CASES, "writer-", None);
}

const CASES: [(&str, &str); 18] = [
    ("rows-typecheck", "ok"),
    ("rows-safety", "ok safety"),
    (
        "rows-reach-pair-takes-the-next-block-where-one-row-is-left",
        "violation unreached",
    ),
    (
        "rows-reach-old-object-stands-where-both-rows-are-lost",
        "violation unreached",
    ),
    (
        "rows-reach-new-object-stands-where-both-rows-passed",
        "violation unreached",
    ),
    (
        "rows-reach-wrong-base-refuses-behind-a-last-row-with-its-own-value",
        "violation unreached",
    ),
    (
        "rows-reach-wrong-base-that-no-row-takes-changes-nothing",
        "violation unreached",
    ),
    (
        "rows-reach-damage-ahead-of-a-passed-block-refuses",
        "violation unreached",
    ),
    (
        "rows-reach-damage-below-the-certified-end-refuses",
        "violation unreached",
    ),
    (
        "rows-reach-damage-of-the-last-block-ends-the-log",
        "violation unreached",
    ),
    ("rows-reach-start-over-a-checkpoint", "violation unreached"),
    (
        "rows-control-pair-over-two-blocks",
        "violation startsAsToday",
    ),
    (
        "rows-control-pair-over-two-blocks-with-a-capture-between",
        "violation givesNoMore",
    ),
    (
        "rows-control-removal-of-a-pair-with-another-cause",
        "violation startsAsToday",
    ),
    (
        "rows-control-no-check-of-a-wrong-base",
        "violation startsAsToday",
    ),
    (
        "rows-control-check-of-the-last-insert-alone",
        "violation startsAsToday",
    ),
    (
        "rows-control-failed-check-ends-the-log",
        "violation givesNoMore",
    ),
    (
        "rows-control-check-of-the-bases",
        "violation refusesForACause",
    ),
];
