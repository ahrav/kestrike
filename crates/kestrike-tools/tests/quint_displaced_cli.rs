#![cfg(target_os = "linux")]

use std::fs;

use kestrike_tools::json::{self, Value};

use crate::quint_check::tree;
use crate::quint_family_cli::member;
use crate::quint_starting_cli::{SILENT, declared, listing, run};

#[rustfmt::skip]
const CASES: [(&str, &str); 104] = [
    ("displaced-typecheck", "ok"),
    ("displaced-slot-across", "ok safety"),
    ("displaced-slot-across-no-end", "ok checksHold"),
    ("displaced-slot-within", "ok safety"),
    ("displaced-slot-within-no-end", "ok checksHold"),
    ("displaced-bad-end", "ok safety"),
    ("displaced-bad-end-no-end", "ok checksHold"),
    ("displaced-attempts", "ok safety"),
    ("displaced-attempts-no-end", "ok checksHold"),
    ("displaced-payload", "ok safety"),
    ("displaced-payload-no-end", "ok checksHold"),
    ("displaced-four-blocks-no-end", "ok checksHold"),
    ("displaced-late-return-no-end", "ok checksHold"),
    ("displaced-two-writes", "ok safety"),
    ("displaced-two-writes-no-end", "ok checksHold"),
    ("displaced-damaged-slot-no-end", "ok checksHold"),
    ("displaced-cleared-no-end", "ok checksHold"),
    ("displaced-restart-by-disable", "ok safety"),
    ("displaced-restart-by-end-self", "ok safety"),
    ("displaced-takeover-by-detach", "ok safety"),
    ("displaced-attached-by-end-foreign", "ok safety"),
    ("displaced-reach-turned", "violation unreached"),
    ("displaced-reach-room-at-the-late-success", "violation unreached"),
    ("displaced-reach-resend-beside-its-first-attempt", "violation unreached"),
    ("displaced-reach-no-resend-behind-a-made-up-end", "violation unreached"),
    ("displaced-reach-slot-across", "violation unreached"),
    ("displaced-reach-slot-across-late-unit", "violation unreached"),
    ("displaced-reach-slot-within", "violation unreached"),
    ("displaced-reach-slot-behind-a-bad-end", "violation unreached"),
    ("displaced-reach-slot-behind-an-unanswered-publication", "violation unreached"),
    ("displaced-reach-slot-behind-the-write-that-settles", "violation unreached"),
    ("displaced-reach-slot-of-a-publication-that-can-land-no-more", "violation unreached"),
    ("displaced-reach-writes-with-no-answer-settle-nothing", "violation unreached"),
    ("displaced-reach-block-again-beside-an-unseen-attempt", "violation unreached"),
    ("displaced-reach-payload-again-behind-a-durable-remove", "violation unreached"),
    ("displaced-reach-invalidation-beside-a-second-use", "violation unreached"),
    ("displaced-reach-granted-room-behind-the-bad-end-of-an-earlier-block", "violation unreached"),
    ("displaced-reach-granted-room-behind-the-bad-end-of-a-slot", "violation unreached"),
    ("displaced-reach-granted-room-over-an-earlier-tenure-s-place", "violation unreached"),
    ("displaced-reach-bound-and-roll", "violation unreached"),
    ("displaced-reach-stop-ahead-of-the-own-suffix", "violation unreached"),
    ("displaced-reach-late-return", "violation unreached"),
    ("displaced-reach-late-return-misses", "violation unreached"),
    ("displaced-reach-payload-refused-hit", "violation unreached"),
    ("displaced-reach-damaged-unit-left-out", "violation unreached"),
    ("displaced-reach-clear-refused-then-taken", "violation unreached"),
    ("displaced-reach-hole-ahead-of-a-whole-block", "violation unreached"),
    ("displaced-reach-hole-at-the-tail", "violation unreached"),
    ("displaced-takeover-ends-nothing-place", "violation PlaceHasNoEarlierWrite"),
    ("displaced-takeover-ends-nothing-history", "violation HistoryStands"),
    ("displaced-takeover-ends-nothing-lost-remove", "violation LoadKeepsRecords"),
    ("displaced-takeover-ends-nothing-held-start", "violation LoadIsWhole"),
    ("displaced-takeover-ends-nothing-slot", "violation NamedSlotStands"),
    ("displaced-takeover-ends-nothing-payload", "violation PayloadStands"),
    ("displaced-restart-ends-nothing-place", "violation PlaceHasNoEarlierWrite"),
    ("displaced-restart-ends-nothing-lost-remove", "violation LoadKeepsRecords"),
    ("displaced-restart-ends-nothing-slot", "violation NamedSlotStands"),
    ("displaced-attached-ends-nothing-place", "violation PlaceHasNoEarlierWrite"),
    ("displaced-attached-ends-nothing-lost-remove", "violation LoadKeepsRecords"),
    ("displaced-attached-ends-nothing-slot", "violation NamedSlotStands"),
    ("displaced-restart-ends-no-displaced-write", "violation PlaceHasNoEarlierWrite"),
    ("displaced-completed-lands-later-place", "violation PlaceHasNoEarlierWrite"),
    ("displaced-completed-lands-later-history", "violation HistoryStands"),
    ("displaced-completed-lands-later-lost-remove", "violation LoadKeepsRecords"),
    ("displaced-completed-lands-later-held-start", "violation LoadIsWhole"),
    ("displaced-completed-lands-later-slot", "violation NamedSlotStands"),
    ("displaced-completed-lands-later-payload", "violation PayloadStands"),
    ("displaced-mutant-slot-behind-a-made-up-completion", "violation SecondUseIsGated"),
    ("displaced-mutant-slot-behind-an-error-status", "violation SecondUseIsGated"),
    ("displaced-mutant-slot-past-the-bad-end-of-a-block", "violation SecondUseIsGated"),
    ("displaced-mutant-slot-published-behind-a-bad-end", "violation SecondUseIsGated"),
    ("displaced-mutant-slot-with-a-child-open", "violation SecondUseIsGated"),
    ("displaced-mutant-slot-of-an-unanswered-publication", "violation SecondUseIsGated"),
    ("displaced-mutant-settled-by-a-write-with-no-answer", "violation NamedSlotIsNotWritten"),
    ("displaced-mutant-settled-to-the-other-slot", "violation NamedSlotIsNotWritten"),
    ("displaced-mutant-room-behind-the-bad-end-of-another-block", "violation SecondUseIsGated"),
    ("displaced-mutant-room-over-a-block-that-ended-badly", "violation SecondUseIsGated"),
    ("displaced-mutant-resend-clears-the-bad-end", "violation SecondUseIsGated"),
    ("displaced-mutant-room-over-a-block-still-out", "violation SecondUseIsGated"),
    ("displaced-mutant-block-ahead-of-the-cut", "violation SecondUseIsGated"),
    ("displaced-mutant-unanswered-publication-gives-room", "violation SecondUseIsGated"),
    ("displaced-mutant-payload-ahead-of-the-durable-remove", "violation SecondUseIsGated"),
    ("displaced-mutant-payload-over-a-live-entry", "violation SecondUseIsGated"),
    ("displaced-mutant-payload-beside-an-open-command", "violation SecondUseIsGated"),
    ("displaced-mutant-resend-behind-a-made-up-end", "violation ResendHoldsTheSameBytes"),
    ("displaced-mutant-resend-of-other-bytes", "violation ResendHoldsTheSameBytes"),
    ("displaced-mutant-block-read-without-its-session", "violation LoadTakesItsOwn"),
    ("displaced-mutant-block-read-without-its-place", "violation LoadTakesItsOwn"),
    ("displaced-mutant-unit-read-without-its-publication", "violation LoadTakesItsOwn"),
    ("displaced-mutant-payload-read-without-its-session", "violation HitIsOwn"),
    ("displaced-mutant-payload-read-without-its-key", "violation HitIsOwn"),
    ("displaced-mutant-chunk-read-without-its-checksum", "violation HitIsOwn"),
    ("displaced-mutant-page-unread-at-the-load", "violation InvalidationHolds"),
    ("displaced-mutant-acknowledged-ahead-of-the-page", "violation InvalidationHolds"),
    ("displaced-mutant-closed-journal-takes-a-fill", "violation LoadKeepsRecords"),
    ("displaced-mutant-last-suffix-read-to-its-certified-end", "violation LoadKeepsRecords"),
    ("displaced-mutant-own-suffix-ahead-of-the-raised-end", "violation LoadKeepsRecords"),
    ("displaced-mutant-whole-block-behind-a-hole-unread", "violation LossIsTold"),
    ("displaced-mutant-certified-end-unread", "violation LossIsTold"),
    ("displaced-mutant-suffix-dropped-at-a-missed-tail", "violation LossIsTold"),
    ("displaced-mutant-journal-unread-beside-a-bad-unit", "violation LossIsTold"),
    ("displaced-mutant-earlier-suffix-read-past-its-end", "violation BarredStaysOut"),
    ("displaced-mutant-publication-below-an-inherited-end", "violation PublicationDropsEarlier"),
    ("displaced-replay", "ok"),
];

