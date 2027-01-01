#![cfg(target_os = "linux")]

use std::fs;

use crate::quint_check::tree;
use crate::quint_endbind_cli::{changed_lines, listed_as_registered, verify};
use crate::quint_starting_cli::{SILENT, run};

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_instance_invariant_and_model() {
    let tracked = fs::read_to_string(tree().join("quint/unread.qnt")).expect("the model reads");
    let violation = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    let faults = |back: &str| {
        format!(
            "LOG = 2, LOSES = \"unit\", CHANGES = true, MISREADS = true, READS_BACK = \"{back}\""
        )
    };
    let lost = |what: &str, back: &str| {
        format!(
            "LOG = 2, LOSES = \"{what}\", CHANGES = false, MISREADS = false, READS_BACK = \"{back}\""
        )
    };
    let whole = "LOG = 2, LOSES = \"pass\", CHANGES = true, MISREADS = true, READS_BACK = \"none\"";
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, usize, &str, usize); 13] = [
        ("unread-safety", completed, "safety", 0, &faults("none"), 0),
        ("unread-read-back-safety", completed, "comparedSafety", 0, &faults("all"), 0),
        ("unread-last-unit-read-back-safety", completed, "comparedSafety", 0, &faults("last"), 0),
        ("unread-read-back-serves-every-durable-row-under-lost-writes", completed, "DurableRowIsServed", 0, &lost("unit", "all"), 0),
        ("unread-last-unit-read-back-serves-every-durable-row-under-lost-passes", completed, "DurableRowIsServed", 0,
         &lost("pass", "last"), 0),
        ("unread-read-back-carries-the-cut-with-no-identity", completed, "OnlyTheNamedCut", 0, &faults("all"), 1),
        ("unread-reach-both-writes-lost-and-the-start-is-cold", violation, "unreached", 8, &faults("none"), 0),
        ("unread-reach-lost-pass-ends-unpublished-and-the-old-slot-and-the-journal-serve", violation, "unreached", 16,
         &lost("pass", "last").replace("false", "true"), 0),
        ("unread-with-no-unit-read-back-the-record-names-a-lost-pass", violation, "LostPassIsNotNamed", 7, whole, 0),
        ("unread-with-the-last-unit-read-back-another-lost-unit-costs-its-row", violation, "DurableRowIsServed", 9,
         &lost("unit", "last"), 0),
        ("unread-with-the-last-unit-alone-written-again-a-lost-pass-costs-its-rows", violation, "DurableRowIsServed", 11,
         &lost("pass", "last"), 1),
        ("unread-control-fill-ahead-of-the-Publish", violation, "NoOlderVersion", 11, &faults("none"), 1),
        ("unread-control-pass-takes-the-named-slot", violation, "NamedSlotIsNotWritten", 8, &faults("none"), 1),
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
            Some(verify("unread", case, invariant, step)),
            "{case}"
        );
        let text = &run.files[&format!("out/{case}/case.qnt")];
        let import = format!("import unread(BOUND = {steps}, {instance}).* from \"./unread\"");
        assert!(text.contains(&import), "{case}: {text}");
        let checked = &run.files[&format!("out/{case}/unread.qnt")];
        assert_eq!(changed_lines(&tracked, checked).len(), changes, "{case}");
    }
}

#[test]
fn the_tool_lists_the_family_s_cases_with_the_outcomes_the_registry_pins() {
    listed_as_registered("unread", &CASES, "tails-", None);
}

#[rustfmt::skip]
const CASES: [(&str, &str); 28] = [
    ("unread-typecheck", "ok"),
    ("unread-safety", "ok safety"),
    ("unread-read-back-safety", "ok comparedSafety"),
    ("unread-last-unit-read-back-safety", "ok comparedSafety"),
    ("unread-read-back-serves-every-durable-row-under-lost-writes", "ok DurableRowIsServed"),
    ("unread-last-unit-read-back-serves-every-durable-row-under-lost-passes", "ok DurableRowIsServed"),
    ("unread-read-back-carries-the-cut-with-no-identity", "ok OnlyTheNamedCut"),
    ("unread-reach-lost-write-costs-a-row-that-the-journal-held", "violation unreached"),
    ("unread-reach-lost-write-costs-the-journal-s-rows-where-the-start-is-cold", "violation unreached"),
    ("unread-reach-lost-write-costs-its-row-alone-and-both-keys-serve-again", "violation unreached"),
    ("unread-reach-changed-unit-costs-its-row-alone-and-both-keys-serve-again", "violation unreached"),
    ("unread-reach-misread-unit-costs-its-row-alone-and-both-keys-serve-again", "violation unreached"),
    ("unread-reach-misread-unit-read-whole-at-the-next-start", "violation unreached"),
    ("unread-reach-both-writes-lost-and-the-start-is-cold", "violation unreached"),
    ("unread-reach-cold-start-clears-the-record-and-both-keys-serve-again", "violation unreached"),
    ("unread-reach-lost-pass-ends-unpublished-and-the-old-slot-and-the-journal-serve", "violation unreached"),
    ("unread-with-no-unit-read-back-the-record-names-a-lost-pass", "violation LostPassIsNotNamed"),
    ("unread-with-the-last-unit-read-back-another-lost-unit-costs-its-row", "violation DurableRowIsServed"),
    ("unread-with-the-last-unit-alone-written-again-a-lost-pass-costs-its-rows", "violation DurableRowIsServed"),
    ("unread-control-sum-checked-and-not-the-identity", "violation OnlyTheNamedCut"),
    ("unread-control-identity-checked-and-not-the-sum", "violation OnlyTheNamedCut"),
    ("unread-control-fill-ahead-of-the-Publish", "violation NoOlderVersion"),
    ("unread-control-hold-ends-at-the-Publish-s-submission", "violation NoOlderVersion"),
    ("unread-control-failing-unit-counted-as-whole", "violation LossIsAccounted"),
    ("unread-control-failing-unit-left-out-of-the-report", "violation LossIsAccounted"),
    ("unread-control-cold-start-that-tells-of-no-loss", "violation DurableRowIsServedOrTold"),
    ("unread-control-pass-takes-the-named-slot", "violation NamedSlotIsNotWritten"),
    ("unread-control-pass-takes-the-slot-of-a-Publish-on-its-way", "violation NamedSlotIsNotWritten"),
];
