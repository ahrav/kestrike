//! `reclaim_cases_recorded.json` supplies the expected `prefixed` texts and every field of the arm root's and the
//! reclaim schedule's cases, in the script's order.

use std::sync::LazyLock;

use super::*;
use crate::json::{Integer, Value};
use crate::quint_check::case_tests::{array, fields, object, text, texts};
use crate::quint_check::recorded_tests;
use crate::quint_check::{Case, Depth, Expected, Refusal};
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("reclaim_cases_recorded.json");

static SCRIPT_BLOB: LazyLock<String> =
    LazyLock::new(|| blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/check.py")));

fn recorded(member: &str) -> Vec<Case> {
    let rows = recorded_tests::rows(DOCUMENT, &SCRIPT_BLOB, member).unwrap();
    rows.iter()
        .map(|row| {
            assert_eq!(object(row).len(), 16, "{row:?}");
            Case::try_from(fields(row)).unwrap()
        })
        .collect()
}

fn names(cases: &[Case]) -> Vec<&str> {
    cases
        .iter()
        .map(|case| case.fields().name.as_str())
        .collect()
}

fn compare(ours: &[Case], recorded: &[Case]) {
    assert_eq!(names(ours), names(recorded), "names in order");
    for (ours, recorded) in ours.iter().zip(recorded) {
        assert_eq!(ours.fields(), recorded.fields(), "{}", ours.fields().name);
    }
}

fn arm_root() -> Result<Vec<Case>, Refusal> {
    arm_root_cases(
        ARM_ROOT,
        ARM_TURNS,
        &ARM_CONSTANTS,
        &ARM_WITNESSES,
        &*ARM_ROOT_MUTANTS,
    )
}

fn bound(case: &Case) -> usize {
    case.fields()
        .settings
        .entries()
        .iter()
        .find(|(name, _)| name == "BOUND")
        .unwrap()
        .1
        .parse()
        .unwrap()
}

fn count(n: usize) -> Option<Integer> {
    Some(Integer::from(n))
}

#[test]
fn the_arm_root_cases_equal_their_rows() {
    let cases = arm_root().unwrap();
    compare(&cases, &recorded("arm_root"));
    let (searches, violations): (Vec<&Case>, Vec<&Case>) = cases
        .iter()
        .partition(|case| case.fields().expected == Expected::Ok);
    assert_eq!((searches.len(), violations.len()), (2, 6));
    for case in searches {
        assert_eq!(bound(case), ARM_ROOT.len() + ARM_TURNS);
        assert_eq!(
            case.fields().depth,
            Some(Depth::from(Integer::from(bound(case) + 1)))
        );
    }
    for case in violations {
        assert_eq!(
            case.fields().after,
            count(ARM_ROOT.len() + 1),
            "{}",
            case.fields().name
        );
    }
}

#[test]
fn the_reclaim_cases_equal_their_rows() {
    let cases = reclaim_cases(&*RECLAIM_ROOTS, &*RECLAIM_RUNS, &*RECLAIM_MUTANTS).unwrap();
    compare(&cases, &recorded("reclaim"));
    let roots = RECLAIM_ROOTS
        .iter()
        .flat_map(|(root, ..)| [3, 4].map(|n| format!("tenure-reclaim-{root}-h{n}")));
    let runs = RECLAIM_RUNS
        .iter()
        .flat_map(|run| ["", "-reached"].map(|end| format!("tenure-run-{}{end}", run.0)));
    let mutants = RECLAIM_MUTANTS
        .iter()
        .map(|mutant| format!("tenure-mutant-{}", mutant.0));
    let grouped: Vec<String> = roots.chain(runs).chain(mutants).collect();
    assert_eq!(
        (grouped.len(), cases.len() - grouped.len()),
        (8 + 108 + 65, 35)
    );
    assert_eq!(names(&cases[..grouped.len()]), grouped);
    assert!(
        cases
            .iter()
            .all(|case| case.fields().extra.starts_with(RECLAIM_INIT))
    );
}

#[test]
fn prefixed_writes_one_branch_a_turn_and_then_the_step() {
    let rows = recorded_tests::rows(DOCUMENT, &SCRIPT_BLOB, "prefixed").unwrap();
    assert_eq!(rows.len(), 3);
    for row in &rows {
        let [prefix, step, written] = array(row) else {
            panic!("a prefixed row is its prefix, its step and its text: {row:?}")
        };
        let step = (step != &Value::Null).then(|| text(step));
        assert_eq!(prefixed(&texts(prefix), step), text(written), "{row:?}");
    }
    let prefix = ["a".to_owned(), "b".to_owned()];
    let two =
        "  action prefix = any {\n    all { turn == 0, a },\n    all { turn == 1, b },\n  }\n";
    let after = "  action prefixed = any { prefix, all { turn >= 2, s } }\n";
    assert_eq!(prefixed(&prefix, Some("s")), format!("{two}{after}"));
    assert_eq!(prefixed(&[], Some("s")), "  action prefixed = s\n");
}

#[test]
fn a_missing_run_root_or_action_is_refused_and_yields_no_case() {
    let refusal = |roots: &[ReclaimRoot], runs: &[ReclaimRun]| {
        reclaim_cases(roots, runs, &*RECLAIM_MUTANTS)
            .unwrap_err()
            .to_string()
    };
    let without = |name: &str| -> Vec<ReclaimRun> {
        RECLAIM_RUNS
            .iter()
            .filter(|run| run.0 != name)
            .cloned()
            .collect()
    };
    assert_eq!(
        refusal(
            &*RECLAIM_ROOTS,
            &without("preemptAfterOwnKeyRemovedRefuses")
        ),
        "tenure-run-preemptAfterOwnKeyRemovedRefuses-ignores-issuer: \
         the reclaim runs hold no run preemptAfterOwnKeyRemovedRefuses"
    );
    assert_eq!(
        refusal(&*RECLAIM_ROOTS, &without("takeoverChainDepthFive")),
        "tenure-run-takeoverChainDepthFive-one-level: the reclaim runs hold no run takeoverChainDepthFive"
    );
    let mut cut = RECLAIM_RUNS.to_vec();
    let recovers = cut
        .iter_mut()
        .find(|run| run.0 == "endedPredecessorFreshHostRecovers")
        .unwrap();
    recovers.1.retain(|action| action != "takeoverReport1(3)");
    assert_eq!(
        refusal(&*RECLAIM_ROOTS, &cut),
        "tenure-mutant-reclaim-takeover-refuses-ended-holder: its recipe holds no action takeoverReport1(3)"
    );
    for (root, case) in [
        ("takenOver", "tenure-reach-witnessFourthEntry"),
        ("ended", "tenure-reach-witnessFourthAttach"),
    ] {
        let roots: Vec<ReclaimRoot> = RECLAIM_ROOTS
            .iter()
            .filter(|r| r.0 != root)
            .cloned()
            .collect();
        assert_eq!(
            refusal(&roots, &*RECLAIM_RUNS),
            format!("{case}: the reclaim roots hold no root {root}")
        );
    }
    let mut far = RECLAIM_ROOTS.to_vec();
    far[0].2 = usize::MAX;
    assert_eq!(
        refusal(&far, &*RECLAIM_RUNS),
        "tenure-reclaim-serving-h3: its bound overflows"
    );
    let refused = arm_root_cases(
        ARM_ROOT,
        usize::MAX,
        &ARM_CONSTANTS,
        &ARM_WITNESSES,
        &*ARM_ROOT_MUTANTS,
    );
    assert_eq!(
        refused.unwrap_err().to_string(),
        "tenure-takeover-afterArmReport1: its bound overflows"
    );
}

#[test]
fn a_cut_ends_at_the_first_position_of_its_action() {
    let mut twice = RECLAIM_RUNS.to_vec();
    let at = twice
        .iter()
        .position(|run| run.0 == "endedPredecessorFreshHostRecovers")
        .unwrap();
    twice[at].1.push("takeoverReport1(3)".into());
    let recipe = twice[at].1.clone();
    let first = recipe
        .iter()
        .position(|a| a == "takeoverReport1(3)")
        .unwrap();
    assert!(first + 1 < recipe.len());
    let cases = reclaim_cases(&*RECLAIM_ROOTS, &twice, &*RECLAIM_MUTANTS).unwrap();
    let name = "tenure-mutant-reclaim-takeover-refuses-ended-holder";
    let cut = cases
        .iter()
        .find(|case| case.fields().name == name)
        .unwrap();
    assert_eq!(cut.fields().recipe, recipe[..=first]);
}

#[test]
fn each_builder_reads_the_tables_it_is_given() {
    let one = &RECLAIM_MUTANTS[..1];
    let runs = &RECLAIM_RUNS[..];
    let unread = runs
        .iter()
        .position(|run| run.0 == "fourthAttachTakesOver")
        .unwrap();
    let fewer = [&runs[..unread], &runs[unread + 1..]].concat();
    let cases = reclaim_cases(&RECLAIM_ROOTS[..], &fewer, one).unwrap();
    assert_eq!(cases.len(), 8 + 106 + 1 + 35);
    assert_eq!(
        cases[114].fields().name,
        format!("tenure-mutant-{}", one[0].0)
    );
    assert!(
        !names(&cases)
            .iter()
            .any(|name| name.contains("fourthAttachTakesOver"))
    );
    let root = &ARM_ROOT[..3];
    let cases = arm_root_cases(root, 1, &[], &["w"], &[]).unwrap();
    assert_eq!(
        names(&cases),
        [
            "tenure-takeover-afterArmReport1",
            "tenure-takeover-ArmFbConfirmed",
            "tenure-takeover-afterArmReport1-reach-w"
        ]
    );
    for case in &cases {
        assert_eq!((bound(case), case.fields().mutations.len()), (4, 0));
        assert!(
            case.fields()
                .extra
                .contains("all { turn >= 3, takeoverStep }")
        );
    }
    assert_eq!(
        cases[0].fields().depth,
        Some(Depth::from(Integer::from(5u64)))
    );
}