fn named() -> Vec<&'static str> {
    CASES.iter().map(|(name, _)| *name).collect()
}

fn array(text: &str) -> Vec<Value> {
    match json::parse_unique(text) {
        Ok(Value::Array(rows)) => rows,
        other => panic!("the text is an array: {other:?}"),
    }
}

#[test]
fn the_tool_lists_the_family_s_cases_at_their_place_with_the_outcomes_the_registry_pins() {
    let pairs: Vec<&str> = named()
        .into_iter()
        .flat_map(|name| ["--case", name])
        .collect();
    let (code, out, err) = listing(&pairs);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let registry = fs::read_to_string(tree().join("verification/quint/expected.json"))
        .expect("the registry reads");
    let Ok(Value::Object(registry)) = json::parse_unique(&registry) else {
        panic!("the registry is an object");
    };
    let Value::Object(pins) = member(&registry, "cases") else {
        panic!("the registry holds its cases");
    };
    let listed = array(&out);
    assert_eq!(listed.len(), CASES.len());
    for (case, (name, outcome)) in listed.iter().zip(CASES) {
        let Value::Object(case) = case else {
            panic!("a listed case is an object");
        };
        assert_eq!(json::text(member(case, "name")), format!("\"{name}\""));
        assert_eq!(declared(case), outcome, "{name}");
        let Value::Object(pin) = member(pins, name) else {
            panic!("the registry pins {name}");
        };
        let pinned = json::text(member(pin, "outcome"));
        assert_eq!(pinned, format!("\"{outcome}\""), "{name}");
        let counted = outcome.starts_with("ok ");
        assert_eq!(pin.get("distinct").is_some(), counted, "{name}");
    }

    let (code, out, err) = listing(&["--fields"]);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let whole: Vec<String> = array(&out)
        .iter()
        .map(|case| match case {
            Value::Object(case) => json::text(member(case, "name"))
                .trim_matches('"')
                .to_owned(),
            other => panic!("a listed case is an object: {other:?}"),
        })
        .collect();
    let first = whole.iter().position(|name| name.starts_with("displaced-"));
    let first = first.expect("the listing holds the family");
    let behind = first + CASES.len();
    assert_eq!(whole[first..behind], named());
    assert_eq!(whole[behind], "shell-typecheck");
}

#[test]
fn a_run_with_an_empty_log_credits_no_case_of_the_family() {
    let violation = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    for (case, wanted, recipe) in [
        ("displaced-slot-across", completed, false),
        ("displaced-cleared-no-end", completed, false),
        ("displaced-reach-late-return", violation, true),
        (
            "displaced-attached-ends-nothing-lost-remove",
            violation,
            true,
        ),
        ("displaced-mutant-page-unread-at-the-load", violation, true),
    ] {
        let (run, argv) = run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        let argv = argv.expect("the tool starts Quint");
        assert_eq!(
            argv.ends_with(&["--step".into(), "recipe".into()]),
            recipe,
            "{case}: {argv:?}"
        );
    }
    let (run, argv) = run(SILENT, "displaced-typecheck");
    assert_eq!((run.code, run.err.as_str()), (Some(0), ""));
    assert_eq!(argv, Some(vec!["typecheck".into(), "displaced.qnt".into()]));
}
