//! Retention and preservation read a `Dropped` row by its tenure tag and
//! its cut, and the ownership monitor reads a `Dropped` step by the same
//! pair. A cold start passes behind the drop of the latest activated cut by
//! the tenure that activated it, until a capture or a cut record follows
//! the drop.

use super::checker::check;
use super::golden::*;
use super::history::History;
use super::ids::{CutId, OpId, Tenure};
use super::obligation::Obligation;
use super::outcome::{LoadCause, NoInformation, Outcome};
use super::ownership::{O3, Step, judge};
use super::preservation::preserved;
use super::script::Script;
use super::tenure_golden::{CUT, Retained, T1, retained};
use super::verdict::{Inconclusive, Verdict};

const OTHER_CUT: CutId = CutId(2);
const T1_SECOND: Tenure = Tenure { g: 1, a: 2 };
const T1_THIRD: Tenure = Tenure { g: 1, a: 4 };
/// A drop tagged `UNLOGGED` yields `Verdict::Inconclusive(Inconclusive::UnloggedTenure { .. })`.
const UNLOGGED: Tenure = Tenure { g: 1, a: 8 };

const LOST: &str = "a retained entry outside every damage set was lost on host loss";
const COLD: &str = "host loss replaced a retained cut with a cold start";

/// `Refused` selects the history used to test whether a drop qualifies for
/// `T1` and `CUT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    Dropped,
    NoDrop,
    OtherTenure,
    UnloggedTenure,
    OtherCut,
    BeforeActivation,
    Uninformed,
    RestoredOne,
    RestoredBoth,
    ServedOne,
    MissedOne,
    InvalidatedOne,
    LateDrop,
}

/// `After` selects what the history records once `T1_SECOND` has activated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    Served,
    ColdAgain,
    CapturedThenCold,
    RecordedThenCold,
    RestoredAndServed,
}

