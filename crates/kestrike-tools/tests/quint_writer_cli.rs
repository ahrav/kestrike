#![cfg(target_os = "linux")]

use std::fs;

use crate::quint_check::tree;
use crate::quint_endbind_cli::{changed_lines, listed_as_registered, verify};
use crate::quint_starting_cli::{SILENT, run};

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_instance_property_and_model() {
    let tracked = fs::read_to_string(tree().join("quint/writer.qnt")).expect("the model reads");
    let invariant = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let temporal = "expected 'Error: Temporal property q_temporalProps was violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    let two = "THREADS = Set(1, 2), ORDERS = Set(1)";
    let one = "THREADS = Set(1), ORDERS = Set(1)";
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, usize, &str, usize); 7] = [
        ("writer-safety", completed, "safety", 0, two, 0),
        ("writer-two-orders-safety", completed, "safety", 0, "THREADS = Set(1), ORDERS = Set(1, 2)", 0),
        ("writer-withdrawal-ends", completed, "withdrawalEnds", 0, one, 0),
        ("writer-reach-publication-behind-both-orders", invariant, "unreached", 16, "THREADS = Set(1, 2), ORDERS = Set(1, 2)", 0),
        ("writer-control-drain-forgets-one-ring", invariant, "drainedHoldsNothing", 7, two, 1),
        ("writer-control-intake-open-behind-the-count", invariant, "drainedHoldsNothing", 8, two, 2),
        ("writer-control-block-of-a-withdrawn-tenure-stays-in-its-ring", temporal, "withdrawalEnds", 0, one, 1),
    ];
    for (case, wanted, property, steps, instance, changes) in rows {
        let step: &[&str] = if steps == 0 {
            &[]
        } else {
            &["--step", "recipe"]
        };
        let (run, argv) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        let mut words = verify("writer", case, property, step);
        if property == "withdrawalEnds" {
            let flag = words.iter_mut().find(|word| *word == "--invariant");
            *flag.expect("the property has a flag") = "--temporal".into();
        }
        assert_eq!(argv, Some(words), "{case}");
        let text = &run.files[&format!("out/{case}/case.qnt")];
        let import = format!("import writer(BOUND = {steps}, {instance}).* from \"./writer\"");
        assert!(text.contains(&import), "{case}: {text}");
        let checked = &run.files[&format!("out/{case}/writer.qnt")];
        assert_eq!(changed_lines(&tracked, checked).len(), changes, "{case}");
    }
}

#[test]
fn the_tool_lists_the_family_s_cases_with_the_outcomes_the_registry_pins() {
    listed_as_registered("writer", &CASES, "following-", Some("rows-typecheck"));
}

const CASES: [(&str, &str); 41] = [
    ("writer-typecheck", "ok"),
    ("writer-safety", "ok safety"),
    ("writer-two-orders-safety", "ok safety"),
    ("writer-withdrawal-ends", "ok withdrawalEnds"),
    (
        "writer-reach-answer-rests-on-its-block",
        "violation unreached",
    ),
    (
        "writer-reach-earlier-end-meets-the-set-s-next-upload",
        "violation unreached",
    ),
    (
        "writer-reach-later-block-waits-for-the-earlier-one",
        "violation unreached",
    ),
    (
        "writer-reach-failed-block-is-written-again-under-its-number",
        "violation unreached",
    ),
    (
        "writer-reach-order-goes-out-behind-the-withdrawal-and-the-drain-waits",
        "violation unreached",
    ),
    (
        "writer-reach-publication-behind-the-withdrawal-and-the-drain-waits",
        "violation unreached",
    ),
    (
        "writer-reach-volume-handed-over-behind-the-drain",
        "violation unreached",
    ),
    (
        "writer-reach-flip-that-the-host-asked-for",
        "violation unreached",
    ),
    (
        "writer-reach-next-tenure-serves-behind-the-drain",
        "violation unreached",
    ),
    (
        "writer-reach-detached-host-s-orders-reach-no-device",
        "violation unreached",
    ),
    (
        "writer-reach-order-goes-out-behind-a-thread-s-end",
        "violation unreached",
    ),
    (
        "writer-reach-INVALIDATE-on-the-way-ends-the-upload",
        "violation unreached",
    ),
    (
        "writer-reach-window-ends-and-a-Report-opens-it",
        "violation unreached",
    ),
    (
        "writer-reach-publication-behind-both-orders",
        "violation unreached",
    ),
    (
        "writer-control-word-read-at-the-hand-over",
        "violation sentUnderItsWord",
    ),
    (
        "writer-control-drain-counts-the-device-alone",
        "violation drainedHoldsNothing",
    ),
    (
        "writer-control-drain-forgets-one-ring",
        "violation drainedHoldsNothing",
    ),
    (
        "writer-control-drain-forgets-the-Report",
        "violation drainedHoldsNothing",
    ),
    (
        "writer-control-intake-open-behind-the-count",
        "violation drainedHoldsNothing",
    ),
    (
        "writer-control-drain-counts-no-upload",
        "violation drainedHoldsNothing",
    ),
    (
        "writer-control-count-raised-behind-the-look-at-the-intake",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "writer-control-count-falls-at-the-submit",
        "violation countIsTrue",
    ),
    (
        "writer-control-end-without-its-generation",
        "violation endsGoHome",
    ),
    (
        "writer-control-upload-published-by-an-earlier-one-s-end",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "writer-control-next-upload-beside-an-order-at-the-device",
        "violation publishedIsWhole",
    ),
    (
        "writer-control-ends-counted-by-their-number",
        "violation publishedIsWhole",
    ),
    (
        "writer-control-publication-by-a-word-ahead-of-the-last-end",
        "violation publishedIsWhole",
    ),
    (
        "writer-control-publication-ahead-of-the-body-s-check",
        "violation publishedIsWhole",
    ),
    (
        "writer-control-publication-behind-an-INVALIDATE",
        "violation removedStaysRemoved",
    ),
    (
        "writer-control-blocks-leave-as-they-come",
        "violation journalInItsOrder",
    ),
    (
        "writer-control-answer-ahead-of-its-block",
        "violation journalInItsOrder",
    ),
    (
        "writer-control-thread-publishes-behind-a-failure",
        "violation fateIsShared",
    ),
    (
        "writer-control-writer-goes-on-by-the-other-pair",
        "violation fateIsShared",
    ),
    (
        "writer-control-thread-serves-behind-a-failure",
        "violation fateIsShared",
    ),
    (
        "writer-control-window-counts-from-the-answer-s-arrival",
        "violation oneHostServes",
    ),
    (
        "writer-control-INVALIDATE-passed-over-in-such-a-window",
        "violation removedStaysRemoved",
    ),
    (
        "writer-control-block-of-a-withdrawn-tenure-stays-in-its-ring",
        "violation withdrawalEnds",
    ),
];
