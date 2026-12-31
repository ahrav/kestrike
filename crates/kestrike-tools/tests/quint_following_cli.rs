#![cfg(target_os = "linux")]

use std::fs;

use crate::quint_check::tree;
use crate::quint_endbind_cli::{changed_lines, listed_as_registered, verify};
use crate::quint_starting_cli::{SILENT, run};

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_instance_property_and_model() {
    let tracked = fs::read_to_string(tree().join("quint/following.qnt")).expect("the model reads");
    let invariant = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let temporal = "expected 'Error: Temporal property q_temporalProps was violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    let default = "SHARDS = Set(1), ENDS = Set(), RELISTS = false";
    let leading = default.replace("Set(1)", "Set(0)");
    let late = "SHARDS = Set(1), ENDS = Set(1), RELISTS = true";
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, usize, &str, usize); 8] = [
        ("following-safety", completed, "safety", 0, default, 0),
        ("following-leading-shard-safety", completed, "safety", 0, &leading, 0),
        ("following-late-attach-ended-by-the-preempt", completed, "hitReadsItsOwnWrite", 0, late, 0),
        ("following-progress", completed, "progress", 0, default, 0),
        ("following-reach-host-starts-again-warm", invariant, "unreached", 14, default, 0),
        ("following-control-follow-over-a-newer-leader", invariant, "followsNeverFall", 9, default, 1),
        ("following-control-late-attach-passes-over-an-INVALIDATE", invariant, "removedStaysRemoved", 16, late, 0),
        ("following-control-follow-with-no-Report", temporal, "progress", 0, default, 2),
    ];
    for (case, wanted, property, steps, instance, changes) in rows {
        let step: &[&str] = match (property, steps) {
            ("progress", _) => &["--step", "calmStep"],
            (_, 0) => &[],
            _ => &["--step", "recipe"],
        };
        let (run, argv) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        let mut words = verify("following", case, property, step);
        if property == "progress" {
            let flag = words.iter_mut().find(|word| *word == "--invariant");
            *flag.expect("the property has a flag") = "--temporal".into();
        }
        assert_eq!(argv, Some(words), "{case}");
        let text = &run.files[&format!("out/{case}/case.qnt")];
        let import =
            format!("import following(BOUND = {steps}, {instance}).* from \"./following\"");
        assert!(text.contains(&import), "{case}: {text}");
        let checked = &run.files[&format!("out/{case}/following.qnt")];
        assert_eq!(changed_lines(&tracked, checked).len(), changes, "{case}");
    }
}

#[test]
fn the_tool_lists_the_family_s_cases_with_the_outcomes_the_registry_pins() {
    listed_as_registered("following", &CASES, "shell-", Some("writer-typecheck"));
}

const CASES: [(&str, &str); 37] = [
    ("following-typecheck", "ok"),
    ("following-safety", "ok safety"),
    ("following-leading-shard-safety", "ok safety"),
    (
        "following-late-attach-ended-by-the-preempt",
        "ok hitReadsItsOwnWrite",
    ),
    ("following-progress", "ok progress"),
    (
        "following-reach-takeover-serves-what-the-displaced-thread-certified",
        "violation unreached",
    ),
    (
        "following-reach-displaced-thread-removes-ahead-of-the-follow",
        "violation unreached",
    ),
    (
        "following-reach-certify-behind-the-read-refuses-the-follow",
        "violation unreached",
    ),
    (
        "following-reach-unanswered-follow-lands-and-the-thread-follows-again",
        "violation unreached",
    ),
    (
        "following-reach-older-process-s-follow-lands-ahead-of-the-new-one-s",
        "violation unreached",
    ),
    (
        "following-reach-range-starts-again-behind-its-last-write",
        "violation unreached",
    ),
    (
        "following-reach-window-ends-and-a-Report-opens-it",
        "violation unreached",
    ),
    (
        "following-reach-host-starts-again-warm",
        "violation unreached",
    ),
    (
        "following-reach-transfer-keeps-the-follower-warm",
        "violation unreached",
    ),
    (
        "following-reach-owner-starts-again-behind-a-transfer-that-did-not-land",
        "violation unreached",
    ),
    (
        "following-reach-flip-behind-the-mark-starts-cold",
        "violation unreached",
    ),
    (
        "following-reach-flip-that-the-host-asked-for",
        "violation unreached",
    ),
    (
        "following-reach-displaced-host-takes-the-volume-back",
        "violation unreached",
    ),
    (
        "following-control-follower-serves-under-an-older-leader",
        "violation removedStaysRemoved",
    ),
    (
        "following-control-window-opens-with-no-Report",
        "violation removedStaysRemoved",
    ),
    (
        "following-control-follow-over-a-newer-leader",
        "violation followsNeverFall",
    ),
    (
        "following-control-under-alone-lets-a-former-generation-follow",
        "violation followsNeverFall",
    ),
    (
        "following-control-under-alone-shuts-a-new-generation-out",
        "violation leaderMayFollow",
    ),
    (
        "following-control-two-leaders-of-one-tenure",
        "violation equalPairIsOwn",
    ),
    (
        "following-control-thread-takes-a-tenure-that-it-did-not-write",
        "violation tenureTakenOnce",
    ),
    (
        "following-control-transfer-ahead-of-a-follower-s-withdrawal",
        "violation removedStaysRemoved",
    ),
    (
        "following-control-two-hosts-serve-behind-such-a-transfer",
        "violation oneHostServes",
    ),
    (
        "following-control-range-starts-again-behind-the-exit",
        "violation removedStaysRemoved",
    ),
    (
        "following-control-flip-asked-for-ahead-of-a-follower-s-withdrawal",
        "violation removedStaysRemoved",
    ),
    (
        "following-control-range-read-ahead-of-its-follow",
        "violation removedStaysRemoved",
    ),
    (
        "following-control-transfer-ahead-of-a-follower-s-drain",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "following-control-detach-leaves-a-write-open",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "following-control-late-attach-lands-a-write",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "following-control-late-attach-passes-over-an-INVALIDATE",
        "violation removedStaysRemoved",
    ),
    (
        "following-control-late-attach-with-one-owner",
        "violation removedStaysRemoved",
    ),
    (
        "following-control-late-attach-lands-a-write-with-one-owner",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "following-control-follow-with-no-Report",
        "violation progress",
    ),
];