/// Separate keys let the history distinguish restoring one retained entry
/// from restoring both.
fn history(refused: Refused, second: Option<CutId>, after: After) -> History {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.publish(J, C, BODY);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (J, C), CUT, (0, 2));
    if refused == Refused::BeforeActivation {
        s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    }
    s.activate(RECOVERED, Some(T1), Some(CUT));
    match refused {
        Refused::Dropped => s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved),
        Refused::NoDrop | Refused::BeforeActivation | Refused::LateDrop => {}
        Refused::MissedOne => {
            s.lookup(K, MISSING, None);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::InvalidatedOne => {
            s.invalidate(K, Outcome::Acknowledged);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::OtherTenure => s.dropped(RECOVERED, (Tenure::INITIAL, CUT), LoadCause::Saved),
        Refused::UnloggedTenure => s.dropped(RECOVERED, (UNLOGGED, CUT), LoadCause::Saved),
        Refused::OtherCut => s.dropped(RECOVERED, (T1, OTHER_CUT), LoadCause::Saved),
        Refused::Uninformed => {
            s.without_information_next();
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::RestoredOne => {
            s.restore(K, A, CUT);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::RestoredBoth => {
            s.restore(K, A, CUT);
            s.restore(J, C, CUT);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::ServedOne => {
            let op = s.lookup(K, HIT, Some(A));
            let payload = bytes(K, A, BODY);
            s.deliver(op, K, A, BODY, Outcome::Complete, payload);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
    }
    s.activate(RECOVERED, Some(T1_SECOND), second);
    if refused == Refused::LateDrop {
        s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    }
    match after {
        After::Served => {}
        After::RestoredAndServed => {
            for (key, label) in [(K, A), (J, C)] {
                s.restore(key, label, CUT);
                let op = s.lookup(key, HIT, Some(label));
                let payload = bytes(key, label, BODY);
                s.deliver(op, key, label, BODY, Outcome::Complete, payload);
            }
            return s.finish();
        }
        After::ColdAgain => {
            s.activate(RECOVERED, Some(T1_THIRD), None);
        }
        After::CapturedThenCold => {
            s.publish(K, B, BODY);
            s.captured(RECOVERED, (K, B), OTHER_CUT, (0, 3));
            s.activate(RECOVERED, Some(T1_THIRD), None);
        }
        After::RecordedThenCold => {
            s.cut_recorded(RECOVERED, OTHER_CUT);
            s.activate(RECOVERED, Some(T1_THIRD), None);
        }
    }
    s.lookup(K, MISSING, None);
    s.lookup(J, MISSING, None);
    s.finish()
}

fn violated(history: &History) -> &'static str {
    assert_violates(history, Obligation::Restart)
}

#[test]
fn a_cold_start_behind_the_activating_tenures_drop_passes_with_an_empty_retained_set() {
    let dropped = history(Refused::Dropped, None, After::Served);
    let verdict = check(&dropped);
    assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
    let accounts = preserved(&dropped).expect("a history that passes");
    let [account] = accounts.as_slice() else {
        panic!("{accounts:?}");
    };
    assert_eq!(
        (account.tenure, account.members, account.served),
        (T1, 0, 0)
    );
    assert!(account.excused.is_empty());
}

#[test]
fn a_drop_row_of_another_tenure_cut_or_span_keeps_the_retained_set() {
    for refused in [Refused::OtherTenure, Refused::OtherCut, Refused::Uninformed] {
        let kept = history(refused, None, After::Served);
        assert_eq!(violated(&kept), LOST, "{refused:?}");
    }
    for (refused, tag) in [
        (Refused::UnloggedTenure, UNLOGGED),
        (Refused::BeforeActivation, T1),
    ] {
        let unlogged = check(&history(refused, None, After::Served));
        assert!(
            matches!(
                unlogged,
                Verdict::Inconclusive(Inconclusive::UnloggedTenure { tenure, .. }) if tenure == tag
            ),
            "{refused:?}: {unlogged:?}"
        );
    }
}

#[test]
fn a_history_with_no_drop_row_keeps_the_refusing_tenures_retained_set() {
    let dropped = check(&history(Refused::Dropped, None, After::Served));
    assert!(matches!(dropped, Verdict::Pass(_)), "{dropped:?}");
    let undropped = history(Refused::NoDrop, None, After::Served);
    assert_eq!(violated(&undropped), LOST);
}

#[test]
fn a_tenure_that_restored_or_served_an_entry_keeps_its_retained_set() {
    for refused in [
        Refused::RestoredOne,
        Refused::ServedOne,
        Refused::MissedOne,
        Refused::InvalidatedOne,
        Refused::LateDrop,
    ] {
        let used = history(refused, None, After::Served);
        assert_eq!(violated(&used), LOST, "{refused:?}");
    }
    // With both entries restored `T1`'s own activation passes, so the verdict is the cold start's.
    let restored = history(Refused::RestoredBoth, None, After::Served);
    assert_eq!(violated(&restored), COLD);
}

#[test]
fn a_later_activation_of_the_dropped_cut_fails_though_it_restores_and_serves_every_entry() {
    let unrecorded = "host loss activated a cut no capture recorded";
    let again = history(Refused::Dropped, Some(CUT), After::RestoredAndServed);
    assert_eq!(violated(&again), unrecorded);
    let undropped = check(&history(
        Refused::RestoredBoth,
        Some(CUT),
        After::RestoredAndServed,
    ));
    assert!(matches!(undropped, Verdict::Pass(_)), "{undropped:?}");
}

#[test]
fn the_admission_ends_at_the_first_capture_or_cut_record_behind_the_drop() {
    let again = check(&history(Refused::Dropped, None, After::ColdAgain));
    assert!(matches!(again, Verdict::Pass(_)), "{again:?}");
    for after in [After::CapturedThenCold, After::RecordedThenCold] {
        let ended = history(Refused::Dropped, None, after);
        assert_eq!(violated(&ended), COLD, "{after:?}");
    }
}

#[test]
fn an_unrecorded_cut_and_a_cold_start_with_no_drop_keep_their_texts() {
    let unrecorded = history(Refused::Dropped, Some(OTHER_CUT), After::Served);
    assert_eq!(
        violated(&unrecorded),
        "host loss activated a cut no capture recorded"
    );
    assert_eq!(violated(&retained(Retained::ColdStart)), COLD);
}

/// `Cold` selects the outcome of `T1_SECOND`'s cold lookup of `K`; `Old` and `Refilled` distinguish the original
/// publication of `A` from a later publication of the same label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cold {
    Old,
    Missed,
    Fresh,
    Refilled,
}

/// Dropping `CUT` makes a cold hit on `(K, A)` a restart violation unless `A` is published again.
fn cold_tenure(dropped: bool, cold: Cold) -> (History, OpId) {
    let mut s = Script::new();
    if cold == Cold::Refilled {
        let pending = s.begin_publish(K, A, BODY, None);
        s.close_custody(pending, Outcome::NoInformation(NoInformation::TimedOut));
    } else {
        s.publish(K, A, BODY);
    }
    if dropped {
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    }
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let label = match cold {
        Cold::Old => Some(A),
        Cold::Missed => None,
        Cold::Fresh => {
            s.publish_replacing(K, B, BODY);
            Some(B)
        }
        Cold::Refilled => {
            s.publish(K, A, BODY);
            Some(A)
        }
    };
    let Some(label) = label else {
        let op = s.lookup(K, MISSING, None);
        return (s.finish(), op);
    };
    let op = s.lookup(K, HIT, Some(label));
    let payload = bytes(K, label, BODY);
    s.deliver(op, K, label, BODY, Outcome::Complete, payload);
    (s.finish(), op)
}

#[test]
fn a_cold_tenure_behind_a_drop_that_serves_a_member_of_the_dropped_cut_fails_at_the_hit() {
    let (served, hit) = cold_tenure(true, Cold::Old);
    let Verdict::Violation(failed) = check(&served) else {
        panic!("{:?}", check(&served));
    };
    assert_eq!(
        (failed.obligation, failed.rule, failed.op),
        (
            Obligation::Restart,
            "a recovery-safe exclusion was revived after restart",
            hit
        )
    );
    for cold in [Cold::Missed, Cold::Fresh, Cold::Refilled] {
        let legal = check(&cold_tenure(true, cold).0);
        assert!(matches!(legal, Verdict::Pass(_)), "{cold:?}: {legal:?}");
    }
}

#[test]
fn a_cold_tenure_with_no_drop_that_reads_an_older_uncovered_label_passes() {
    let undropped = check(&cold_tenure(false, Cold::Old).0);
    assert!(matches!(undropped, Verdict::Pass(_)), "{undropped:?}");
}

const S1: Tenure = Tenure { g: 3, a: 10 };
const S2: Tenure = Tenure { g: 3, a: 12 };
const S3: Tenure = Tenure { g: 3, a: 14 };

fn warm(tenure: Tenure, cut: CutId) -> [Step; 2] {
    let durable = Some(cut);
    [
        Step::Fenced { tenure, durable },
        Step::Recovered {
            tenure,
            cut: durable,
        },
    ]
}

fn cold(tenure: Tenure) -> [Step; 2] {
    [
        Step::Fenced {
            tenure,
            durable: None,
        },
        Step::Recovered { tenure, cut: None },
    ]
}

fn dropped(tenure: Tenure, cut: CutId) -> [Step; 1] {
    [Step::Dropped { tenure, cut }]
}

fn steps(parts: &[&[Step]]) -> Vec<Step> {
    parts.concat()
}

/// `o3_at` returns the zero-based step index for a `Restart` violation of
/// `O3` and panics on any other verdict.
fn o3_at(steps: &[Step]) -> u32 {
    match judge(steps) {
        Err(Verdict::Violation(violation)) => {
            assert_eq!(
                (violation.obligation, violation.rule),
                (Obligation::Restart, O3)
            );
            violation.op.0
        }
        judged => panic!("{judged:?}"),
    }
}

#[test]
fn the_monitor_admits_cutless_fences_behind_the_latest_tenures_drop_of_its_durable_cut() {
    let first = steps(&[&warm(S1, CUT), &dropped(S1, CUT), &cold(S2)]);
    assert_eq!(judge(&first), Ok(()));
    let second = steps(&[&first, &cold(S3)]);
    assert_eq!(judge(&second), Ok(()));
}

#[test]
fn the_monitor_fails_a_cold_recovery_behind_a_fence_that_carries_a_cut() {
    let undropped = steps(&[
        &warm(S1, CUT),
        &[Step::Fenced {
            tenure: S2,
            durable: Some(CUT),
        }],
        &[Step::Recovered {
            tenure: S2,
            cut: None,
        }],
    ]);
    assert_eq!(o3_at(&undropped), 3);
    let captured = steps(&[
        &warm(S1, CUT),
        &dropped(S1, CUT),
        &cold(S2),
        &[Step::Fenced {
            tenure: S3,
            durable: Some(OTHER_CUT),
        }],
        &[Step::Recovered {
            tenure: S3,
            cut: None,
        }],
    ]);
    assert_eq!(o3_at(&captured), 6);
}

#[test]
fn the_monitor_counts_no_drop_of_another_tenure_or_another_cut() {
    let earlier_tenure = steps(&[&warm(S1, CUT), &warm(S2, CUT), &dropped(S1, CUT), &cold(S3)]);
    assert_eq!(o3_at(&earlier_tenure), 6);
    let other_cut = steps(&[&warm(S1, CUT), &dropped(S1, OTHER_CUT), &cold(S2)]);
    assert_eq!(o3_at(&other_cut), 4);
    let unrecovered = [Step::Fenced {
        tenure: S2,
        durable: None,
    }];
    let twice = steps(&[
        &warm(S1, CUT),
        &dropped(S1, OTHER_CUT),
        &unrecovered,
        &cold(S3),
    ]);
    assert_eq!(o3_at(&twice), 5);
    let renewed = steps(&[
        &warm(S1, CUT),
        &dropped(S1, OTHER_CUT),
        &warm(S2, CUT),
        &cold(S3),
    ]);
    assert_eq!(judge(&renewed), Ok(()));
}

#[test]
fn a_drop_counts_against_the_cut_its_fence_observed_and_an_uncounted_one_keeps_the_cut() {
    let unrecovered = [Step::Fenced {
        tenure: S2,
        durable: None,
    }];
    let inherited = steps(&[
        &warm(S1, CUT),
        &dropped(S1, OTHER_CUT),
        &unrecovered,
        &dropped(S2, CUT),
        &cold(S3),
    ]);
    assert_eq!(o3_at(&inherited), 6);
    let warm_again = steps(&[
        &warm(S1, CUT),
        &dropped(S1, OTHER_CUT),
        &unrecovered,
        &[Step::Recovered {
            tenure: S2,
            cut: Some(CUT),
        }],
    ]);
    assert_eq!(o3_at(&warm_again), 4);
    let retired = steps(&[&warm(S1, CUT), &dropped(S1, CUT), &warm(S2, CUT)]);
    assert_eq!(o3_at(&retired), 4);
    let counted_first = steps(&[
        &warm(S1, CUT),
        &dropped(S1, CUT),
        &dropped(S1, OTHER_CUT),
        &cold(S2),
    ]);
    assert_eq!(o3_at(&counted_first), 5);
    let counted_last = steps(&[
        &warm(S1, CUT),
        &dropped(S1, OTHER_CUT),
        &dropped(S1, CUT),
        &cold(S2),
    ]);
    assert_eq!(judge(&counted_last), Ok(()));
    let repeated = steps(&[
        &warm(S1, CUT),
        &dropped(S1, CUT),
        &dropped(S1, OTHER_CUT),
        &dropped(S1, CUT),
        &cold(S2),
    ]);
    assert_eq!(o3_at(&repeated), 6);
    let doubled = steps(&[
        &warm(S1, CUT),
        &dropped(S1, CUT),
        &dropped(S1, CUT),
        &cold(S2),
    ]);
    assert_eq!(
        o3_at(&doubled),
        5,
        "a repeated drop of a retired cut counts no second time"
    );
    let fenced = [Step::Fenced {
        tenure: S1,
        durable: Some(CUT),
    }];
    let premature = steps(&[&fenced, &dropped(S1, CUT), &cold(S2)]);
    assert_eq!(o3_at(&premature), 3);
    let again = steps(&[
        &warm(S1, CUT),
        &dropped(S1, CUT),
        &[Step::Fenced {
            tenure: S2,
            durable: Some(CUT),
        }],
        &dropped(S2, CUT),
        &cold(S3),
    ]);
    assert_eq!(o3_at(&again), 6);
    let renamed = steps(&[
        &warm(S1, CUT),
        &dropped(S1, CUT),
        &dropped(S1, OTHER_CUT),
        &[Step::Fenced {
            tenure: S2,
            durable: Some(CUT),
        }],
        &cold(S3),
    ]);
    assert_eq!(o3_at(&renamed), 6);
}

#[test]
fn a_drop_step_of_a_tenure_with_no_fence_is_malformed() {
    for unfenced in [
        steps(&[&dropped(S1, CUT)]),
        steps(&[&warm(S1, CUT), &dropped(S2, CUT)]),
    ] {
        let judged = judge(&unfenced);
        let malformed = matches!(
            judged,
            Err(Verdict::Inconclusive(Inconclusive::Malformed { op, .. }))
                if op.0 as usize == unfenced.len() - 1
        );
        assert!(malformed, "{judged:?}");
    }
}
