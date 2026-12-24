//! `reclaim_cases_recorded.json` supplies the expected `prefixed` texts and every field of the arm root's and the
//! reclaim schedule's cases, in the script's order.

use super::*;
use crate::json::{Integer, Value};
use crate::quint_check::case_tests::{array, fields, object, text, texts};
use crate::quint_check::recorded_tests;
use crate::quint_check::{Case, CaseFields, Depth, Expected};

const DOCUMENT: &str = include_str!("reclaim_cases_recorded.json");

fn recorded(member: &str) -> Vec<CaseFields> {
    let rows = recorded_tests::rows(DOCUMENT, member).unwrap();
    rows.iter()
        .map(|row| {
            assert_eq!(object(row).len(), 16, "{row:?}");
            fields(row)
        })
        .collect()
}

fn names(cases: &[Case]) -> Vec<&str> {
    cases
        .iter()
        .map(|case| case.fields().name.as_str())
        .collect()
}

fn compare(ours: &[Case], recorded: &[CaseFields]) {
    let theirs: Vec<&str> = recorded.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names(ours), theirs, "names in order");
    for (ours, recorded) in ours.iter().zip(recorded) {
        assert_eq!(ours.fields(), recorded, "{}", recorded.name);
    }
}

fn case<'c>(cases: &'c [Case], name: &str) -> &'c CaseFields {
    let found = cases.iter().find(|case| case.fields().name == name);
    found.unwrap_or_else(|| panic!("no case {name}")).fields()
}

fn bound(f: &CaseFields) -> &str {
    let entries = f.settings.entries();
    &entries.iter().find(|(name, _)| name == "BOUND").unwrap().1
}

fn reclaim(roots: &[ReclaimRoot], runs: &[ReclaimRun]) -> Vec<Case> {
    reclaim_cases(roots, runs, &*RECLAIM_MUTANTS).unwrap()
}

fn refusal(roots: &[ReclaimRoot], runs: &[ReclaimRun]) -> String {
    let refused = reclaim_cases(roots, runs, &*RECLAIM_MUTANTS);
    refused.unwrap_err().to_string()
}

fn without(name: &str) -> Vec<ReclaimRun> {
    let runs = RECLAIM_RUNS.iter().filter(|run| run.0 != name);
    runs.cloned().collect()
}

#[test]
fn the_arm_root_cases_equal_their_rows() {
    let mutants = &*ARM_ROOT_MUTANTS;
    let cases = arm_root_cases(ARM_ROOT, ARM_TURNS, &ARM_CONSTANTS, &ARM_WITNESSES, mutants);
    let cases = cases.unwrap();
    compare(&cases, &recorded("arm_root"));
    let (searches, violations): (Vec<&Case>, Vec<&Case>) = cases
        .iter()
        .partition(|case| case.fields().expected == Expected::Ok);
    assert_eq!((searches.len(), violations.len()), (2, 6));
    let limit = ARM_ROOT.len() + ARM_TURNS;
    for case in searches {
        assert_eq!(bound(case.fields()), limit.to_string());
        let depth = Some(Depth::from(Integer::from(limit + 1)));
        assert_eq!(case.fields().depth, depth);
    }
    for case in violations {
        let after = Some(Integer::from(ARM_ROOT.len() + 1));
        assert_eq!(case.fields().after, after, "{}", case.fields().name);
    }
}

#[test]
fn the_reclaim_cases_equal_their_rows() {
    let cases = reclaim(&*RECLAIM_ROOTS, &*RECLAIM_RUNS);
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
        (8 + 112 + 69, 35)
    );
    assert_eq!(names(&cases[..grouped.len()]), grouped);
    let init = |case: &Case| case.fields().extra.starts_with(RECLAIM_INIT);
    assert!(cases.iter().all(init));
}

