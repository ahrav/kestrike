#![cfg(target_os = "linux")]

use std::fs;

use crate::quint_check::tree;
use crate::quint_endbind_cli::{changed_lines, listed_as_registered, verify};
use crate::quint_starting_cli::{SILENT, run};

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_instance_property_and_model() {
    let tracked = fs::read_to_string(tree().join("quint/rewrite.qnt")).expect("the model reads");
    let invariant = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let temporal = "expected 'Error: Temporal property q_temporalProps was violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    let default = r#"TENURES = 2, FILLS = 0, READ = Set(1), HITS = 2, LIMIT = 1, COMMANDS = 1, FOLLOWS = false, CLOSES = "decision", DRIVE = "whole", DISABLE = true"#;
    let filled = default.replace("FILLS = 0", "FILLS = 1");
    let broad = filled
        .replace("TENURES = 2", "TENURES = 3")
        .replace("HITS = 2", "HITS = 1");
    let two = default.replace("COMMANDS = 1", "COMMANDS = 2");
    let followed = two.replace("FOLLOWS = false", "FOLLOWS = true");
    let alone = followed.replace("HITS = 2", "HITS = 1");
    let torn = default.replace("whole", "torn");
    let late = default.replace("decision", "submit");
    let outlive = filled.replace("DISABLE = true", "DISABLE = false");
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, usize, &str, usize); 13] = [
        ("rewrite-safety", completed, "safety", 0, default, 0),
        ("rewrite-torn-any-drive", completed, "anyDrive", 0, &torn, 0),
        ("rewrite-broad-third-tenure-safety", completed, "safety", 0, &broad, 0),
        ("rewrite-progress", completed, "progress", 0, default, 0),
        ("rewrite-hold-ends", completed, "holdEnds", 0, default, 0),
        ("rewrite-reach-ends-well", invariant, "unreached", 7, default, 0),
        ("rewrite-control-failed-record-stays-listed", invariant, "FailedRecordLeaves", 5, default, 1),
        ("rewrite-control-writes-outlive-the-next-connect", invariant, "ListedObjectLiesWhole", 9, &outlive, 0),
        ("rewrite-control-most-read-object-is-never-written-again", temporal, "progress", 0, &late, 0),
        ("rewrite-control-no-count-ends-the-hold", temporal, "holdEnds", 0, default, 1),
        ("rewrite-two-commands-safety", completed, "safety", 0, &followed, 0),
        ("rewrite-two-commands-hold-ends", completed, "holdEnds", 0, &alone, 0),
        ("rewrite-control-second-submit-refused-behind-the-first", invariant, "NoCommandIsLeftBehind", 5, &two, 1),
    ];
    for (case, wanted, property, steps, instance, changes) in rows {
        let step: &[&str] = if steps > 0 {
            &["--step", "recipe"]
        } else {
            &[]
        };
        let (run, argv) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        let mut words = verify("rewrite", case, property, step);
        if ["progress", "holdEnds"].contains(&property) {
            let flag = words.iter_mut().find(|word| *word == "--invariant");
            *flag.expect("the property has a flag") = "--temporal".into();
        }
        assert_eq!(argv, Some(words), "{case}");
        let text = &run.files[&format!("out/{case}/case.qnt")];
        let import = format!("import rewrite(BOUND = {steps}, {instance}).* from \"./rewrite\"");
        assert!(text.contains(&import), "{case}: {text}");
        let checked = &run.files[&format!("out/{case}/rewrite.qnt")];
        assert_eq!(changed_lines(&tracked, checked).len(), changes, "{case}");
    }
}

#[test]
fn the_tool_lists_the_family_s_cases_with_the_outcomes_the_registry_pins() {
    listed_as_registered("rewrite", &CASES, "payload-", Some("tail-typecheck"));
}

const CASES: [(&str, &str); 114] = [
    ("rewrite-typecheck", "ok"),
    ("rewrite-safety", "ok safety"),
    ("rewrite-third-tenure-safety", "ok safety"),
    ("rewrite-fill-safety", "ok safety"),
    ("rewrite-both-keys-safety", "ok safety"),
    ("rewrite-two-rewrites-safety", "ok safety"),
    ("rewrite-torn-any-drive", "ok anyDrive"),
    ("rewrite-wide-any-drive", "ok anyDrive"),
    ("rewrite-broad-third-tenure-safety", "ok safety"),
    ("rewrite-broad-both-keys-safety", "ok safety"),
    ("rewrite-asking-hit-safety", "ok safety"),
    ("rewrite-asking-hit-third-tenure-safety", "ok safety"),
    ("rewrite-two-commands-safety", "ok safety"),
    ("rewrite-two-commands-third-tenure-safety", "ok safety"),
    ("rewrite-two-commands-fill-safety", "ok safety"),
    ("rewrite-two-commands-torn-any-drive", "ok anyDrive"),
    ("rewrite-two-commands-wide-any-drive", "ok anyDrive"),
    ("rewrite-progress", "ok progress"),
    ("rewrite-hold-ends", "ok holdEnds"),
    ("rewrite-two-commands-progress", "ok progress"),
    ("rewrite-two-commands-hold-ends", "ok holdEnds"),
    ("rewrite-reach-ends-well", "violation unreached"),
    ("rewrite-reach-open-read-ends-first", "violation unreached"),
    (
        "rewrite-reach-given-up-beside-an-open-read-then-the-held-hit-reads",
        "violation unreached",
    ),
    (
        "rewrite-reach-decided-again-behind-a-give-up",
        "violation unreached",
    ),
    ("rewrite-reach-held-hit-goes-on", "violation unreached"),
    (
        "rewrite-reach-reset-between-two-blocks-then-warm",
        "violation unreached",
    ),
    (
        "rewrite-reach-reset-between-two-blocks-then-cold",
        "violation unreached",
    ),
    (
        "rewrite-reach-object-of-an-earlier-tenure",
        "violation unreached",
    ),
    (
        "rewrite-reach-kill-puts-other-bytes-on-the-second-block",
        "violation unreached",
    ),
    (
        "rewrite-reach-kill-puts-another-record-on-the-place",
        "violation unreached",
    ),
    (
        "rewrite-reach-error-lands-late-and-its-removal-is-lost",
        "violation unreached",
    ),
    (
        "rewrite-reach-failed-record-is-read-ahead-of-its-removal",
        "violation unreached",
    ),
    (
        "rewrite-reach-held-hit-ends-behind-the-deadline",
        "violation unreached",
    ),
    (
        "rewrite-reach-short-end-then-the-place-used-behind-the-next-start",
        "violation unreached",
    ),
    (
        "rewrite-reach-INVALIDATE-meanwhile-then-the-place-used-again",
        "violation unreached",
    ),
    (
        "rewrite-reach-eviction-meanwhile-then-an-error",
        "violation unreached",
    ),
    (
        "rewrite-reach-authority-lost-meanwhile",
        "violation unreached",
    ),
    (
        "rewrite-reach-success-behind-the-deadline-beside-a-successor",
        "violation unreached",
    ),
    (
        "rewrite-reach-torn-first-block-is-missed",
        "violation unreached",
    ),
    (
        "rewrite-reach-torn-second-block-is-missed",
        "violation unreached",
    ),
    (
        "rewrite-reach-unit-across-two-places-costs-the-neighbour",
        "violation unreached",
    ),
    (
        "rewrite-reach-asking-hit-hands-out-behind-the-terminal",
        "violation unreached",
    ),
    (
        "rewrite-reach-asking-hit-ends-with-no-byte-behind-an-INVALIDATE",
        "violation unreached",
    ),
    (
        "rewrite-reach-asking-hit-cancelled-then-the-deadline-ends-the-hold",
        "violation unreached",
    ),
    (
        "rewrite-reach-two-commands-end-in-the-other-order",
        "violation unreached",
    ),
    (
        "rewrite-reach-one-command-ends-ahead-of-the-other-s-submit",
        "violation unreached",
    ),
    (
        "rewrite-reach-first-command-fails-and-the-second-ends-well",
        "violation unreached",
    ),
    (
        "rewrite-reach-second-command-fails-and-the-first-lands-later",
        "violation unreached",
    ),
    (
        "rewrite-reach-first-command-fails-ahead-of-the-second-s-submit",
        "violation unreached",
    ),
    (
        "rewrite-reach-INVALIDATE-between-the-submits-then-the-place-used-again",
        "violation unreached",
    ),
    (
        "rewrite-reach-authority-lost-between-the-submits",
        "violation unreached",
    ),
    (
        "rewrite-reach-one-command-over-its-deadline",
        "violation unreached",
    ),
    (
        "rewrite-reach-reset-between-the-submits-then-warm",
        "violation unreached",
    ),
    (
        "rewrite-reach-second-command-refused-and-the-record-stays",
        "violation unreached",
    ),
    (
        "rewrite-reach-new-hit-waits-through-the-second-read",
        "violation unreached",
    ),
    (
        "rewrite-reach-second-read-fails-its-check-and-the-rewrite-goes",
        "violation unreached",
    ),
    (
        "rewrite-reach-given-up-ahead-of-the-second-piece",
        "violation unreached",
    ),
    (
        "rewrite-control-source-read-in-part",
        "violation RewriteChangesNoByte",
    ),
    (
        "rewrite-control-buffer-back-ahead-of-the-terminal",
        "violation RewriteChangesNoByte",
    ),
    (
        "rewrite-control-rewrite-takes-an-identity-of-its-own",
        "violation RewriteNamesNothingAnew",
    ),
    (
        "rewrite-control-rewrite-journals-its-record-anew",
        "violation RewriteNamesNothingAnew",
    ),
    (
        "rewrite-control-place-freed-at-an-INVALIDATE",
        "violation OpenPlaceGoesToNobody",
    ),
    (
        "rewrite-control-place-freed-at-an-eviction",
        "violation OpenPlaceGoesToNobody",
    ),
    (
        "rewrite-control-place-freed-at-a-loss-of-the-authority",
        "violation OpenPlaceGoesToNobody",
    ),
    (
        "rewrite-control-failed-record-stays-listed",
        "violation FailedRecordLeaves",
    ),
    (
        "rewrite-control-failed-record-leaves-the-index-alone",
        "violation FailedRecordLeaves",
    ),
    (
        "rewrite-control-short-end-taken-for-a-success",
        "violation FailedRecordLeaves",
    ),
    (
        "rewrite-control-failed-place-given-out-again",
        "violation FailedPlaceStaysHeld",
    ),
    (
        "rewrite-control-failed-rewrite-lands-over-a-successor",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-control-failed-record-decided-again",
        "violation FailedRecordIsNoSource",
    ),
    (
        "rewrite-control-late-completion-removes-the-successor",
        "violation SuccessorIsUntouched",
    ),
    (
        "rewrite-control-deadline-taken-for-an-end",
        "violation DeadlineIsNoEnd",
    ),
    (
        "rewrite-control-buffer-back-at-the-deadline",
        "violation DeadlineIsNoEnd",
    ),
    (
        "rewrite-control-decided-ahead-of-the-slot",
        "violation NoHitWaitsForASlot",
    ),
    (
        "rewrite-control-give-up-keeps-its-slot",
        "violation SlotGoesBack",
    ),
    (
        "rewrite-control-given-up-behind-the-submit",
        "violation RewriteIsAlone",
    ),
    (
        "rewrite-control-decided-again-while-a-hit-waits",
        "violation HitWaitsForOneRewrite",
    ),
    (
        "rewrite-control-hits-wait-from-the-submit-on",
        "violation NoReadStartsBehindTheDecision",
    ),
    (
        "rewrite-control-submit-ahead-of-an-open-read-s-end",
        "violation RewriteIsAlone",
    ),
    (
        "rewrite-control-hit-reads-beside-the-rewrite",
        "violation RewriteIsAlone",
    ),
    (
        "rewrite-control-submit-asks-no-close",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-submit-asks-no-authority",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-submit-asks-no-grant",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-submit-asks-no-revocation",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-rewrite-lands-over-a-successor",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-control-held-hit-asks-no-close",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-held-hit-asks-no-authority",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-held-hit-asks-no-grant",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-held-hit-asks-no-revocation",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-asking-hit-asks-no-revocation",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-asking-hit-asks-no-authority",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-rewrites-past-their-limit",
        "violation RewritesAreFew",
    ),
    (
        "rewrite-control-rewrite-ahead-of-a-waiting-fill",
        "violation RewriteYieldsToFills",
    ),
    (
        "rewrite-control-record-s-identity-unasked",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "rewrite-control-block-s-checksum-unasked",
        "violation RestartServesWholeOrMisses",
    ),
    (
        "rewrite-control-writes-outlive-the-next-connect",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-control-drive-tears-a-block",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-control-drive-updates-two-places-as-one",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-control-buffers-back-at-the-first-end",
        "violation RewriteChangesNoByte",
    ),
    (
        "rewrite-control-place-back-at-the-first-end",
        "violation OpenPlaceGoesToNobody",
    ),
    (
        "rewrite-control-place-of-two-commands-lands-over-a-successor",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-control-second-submit-refused-behind-the-first",
        "violation NoCommandIsLeftBehind",
    ),
    (
        "rewrite-control-first-command-s-error-forgotten",
        "violation FailedRecordLeaves",
    ),
    (
        "rewrite-control-unsent-second-command-costs-the-record",
        "violation UnsentCostsNoRecord",
    ),
    (
        "rewrite-control-first-buffer-back-ahead-of-the-second-read",
        "violation RewriteChangesNoByte",
    ),
    (
        "rewrite-control-second-piece-unchecked",
        "violation RewriteChangesNoByte",
    ),
    (
        "rewrite-control-new-hits-read-beside-the-second-read",
        "violation NoReadStartsBehindTheDecision",
    ),
    (
        "rewrite-control-second-submit-asks-no-authority",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-second-submit-asks-no-revocation",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-control-most-read-object-is-never-written-again",
        "violation progress",
    ),
    (
        "rewrite-control-no-count-ends-the-hold",
        "violation holdEnds",
    ),
    (
        "rewrite-control-rewrite-outlives-its-second-read",
        "violation progress",
    ),
    (
        "rewrite-control-deadline-goes-with-the-asking-hit",
        "violation holdEnds",
    ),
];