#[test]
fn prefixed_writes_one_branch_a_turn_and_then_the_step() {
    let rows = recorded_tests::rows(DOCUMENT, "prefixed").unwrap();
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
    for (run, case) in [
        (
            "preemptAfterOwnKeyRemovedRefuses",
            "tenure-run-preemptAfterOwnKeyRemovedRefuses-ignores-issuer",
        ),
        (
            "takeoverChainDepthFive",
            "tenure-run-takeoverChainDepthFive-one-level",
        ),
        (
            "endedPredecessorFreshHostRecovers",
            "tenure-mutant-reclaim-takeover-refuses-ended-holder",
        ),
    ] {
        let expected = format!("{case}: the reclaim runs hold no run {run}");
        assert_eq!(refusal(&*RECLAIM_ROOTS, &without(run)), expected);
    }
    let mut cut = RECLAIM_RUNS.to_vec();
    let recovers = cut
        .iter_mut()
        .find(|run| run.0 == "endedPredecessorFreshHostRecovers");
    recovers
        .unwrap()
        .1
        .retain(|action| action != "takeoverReport1(3)");
    assert_eq!(
        refusal(&*RECLAIM_ROOTS, &cut),
        "tenure-mutant-reclaim-takeover-refuses-ended-holder: its recipe holds no action takeoverReport1(3)"
    );
    for (root, case) in [
        ("serving", "tenure-reach-witnessFourthEntry"),
        ("takenOver", "tenure-reach-witnessFourthAttach"),
    ] {
        let roots: Vec<ReclaimRoot> = RECLAIM_ROOTS
            .iter()
            .filter(|r| r.0 != root)
            .cloned()
            .collect();
        let expected = format!("{case}: the reclaim roots hold no root {root}");
        assert_eq!(refusal(&roots, &*RECLAIM_RUNS), expected);
    }
}

#[test]
fn a_bound_that_fits_usize_is_written_and_one_past_it_is_refused() {
    let past = (usize::MAX as u128 + 1).to_string();
    let mut widest = RECLAIM_ROOTS.to_vec();
    widest[0].2 = usize::MAX;
    let cases = reclaim(&widest, &*RECLAIM_RUNS);
    let serving = case(&cases, "tenure-reclaim-serving-h3");
    assert_eq!(bound(serving), usize::MAX.to_string());
    assert_eq!(
        serving.depth.as_ref().map(Depth::as_str),
        Some(past.as_str())
    );
    let mut over = RECLAIM_ROOTS.to_vec();
    over[1].2 = usize::MAX;
    let expected = "tenure-reclaim-takenOver-h3: its bound overflows";
    assert_eq!(refusal(&over, &*RECLAIM_RUNS), expected);
    let arm = arm_root_cases(&[], usize::MAX, &[], &[], &[]).unwrap();
    assert_eq!(bound(arm[0].fields()), usize::MAX.to_string());
    let depth = arm[0].fields().depth.as_ref();
    assert_eq!(depth.map(Depth::as_str), Some(past.as_str()));
    let refused = arm_root_cases(
        ARM_ROOT,
        usize::MAX,
        &ARM_CONSTANTS,
        &ARM_WITNESSES,
        &*ARM_ROOT_MUTANTS,
    );
    let expected = "tenure-takeover-afterArmReport1: its bound overflows";
    assert_eq!(refused.unwrap_err().to_string(), expected);
}

#[test]
fn a_cut_ends_at_the_first_position_of_its_action() {
    let mut twice = RECLAIM_RUNS.to_vec();
    let at = twice
        .iter()
        .position(|run| run.0 == "endedPredecessorFreshHostRecovers");
    let at = at.unwrap();
    twice[at].1.push("takeoverReport1(3)".into());
    let recipe = twice[at].1.clone();
    let first = recipe
        .iter()
        .position(|a| a == "takeoverReport1(3)")
        .unwrap();
    assert!(first + 1 < recipe.len());
    let cases = reclaim(&*RECLAIM_ROOTS, &twice);
    let cut = case(
        &cases,
        "tenure-mutant-reclaim-takeover-refuses-ended-holder",
    );
    assert_eq!(cut.recipe, recipe[..=first]);
}

#[test]
fn each_builder_reads_the_tables_it_is_given() {
    let one = &RECLAIM_MUTANTS[..1];
    let fewer = without("fourthAttachTakesOver");
    let cases = reclaim_cases(&RECLAIM_ROOTS[..], &fewer, one).unwrap();
    assert_eq!(cases.len(), 8 + 110 + 1 + 35);
    assert_eq!(
        cases[118].fields().name,
        format!("tenure-mutant-{}", one[0].0)
    );
    assert!(
        !names(&cases)
            .iter()
            .any(|name| name.contains("fourthAttachTakesOver"))
    );
    let root = &ARM_ROOT[..3];
    let mutants: [ArmRootMutant; 1] = [("m", "inv", ("a", "b"))];
    let cases = arm_root_cases(root, 1, &[], &["w"], &mutants).unwrap();
    let expected = [
        "tenure-takeover-afterArmReport1",
        "tenure-takeover-ArmFbConfirmed",
        "tenure-takeover-afterArmReport1-reach-w",
        "tenure-takeover-afterArmReport1-mutant-m",
    ];
    assert_eq!(names(&cases), expected);
    for case in &cases {
        assert_eq!(bound(case.fields()), "4");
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
    for case in &cases[2..] {
        assert_eq!(case.fields().after, Some(Integer::from(4u64)));
    }
    assert_eq!(cases[2].fields().mutations, []);
    assert_eq!(
        cases[3].fields().mutations,
        [("a".to_owned(), "b".to_owned())]
    );
}

#[test]
fn the_bound_controls_read_the_prefix_and_turns_of_their_named_roots() {
    let mut roots = RECLAIM_ROOTS.to_vec();
    roots[0].2 = 7;
    roots[1].1.truncate(4);
    roots[1].2 = 5;
    let cases = reclaim(&roots, &*RECLAIM_RUNS);
    let entry = case(&cases, "tenure-reach-witnessFourthEntry");
    assert_eq!(
        (bound(entry), entry.after.clone()),
        ("7", Some(Integer::from(1u64)))
    );
    assert!(entry.extra.contains("  action prefixed = reclaimStep\n"));
    let attach = case(&cases, "tenure-reach-witnessFourthAttach");
    let attached = r_attach("h4", 4);
    let prefix = [&roots[1].1[..], &attached].concat();
    assert_eq!(
        (bound(attach), attach.after.clone()),
        ("12", Some(Integer::from(8u64)))
    );
    assert_eq!(
        attach.extra,
        format!(
            "{RECLAIM_INIT}{}  val unreached = not(witnessFourthAttach)\n",
            prefixed(&prefix, None)
        )
    );
    assert!(attach.extra.contains("all { turn >= 7, reclaimStep }"));
    let unended = case(&cases, "tenure-mutant-reclaim-no-end");
    assert_eq!(bound(unended), "7");
    assert_eq!(unended.depth, Some(Depth::from(Integer::from(8u64))));
}

#[test]
fn each_control_takes_the_run_s_edits_and_end_as_its_row_names() {
    let marked: Vec<ReclaimRun> = RECLAIM_RUNS
        .iter()
        .map(|(name, recipe, _, mutations)| {
            let end: &'static str = Box::leak(format!("END-{name}").into_boxed_str());
            let mark = (format!("MARK-{name}"), String::new());
            (
                *name,
                recipe.clone(),
                end,
                [mutations.clone(), vec![mark]].concat(),
            )
        })
        .collect();
    let cases = reclaim(&*RECLAIM_ROOTS, &marked);
    let named = "END-nonHolderSelfPreemptEndsOwnRegistration";
    let draining = "END-drainingReportRecordsAbsence";
    #[rustfmt::skip]
    let rows = [
        ("preemptAfterOwnKeyRemovedRefuses", "ignores-issuer", false, Some(UNREGISTERED_END)),
        ("preemptAfterOwnKeyRemovedRefuses", "names-later-key", false, None),
        ("selfPreemptAfterOwnKeyRemovedRefuses", "ignores-issuer", false, Some(SELF_PREEMPT_END)),
        ("nonHolderSelfPreemptEndsOwnRegistration", "keeps-registration", true, Some(named)),
        ("drainingReportRecordsAbsence", "active-alone", false, Some(draining)),
        ("armPreemptAfterOwnKeyRemovedRefuses", "names-unshown-key", true, None),
        ("takeoverChainDepthFive", "one-level", false, None),
    ];
    for (run, suffix, keeps, end) in rows {
        let name = format!("tenure-run-{run}-{suffix}");
        let control = case(&cases, &name);
        let marks: Vec<&str> = control.mutations.iter().map(|m| m.0.as_str()).collect();
        let (edit, kept) = marks.split_last().unwrap();
        assert!(!edit.starts_with("MARK-"), "{name}");
        let marked: Vec<&str> = kept
            .iter()
            .copied()
            .filter(|m| m.starts_with("MARK-"))
            .collect();
        let expected = format!("MARK-{run}");
        let expected: Vec<&str> = if keeps { vec![&expected] } else { Vec::new() };
        assert_eq!(marked, expected, "{name}");
        match end {
            Some(end) => assert!(
                control.extra.contains(&format!("implies ({end})")),
                "{name}"
            ),
            None => assert_eq!(control.extra, RECLAIM_INIT, "{name}"),
        }
    }
    let chain = case(&cases, "tenure-run-takeoverChainDepthFive-one-level");
    assert_eq!(chain.mutations[..4], chain_settings(5));
}
