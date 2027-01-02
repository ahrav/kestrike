//! Abstract recovery goldens and rejection witnesses: the evidence ledger
//! under each hypothesis, admission and authority facts, and restart.

use super::action::ActionKind;
use super::checker::check;
use super::coverage::Cover;
use super::evidence::{Decision, DurableFact, Evidence, Hypothesis, Qualified};
use super::golden::*;
use super::history::History;
use super::ids::{ClientId, ClockSample, CutId, KeyId, Label, OpId, Tenure};
use super::obligation::Obligation;
use super::outcome::{Failure, NoInformation, Outcome, VisibilityCause};
use super::row::Row;
use super::script::Script;
use super::verdict::{Inconclusive, Verdict};

#[test]
fn golden_8_completion_as_durability_control_fails_restart() {
    let original = check(&completion_as_durability(false));
    assert!(original.satisfies(&[Obligation::Restart]), "{original:?}");
    assert_eq!(
        assert_violates(&completion_as_durability(true), Obligation::Restart),
        "a write completion was taken as durable payload evidence"
    );
}

#[test]
fn an_upload_receipt_and_write_completion_are_no_durable_payload_evidence() {
    let original = check(&upload_as_durability(false));
    assert!(original.satisfies(&[Obligation::Restart]), "{original:?}");
    assert_eq!(
        assert_violates(&upload_as_durability(true), Obligation::Restart),
        "a write completion was taken as durable payload evidence"
    );
}

#[test]
fn golden_9_recovery_needs_every_fact_and_keeps_exclusions() {
    let served = check(&recovered(None, false, HIT));
    assert!(served.satisfies(&[Obligation::Restart]), "{served:?}");
    assert!(check(&recovered(None, true, MISSING)).satisfies(&[Obligation::Restart]));
    assert_eq!(
        assert_violates(&recovered(None, true, HIT), Obligation::Restart),
        "a recovery-safe exclusion was revived after restart"
    );
    for withheld in [DurableFact::Freshness, DurableFact::PortableExpiry] {
        assert!(
            check(&recovered(Some(withheld), false, MISSING)).satisfies(&[Obligation::Restart])
        );
        assert_violates(&recovered(Some(withheld), false, HIT), Obligation::Restart);
    }
    assert!(check(&b_or_miss(MISSING, None)).satisfies(&[Obligation::Restart]));
    assert_violates(&b_or_miss(HIT, Some(A)), Obligation::Restart);
    assert_eq!(
        assert_violates(&b_or_miss(HIT, Some(B)), Obligation::Restart),
        "a recovered candidate was found without admission"
    );
}

#[test]
fn golden_9_a_row_on_an_open_recovery_decision_is_inconclusive() {
    let history = b_or_miss(MISSING, None);
    let op = history.rows().last().unwrap().op;
    let marked = edited(&history, |rows| {
        rows.last_mut().unwrap().unresolved = Some(Decision::DurableBeforeExclusion);
    });
    assert_eq!(
        check(&marked),
        Verdict::Inconclusive(Inconclusive::Unresolved {
            op,
            decision: Decision::DurableBeforeExclusion,
        })
    );
}

#[test]
fn every_admission_and_authority_fact_is_required() {
    for withheld in ADMISSION {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        for fact in ADMISSION.into_iter().filter(|&f| f != withheld) {
            s.fact(RECOVERED, K, A, fact);
        }
        s.admission(RECOVERED, K, A);
        assert_violates(&s.finish(), Obligation::Restart);
    }
    for withheld in AUTHORITY {
        assert!(
            check(&recovered(Some(withheld), false, MISSING)).satisfies(&[Obligation::Restart])
        );
        assert_violates(&recovered(Some(withheld), false, HIT), Obligation::Restart);
    }
}

#[test]
fn facts_stay_inside_their_hypothesis() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    for fact in ADMISSION.into_iter().chain(AUTHORITY) {
        s.fact(RECOVERED, K, A, fact);
    }
    s.admission(B_OR_MISS, K, A);
    assert_violates(&s.finish(), Obligation::Restart);
}

#[test]
fn b_or_miss_accepts_b_and_missing_and_rejects_a() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    let replace = s.begin_replace(K, B, BODY);
    s.close(replace, Some(ACK));
    for fact in ADMISSION.into_iter().chain(AUTHORITY) {
        s.fact(B_OR_MISS, K, A, fact);
        s.fact(B_OR_MISS, K, B, fact);
    }
    s.admission(B_OR_MISS, K, A);
    s.admission(B_OR_MISS, K, B);
    s.fact(B_OR_MISS, K, A, DurableFact::RecoveryExclusion);
    s.restart(B_OR_MISS, K);
    let base = s;
    let accepted = |outcome, label| {
        let mut s = base.clone();
        s.recovered_lookup(B_OR_MISS, K, outcome, label);
        check(&s.finish())
    };
    assert!(accepted(HIT, Some(B)).satisfies(&[Obligation::Restart]));
    assert!(accepted(MISSING, None).satisfies(&[Obligation::Restart]));
    assert!(matches!(accepted(HIT, Some(A)), Verdict::Violation(_)));
}

#[test]
fn a_live_invalidation_is_not_a_recovery_safe_exclusion() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.invalidate(K, ACK);
    for fact in ADMISSION.into_iter().chain(AUTHORITY) {
        s.fact(RECOVERED, K, A, fact);
    }
    s.admission(RECOVERED, K, A);
    s.restart(RECOVERED, K);
    s.recovered_lookup(RECOVERED, K, HIT, Some(A));
    assert!(check(&s.finish()).satisfies(&[Obligation::Restart]));
}

#[test]
fn a_recovered_lookup_before_restart_is_a_violation() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.recovered_lookup(RECOVERED, K, HIT, Some(A));
    assert_violates(&s.finish(), Obligation::Restart);
}

#[test]
fn a_recovered_expired_candidate_needs_admission_and_no_exclusion() {
    let found = |excluded, admitted| {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.fact(RECOVERED, K, A, DurableFact::PortableExpiry);
        if admitted {
            for fact in ADMISSION {
                s.fact(RECOVERED, K, A, fact);
            }
            s.admission(RECOVERED, K, A);
        }
        if excluded {
            s.fact(RECOVERED, K, A, DurableFact::RecoveryExclusion);
        }
        s.restart(RECOVERED, K);
        s.recovered_lookup(RECOVERED, K, Outcome::Expired, Some(A));
        s.finish()
    };
    assert!(check(&found(false, true)).satisfies(&[Obligation::Restart]));
    assert_eq!(
        assert_violates(&found(true, true), Obligation::Restart),
        "a recovery-safe exclusion was revived after restart"
    );
    assert_eq!(
        assert_violates(&found(false, false), Obligation::Restart),
        "a recovered candidate was found without admission"
    );
}

#[test]
fn a_recovered_candidate_is_judged_on_its_owner_keys_facts() {
    let recovered = |admitted: bool| {
        let mut s = Script::new();
        s.publish(J, C, BODY);
        if admitted {
            for fact in ADMISSION.into_iter().chain(AUTHORITY) {
                s.fact(RECOVERED, J, C, fact);
            }
            s.admission(RECOVERED, J, C);
        }
        s.restart(RECOVERED, K);
        s.recovered_lookup(RECOVERED, K, HIT, Some(C));
        edited(&s.finish(), |rows| {
            let lookup = rows.iter_mut().rev().find(|r| r.kind == ActionKind::Lookup);
            lookup.unwrap().candidate_key = Some(J);
        })
    };
    assert!(check(&recovered(true)).satisfies(&[Obligation::Restart]));
    assert_eq!(
        assert_violates(&recovered(false), Obligation::Restart),
        "a recovered candidate was found without admission"
    );
}

#[test]
fn abstract_evidence_with_a_no_information_outcome_adds_nothing() {
    let history = recovered(None, false, HIT);
    for kind in [
        ActionKind::Admission,
        ActionKind::Persistence,
        ActionKind::Restart,
    ] {
        let refused = edited(&history, |rows| {
            for row in rows.iter_mut().filter(|r| r.kind == kind) {
                row.outcome = Some(REFUSED);
            }
        });
        assert_violates(&refused, Obligation::Restart);
    }
}

#[test]
fn a_recovered_lookup_is_invoked_after_the_restart_responded() {
    let overlapping = edited(&recovered(None, false, HIT), |rows| {
        let restart = rows
            .iter()
            .position(|r| r.kind == ActionKind::Restart)
            .unwrap();
        let lookup = rows
            .iter()
            .rposition(|r| r.kind == ActionKind::Lookup)
            .unwrap();
        let before = rows[restart].responded;
        rows[restart].responded = rows[lookup].invoked;
        rows[lookup].invoked = before;
    });
    assert_eq!(
        assert_violates(&overlapping, Obligation::Restart),
        "recovered acquisition precedes restart"
    );
}

#[test]
fn restart_activates_only_at_a_recovered_lookup() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    for fact in ADMISSION {
        s.fact(RECOVERED, K, A, fact);
    }
    s.admission(RECOVERED, K, A);
    let verdict = check(&s.finish());
    assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
    assert!(!verdict.satisfies(&[Obligation::Restart]));
}

#[test]
fn one_recovered_lookup_row_per_operation() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    for fact in ADMISSION.into_iter().chain(AUTHORITY) {
        s.fact(RECOVERED, K, A, fact);
    }
    s.admission(RECOVERED, K, A);
    s.restart(RECOVERED, K);
    s.recovered_lookup(RECOVERED, K, HIT, Some(A));
    s.recovered_lookup(RECOVERED, K, MISSING, None);
    let mut op = None;
    let reused = edited(&s.finish(), |rows| {
        let mut lookups = rows.iter_mut().filter(|r| r.kind == ActionKind::Lookup);
        let first = lookups.next().unwrap().op;
        lookups.next().unwrap().op = first;
        op = Some(first);
    });
    assert_eq!(
        check(&reused),
        Verdict::Inconclusive(Inconclusive::Malformed {
            op: op.unwrap(),
            field: super::row::Field::Invocation,
        })
    );
}

#[test]
fn a_recovered_expiry_needs_portable_expiry_authority() {
    let found = |facts: &[DurableFact]| {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        for &fact in ADMISSION.iter().chain(facts) {
            s.fact(RECOVERED, K, A, fact);
        }
        s.admission(RECOVERED, K, A);
        s.restart(RECOVERED, K);
        s.recovered_lookup(RECOVERED, K, Outcome::Expired, Some(A));
        s.finish()
    };
    assert!(check(&found(&[DurableFact::PortableExpiry])).satisfies(&[Obligation::Restart]));
    assert_eq!(
        assert_violates(&found(&[]), Obligation::Restart),
        "a recovered expiry without portable expiry authority"
    );
}

#[test]
fn a_no_information_recovered_lookup_activates_nothing() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    for fact in ADMISSION.into_iter().chain(AUTHORITY) {
        s.fact(RECOVERED, K, A, fact);
    }
    s.admission(RECOVERED, K, A);
    s.restart(RECOVERED, K);
    s.recovered_lookup(RECOVERED, K, REFUSED, None);
    let verdict = check(&s.finish());
    assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
    assert!(!verdict.satisfies(&[Obligation::Restart]));
}

#[test]
fn abstract_evidence_keeps_a_label_with_one_key() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    for fact in ADMISSION.into_iter().chain(AUTHORITY) {
        s.fact(RECOVERED, K, A, fact);
        s.fact(RECOVERED, J, A, fact);
    }
    s.admission(RECOVERED, K, A);
    s.admission(RECOVERED, J, A);
    s.restart(RECOVERED, K);
    s.recovered_lookup(RECOVERED, K, HIT, Some(A));
    s.recovered_lookup(RECOVERED, J, HIT, Some(A));
    assert!(matches!(
        check(&s.finish()),
        Verdict::Inconclusive(Inconclusive::Malformed {
            field: super::row::Field::Label,
            ..
        })
    ));
}

#[test]
fn recovery_evidence_counts_only_when_recorded_before_restart() {
    for late in [ADMISSION[1], AUTHORITY[0]] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        for fact in ADMISSION.into_iter().chain(AUTHORITY) {
            if fact != late {
                s.fact(RECOVERED, K, A, fact);
            }
        }
        if late != ADMISSION[1] {
            s.admission(RECOVERED, K, A);
        }
        s.restart(RECOVERED, K);
        s.fact(RECOVERED, K, A, late);
        if late == ADMISSION[1] {
            s.admission(RECOVERED, K, A);
        }
        s.recovered_lookup(RECOVERED, K, HIT, Some(A));
        assert_violates(&s.finish(), Obligation::Restart);
    }
}

#[test]
fn an_abstract_fill_flow_adds_no_fact() {
    let mut s = Script::new();
    let op = s.publish(K, A, BODY);
    s.restart(RECOVERED, K);
    s.recovered_lookup(RECOVERED, K, MISSING, None);
    let hypothetical = edited(&s.finish(), |rows| {
        for row in rows.iter_mut().filter(|r| r.op == op) {
            row.evidence = Evidence::Abstract(RECOVERED);
        }
    });
    let verdict = check(&hypothetical);
    assert!(verdict.satisfies(&[Obligation::Restart]), "{verdict:?}");
}

/// A cut record names no key and the ledger leaves it to the retained-set
/// judgment: beside publications under as many keys as a history may name,
/// none of them key zero, the history stays within its bound on keys and
/// passes.
#[test]
fn a_cut_record_names_no_key_and_passes_the_ledger() {
    let keys = [KeyId(1), KeyId(2)];
    assert_eq!(keys.len(), super::bounds::MAX_KEYS);
    let mut s = Script::new();
    s.publish(keys[0], A, BODY);
    s.publish(keys[1], C, BODY);
    s.cut_recorded(RECOVERED, CutId(1));
    let verdict = check(&s.finish());
    assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
}

/// Host loss keeps every retained entry of the named cut outside the damage
/// set: a lost entry fails even when every lookup misses. An earlier
/// tenure's acknowledged invalidation covering the entry, at any ordinal,
/// its recorded expiry, or a slot release or eviction recorded after the
/// capture and before the activation each exclude it. An INVALIDATE that the
/// recovering tenure acknowledged accounts for an entry that it never
/// restored only where it was sent ahead of that tenure's `Activate` row. An eviction
/// recorded after the activation, or before a recapture, excludes nothing.
/// A replacement or invalidation that may still land or take effect last
/// leaves the entry unrequired, unless a close leaves it refused, its
/// interval misses the entry's version, an earlier invalidation revoked the
/// replacement's fill, its own sample is past its deadline, its label is
/// already published, its fill's segment lies below the entry's, a later
/// hit rules out the invalidation's landing, or it is recovery evidence the
/// key search does not read; a capture of a pending publication keeps that
/// publication's version, and a restore from a cut no capture recorded
/// fails. A capture whose outcome carries no information captures nothing. A row whose outcome
/// carries no information records no eviction, damage or restore. A
/// recovery-time eviction or visibility end before any restore cannot stand
/// in for one recorded before the loss, damage recorded after the tenure
/// serves excuses nothing, a restore of an entry the cut never captured
/// fails while one of an entry that a removal leaves unrequired is no failure of the retained set, an effect
/// bound to a later tenure excuses nothing in an earlier recovery, and a
/// cold start, or an activation naming a cut no capture recorded, replaces
/// a captured cut only after whole-volume damage before the first lookup.
/// A cut record before an activation records the activated cut, whatever
/// entries it holds: a recovery from a recorded cut of no entry passes, and
/// a recorded cut still owes each entry it captured and restores no entry
/// it never captured. A record of another cut, a record after the
/// activation, a record whose outcome carries no information and an earlier
/// activation from the cut each record nothing. A provider witness on a
/// publication of another key or of another label excuses no entry, a
/// second publication of an entry's label that may take hold without the
/// witness keeps the entry required, and a witnessed publication that takes
/// hold in the activated tenure excuses nothing the cut captured; the entry
/// lost in the first of these is the one whose publication carries no
/// witness. A restore of a live-only entry fails with no hit of it, and a
/// hit of it fails with no restore row and no publication of it in the
/// activated tenure. Where an acknowledged invalidation covers the one
/// publication without the witness and leaves the one with it, the entry is
/// live-only: the first tenure's omission passes and the second tenure's
/// restore of it fails, as does a restore beside a timed-out
/// publication without the witness in the activated tenure. Such a
/// publication keeps no entry required whose publications below the
/// activated tenure, one or more, each carry the witness.
#[test]
fn retained_set_after_host_loss() {
    use super::tenure_golden::{
        CutRecord, LaterUse, Removal, Retained, invalidation_bound_above_recovery,
        invalidation_omitted_in_later_tenure, recovered_from_a_cut_of_no_entry,
        removed_then_recaptured, restore_from_uncaptured_cut, retained,
        superseded_by_earlier_tenure_fill, unbound_invalidation_before_forced_publication,
    };
    for case in [
        Retained::Restored,
        Retained::EvictedBefore,
        Retained::ReleasedBefore,
        Retained::ExpiredBefore,
        Retained::ExpiryEndedBefore,
        Retained::CaptureRefused,
        Retained::AllCapturesRefused,
        Retained::SupersededBefore,
        Retained::LateSupersession,
        Retained::OverlappingSupersession,
        Retained::PendingSupersession,
        Retained::LateInvalidation,
        Retained::PendingInvalidation,
        Retained::RangeCoversVersion,
        Retained::PendingPublicationCovered,
        Retained::Damaged,
        Retained::DamagedRowUnit,
        Retained::LaterDuplicateThenPendingInvalidation,
        Retained::EarlierPendingTwinOmitted,
        Retained::UnorderedThroughMiss,
        Retained::ThroughMissAfterPublication,
        Retained::CoveredEntrySampledAboveLaterLabel,
        Retained::OverlappingSupersessionSampledEqual,
        Retained::OverlappingSupersessionSampledBefore,
        Retained::RestoredNotRequired,
        Retained::ColdStartAfterWholeLoss,
        Retained::WitnessBelowALaterLanding,
    ] {
        let verdict = check(&retained(case));
        assert!(matches!(verdict, Verdict::Pass(_)), "{case:?}: {verdict:?}");
    }
    let lost = "a retained entry outside every damage set was lost on host loss";
    for removal in Removal::ALL {
        let recaptured = check(&removed_then_recaptured(removal, true));
        assert!(
            matches!(recaptured, Verdict::Pass(_)),
            "{removal:?}: {recaptured:?}"
        );
        assert_eq!(
            assert_violates(
                &removed_then_recaptured(removal, false),
                Obligation::Restart
            ),
            lost,
            "{removal:?}"
        );
    }
    let stale = "a recovery-time stale refusal stood in for a recorded eviction";
    let cold = "host loss replaced a retained cut with a cold start";
    let unrecorded = "host loss activated a cut no capture recorded";
    let live_only = "a recovery restored a live-only entry";
    for (case, obligation, rule) in [
        (Retained::Lost, Obligation::Restart, lost),
        (
            Retained::InvalidatedBeforeRestore,
            Obligation::Restart,
            lost,
        ),
        (Retained::RefusedEviction, Obligation::Restart, lost),
        (Retained::RevokedSupersession, Obligation::Restart, lost),
        (
            Retained::OverlappingRevokedSupersession,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::OverlappingRevokedSupersessionAcrossActivation,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::PublicationForcedAfterPendingInvalidation,
            Obligation::Restart,
            lost,
        ),
        (Retained::LapsedSupersession, Obligation::Restart, lost),
        (Retained::DuplicatePending, Obligation::Restart, lost),
        (Retained::LaterDuplicate, Obligation::Restart, lost),
        (Retained::OrderedOverlap, Obligation::Restart, lost),
        (Retained::OrderedThroughMiss, Obligation::Restart, lost),
        (
            Retained::PendingInvalidationOverlapsPublication,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::PendingInvalidationAfterSampledPublication,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::AcknowledgedInvalidationBeforeFill,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::PendingInvalidationBeforeEarlierLabel,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::PendingInvalidationLandingAboveActivation,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::PendingInvalidationBeforeAcknowledgedPublication,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::PendingInvalidationBeforeLandedPublication,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::PendingInvalidationBeforeLandedPublicationTaggedLater,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::OrderedOverlapAcrossActivation,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::PendingInvalidationOmitted,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::PendingInvalidationOmittedByExpiry,
            Obligation::Restart,
            lost,
        ),
        (Retained::AbstractInvalidation, Obligation::Restart, lost),
        (
            Retained::UnrecordedCutRestored,
            Obligation::Restart,
            "a recovery restored an entry its cut never captured",
        ),
        (Retained::EvictedAfterActivation, Obligation::Restart, lost),
        (
            Retained::ClosedPendingInvalidation,
            Obligation::Restart,
            lost,
        ),
        (Retained::RangeMissesVersion, Obligation::Restart, lost),
        (
            Retained::PendingPublicationPendingCover,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::OpenPublicationThenPendingInvalidation,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::PublishedAgainAfterInvalidation,
            Obligation::Restart,
            "a hit of a version an acknowledged invalidation covered",
        ),
        (
            Retained::PublishedAgainAfterInvalidationRestored,
            Obligation::Restart,
            "a recorded restore of a covered version",
        ),
        (Retained::RefusedRestore, Obligation::Restart, lost),
        (Retained::RefusedDamage, Obligation::Restart, lost),
        (Retained::DamagedOtherLost, Obligation::Restart, lost),
        (Retained::DamagedAfterServing, Obligation::Restart, lost),
        (
            Retained::DamagedAfterUnansweredLookup,
            Obligation::Restart,
            lost,
        ),
        (Retained::EvictedAfterRestore, Obligation::Restart, lost),
        (Retained::StaleRefusal, Obligation::Restart, stale),
        (Retained::StaleVisibilityEnd, Obligation::Restart, stale),
        (
            Retained::RestoredUncaptured,
            Obligation::Restart,
            "a recovery restored an entry its cut never captured",
        ),
        (
            Retained::LateInvalidationRestored,
            Obligation::History,
            "a recorded restore of a covered version",
        ),
        (Retained::ColdStart, Obligation::Restart, cold),
        (
            Retained::ColdStartDamagedAfterServing,
            Obligation::Restart,
            cold,
        ),
        (Retained::UnrecordedCut, Obligation::Restart, unrecorded),
        (Retained::RecordedCutLost, Obligation::Restart, lost),
        (
            Retained::WitnessOnOtherPublications,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::WitnessOnOneOfTwoLandings,
            Obligation::Restart,
            lost,
        ),
        (
            Retained::WitnessOnALaterPublication,
            Obligation::Restart,
            lost,
        ),
        (Retained::LiveOnlyRead, Obligation::Restart, live_only),
        (Retained::LiveOnlyRestored, Obligation::Restart, live_only),
        (
            Retained::WitnessOnTheUncoveredLanding,
            Obligation::Restart,
            live_only,
        ),
        (
            Retained::WitnessOnTheUncoveredLandingBelowALaterLanding,
            Obligation::Restart,
            live_only,
        ),
    ] {
        assert_eq!(
            assert_violates(&retained(case), obligation),
            rule,
            "{case:?}"
        );
    }
    let witnessed_elsewhere = retained(Retained::WitnessOnOtherPublications);
    let capture_of_a = (witnessed_elsewhere.rows().iter())
        .find(|row| row.kind == ActionKind::Captured && row.key() == Some(K))
        .map(|row| row.op);
    let violation_op = |history: &History| match check(history) {
        Verdict::Violation(violation) => Some(violation.op),
        _ => None,
    };
    assert_eq!(
        violation_op(&witnessed_elsewhere),
        capture_of_a,
        "the lost entry is A, whose publication carries no witness"
    );
    let two_activations = retained(Retained::WitnessOnTheUncoveredLanding);
    let restore_of_a = (two_activations.rows().iter())
        .find(|row| row.kind == ActionKind::Restore && row.key() == Some(K))
        .map(|row| row.op);
    assert_eq!(
        violation_op(&two_activations),
        restore_of_a,
        "the row fails at the second tenure's restore of A, the one restore of A it records"
    );
    let recorded = check(&recovered_from_a_cut_of_no_entry(CutRecord::Recorded));
    assert!(matches!(recorded, Verdict::Pass(_)), "{recorded:?}");
    for record in [
        CutRecord::Unrecorded,
        CutRecord::OfAnotherCut,
        CutRecord::AfterActivation,
        CutRecord::Refused,
        CutRecord::EarlierActivation,
    ] {
        let verdict = check(&recovered_from_a_cut_of_no_entry(record));
        assert_eq!(
            rule(&verdict),
            Some((Obligation::Restart, unrecorded)),
            "{record:?}: {verdict:?}"
        );
    }
    let uncaptured = check(&retained(Retained::RecordedCutRestored));
    assert_eq!(
        rule(&uncaptured),
        Some((
            Obligation::Restart,
            "a recovery restored an entry its cut never captured"
        )),
        "{uncaptured:?}"
    );
    for history in [
        invalidation_bound_above_recovery(),
        unbound_invalidation_before_forced_publication(),
        superseded_by_earlier_tenure_fill(),
        invalidation_omitted_in_later_tenure(LaterUse::Hit, false),
        invalidation_omitted_in_later_tenure(LaterUse::Restore, false),
        invalidation_omitted_in_later_tenure(LaterUse::Expire, false),
        invalidation_omitted_in_later_tenure(LaterUse::Evict, false),
    ] {
        assert_eq!(assert_violates(&history, Obligation::Restart), lost);
    }
    for used in [
        LaterUse::Hit,
        LaterUse::Restore,
        LaterUse::Expire,
        LaterUse::Evict,
    ] {
        let verdict = check(&invalidation_omitted_in_later_tenure(used, true));
        assert!(
            verdict.satisfies(&[Obligation::Restart]),
            "{used:?}: {verdict:?}"
        );
    }
    assert_eq!(
        assert_violates(&restore_from_uncaptured_cut(), Obligation::Restart),
        "a recovery restored an entry its cut never captured"
    );
    let restored = check(&retained(Retained::Restored));
    assert!(restored.satisfies(&[Obligation::Restart]), "{restored:?}");
}

/// An invalidation of K whose interval holds `version` alone, closed with
/// `outcome`: acknowledged, or cancelled or timed out with its custody
/// ended.
fn invalidate_version(s: &mut Script, version: u64, outcome: Outcome) {
    let mut invalidation = s.begin_invalidate(K);
    invalidation.set_covers(Cover::Range {
        lo: version,
        hi: version,
    });
    if outcome == ACK {
        s.close(invalidation, Some(ACK));
    } else {
        s.close_custody(invalidation, outcome);
    }
}

/// A history of A under a publication at version one that carries the
/// provider witness and one at each version of `plain` that carries none,
/// each timed out ahead of the capture of A. `t0` scripts what the
/// publishing tenure records behind the capture, and `t1` what T1 records
/// behind its activation from the cut.
fn witnessed_beside(plain: &[u64], t0: impl Fn(&mut Script), t1: impl Fn(&mut Script)) -> History {
    use super::tenure_golden::{CUT, T1};
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    s.untrusted_next(K);
    let mut witnessed = s.begin_publish(K, A, BODY, None);
    witnessed.set_version(1);
    s.close_custody(witnessed, timed_out);
    for &version in plain {
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(version);
        s.close_custody(publication, timed_out);
    }
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    t0(&mut s);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    t1(&mut s);
    s.finish()
}

/// What a restore or a hit of a live-only entry needs to fail, in the cases
/// the retained-set table leaves out.
///
/// A restore beside a second publication with the witness. An invalidation
/// of the other publication that timed out may not have taken hold: it
/// excuses the entry's omission and is no proof that this publication
/// cannot be the restore's origin, so the restore stands. Acknowledged, the
/// same invalidation leaves the witnessed publication as the one origin:
/// the omission still passes and the restore fails, and it fails as well
/// where the first tenure evicts the entry behind the capture and where an
/// invalidation of the witnessed publication's version times out there,
/// since a removal, certain or possible, makes no origin portable. An
/// unversioned
/// acknowledged invalidation counts the same way where it follows the
/// publication without the witness in every legal order, and not where it
/// may take effect ahead of that publication's fill.
///
/// A hit with no restore. It fails also where the activated tenure attempted the
/// label again without an answer, behind the hit's response, ahead of it or
/// inside the lookup: that attempt stands behind the capture of its label, so it
/// did not land. An expired lookup fails as a hit does. A hit that the publishing
/// tenure answered passes. A
/// hit of another label of the key, which the activated tenure published,
/// is no hit of the entry and passes. A history that records both a
/// restore and a hit of the entry fails at the restore. A
/// publication that takes hold only in a later tenure supplies no hit that
/// the activated tenure answers: the hit fails. Beside the acknowledged
/// invalidation of the publication without the witness, a hit fails as well
/// where the activated tenure acknowledges an invalidation of the key
/// behind it: with no restore row that invalidation removes the entry under
/// the witnessed publication, which stays the hit's one origin.
#[test]
fn a_live_only_restore_or_hit_fails_only_where_no_other_origin_explains_it() {
    use super::tenure_golden::{C1, CUT, T1, T2};
    let live_only = "a recovery restored a live-only entry";
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let passes = |history: History| {
        let verdict = check(&history);
        assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
    };
    let fails = |history: History| {
        assert_eq!(assert_violates(&history, Obligation::Restart), live_only);
    };

    let omits = |_: &mut Script| {};
    let restores = |s: &mut Script| {
        s.restore(K, A, CUT);
    };
    let pending = |s: &mut Script| invalidate_version(s, 2, timed_out);
    let covered = |s: &mut Script| invalidate_version(s, 2, ACK);
    passes(witnessed_beside(&[2], pending, omits));
    passes(witnessed_beside(&[2], pending, restores));
    passes(witnessed_beside(&[2], covered, omits));
    fails(witnessed_beside(&[2], covered, restores));
    let covered_then_evicted = |s: &mut Script| {
        covered(s);
        s.evict(K, A);
    };
    passes(witnessed_beside(&[2], covered_then_evicted, omits));
    fails(witnessed_beside(&[2], covered_then_evicted, restores));
    let covered_beside_a_pending_invalidation_of_the_witnessed = |s: &mut Script| {
        covered(s);
        invalidate_version(s, 1, timed_out);
    };
    passes(witnessed_beside(
        &[2],
        covered_beside_a_pending_invalidation_of_the_witnessed,
        omits,
    ));
    fails(witnessed_beside(
        &[2],
        covered_beside_a_pending_invalidation_of_the_witnessed,
        restores,
    ));
    fails(witnessed_beside(&[2], covered, |s| {
        hit(s, K, A);
        s.invalidate(K, ACK);
    }));

    let beside_an_unversioned = |ahead_of_the_fill: bool| {
        let mut s = Script::new();
        let early = ahead_of_the_fill.then(|| s.begin_invalidate(K));
        let trusted = s.begin_publish(K, A, BODY, None);
        s.close_custody(trusted, timed_out);
        match early {
            Some(invalidation) => {
                s.close(invalidation, Some(ACK));
            }
            None => {
                s.invalidate(K, ACK);
            }
        }
        s.untrusted_next(K);
        let witnessed = s.begin_publish(K, A, BODY, None);
        s.close_custody(witnessed, timed_out);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        s.finish()
    };
    fails(beside_an_unversioned(false));
    passes(beside_an_unversioned(true));

    // The hit's shapes: what T1 does behind its activation from the cut that
    // captured A from one timed-out, witnessed publication.
    let read = |successor: fn(&mut Script, Outcome)| {
        let mut s = Script::new();
        s.untrusted_next(K);
        let witnessed = s.begin_publish(K, A, BODY, None);
        s.close_custody(witnessed, timed_out);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        successor(&mut s, timed_out);
        s.finish()
    };
    fails(read(|s, timed_out| {
        hit(s, K, A);
        let later = s.begin_publish(K, A, BODY, None);
        s.close_custody(later, timed_out);
    }));
    fails(read(|s, _| {
        s.lookup(K, Outcome::Expired, Some(A));
    }));
    fails(read(|s, timed_out| {
        let fresh = s.begin_publish(K, A, BODY, None);
        s.close_custody(fresh, timed_out);
        hit(s, K, A);
    }));
    passes(read(|s, _| {
        s.publish(K, B, BODY);
        hit(s, K, B);
    }));
    fails(read(|s, timed_out| {
        let lookup = s.begin_lookup(K, ClockSample::Seconds(1));
        let fresh = s.begin_publish(K, A, BODY, None);
        s.end_lookup(lookup, HIT, Some(A));
        s.close_custody(fresh, timed_out);
    }));
    let restored_and_read = read(|s, _| {
        s.restore(K, A, CUT);
        hit(s, K, A);
    });
    let restore = (restored_and_read.rows().iter())
        .find(|row| row.kind == ActionKind::Restore)
        .map(|row| row.op);
    let failed = match check(&restored_and_read) {
        Verdict::Violation(violation) => Some((violation.rule.text(), Some(violation.op))),
        _ => None,
    };
    assert_eq!(
        failed,
        Some((live_only, restore)),
        "the restore row is judged ahead of the hit"
    );
    fails(read(|s, timed_out| {
        s.activate(RECOVERED, Some(T2), Some(CUT));
        let above = s.begin_publish(K, A, BODY, None);
        s.close_custody(above, timed_out);
        s.in_tenure(Some(T1));
        s.by_client(Some(C1));
        hit(s, K, A);
    }));

    let mut s = Script::new();
    s.untrusted_next(K);
    s.publish(K, A, BODY);
    hit(&mut s, K, A);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.lookup(K, MISSING, None);
    passes(s.finish());
}

/// The certain cover is read on each publication without the witness, an
/// invalidation covers by its own interval, and one that the activated
/// tenure acknowledges behind its restore of the entry covers nothing.
///
/// A's publication at version one carries the witness and those at
/// versions two and three carry none. With version two under an
/// acknowledged invalidation and no effect on version three, that
/// publication keeps the entry required: the omission fails as lost and the
/// restore passes. With version three under an invalidation that timed out,
/// the publication at version three may be a restore's origin: the omission
/// passes and the restore stands. With both acknowledged the restore fails.
/// Beside one publication without the witness, at version two, under a
/// timed-out invalidation: an acknowledged invalidation whose interval
/// holds no published version covers nothing, and one of version two that
/// the activated tenure acknowledges behind its restore of the entry is no
/// proof that the restore came from the witnessed publication, so the
/// restore stands in both.
#[test]
fn a_restore_stands_while_a_publication_without_the_witness_is_not_covered_for_certain() {
    use super::tenure_golden::CUT;
    let live_only = "a recovery restored a live-only entry";
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let passes = |history: History| {
        let verdict = check(&history);
        assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
    };
    let omits = |_: &mut Script| {};
    let restores = |s: &mut Script| {
        s.restore(K, A, CUT);
    };

    let one_of_two_kept = |s: &mut Script| invalidate_version(s, 2, ACK);
    assert_eq!(
        assert_violates(
            &witnessed_beside(&[2, 3], one_of_two_kept, omits),
            Obligation::Restart
        ),
        "a retained entry outside every damage set was lost on host loss"
    );
    passes(witnessed_beside(&[2, 3], one_of_two_kept, restores));
    let one_of_two_covered = |s: &mut Script| {
        invalidate_version(s, 2, ACK);
        invalidate_version(s, 3, timed_out);
    };
    passes(witnessed_beside(&[2, 3], one_of_two_covered, omits));
    passes(witnessed_beside(&[2, 3], one_of_two_covered, restores));
    let each_covered = |s: &mut Script| {
        invalidate_version(s, 2, ACK);
        invalidate_version(s, 3, ACK);
    };
    passes(witnessed_beside(&[2, 3], each_covered, omits));
    assert_eq!(
        assert_violates(
            &witnessed_beside(&[2, 3], each_covered, restores),
            Obligation::Restart
        ),
        live_only
    );

    let pending = |s: &mut Script| invalidate_version(s, 2, timed_out);
    let beside_an_interval_of_no_version = |s: &mut Script| {
        pending(s);
        invalidate_version(s, 3, ACK);
    };
    passes(witnessed_beside(
        &[2],
        beside_an_interval_of_no_version,
        restores,
    ));
    passes(witnessed_beside(&[2], pending, |s| {
        s.restore(K, A, CUT);
        invalidate_version(s, 2, ACK);
    }));
}

/// A cut record is no capture. A cold start after a cut record alone
/// replaces no retained cut and passes; after a capture it fails, whatever
/// cut record follows the capture.
#[test]
fn a_cut_record_is_no_capture_for_a_later_cold_start() {
    use super::tenure_golden::cold_start_after_a_cut_record;
    let uncaptured = check(&cold_start_after_a_cut_record(false));
    assert!(matches!(uncaptured, Verdict::Pass(_)), "{uncaptured:?}");
    assert_eq!(
        assert_violates(&cold_start_after_a_cut_record(true), Obligation::Restart),
        "host loss replaced a retained cut with a cold start"
    );
}

/// A hit of `key`'s `label` with a complete delivery of its bytes.
pub(super) fn hit(s: &mut Script, key: KeyId, label: Label) -> OpId {
    let op = s.lookup(key, HIT, Some(label));
    s.deliver(
        op,
        key,
        label,
        BODY,
        Outcome::Complete,
        bytes(key, label, BODY),
    );
    op
}

/// When a history of [`recovered_and_read`] records its damage rows, and the
/// lookups, hits and tenures a shape adds or drops: `KeyNeverRead`,
/// `KeyNeverReadDamageAfter` and `LedgerLookupAfterDamage` drop T1's lookup
/// of A's key, and
/// `LaterTenureServes` drops T1's lookups and adds T2, which restores and
/// serves both entries whatever `restored` and `served` name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Damage before the activation.
    Plain,
    /// Damage before the captures.
    DamageBeforeCapture,
    /// Damage after T1's lookups.
    DamageAfterLookups,
    /// Damage that T2's load met, which activates from the cut after T1's lookups,
    /// restores C and serves it.
    DamageInLaterTenure,
    /// Damage that T2's load met, which activates from the cut after T1's restores and
    /// before T1's lookups, restores C and serves it.
    LaterTenureDamageBeforeLookups,
    /// Damage after T1's lookups, followed by a second miss of A.
    DamageBetweenMisses,
    /// T0 serves A before the activation.
    HitBeforeActivation,
    /// T0, deposed, serves A to a second client after T1's lookups.
    LowerTenureHit,
    /// T1 publishes a new label B of A's key after its lookups and serves
    /// B.
    RefilledUnderNewLabel,
    /// T1 never looks A's key up; damage before J's lookup.
    KeyNeverRead,
    /// T1 never looks A's key up; damage after J's lookup.
    KeyNeverReadDamageAfter,
    /// T1 never looks A's key up; damage after J's lookup, then a
    /// recovery-ledger lookup of A's key.
    LedgerLookupAfterDamage,
    /// T1 answers no lookup, and T2 activates from the cut, restores both
    /// entries and serves them.
    LaterTenureServes,
    /// A lookup of A's key times out before the damage, and T1's lookups
    /// follow it.
    TimedOutBeforeDamage,
    /// T1 answers a lookup of A's key with C, a colliding candidate whose
    /// header check fails. The damage follows that lookup and precedes T1's
    /// lookup of each key.
    CollisionBeforeDamage,
    /// T1 answers a lookup of C's key with A, a colliding candidate whose
    /// header check fails. The damage follows that lookup and precedes T1's
    /// lookup of each key.
    CandidateBeforeDamage,
}

/// `tenure` activates from `cut`, and the reads of its load lied about each unit of `damaged`: the rows begin ahead of
/// the activation, end behind it and carry the tenure.
fn lied_to(s: &mut Script, damaged: &[Option<u32>], tenure: Tenure, cut: CutId) {
    s.in_tenure(Some(tenure));
    let lies: Vec<_> = (damaged.iter())
        .map(|&unit| s.begin_damaged(RECOVERED, unit))
        .collect();
    s.activate(RECOVERED, Some(tenure), Some(cut));
    for lie in lies {
        s.close(lie, None);
    }
}

/// T0 publishes A and C, both captured in the cut at units `(0, 1)` and
/// `(0, 2)`; T1 activates from the cut, restores what `restored` names and
/// answers a lookup of each key: a hit with a complete delivery for a key
/// `served` names, a miss for the other. Damage is recorded on each unit of
/// `damaged`, `None` naming the whole volume, where `shape` places it. A
/// shape may drop lookups and add a tenure, as [`Shape`] states, and then
/// `served` names nothing for the dropped lookups.
fn recovered_and_read(
    restored: [bool; 2],
    served: [bool; 2],
    damaged: &[Option<u32>],
    shape: Shape,
) -> History {
    let (cut, t1, t2) = (CutId(1), Tenure { g: 1, a: 0 }, Tenure { g: 2, a: 0 });
    let entries = [(K, A, 1), (J, C, 2)];
    let mut s = Script::new();
    let damage = |s: &mut Script, at: Shape| {
        if shape == at {
            for &unit in damaged {
                s.damaged(RECOVERED, unit);
            }
        }
    };
    for (key, label, _) in entries {
        s.publish(key, label, BODY);
    }
    damage(&mut s, Shape::DamageBeforeCapture);
    for (key, label, unit) in entries {
        s.captured(RECOVERED, (key, label), cut, (0, unit));
    }
    if shape == Shape::HitBeforeActivation {
        hit(&mut s, K, A);
    }
    damage(&mut s, Shape::HitBeforeActivation);
    damage(&mut s, Shape::KeyNeverRead);
    damage(&mut s, Shape::Plain);
    s.activate(RECOVERED, Some(t1), Some(cut));
    s.in_tenure(Some(t1));
    for ((key, label, _), restored) in entries.into_iter().zip(restored) {
        if restored {
            s.restore(key, label, cut);
        }
    }
    if shape == Shape::LaterTenureDamageBeforeLookups {
        lied_to(&mut s, damaged, t2, cut);
        s.restore(J, C, cut);
        hit(&mut s, J, C);
        s.in_tenure(Some(t1));
    }
    if shape == Shape::TimedOutBeforeDamage {
        s.lookup(K, Outcome::NoInformation(NoInformation::TimedOut), None);
        damage(&mut s, Shape::TimedOutBeforeDamage);
    }
    for (at, key, owner, label) in [
        (Shape::CollisionBeforeDamage, K, J, C),
        (Shape::CandidateBeforeDamage, J, K, A),
    ] {
        if shape == at {
            let op = s.candidate_lookup(key, owner, HIT, Some(label));
            let mismatch = Outcome::Damaged(Failure::HeaderMismatch);
            s.deliver(op, key, label, BODY, mismatch, Vec::new());
            damage(&mut s, at);
        }
    }
    let unread = matches!(
        shape,
        Shape::KeyNeverRead | Shape::KeyNeverReadDamageAfter | Shape::LedgerLookupAfterDamage
    );
    let silent = shape == Shape::LaterTenureServes;
    for ((key, label, _), served) in entries.into_iter().zip(served) {
        if silent || (unread && key == K) {
            continue;
        }
        if served {
            hit(&mut s, key, label);
        } else {
            s.lookup(key, MISSING, None);
        }
    }
    damage(&mut s, Shape::DamageAfterLookups);
    damage(&mut s, Shape::KeyNeverReadDamageAfter);
    damage(&mut s, Shape::LedgerLookupAfterDamage);
    if shape == Shape::LedgerLookupAfterDamage {
        s.recovered_lookup(RECOVERED, K, MISSING, None);
    }
    if shape == Shape::RefilledUnderNewLabel {
        s.publish(K, B, BODY);
        hit(&mut s, K, B);
    }
    if shape == Shape::LaterTenureServes {
        s.activate(RECOVERED, Some(t2), Some(cut));
        s.in_tenure(Some(t2));
        for (key, label, _) in entries {
            s.restore(key, label, cut);
            hit(&mut s, key, label);
        }
    }
    damage(&mut s, Shape::DamageBetweenMisses);
    if shape == Shape::DamageBetweenMisses {
        s.lookup(K, MISSING, None);
    }
    if shape == Shape::LowerTenureHit {
        s.in_tenure(Some(Tenure::INITIAL));
        s.by_client(Some(ClientId(2)));
        hit(&mut s, K, A);
        s.by_client(None);
    }
    if shape == Shape::DamageInLaterTenure {
        lied_to(&mut s, damaged, t2, cut);
        s.restore(J, C, cut);
        hit(&mut s, J, C);
    }
    s.finish()
}

/// The positive-preservation judgment counts a member served only by a hit
/// with a complete delivery at or above the activated tenure and after the
/// activation. In a history with no load refusal it excuses an unserved
/// member only by damage on its own row or
/// payload unit recorded after its capture, at or below the tenure and
/// before the key's first lookup, and fails a member that is neither, which
/// `check` passes as a legal miss. A failure of `check` is its verdict, and
/// an activation naming no cut has no account.
#[test]
fn preservation_requires_each_retained_entry_served_or_on_a_damaged_unit() {
    use super::preservation::preserved;
    let unserved = "a retained entry outside every damage set was never served after host loss";
    let rule = |history: &History| preserved(history).unwrap_err().violated();
    let unserved_rule = Some((Obligation::Restart, unserved));
    let read = |restored, served, damaged: &[Option<u32>]| {
        recovered_and_read(restored, served, damaged, Shape::Plain)
    };

    let whole = preserved(&read([true; 2], [true; 2], &[])).unwrap();
    let [account] = whole.as_slice() else {
        panic!("{whole:?}");
    };
    assert_eq!((account.members, account.served), (2, 2));
    assert_eq!(account.served_bytes, 2 * bytes(K, A, BODY).len() as u64);
    assert!(account.excused.is_empty());

    // Restored and never served: `check` passes the misses, and the
    // preservation judgment fails them.
    let missed = read([true; 2], [false; 2], &[]);
    assert!(check(&missed).satisfies(&[Obligation::Restart]));
    assert_eq!(rule(&missed), unserved_rule);
    assert_eq!(rule(&read([true; 2], [true, false], &[])), unserved_rule);

    // Damage on A's payload unit excuses A alone; damage on the shared row
    // unit excuses both.
    let payload = preserved(&read([true; 2], [false, true], &[Some(1)])).unwrap();
    assert_eq!(
        (payload[0].served, &payload[0].excused[..]),
        (1, &[(K, A)][..])
    );
    assert_eq!(
        rule(&read([true; 2], [false, true], &[Some(2)])),
        unserved_rule
    );
    let row = preserved(&read([false; 2], [false; 2], &[Some(0)])).unwrap();
    assert_eq!(
        (row[0].members, row[0].served, row[0].excused.len()),
        (2, 0, 2)
    );

    // A restore after row-unit damage shows the row unit decoded, so that
    // damage excuses no later miss of the restored member.
    assert_eq!(
        rule(&read([true; 2], [false, true], &[Some(0)])),
        unserved_rule
    );

    // A damaged unit whose member is served anyway counts as served.
    let repaired = preserved(&read([true; 2], [true; 2], &[Some(1)])).unwrap();
    assert_eq!((repaired[0].served, repaired[0].excused.len()), (2, 0));

    // Damage excuses only when recorded after the capture, before the key's
    // first lookup and at or below the activated tenure: a miss before the
    // damage stays unexcused by a later miss, and damage a later tenure
    // records before T1's lookups excuses nothing in T1. A row naming the
    // whole volume excuses no member of a cut-naming activation.
    for shape in [
        Shape::DamageBeforeCapture,
        Shape::DamageAfterLookups,
        Shape::DamageInLaterTenure,
        Shape::LaterTenureDamageBeforeLookups,
        Shape::DamageBetweenMisses,
    ] {
        let late = recovered_and_read([true; 2], [false, true], &[Some(1)], shape);
        assert_eq!(rule(&late), unserved_rule);
    }
    assert_eq!(
        rule(&read([true; 2], [false, true], &[None])),
        unserved_rule
    );

    for shape in [Shape::CollisionBeforeDamage, Shape::CandidateBeforeDamage] {
        let collided = recovered_and_read([true; 2], [false, true], &[Some(1)], shape);
        assert!(matches!(check(&collided), Verdict::Pass(_)));
        assert_eq!(rule(&collided), unserved_rule);
    }

    // A hit before the activation, or from a lower tenure after it, serves
    // no member of the activation's retained set, and a hit of another label
    // of the member's key, published after the activation, serves nothing.
    for shape in [
        Shape::HitBeforeActivation,
        Shape::LowerTenureHit,
        Shape::RefilledUnderNewLabel,
    ] {
        let elsewhere = recovered_and_read([true; 2], [false, true], &[], shape);
        assert!(check(&elsewhere).satisfies(&[Obligation::Restart]));
        assert_eq!(rule(&elsewhere), unserved_rule, "an unserved member");
    }

    // The damage bound is the key's first answered lookup after the
    // activation: a lookup before the activation and a timed-out lookup set
    // no bound, so damage after either still excuses A.
    for shape in [Shape::HitBeforeActivation, Shape::TimedOutBeforeDamage] {
        let bounded = recovered_and_read([true; 2], [false, true], &[Some(1)], shape);
        let account = preserved(&bounded).unwrap();
        assert_eq!(&account[0].excused[..], &[(K, A)][..]);
    }

    // A key never looked up is bounded by the tenure's first answered lookup.
    let never = recovered_and_read([true; 2], [false, true], &[Some(1)], Shape::KeyNeverRead);
    assert_eq!(&preserved(&never).unwrap()[0].excused[..], &[(K, A)][..]);
    let after = Shape::KeyNeverReadDamageAfter;
    let after = recovered_and_read([true; 2], [false, true], &[Some(1)], after);
    assert_eq!(rule(&after), unserved_rule);

    // A recovery-ledger lookup is no lookup of the tenure: one of A's key
    // after the damage sets no bound, so J's earlier lookup still bounds the
    // damage and A stays unexcused.
    let ledger = Shape::LedgerLookupAfterDamage;
    let ledger = recovered_and_read([true; 2], [false, true], &[Some(1)], ledger);
    assert!(matches!(check(&ledger), Verdict::Pass(_)));
    assert_eq!(rule(&ledger), unserved_rule);

    // A later cut-naming tenure's hits serve the earlier activation's
    // members too.
    let later = recovered_and_read([true; 2], [false; 2], &[], Shape::LaterTenureServes);
    let served: Vec<_> = (preserved(&later).unwrap().iter())
        .map(|account| (account.tenure, account.served))
        .collect();
    assert_eq!(
        served,
        [(Tenure { g: 1, a: 0 }, 2), (Tenure { g: 2, a: 0 }, 2)]
    );

    // The checker's own failure is the verdict.
    let lost = read([false, true], [false, true], &[]);
    assert_eq!(
        rule(&lost),
        Some((
            Obligation::Restart,
            "a retained entry outside every damage set was lost on host loss"
        ))
    );

    let mut cold = Script::new();
    cold.activate(RECOVERED, None, None);
    assert_eq!(preserved(&cold.finish()), Ok(Vec::new()));
}

/// T0 publishes A and C, captured in the cut at units `(0, 1)` and `(0, 2)`;
/// damage lands on A's payload unit; T1 activates, restores both and serves
/// both whole; then, after damage on that unit again when `redamaged`, T2
/// activates from the cut, restores C and A when `restored`, misses A and
/// serves C.
fn served_then_lost(restored: bool, redamaged: bool) -> History {
    let (cut, t1, t2) = (CutId(1), Tenure { g: 1, a: 0 }, Tenure { g: 2, a: 0 });
    let mut s = Script::new();
    for (key, label) in [(K, A), (J, C)] {
        s.publish(key, label, BODY);
    }
    s.captured(RECOVERED, (K, A), cut, (0, 1));
    s.captured(RECOVERED, (J, C), cut, (0, 2));
    s.damaged(RECOVERED, Some(1));
    s.activate(RECOVERED, Some(t1), Some(cut));
    s.in_tenure(Some(t1));
    s.restore(K, A, cut);
    s.restore(J, C, cut);
    hit(&mut s, K, A);
    hit(&mut s, J, C);
    s.in_tenure(None);
    if redamaged {
        s.damaged(RECOVERED, Some(1));
    }
    s.activate(RECOVERED, Some(t2), Some(cut));
    s.in_tenure(Some(t2));
    if restored {
        s.restore(K, A, cut);
    }
    s.restore(J, C, cut);
    s.lookup(K, MISSING, None);
    hit(&mut s, J, C);
    s.finish()
}

/// A complete delivery of a member's label, whose lookup began after a damage
/// row on the member's payload unit, shows that unit read whole here: each
/// history has one cut, which captured the member on that unit alone, and the
/// delivering tenure restored the member from it ahead of the lookup. So the row
/// excuses no loss under a later activation: a later tenure that misses the
/// member, or never restores it, fails, and fresh damage recorded after the
/// delivery excuses both.
#[test]
fn a_complete_delivery_retires_the_damage_that_preceded_it() {
    use super::preservation::preserved;
    let rule = |history: &History| preserved(history).unwrap_err().violated();
    let unserved = "a retained entry outside every damage set was never served after host loss";
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(
        rule(&served_then_lost(true, false)),
        Some((Obligation::Restart, unserved))
    );
    assert_eq!(
        rule(&served_then_lost(false, false)),
        Some((Obligation::Restart, lost))
    );
    for restored in [true, false] {
        let accounts = preserved(&served_then_lost(restored, true)).unwrap();
        assert_eq!(&accounts[1].excused[..], &[(K, A)][..], "{restored}");
    }
}

/// Retiring evidence counts for the activations it precedes and, for a
/// restore, for the activation of its own tenure, and only for the unit it
/// read. Damage on A's payload unit excuses T1's missing restore of A in
/// `check` though a later T2 restores and serves A whole. Damage on the row
/// unit after T1's restore excuses T2's loss of A though T1 then served A
/// whole, since a delivery reads the payload alone. C's row stands on a unit of its
/// own, since T2 restores C, which reads C's row unit whole behind the damage. T1's restore from a second
/// cut retires no damage on the row unit under the first cut, whether the
/// second cut captured A on another row unit or on one of the same number:
/// each row unit is a unit of its own cut's checkpoint.
#[test]
fn retiring_evidence_counts_before_the_judged_activation_and_for_its_unit() {
    use super::preservation::preserved;
    let (cut, t1, t2) = (CutId(1), Tenure { g: 1, a: 0 }, Tenure { g: 2, a: 0 });
    for row_unit in [false, true] {
        let mut s = Script::new();
        for (key, label) in [(K, A), (J, C)] {
            s.publish(key, label, BODY);
        }
        s.captured(RECOVERED, (K, A), cut, (0, 1));
        s.captured(RECOVERED, (J, C), cut, (3, 2));
        if !row_unit {
            s.damaged(RECOVERED, Some(1));
        }
        s.activate(RECOVERED, Some(t1), Some(cut));
        s.in_tenure(Some(t1));
        if row_unit {
            s.restore(K, A, cut);
        }
        s.restore(J, C, cut);
        s.in_tenure(None);
        if row_unit {
            s.damaged(RECOVERED, Some(0));
        }
        s.in_tenure(Some(t1));
        if row_unit {
            hit(&mut s, K, A);
        } else {
            s.lookup(K, MISSING, None);
        }
        hit(&mut s, J, C);
        s.activate(RECOVERED, Some(t2), Some(cut));
        s.in_tenure(Some(t2));
        if !row_unit {
            s.restore(K, A, cut);
            hit(&mut s, K, A);
        }
        s.restore(J, C, cut);
        hit(&mut s, J, C);
        let history = s.finish();
        let verdict = check(&history);
        assert!(
            matches!(verdict, Verdict::Pass(_)),
            "{row_unit}: {verdict:?}"
        );
        let accounts = preserved(&history).unwrap();
        if row_unit {
            assert_eq!(&accounts[1].excused[..], &[(K, A)][..]);
        } else {
            // T2's whole hit of A serves T1's member too.
            assert_eq!((accounts[0].served, accounts[0].excused.len()), (2, 0));
        }
    }

    let second = CutId(2);
    for shared in [false, true] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), cut, (0, 1));
        s.captured(RECOVERED, (K, A), second, (if shared { 0 } else { 2 }, 1));
        s.damaged(RECOVERED, Some(0));
        s.activate(RECOVERED, Some(t1), Some(second));
        s.in_tenure(Some(t1));
        s.restore(K, A, second);
        hit(&mut s, K, A);
        s.activate(RECOVERED, Some(t2), Some(cut));
        s.in_tenure(Some(t2));
        s.lookup(K, MISSING, None);
        let accounts = preserved(&s.finish()).unwrap();
        assert_eq!(&accounts[1].excused[..], &[(K, A)][..], "{shared}");
    }
}

/// One row that [`damage_is_retired_only_by_evidence_that_binds_the_damaged_unit`] records between the entry's
/// publication and the judged activation.
#[derive(Clone, Copy)]
enum UnitStep {
    /// The cut's capture of the entry on a row unit and a payload unit.
    Captured(CutId, (u32, u32)),
    /// Damage on a unit.
    Damaged(u32),
    /// The earlier tenure's activation from the cut.
    Activated(CutId),
    /// The current tenure's restore of the entry from the cut.
    Restored(CutId),
    /// The current tenure's restore of the entry from the judged cut, open while damage lands on the unit.
    RestoredAcrossDamage(u32),
    /// The current tenure's hit of the entry with a complete delivery.
    Served,
    /// The same, with the lookup open while the tenure restores the entry from the cut.
    ServedAcrossRestore(CutId),
    /// The same, and the restore is followed by a second hit, invoked and answered inside the lookup and released with
    /// no delivery. The samples are the second hit's and the lookup's.
    ServedBehindASecondHit(CutId, [u64; 2]),
    /// The current tenure's hit of the entry with a complete delivery, inside its open restore of the entry from the
    /// cut.
    ServedInsideRestore(CutId),
    /// A second attempt of the entry, which the current tenure refuses.
    RefusedAgain,
}

/// A damage row on one of the entry's units is retired only by a read behind it that must have read that unit whole.
/// Each history publishes one entry and records its steps; a later tenure then activates from the first cut, never
/// restores the entry and misses its key. The entry is excused, once however many capture rows name it, where each of
/// those rows stands on a unit whose damage nothing retired, and it reads lost otherwise.
///
/// A restore from the judged cut that began behind the damage reads the row unit that the cut's captures ahead of the
/// restoring tenure's activation name. Where they name two, it read one of them, and the captures are judged together:
/// the entry is lost where the excuse of one is false whichever it read. A complete delivery whose lookup comes
/// behind the damage reads the payload unit of the restored copy, of the tenure's own copy, or of either: the restored
/// copy can have answered unless the lookup comes before the restore, and the own copy unless it comes after. A row
/// unit is a unit of its cut's checkpoint, so another cut's restore reads another unit, and captures on two payload
/// units leave open which one was read.
///
/// The controls stand last. Each has a read that retires the excuse of at least one capture, so the entry reads lost.
/// Each names a rule that doubts too much and excuses the loss. The first rejects a rule that reads captures up to the
/// restore, or with no bound: the tenure's activation is the bound. The second rejects one that asks for a restore in
/// the publishing tenure, the third one that takes a refused attempt for a source of the answer, and the fourth one
/// that lets the row unit's lack of a witness stand where the payload unit has the same number and was read. The fifth
/// rejects one that takes a restore behind the answer for one ahead of it, and the sixth one that reads the captures
/// behind that restore for the own copy. The seventh rejects one that finds a doubt in every open restore. The eighth
/// rejects one that finds a doubt in every cut with two row units of the entry, and one that lets a payload unit go on
/// excusing a capture behind the delivery that read it. The ninth rejects one that lets the excuse of one capture
/// stand for another on its row unit, and the tenth one that orders a lookup by its interval alone: its sample puts it
/// behind the second hit, which the restore precedes.
#[test]
fn damage_is_retired_only_by_evidence_that_binds_the_damaged_unit() {
    use super::preservation::preserved;
    use super::recovery_tests::UnitStep::*;
    let (cut, second) = (CutId(1), CutId(2));
    let (third, fourth) = (CutId(3), CutId(4));
    let (t1, t2) = (Tenure { g: 1, a: 0 }, Tenure { g: 2, a: 0 });
    let excused = || Ok(vec![(K, A)]);
    let lost = || {
        Err(Some((
            Obligation::Restart,
            "a retained entry outside every damage set was lost on host loss",
        )))
    };
    let histories = [
        (
            "a capture of the restoring cut behind its restore",
            &[
                Captured(cut, (0, 1)),
                Captured(second, (2, 1)),
                Damaged(0),
                Activated(second),
                Restored(second),
                Served,
                Captured(second, (0, 1)),
            ][..],
            excused(),
        ),
        (
            "a delivery from the payload unit of another cut's capture",
            &[
                Captured(cut, (0, 1)),
                Captured(second, (2, 3)),
                Damaged(1),
                Activated(second),
                Restored(second),
                Served,
            ],
            excused(),
        ),
        (
            "a restore from a cut that captured the entry on two row units, one of them damaged behind it",
            &[
                Captured(cut, (0, 1)),
                Captured(cut, (2, 1)),
                Damaged(0),
                Activated(cut),
                Restored(cut),
                Served,
                Damaged(2),
            ],
            excused(),
        ),
        (
            "a restore from a cut that captured the entry on two row units, one of them on a damaged payload unit",
            &[
                Captured(cut, (0, 1)),
                Captured(cut, (2, 3)),
                Damaged(1),
                Damaged(2),
                Activated(cut),
                Restored(cut),
            ],
            excused(),
        ),
        (
            "a delivery behind a restore from a cut that captured the entry on two payload units",
            &[
                Captured(cut, (0, 1)),
                Captured(cut, (0, 3)),
                Damaged(1),
                Activated(cut),
                Restored(cut),
                Served,
                Damaged(3),
            ],
            excused(),
        ),
        (
            "a delivery in the publishing tenure, whose two cuts captured the entry on two payload units",
            &[
                Captured(cut, (0, 1)),
                Captured(second, (2, 3)),
                Damaged(1),
                Served,
            ],
            excused(),
        ),
        (
            "the same, with the damage on the unit captured last",
            &[
                Captured(second, (2, 3)),
                Captured(cut, (0, 1)),
                Damaged(1),
                Served,
            ],
            excused(),
        ),
        (
            "the same, with the capture on the other unit behind the delivery",
            &[
                Captured(cut, (0, 1)),
                Damaged(1),
                Served,
                Captured(second, (2, 3)),
            ],
            excused(),
        ),
        (
            "a delivery ahead of its tenure's restore",
            &[
                Captured(cut, (0, 1)),
                Damaged(1),
                Activated(cut),
                Served,
                Restored(cut),
            ],
            excused(),
        ),
        (
            "a delivery whose lookup was open at its tenure's restore",
            &[
                Captured(cut, (0, 1)),
                Damaged(1),
                Activated(cut),
                ServedAcrossRestore(cut),
            ],
            excused(),
        ),
        (
            "the same, with a second hit of an equal sample behind the restore",
            &[
                Captured(cut, (0, 1)),
                Damaged(1),
                Activated(cut),
                ServedBehindASecondHit(cut, [1, 1]),
            ],
            excused(),
        ),
        (
            "a delivery inside an open restore from another payload unit than the tenure's own copy",
            &[
                Captured(cut, (0, 1)),
                Captured(second, (2, 3)),
                Damaged(1),
                Activated(second),
                Captured(third, (4, 1)),
                ServedInsideRestore(second),
            ],
            excused(),
        ),
        (
            "a restore that was open at the damage",
            &[
                Captured(cut, (0, 1)),
                Activated(cut),
                RestoredAcrossDamage(0),
                Served,
            ],
            excused(),
        ),
        (
            "control: a capture of the judged cut between the activation and the restore that read the damaged unit",
            &[
                Captured(cut, (0, 1)),
                Damaged(0),
                Activated(cut),
                Captured(cut, (2, 1)),
                Restored(cut),
                Served,
                Damaged(2),
            ],
            lost(),
        ),
        (
            "control: a delivery in the publishing tenure, which restored nothing",
            &[Captured(cut, (0, 1)), Damaged(1), Served],
            lost(),
        ),
        (
            "control: a delivery behind a second attempt that its tenure refused",
            &[
                Captured(cut, (0, 1)),
                Damaged(1),
                Activated(cut),
                Restored(cut),
                RefusedAgain,
                Served,
            ],
            lost(),
        ),
        (
            "control: a delivery in the publishing tenure of an entry whose row and payload share one unit",
            &[Captured(cut, (7, 7)), Damaged(7), Served],
            lost(),
        ),
        (
            "control: a delivery ahead of a restore from another unit, in a tenure that had captured the entry",
            &[
                Captured(cut, (0, 1)),
                Captured(second, (2, 3)),
                Damaged(1),
                Activated(second),
                Captured(third, (4, 1)),
                Served,
                Restored(second),
            ],
            lost(),
        ),
        (
            "control: the same, with a capture of the restored copy behind the restore",
            &[
                Captured(cut, (0, 1)),
                Captured(second, (2, 3)),
                Damaged(1),
                Activated(second),
                Captured(third, (4, 1)),
                Served,
                Restored(second),
                Captured(fourth, (5, 3)),
            ],
            lost(),
        ),
        (
            "control: a delivery inside an open restore, with both copies on the damaged unit",
            &[
                Captured(cut, (0, 1)),
                Damaged(1),
                Activated(cut),
                Captured(second, (2, 1)),
                ServedInsideRestore(cut),
            ],
            lost(),
        ),
        (
            "control: a restore from a cut that captured the entry on two row units, both damaged ahead of it, as is the payload",
            &[
                Captured(cut, (0, 1)),
                Captured(cut, (2, 1)),
                Damaged(1),
                Damaged(0),
                Damaged(2),
                Activated(cut),
                Restored(cut),
                Served,
            ],
            lost(),
        ),
        (
            "control: a restore from a row unit that the cut captured again behind the damage on the payload unit",
            &[
                Captured(cut, (0, 1)),
                Activated(cut),
                Damaged(1),
                Captured(cut, (0, 1)),
                Damaged(0),
                Restored(cut),
            ],
            lost(),
        ),
        (
            "control: a delivery whose lookup was open at the restore, with a second hit of a lower sample behind it",
            &[
                Captured(cut, (0, 1)),
                Damaged(1),
                Activated(cut),
                ServedBehindASecondHit(cut, [1, 2]),
            ],
            lost(),
        ),
    ];
    let whole = |s: &mut Script, op| {
        s.deliver(op, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    };
    let judged = histories.each_ref().map(|(name, steps, _)| {
        let mut s = Script::new();
        // The script's open restore names no cut, so each history's one open restore takes its cut behind the script.
        let mut open_from = None;
        s.publish(K, A, BODY);
        for &step in *steps {
            match step {
                Captured(cut, units) => {
                    s.captured(RECOVERED, (K, A), cut, units);
                }
                Damaged(unit) => s.damaged(RECOVERED, Some(unit)),
                Activated(cut) => {
                    s.activate(RECOVERED, Some(t1), Some(cut));
                }
                Restored(cut) => {
                    s.restore(K, A, cut);
                }
                RestoredAcrossDamage(unit) => {
                    let restore = s.open(OpId(900), ActionKind::Restore, K, Some(A));
                    s.damaged(RECOVERED, Some(unit));
                    s.close(restore, None);
                    open_from = Some(cut);
                }
                Served => {
                    hit(&mut s, K, A);
                }
                ServedAcrossRestore(cut) => {
                    let lookup = s.begin_lookup(K, ClockSample::Seconds(1));
                    s.restore(K, A, cut);
                    let op = s.end_lookup(lookup, HIT, Some(A));
                    whole(&mut s, op);
                }
                ServedBehindASecondHit(cut, [between, answered]) => {
                    let lookup = s.begin_lookup(K, ClockSample::Seconds(answered));
                    s.restore(K, A, cut);
                    let second = s.begin_lookup(K, ClockSample::Seconds(between));
                    let second = s.end_lookup(second, HIT, Some(A));
                    s.release_key(second, K);
                    let op = s.end_lookup(lookup, HIT, Some(A));
                    whole(&mut s, op);
                }
                ServedInsideRestore(cut) => {
                    let restore = s.open(OpId(900), ActionKind::Restore, K, Some(A));
                    hit(&mut s, K, A);
                    s.close(restore, None);
                    open_from = Some(cut);
                }
                RefusedAgain => {
                    let attempt = s.begin_publish(K, A, BODY, None);
                    s.close(attempt, Some(REFUSED));
                }
            }
        }
        s.activate(RECOVERED, Some(t2), Some(cut));
        s.lookup(K, MISSING, None);
        let history = edited(&s.finish(), |rows| {
            let restores = rows.iter_mut();
            for row in restores.filter(|row| row.kind == ActionKind::Restore) {
                row.cut = row.cut.or(open_from);
            }
        });
        let last = |accounts: Vec<super::preservation::Preserved>| {
            let account = accounts.last().expect("the judged activation's account");
            account.excused.clone()
        };
        let judged = preserved(&history);
        (
            *name,
            judged.map(last).map_err(|verdict| verdict.violated()),
        )
    });
    assert_eq!(
        judged,
        histories.map(|(name, _, expected)| (name, expected))
    );
}

/// The one cut of [`judge_two`]'s histories.
const JUDGED: CutId = CutId(1);

/// The evidence of a row that was recorded of the attached device `identity`.
pub(super) const fn attached(identity: u64) -> Qualified {
    Qualified {
        identity,
        ..qualified(1, None, 0)
    }
}

/// Judges the history of `(K, A)` and `(J, C)`, which `rows` captures in [`JUDGED`] and loses or keeps, with a miss of
/// each key behind it, by the check, by the second judge and by the account of preservation. The three agree that the
/// entries of the keys `lost` are lost, in the order of their captures, or that none is and the last activation's
/// account excuses `excused`. The second judge names each lost key, and the check and the account name the first one's
/// capture.
fn judge_two(what: &str, rows: fn(&mut Script), lost: &[KeyId], excused: &[(KeyId, Label)]) {
    use super::preservation::preserved;
    use super::retention_definition::definition;
    use super::verdict::Violation;
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.publish(J, C, BODY);
    rows(&mut s);
    s.lookup(K, MISSING, None);
    s.lookup(J, MISSING, None);
    let history = s.finish();
    let captured = |key: KeyId| {
        let of_key = |row: &&Row| row.kind == ActionKind::Captured && row.key() == Some(key);
        history.rows().iter().find(of_key).map(|row| row.op)
    };
    let rule = rule!("a retained entry outside every damage set was lost on host loss");
    let named = |key| definition(history.rows(), key).map(|fault| (fault.text, fault.op));
    let due = |key| {
        let lost = lost.contains(&key).then(|| captured(key)).flatten();
        lost.map(|op| (rule.text(), op))
    };
    assert_eq!([K, J].map(named), [K, J].map(due), "{what}");
    let failed = lost.first().map(|&key| {
        let op = captured(key).expect("a lost key's capture");
        let obligation = Obligation::Restart;
        Verdict::Violation(Violation {
            obligation,
            op,
            rule,
        })
    });
    let verdict = check(&history);
    assert_eq!(
        failed.is_none(),
        matches!(verdict, Verdict::Pass(_)),
        "{what}"
    );
    assert_eq!(failed.unwrap_or(verdict), verdict, "{what}");
    let last = preserved(&history).map(|accounts| accounts.last().unwrap().excused.clone());
    assert_eq!(last, failed.map_or(Ok(excused.to_vec()), Err), "{what}");
}

/// `JUDGED` captures both entries on row unit 10, each on a payload unit of its own, as read from device 7.
fn on_one_row_unit(s: &mut Script) {
    s.captured(attached(7), (K, A), JUDGED, (10, 40));
    s.captured(attached(7), (J, C), JUDGED, (10, 41));
}

/// The next tenure loads `JUDGED` from device 7.
fn load(s: &mut Script, g: u64) {
    s.activate(attached(7), Some(Tenure { g, a: 0 }), Some(JUDGED));
}

/// A fault behind the load, whose end the activation's row records, explains nothing that the load left out. The same
/// fault ahead of the load excuses both entries of the unit, and a fault of a payload behind a load that restored its
/// entry explains that no lookup served it.
#[test]
fn a_fault_behind_the_load_excuses_no_entry_that_the_load_left_out() {
    let behind = |s: &mut Script| {
        on_one_row_unit(s);
        load(s, 1);
        s.damaged(attached(7), Some(10));
    };
    judge_two("behind the load", behind, &[K, J], &[]);
    let ahead = |s: &mut Script| {
        on_one_row_unit(s);
        s.damaged(attached(7), Some(10));
        load(s, 1);
    };
    judge_two("ahead of the load", ahead, &[], &[(K, A), (J, C)]);
    let restored = |s: &mut Script| {
        on_one_row_unit(s);
        load(s, 1);
        s.restore(K, A, JUDGED);
        s.restore(J, C, JUDGED);
        s.damaged(attached(7), Some(40));
        hit(s, J, C);
    };
    judge_two("behind the restores", restored, &[], &[(K, A)]);
    // The first live reply bounds the end of the row: one that is open at the reply excuses nothing.
    let open = |s: &mut Script| {
        on_one_row_unit(s);
        let fault = s.begin_damaged(attached(7), Some(10));
        load(s, 1);
        s.lookup(K, MISSING, None);
        s.close(fault, None);
    };
    judge_two("open at the first reply", open, &[K, J], &[]);
    let closed = |s: &mut Script| {
        on_one_row_unit(s);
        let fault = s.begin_damaged(attached(7), Some(10));
        load(s, 1);
        s.close(fault, None);
    };
    judge_two("open across the activation", closed, &[], &[(K, A), (J, C)]);
}

/// A fault behind a load that restored the entry explains that no lookup served it where it fell on the unit that a
/// delivery reads, the payload unit. The row unit served the load alone, so a later fault of it explains nothing. A
/// unit that is both counts.
#[test]
fn a_fault_behind_a_restore_excuses_a_miss_on_the_payload_unit_alone() {
    use super::preservation::{NEVER_SERVED, preserved};
    for (row, fault, excused) in [(10, 40, true), (10, 10, false), (40, 40, true)] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(attached(7), (K, A), JUDGED, (row, 40));
        load(&mut s, 1);
        s.restore(K, A, JUDGED);
        s.damaged(attached(7), Some(fault));
        s.lookup(K, MISSING, None);
        let history = s.finish();
        let what = format!("row unit {row}, the fault on {fault}");
        assert!(check(&history).satisfies(&[Obligation::Restart]), "{what}");
        let judged = preserved(&history).map(|accounts| accounts[0].excused.clone());
        let judged = judged.map_err(|verdict| verdict.violated());
        let unserved = Err(Some((Obligation::Restart, NEVER_SERVED)));
        let due = if excused { Ok(vec![(K, A)]) } else { unserved };
        assert_eq!(judged, due, "{what}");
    }
}

/// A unit has its number on one device alone: a fault of block 10 of device 8 excuses no entry with its row on block 10
/// of device 7, which the load read, and a fault of device 7's own block does. A fault of one payload of device 7
/// beside the other device's fault excuses the one entry on it.
#[test]
fn a_fault_of_another_device_excuses_no_entry_of_the_load() {
    let other = |s: &mut Script| {
        on_one_row_unit(s);
        s.damaged(attached(8), Some(10));
        load(s, 1);
    };
    judge_two("another device", other, &[K, J], &[]);
    let own = |s: &mut Script| {
        on_one_row_unit(s);
        s.damaged(attached(8), Some(10));
        s.damaged(attached(7), Some(10));
        load(s, 1);
    };
    judge_two("the load's device", own, &[], &[(K, A), (J, C)]);
    let payload = |s: &mut Script| {
        on_one_row_unit(s);
        s.damaged(attached(8), Some(10));
        s.damaged(attached(7), Some(40));
        load(s, 1);
    };
    judge_two("one payload beside it", payload, &[J], &[]);
    // A restore of the entry itself retires the fault whatever device its load read, though a load of device 8 read its
    // own block 10.
    let restored = |s: &mut Script| {
        on_one_row_unit(s);
        s.damaged(attached(7), Some(10));
        s.activate(attached(8), Some(Tenure { g: 1, a: 0 }), Some(JUDGED));
        s.restore(K, A, JUDGED);
        s.restore(J, C, JUDGED);
        hit(s, K, A);
        hit(s, J, C);
        load(s, 2);
    };
    judge_two("a restore of another device", restored, &[K, J], &[]);
    // Of another entry's restore the device is asked: a load of device 8 read its own block 10, so it shows nothing of
    // device 7's.
    let beside = |s: &mut Script| {
        on_one_row_unit(s);
        s.damaged(attached(7), Some(10));
        s.damaged(attached(8), Some(40));
        s.activate(attached(8), Some(Tenure { g: 1, a: 0 }), Some(JUDGED));
        s.restore(J, C, JUDGED);
        hit(s, J, C);
        load(s, 2);
    };
    judge_two("another entry's restore there", beside, &[J], &[]);
    let volume = |s: &mut Script| {
        on_one_row_unit(s);
        s.damaged(attached(8), None);
        load(s, 1);
    };
    judge_two("the whole of another device", volume, &[K, J], &[]);
}

/// The loss of the whole volume excuses a cold start on the device that it names and on no other, by both judges.
#[test]
fn the_loss_of_another_volume_excuses_no_cold_start() {
    use super::retention_definition::judged;
    for device in [7, 8] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(attached(7), (K, A), JUDGED, (10, 40));
        s.damaged(attached(device), None);
        s.activate(attached(7), Some(Tenure { g: 1, a: 0 }), None);
        let replaced = "host loss replaced a retained cut with a cold start";
        let history = s.finish();
        let verdict = check(&history);
        let defined = judged(history.rows(), &[K]).map(|fault| fault.text);
        if device == 7 {
            assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
            assert_eq!(defined, None);
        } else {
            assert_eq!(verdict.violated(), Some((Obligation::Restart, replaced)));
            assert_eq!(defined, Some(replaced));
        }
    }
}

/// A load reads a unit whole or fails it whole. So a restore that began behind a fault of the row unit, of one entry
/// that the cut captured there, shows the unit whole for the other entry as well. It shows nothing where it began ahead
/// of the fault, where its entry stands on another unit, and where the cut captured its entry on a second row unit too,
/// which the load may have read in place of the damaged one. The captures of its own device alone say where its entry
/// stands.
#[test]
fn a_restore_reads_its_row_unit_for_each_entry_on_it() {
    // Device 7 captures A alone. Device 8 captures C on its own unit 10, and on device 7 the row of C can stand elsewhere.
    let foreign = |s: &mut Script| {
        s.captured(attached(7), (K, A), JUDGED, (10, 40));
        s.captured(attached(8), (J, C), JUDGED, (10, 41));
        s.damaged(attached(7), Some(10));
        load(s, 1);
        s.restore(J, C, JUDGED);
        hit(s, J, C);
    };
    judge_two("a place on another device", foreign, &[], &[(K, A)]);
    let beside_foreign = |s: &mut Script| {
        on_one_row_unit(s);
        s.captured(attached(8), (J, C), JUDGED, (15, 41));
        s.damaged(attached(7), Some(10));
        load(s, 1);
        s.restore(J, C, JUDGED);
        hit(s, J, C);
    };
    judge_two(
        "another device's place beside its own",
        beside_foreign,
        &[K],
        &[],
    );
    let shared = |s: &mut Script| {
        on_one_row_unit(s);
        s.damaged(attached(7), Some(10));
        load(s, 1);
        s.restore(K, A, JUDGED);
        hit(s, K, A);
    };
    judge_two("the other entry of the unit", shared, &[J], &[]);
    let ahead = |s: &mut Script| {
        on_one_row_unit(s);
        load(s, 1);
        s.restore(K, A, JUDGED);
        s.restore(J, C, JUDGED);
        hit(s, K, A);
        hit(s, J, C);
        s.damaged(attached(7), Some(10));
        load(s, 2);
    };
    judge_two("a restore ahead", ahead, &[], &[(K, A), (J, C)]);
    let elsewhere = |s: &mut Script| {
        s.captured(attached(7), (K, A), JUDGED, (11, 40));
        s.captured(attached(7), (J, C), JUDGED, (10, 41));
        s.damaged(attached(7), Some(10));
        load(s, 1);
        s.restore(K, A, JUDGED);
        hit(s, K, A);
    };
    judge_two("another unit", elsewhere, &[], &[(J, C)]);
    let doubtful = |s: &mut Script| {
        on_one_row_unit(s);
        s.captured(attached(7), (K, A), JUDGED, (11, 40));
        s.damaged(attached(7), Some(10));
        load(s, 1);
        s.restore(K, A, JUDGED);
        hit(s, K, A);
    };
    judge_two("a second row unit", doubtful, &[], &[(J, C)]);
    // A load's reads end ahead of its activation. So the restore of another entry that is recorded behind a later fault
    // read the unit ahead of it, and shows nothing of it to the next load.
    let late = |s: &mut Script| {
        on_one_row_unit(s);
        load(s, 1);
        s.restore(K, A, JUDGED);
        s.damaged(attached(7), Some(10));
        s.restore(J, C, JUDGED);
        hit(s, K, A);
        hit(s, J, C);
        s.evict(J, C);
        load(s, 2);
    };
    judge_two(
        "another entry's restore recorded late",
        late,
        &[],
        &[(K, A)],
    );
    // One unit can hold an entry's row and its payload. A read of the row unit reads it whole for both.
    let one_number = |s: &mut Script| {
        s.captured(attached(7), (K, A), JUDGED, (10, 10));
        s.captured(attached(7), (J, C), JUDGED, (10, 41));
        s.damaged(attached(7), Some(10));
        load(s, 1);
        s.restore(J, C, JUDGED);
        hit(s, J, C);
    };
    judge_two("a row and a payload on one unit", one_number, &[K], &[]);
}

/// A hit or a complete delivery the client rejected serves no member, though
/// its bytes are whole: a rejected lookup, a rejected delivery and both fail
/// the unserved rule, and the same answer accepted serves the member.
#[test]
fn a_rejected_delivery_serves_no_retained_entry() {
    use super::preservation::preserved;
    let unserved = "a retained entry outside every damage set was never served after host loss";
    let (cut, t1) = (CutId(1), Tenure { g: 1, a: 0 });
    for (lookup, delivery) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), cut, (0, 1));
        s.activate(RECOVERED, Some(t1), Some(cut));
        s.in_tenure(Some(t1));
        s.restore(K, A, cut);
        s.by_client(Some(ClientId(1)));
        if lookup {
            s.reject_next();
        }
        let op = s.lookup(K, HIT, Some(A));
        if delivery {
            s.reject_next();
        }
        s.deliver(op, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
        let history = s.finish();
        let arm = (lookup, delivery);
        assert!(check(&history).satisfies(&[Obligation::Restart]), "{arm:?}");
        match preserved(&history) {
            Ok(accounts) => assert!(arm == (false, false) && accounts[0].served == 1),
            Err(verdict) => {
                assert_ne!(arm, (false, false), "{verdict:?}");
                assert_eq!(verdict.violated(), Some((Obligation::Restart, unserved)));
            }
        }
    }
}

/// A captured entry that leaves the retained set only through a timed-out
/// invalidation or a timed-out replacement, either of which may or may not
/// have landed, makes the preservation judgment inconclusive, though `check`
/// passes the miss; acknowledged, either removes the entry and the account
/// holds no member.
#[test]
fn an_exclusion_by_an_unknown_outcome_is_inconclusive() {
    use super::preservation::preserved;
    let (cut, t1) = (CutId(1), Tenure { g: 1, a: 0 });
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    for invalidation in [true, false] {
        for known in [false, true] {
            let mut s = Script::new();
            s.publish(K, A, BODY);
            s.captured(RECOVERED, (K, A), cut, (0, 1));
            let outcome = if known { ACK } else { timed_out };
            if invalidation {
                let open = s.begin_invalidate(K);
                s.close(open, Some(outcome));
            } else {
                let open = s.begin_publish(K, B, BODY, None);
                s.close(open, Some(outcome));
            }
            s.activate(RECOVERED, Some(t1), Some(cut));
            s.in_tenure(Some(t1));
            s.lookup(K, MISSING, None);
            let history = s.finish();
            let name = format!("invalidation {invalidation}, acknowledged {known}");
            let verdict = check(&history);
            assert!(matches!(verdict, Verdict::Pass(_)), "{name}: {verdict:?}");
            let captured = (history.rows().iter())
                .find(|row| row.kind == ActionKind::Captured)
                .map(|row| row.op);
            match preserved(&history) {
                Ok(accounts) => {
                    assert!(known, "{name}: {accounts:?}");
                    assert_eq!(accounts[0].members, 0, "{name}");
                }
                Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { op })) => {
                    assert!(!known, "{name}");
                    assert_eq!(Some(op), captured, "{name}");
                }
                Err(verdict) => panic!("{name}: {verdict:?}"),
            }
        }
    }

    for known in [true, false] {
        let mut s = Script::new();
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(7);
        s.close(publication, Some(timed_out));
        s.captured(RECOVERED, (K, A), cut, (0, 1));
        let mut invalidation = s.begin_invalidate(K);
        invalidation.set_covers(Cover::Range { lo: 7, hi: 7 });
        s.close(invalidation, Some(if known { ACK } else { timed_out }));
        s.activate(RECOVERED, Some(t1), Some(cut));
        s.in_tenure(Some(t1));
        s.lookup(K, MISSING, None);
        let history = s.finish();
        let verdict = check(&history);
        assert!(matches!(verdict, Verdict::Pass(_)), "{known}: {verdict:?}");
        match preserved(&history) {
            Ok(accounts) => assert!(known && accounts[0].members == 0, "{accounts:?}"),
            Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { .. })) => assert!(!known),
            Err(verdict) => panic!("{known}: {verdict:?}"),
        }
    }

    // A restored and never served member is the verdict before an unknown
    // exclusion of another entry.
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.publish(J, C, BODY);
    s.captured(RECOVERED, (K, A), cut, (0, 1));
    s.captured(RECOVERED, (J, C), cut, (0, 2));
    let open = s.begin_invalidate(K);
    s.close(open, Some(timed_out));
    s.activate(RECOVERED, Some(t1), Some(cut));
    s.in_tenure(Some(t1));
    s.restore(J, C, cut);
    s.lookup(K, MISSING, None);
    s.lookup(J, MISSING, None);
    let unserved = "a retained entry outside every damage set was never served after host loss";
    let verdict = preserved(&s.finish()).unwrap_err();
    assert_eq!(verdict.violated(), Some((Obligation::Restart, unserved)));
}

/// One row of a history of
/// [`an_unanswered_invalidation_is_decided_by_the_stores_record_of_its_page`],
/// on the judged entry unless it says otherwise.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// The entry captured ahead is bound in place of excluded.
    OtherBound,
    /// A timed-out invalidation of every version of the key.
    Invalidated,
    /// The same, of one version alone.
    InvalidatedAt(u64),
    /// The same, sent by a client, with its tenure unrecorded.
    InvalidatedByClient,
    /// The same, as recovery evidence and no live request.
    InvalidatedInEvidence,
    /// An acknowledged invalidation of every version of the key.
    InvalidatedKnown,
    /// The invocation of an invalidation, the lost owner's or a client's, and
    /// its timeout, which ends its custody.
    Invoked,
    InvokedByClient,
    TimedOut,
    /// A timed-out publication of a label of the key, and an acknowledged one.
    Published(Label),
    PublishedKnown(Label),
    /// The same, with a deadline that had passed ahead of it.
    PublishedLapsed(Label),
    /// A timed-out publication of a label of the key, as recovery evidence
    /// and no live request.
    PublishedInEvidence(Label),
    Excluded(Label),
    ExcludedFrozen,
    /// The same, read under another hypothesis than the capture and the activation.
    ExcludedElsewhere,
    Bound,
    Damaged,
    VolumeLost,
    /// The judged activation, one of a later tenure from the same cut, and
    /// one of the judged tenure from another cut, which captured no entry.
    Activated,
    ActivatedAbove,
    /// The later tenure's activation from the same cut, whose load a read of the entry's payload unit lied to.
    ActivatedLied,
    ActivatedElsewhere,
    Restored,
    Hit,
    /// A lookup that finds the entry past its deadline.
    Expired,
    /// An end of the entry: by its expiry, by an eviction, and as a visibility end.
    Ended,
    Evicted,
    Faded,
    Missed,
    /// A miss that names the entry's label all the same.
    MissedNamed,
}

/// A fact row of a captured entry decides it under an unanswered invalidation
/// of its key, where the row and the invalidation's invocation stand ahead of
/// the activation. An exclusion on
/// either side of the invalidation takes the entry out of the members, and a
/// restore of it fails, as does a lookup that finds it, a hit or an expired one,
/// unless that very tenure acknowledged
/// a live publication or replacement of its key and label that was invoked ahead
/// of the lookup's answer. With no exclusion, a binding behind the
/// invalidation makes it a member where retention holds it once the
/// invalidations that the binding settles are left out. The judgment of an
/// entry that some legal orders alone take out stays inconclusive with the fact
/// behind the activation or on another label, with both facts and neither
/// that restore nor that hit, and with a binding beside another unanswered
/// effect that may have removed the entry or may still remove it. A further
/// invalidation that cannot cover the entry, a replacement whose deadline had
/// passed and one that stands as recovery evidence with no live request leave
/// the binding to decide.
///
/// An entry whose version is nonzero and outside the interval of an invalidation leaves
/// under it only where an exclusion of the judged recovery records the removal, and
/// `check` then asks a tenure that left the entry out for no restore of it, with or
/// without damage. No
/// miss shows that the tenure held it, also where the miss names the entry's label.
/// `check` itself fails an owed entry that is neither restored nor excused, at its
/// capture: with no fact, with a binding, with an exclusion of another hypothesis, and
/// with the exclusion where a lookup finds the entry, a hit or an expired one, or where
/// the entry ends in the tenure. Each is a loss but an eviction, which is a stale
/// refusal. Beside a binding that was read behind the invalidation the
/// exclusion is in dispute, so `check` passes and the entry is unknown. A binding that was
/// read ahead of the invalidation disputes nothing.
///
/// Another entry is captured ahead in every case, under a cancelled
/// invalidation. An exclusion takes it out beside a timed-out publication of
/// another label, so a judgment of the first such entry alone fails the bound
/// case. In the revived case it is bound and unserved, so the restore fails
/// ahead of it. The bound case less its fact row and the rows of its other
/// entry is the timed-out arm of
/// [`an_exclusion_by_an_unknown_outcome_is_inconclusive`].
///
/// Where a later tenure activates the cut again, each activation reads the facts
/// ahead of it alone, and of the exclusions with a frozen identity those behind the earlier
/// activation alone. Two rows hold the first by what each activation can observe.
/// Damage that the later tenure records excuses nothing of the earlier one, so a
/// binding of the later fence read for the earlier activation leaves a member with
/// no service and no excuse. A label that the earlier tenure published takes the
/// entry out for the later one alone, so the earlier activation, which named a cut
/// with no entry, would be in doubt where it was judged on the later one's cut.
#[test]
fn an_unanswered_invalidation_is_decided_by_the_stores_record_of_its_page() {
    use super::preservation::preserved;
    use super::recovery_tests::Step::*;
    const T1: Tenure = Tenure { g: 1, a: 0 };
    const T2: Tenure = Tenure { g: 1, a: 1 };
    let revived = "a recovery-safe exclusion was revived after restart";
    let unserved = "a retained entry outside every damage set was never served after host loss";
    let lost = "a retained entry outside every damage set was lost on host loss";
    let stale = "a recovery-time stale refusal stood in for a recorded eviction";
    let (cut, t1, t2) = (CutId(1), T1, T2);
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let cancelled = Outcome::NoInformation(NoInformation::Cancelled);
    let (excluded, bound) = (DurableFact::RecoveryExclusion, DurableFact::Binding);
    // The tenure of each account with its members, its served and its excused, or the violated rule, or `None` for an
    // unknown exclusion.
    type Expected = Result<&'static [(Tenure, u32, u32, usize)], Option<&'static str>>;
    let cases: [(&[Step], Expected); 63] = [
        (
            &[Invalidated, Excluded(A), Activated, Missed],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        (
            &[Invalidated, ExcludedFrozen, Activated, Missed],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        (
            &[Excluded(A), Invalidated, Activated, Missed],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        (
            &[
                OtherBound,
                Invalidated,
                Excluded(A),
                Activated,
                Restored,
                Missed,
            ],
            Err(Some(revived)),
        ),
        (
            &[Excluded(A), Invalidated, Activated, Restored, Hit],
            Err(Some(revived)),
        ),
        (
            &[Invoked, Excluded(A), Activated, TimedOut, Restored, Hit],
            Err(Some(revived)),
        ),
        (
            &[Invalidated, Excluded(A), Damaged, Activated, Hit],
            Err(Some(revived)),
        ),
        (
            &[
                Invalidated,
                Excluded(A),
                Damaged,
                Activated,
                Hit,
                Published(A),
            ],
            Err(Some(revived)),
        ),
        (
            &[
                Invalidated,
                Excluded(A),
                Damaged,
                Activated,
                ActivatedAbove,
                Published(A),
                Hit,
            ],
            Err(Some(revived)),
        ),
        (
            &[
                Invalidated,
                Excluded(A),
                Damaged,
                Activated,
                Published(A),
                Hit,
            ],
            Err(Some(revived)),
        ),
        (
            &[InvalidatedInEvidence, Excluded(A), Activated, Restored, Hit],
            Ok(&[(T1, 1, 1, 0)]),
        ),
        (
            &[Invalidated, Excluded(A), Damaged, Activated, Expired],
            Err(Some(revived)),
        ),
        (
            &[Invalidated, Excluded(A), Damaged, Activated, Missed],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        (
            &[Invalidated, Bound, Activated, Restored, Expired],
            Err(Some(unserved)),
        ),
        (
            &[Invalidated, Bound, Activated, Missed],
            Err(Some(unserved)),
        ),
        (
            &[Invalidated, Bound, Activated, Restored, Hit],
            Ok(&[(T1, 1, 1, 0)]),
        ),
        (
            &[Invalidated, Bound, Damaged, Activated, Missed],
            Ok(&[(T1, 1, 0, 1)]),
        ),
        (&[InvalidatedByClient, Bound, Activated, Missed], Err(None)),
        (&[Invalidated, Activated, Excluded(A), Missed], Err(None)),
        (&[Invalidated, Excluded(B), Activated, Missed], Err(None)),
        (
            &[Invalidated, Excluded(A), Bound, Activated, Missed],
            Err(None),
        ),
        (
            &[Invalidated, Excluded(A), Bound, Activated, Restored, Hit],
            Err(Some(revived)),
        ),
        (
            &[Invalidated, Published(B), Bound, Activated, Missed],
            Err(None),
        ),
        (
            &[Invalidated, Bound, InvalidatedAt(3), Activated, Missed],
            Err(None),
        ),
        (
            &[Invalidated, Bound, InvalidatedAt(7), Activated, Missed],
            Err(Some(unserved)),
        ),
        (
            &[InvalidatedAt(7), Excluded(A), VolumeLost, Activated, Missed],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        (
            &[InvalidatedKnown, Invalidated, Bound, Activated, Missed],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        // The binding rules out the one removal that could account for the omission, and the
        // one that the tenure acknowledged was sent behind its activation.
        (
            &[Invalidated, Bound, Activated, Missed, InvalidatedKnown],
            Err(Some(unserved)),
        ),
        (
            &[Invalidated, Bound, Activated, InvalidatedKnown, Missed],
            Err(Some(unserved)),
        ),
        // The attempt from below took no hold: the tenure restored the entry, served it
        // whole and then acknowledged the attempt that came again.
        (
            &[
                Invalidated,
                Activated,
                Restored,
                Hit,
                InvalidatedKnown,
                Missed,
            ],
            Ok(&[(T1, 1, 1, 0)]),
        ),
        (
            &[Invalidated, PublishedLapsed(B), Bound, Activated, Missed],
            Err(Some(unserved)),
        ),
        (
            &[
                Invalidated,
                PublishedInEvidence(B),
                Bound,
                Activated,
                Missed,
            ],
            Err(Some(unserved)),
        ),
        (
            &[
                InvokedByClient,
                Bound,
                Activated,
                TimedOut,
                ActivatedAbove,
                Missed,
            ],
            Err(None),
        ),
        (
            &[
                InvokedByClient,
                Bound,
                Activated,
                TimedOut,
                Bound,
                ActivatedAbove,
                Missed,
            ],
            Err(Some(unserved)),
        ),
        (
            &[
                Invalidated,
                Bound,
                ActivatedElsewhere,
                ActivatedAbove,
                Missed,
            ],
            Err(Some(unserved)),
        ),
        (
            &[
                InvokedByClient,
                Bound,
                ActivatedElsewhere,
                TimedOut,
                ActivatedAbove,
                Missed,
            ],
            Err(None),
        ),
        (
            &[
                InvokedByClient,
                Bound,
                Activated,
                Missed,
                TimedOut,
                Bound,
                ActivatedLied,
                Missed,
            ],
            Err(None),
        ),
        (
            &[
                InvokedByClient,
                Bound,
                ActivatedElsewhere,
                TimedOut,
                PublishedKnown(B),
                ActivatedAbove,
                Missed,
            ],
            Ok(&[(T1, 0, 0, 0), (T2, 0, 0, 0)]),
        ),
        (
            &[InvalidatedAt(7), Bound, Activated, Restored, Hit],
            Ok(&[(T1, 1, 1, 0)]),
        ),
        (
            &[InvalidatedAt(7), Bound, Activated, Missed],
            Err(Some(lost)),
        ),
        (&[InvalidatedAt(1), Activated, Missed], Err(Some(lost))),
        (&[InvalidatedAt(7), Activated, Missed], Err(Some(lost))),
        (
            &[InvalidatedAt(7), ExcludedElsewhere, Activated, Missed],
            Err(Some(lost)),
        ),
        (
            &[InvalidatedAt(7), ExcludedFrozen, Activated, Expired],
            Err(Some(lost)),
        ),
        (
            &[InvalidatedAt(7), ExcludedFrozen, Activated, Ended],
            Err(Some(lost)),
        ),
        (
            &[InvalidatedAt(7), ExcludedFrozen, Activated, Faded],
            Err(Some(lost)),
        ),
        (
            &[InvalidatedAt(7), ExcludedFrozen, Activated, Evicted],
            Err(Some(stale)),
        ),
        (
            &[InvalidatedAt(7), ExcludedFrozen, Bound, Activated, Missed],
            Err(None),
        ),
        (
            &[
                InvalidatedAt(7),
                Excluded(A),
                Bound,
                VolumeLost,
                Activated,
                Missed,
            ],
            Err(None),
        ),
        // The binding disputes each exclusion of the entry, the latest one too, which was read
        // behind a later fence. The first load is from another cut, so it owes nothing.
        (
            &[
                InvalidatedAt(7),
                Excluded(A),
                Bound,
                ActivatedElsewhere,
                Excluded(A),
                ActivatedAbove,
                Missed,
            ],
            Err(None),
        ),
        (
            &[
                InvalidatedAt(7),
                Excluded(A),
                Bound,
                ActivatedElsewhere,
                ActivatedAbove,
                Missed,
            ],
            Err(None),
        ),
        // A binding of the same fence that was read ahead of the invalidation.
        (
            &[Bound, InvalidatedAt(7), ExcludedFrozen, Activated, Missed],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        // The acknowledged one takes the entry out in every order, whatever the facts say.
        (
            &[
                InvalidatedKnown,
                Invalidated,
                Excluded(A),
                Bound,
                Activated,
                Missed,
            ],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        // A page with no room for the entry, or the applied record of its removal, took it
        // out. The later request that names it was sent behind the activation, and with no
        // row of the removal it leaves a loss.
        (
            &[
                InvalidatedAt(7),
                Excluded(A),
                Activated,
                InvalidatedKnown,
                Missed,
            ],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        (
            &[
                InvalidatedAt(7),
                ExcludedFrozen,
                Activated,
                InvalidatedKnown,
            ],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        (
            &[InvalidatedAt(7), Activated, InvalidatedKnown, Missed],
            Err(Some(lost)),
        ),
        (
            &[InvalidatedAt(7), ExcludedFrozen, Activated, MissedNamed],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        (
            &[InvalidatedAt(7), ExcludedFrozen, Activated, Hit],
            Err(Some(lost)),
        ),
        (
            &[InvalidatedAt(7), ExcludedFrozen, Activated, Missed],
            Ok(&[(T1, 0, 0, 0)]),
        ),
        // A removal that was read from the media speaks of the next load alone, so the second
        // load of the cut needs a reading of its own. The reading of a page speaks of both.
        (
            &[
                InvalidatedAt(7),
                ExcludedFrozen,
                Activated,
                Missed,
                ActivatedAbove,
                Missed,
            ],
            Err(Some(lost)),
        ),
        (
            &[
                InvalidatedAt(7),
                ExcludedFrozen,
                Activated,
                Missed,
                ExcludedFrozen,
                ActivatedAbove,
                Missed,
            ],
            Ok(&[(T1, 0, 0, 0), (T2, 0, 0, 0)]),
        ),
        (
            &[
                InvalidatedAt(7),
                Excluded(A),
                Activated,
                Missed,
                ActivatedAbove,
                Missed,
            ],
            Ok(&[(T1, 0, 0, 0), (T2, 0, 0, 0)]),
        ),
        // So it does where a removal was read behind it, which says nothing of the second load.
        (
            &[
                InvalidatedAt(7),
                Excluded(A),
                ExcludedFrozen,
                Activated,
                Missed,
                ActivatedAbove,
                Missed,
            ],
            Ok(&[(T1, 0, 0, 0), (T2, 0, 0, 0)]),
        ),
    ];
    for (steps, expected) in cases {
        // An interval invalidation needs the entry's version, and a later publication of the entry's label can
        // take hold only where the first one is unanswered.
        let versioned = steps.iter().any(|step| matches!(step, InvalidatedAt(_)));
        let retried = steps.contains(&Published(A));
        let mut s = Script::new();
        s.publish(J, C, BODY);
        let mut publication = s.begin_publish(K, A, BODY, None);
        if versioned {
            publication.set_version(3);
        }
        s.close(publication, Some(if retried { timed_out } else { ACK }));
        s.captured(RECOVERED, (J, C), cut, (0, 2));
        let captured = s.captured(RECOVERED, (K, A), cut, (0, 1));
        s.invalidate(J, cancelled);
        if steps.contains(&OtherBound) {
            s.fact(RECOVERED, J, C, bound);
        } else {
            let open = s.begin_publish(J, Label(21), BODY, None);
            s.close(open, Some(timed_out));
            s.fact(RECOVERED, J, C, excluded);
        }
        let (mut invoked, mut shown, mut evidence) = (None, None, None);
        for &step in steps {
            match step {
                OtherBound => {}
                Invoked => {
                    s.in_tenure(Some(Tenure::INITIAL));
                    invoked = Some(s.begin_invalidate(K));
                    s.in_tenure(None);
                }
                InvokedByClient => {
                    s.by_client(Some(ClientId(1)));
                    invoked = Some(s.begin_invalidate(K));
                    s.by_client(None);
                }
                TimedOut => {
                    s.close_custody(invoked.take().expect("an invoked one"), timed_out);
                }
                InvalidatedKnown => {
                    s.invalidate(K, ACK);
                }
                Invalidated | InvalidatedAt(_) | InvalidatedByClient | InvalidatedInEvidence => {
                    s.by_client((step == InvalidatedByClient).then_some(ClientId(1)));
                    let mut open = s.begin_invalidate(K);
                    match step {
                        InvalidatedAt(at) => open.set_covers(Cover::Range { lo: at, hi: at }),
                        InvalidatedInEvidence => open.set_evidence(RECOVERED),
                        _ => {}
                    }
                    s.close(open, Some(timed_out));
                    s.by_client(None);
                }
                Published(label) | PublishedLapsed(label) => {
                    let lapsed = (step == PublishedLapsed(label)).then_some(0);
                    let open = s.begin_publish(K, label, BODY, lapsed);
                    s.close(open, Some(timed_out));
                }
                PublishedKnown(label) => {
                    s.publish(K, label, BODY);
                }
                PublishedInEvidence(label) => {
                    let open = s.begin_publish(K, label, BODY, None);
                    evidence = Some(s.close(open, Some(timed_out)));
                }
                Excluded(label) => s.fact(RECOVERED, K, label, excluded),
                ExcludedFrozen => s.exclusion(RECOVERED, K, A, 1),
                ExcludedElsewhere => s.exclusion(Hypothesis("another-recovery"), K, A, 1),
                Bound => s.fact(RECOVERED, K, A, bound),
                Damaged => s.damaged(RECOVERED, Some(1)),
                VolumeLost => s.damaged(RECOVERED, None),
                Activated | ActivatedAbove | ActivatedElsewhere => {
                    let tenure = if step == ActivatedAbove { t2 } else { t1 };
                    let mut from = cut;
                    s.in_tenure(None);
                    if step == ActivatedElsewhere {
                        from = CutId(2);
                        s.cut_recorded(RECOVERED, from);
                    }
                    s.activate(RECOVERED, Some(tenure), Some(from));
                    s.in_tenure(Some(tenure));
                }
                ActivatedLied => lied_to(&mut s, &[Some(1)], t2, cut),
                Restored => shown = Some(s.restore(K, A, cut)),
                Hit => {
                    s.in_tenure(Some(t1));
                    let op = hit(&mut s, K, A);
                    shown.get_or_insert(op);
                }
                Expired => {
                    let open = s.begin_lookup(K, ClockSample::Seconds(5));
                    let op = s.end_lookup(open, Outcome::Expired, Some(A));
                    shown.get_or_insert(op);
                }
                Ended => s.expire(K, A, 5),
                Evicted => s.evict(K, A),
                Faded => s.ended(K, A, VisibilityCause::Expiry),
                Missed => {
                    s.lookup(K, MISSING, None);
                }
                MissedNamed => {
                    s.lookup(K, MISSING, Some(A));
                }
            }
        }
        // Every row of a publication in evidence, its fill among them, stands under the recovery hypothesis.
        let history = edited(&s.finish(), |rows| {
            for row in rows.iter_mut().filter(|row| Some(row.op) == evidence) {
                row.evidence = Evidence::Abstract(RECOVERED);
            }
        });
        let verdict = match check(&history) {
            Verdict::Pass(_) => None,
            Verdict::Violation(of) => Some((of.obligation, of.op, of.rule.text())),
            verdict => panic!("{steps:?}: {verdict:?}"),
        };
        let unkept = [lost, stale]
            .into_iter()
            .find(|&rule| expected == Err(Some(rule)));
        let due = unkept.map(|rule| (Obligation::Restart, captured, rule));
        assert_eq!(verdict, due, "{steps:?}");
        let judged = preserved(&history)
            .map(|accounts| {
                let excused = accounts.iter().flat_map(|account| &account.excused);
                assert!(excused.into_iter().all(|of| *of == (K, A)), "{steps:?}");
                let accounts = accounts.iter();
                accounts
                    .map(|of| (of.tenure, of.members, of.served, of.excused.len()))
                    .collect::<Vec<_>>()
            })
            .map_err(|verdict| match verdict {
                Verdict::Violation(violation) => {
                    assert_eq!(violation.obligation, Obligation::Restart, "{steps:?}");
                    (violation.op, Some(violation.rule.text()))
                }
                Verdict::Inconclusive(Inconclusive::UnknownExclusion { op }) => (op, None),
                verdict => panic!("{steps:?}: {verdict:?}"),
            });
        // A revived exclusion names the first row that shows the entry, and every other verdict its capture.
        let named = |rule| shown.filter(|_| rule == Some(revived)).unwrap_or(captured);
        let due = expected.map(<[_]>::to_vec);
        assert_eq!(judged, due.map_err(|rule| (named(rule), rule)), "{steps:?}");
    }
}

/// An omission passes by the recorded removal or by a cover, and one of the two has to
/// account for it alone. The removal takes an exclusion ahead of the activation and a
/// request that nobody answered, whatever version it names. The cover takes an
/// acknowledged request for the entry's version that was sent ahead of the activation,
/// wherever it was answered. In each combination of their parts no part of one stands in
/// for a part of the other: `check` names the loss at the capture where neither is whole,
/// and the account holds no member where one is.
#[test]
fn an_omission_passes_only_where_one_of_its_two_excuses_is_whole() {
    let (cut, t1) = (CutId(1), Tenure { g: 1, a: 0 });
    let lost = "a retained entry outside every damage set was lost on host loss";
    // Whether the acknowledged request was sent ahead of the activation, and whether it was
    // answered there.
    let places = [
        None,
        Some((true, true)),
        Some((true, false)),
        Some((false, false)),
    ];
    let mut judged = [0, 0];
    for unanswered in [false, true] {
        for excluded in [None, Some(true), Some(false)] {
            for version in [3, 7] {
                for cover in places {
                    // With no acknowledged request the version stands in no row.
                    if cover.is_none() && version == 7 {
                        continue;
                    }
                    let mut s = Script::new();
                    let mut publication = s.begin_publish(K, A, BODY, None);
                    publication.set_version(3);
                    s.close(publication, Some(ACK));
                    let op = s.captured(RECOVERED, (K, A), cut, (0, 1));
                    if unanswered {
                        let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
                        invalidate_version(&mut s, 7, timed_out);
                    }
                    let send = |s: &mut Script| {
                        let mut open = s.begin_invalidate(K);
                        open.set_covers(Cover::Range {
                            lo: version,
                            hi: version,
                        });
                        open
                    };
                    let mut open = cover.is_some_and(|of| of.0).then(|| send(&mut s));
                    if cover == Some((true, true)) {
                        s.close(open.take().expect("a sent one"), Some(ACK));
                    }
                    if excluded == Some(true) {
                        s.exclusion(RECOVERED, K, A, 1);
                    }
                    s.activate(RECOVERED, Some(t1), Some(cut));
                    if excluded == Some(false) {
                        s.exclusion(RECOVERED, K, A, 1);
                    }
                    s.in_tenure(Some(t1));
                    if cover == Some((false, false)) {
                        open = Some(send(&mut s));
                    }
                    if let Some(open) = open {
                        s.close(open, Some(ACK));
                    }
                    s.lookup(K, MISSING, None);
                    let history = s.finish();
                    let removal = unanswered && excluded == Some(true);
                    let covered = version == 3 && cover.is_some_and(|of| of.0);
                    let of = (unanswered, excluded, version, cover);
                    judged[usize::from(removal || covered)] += 1;
                    if removal || covered {
                        assert_eq!(accounts(&history, op), Ok(vec![(0, 0)]), "{of:?}");
                        continue;
                    }
                    let Verdict::Violation(violation) = check(&history) else {
                        panic!("{of:?} passes");
                    };
                    assert_eq!((violation.op, violation.rule.text()), (op, lost), "{of:?}");
                }
            }
        }
    }
    // The removal is whole in 7 of the 42, and a cover in 12, of which 2 hold both.
    assert_eq!(judged, [25, 17]);
}

/// The members and the served of each account, or the violated rule, or `None` where
/// the entry captured by `op` is an unknown exclusion. `check` passes the history.
fn accounts(history: &History, op: OpId) -> Result<Vec<(u32, u32)>, Option<&'static str>> {
    let verdict = check(history);
    assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
    let judged = super::preservation::preserved(history);
    let judged = judged.map_err(|verdict| match verdict {
        Verdict::Violation(violation) => Some(violation.rule.text()),
        Verdict::Inconclusive(Inconclusive::UnknownExclusion { op: of }) if of == op => None,
        verdict => panic!("{verdict:?}"),
    })?;
    Ok(judged.iter().map(|of| (of.members, of.served)).collect())
}

/// A fact row decides an entry as evidence of the recovery that is judged, whose
/// scope the entry's capture and the activation share: one hypothesis, or one
/// qualified profile under one attached identity. Evidence of another recovery leaves
/// the entry as no row at all does: an exclusion certifies no omission, and a binding
/// owes no service. An exclusion of any scope forbids the restore all the same.
#[test]
fn a_fact_decides_an_entry_only_under_the_hypothesis_of_its_capture_and_its_activation() {
    use super::preservation::NEVER_SERVED;
    let revived = "a recovery-safe exclusion was revived after restart";
    let (cut, t1) = (CutId(1), Tenure { g: 1, a: 0 });
    let under = |hypothesis| [Evidence::Abstract(hypothesis); 3];
    let attached = |profile, identity| {
        [1, 2, 3].map(|command| {
            Evidence::Qualified(Qualified {
                profile,
                identity,
                ..qualified(command, None, 0)
            })
        })
    };
    let pairs = [
        [under(RECOVERED), under(Hypothesis("another-recovery"))],
        [attached(PROFILE, IDENTITY), attached(PROFILE, IDENTITY + 1)],
        [
            attached(PROFILE, IDENTITY),
            attached("declared-512", IDENTITY),
        ],
    ];
    // Which scope of the pair the capture, the fact and the activation stand under. The fact
    // is evidence of the load where the three are one, by these numbers and not by the
    // scope that the judgment reads from a row.
    let scopes = (0..8).map(|of| [of & 1, of >> 1 & 1, of >> 2]);
    let orders = pairs
        .iter()
        .flat_map(|pair| scopes.clone().map(move |of| (pair, of)));
    for (pair, of) in orders {
        let [captured, read, activated] = [0, 1, 2].map(|row| pair[of[row]][row]);
        for (fact, restored, due) in [
            (DurableFact::RecoveryExclusion, false, Ok(vec![(0, 0)])),
            (DurableFact::Binding, false, Err(Some(NEVER_SERVED))),
            (DurableFact::RecoveryExclusion, true, Err(Some(revived))),
        ] {
            let mut s = Script::new();
            s.publish(K, A, BODY);
            let op = s.captured(captured, (K, A), cut, (0, 1));
            s.invalidate(K, Outcome::NoInformation(NoInformation::TimedOut));
            if fact == DurableFact::RecoveryExclusion {
                s.exclusion(read, K, A, 1);
            } else {
                s.fact(read, K, A, fact);
            }
            s.activate(activated, Some(t1), Some(cut));
            s.in_tenure(Some(t1));
            if restored {
                s.restore(K, A, cut);
                hit(&mut s, K, A);
            } else {
                s.lookup(K, MISSING, None);
            }
            let of_this = of == [of[1]; 3];
            let due = if of_this || restored { due } else { Err(None) };
            let under = (captured, read, activated, fact, restored);
            assert_eq!(accounts(&s.finish(), op), due, "{under:?}");
        }
    }
}

/// A binding that the recovery ledger refuses to count is no observation. The writer
/// of the second one is the incarnation that the first restart ended, so the first one
/// stays the latest, and it says nothing of a request that could take hold in the
/// tenure whose fence it was read behind. Counted, the second one settles that
/// request, and the entry has to be served.
#[test]
fn a_binding_that_the_ledger_refuses_to_count_settles_nothing() {
    use super::preservation::NEVER_SERVED;
    let (cut, t1, t2) = (CutId(1), Tenure { g: 1, a: 0 }, Tenure { g: 2, a: 0 });
    for (writer, restored, due) in [
        (0, false, Err(None)),
        (1, false, Err(Some(NEVER_SERVED))),
        (1, true, Ok(vec![(1, 1), (1, 1)])),
    ] {
        let mut s = Script::new();
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(3);
        s.close(publication, Some(ACK));
        let op = s.captured(qualified(1, None, 0), (K, A), cut, (0, 1));
        s.by_client(Some(ClientId(1)));
        let mut removal = s.begin_invalidate(K);
        removal.set_covers(Cover::Range { lo: 3, hi: 3 });
        s.by_client(None);
        s.fact(qualified(2, None, 0), K, A, DurableFact::Binding);
        s.activate(qualified(3, None, 0), Some(t1), Some(cut));
        s.in_tenure(Some(t1));
        s.restore(K, A, cut);
        hit(&mut s, K, A);
        s.close_custody(removal, Outcome::NoInformation(NoInformation::TimedOut));
        s.in_tenure(None);
        s.fact(qualified(4, None, writer), K, A, DurableFact::Binding);
        s.activate(qualified(5, None, 1), Some(t2), Some(cut));
        s.in_tenure(Some(t2));
        if restored {
            s.restore(K, A, cut);
            hit(&mut s, K, A);
        } else {
            s.lookup(K, MISSING, None);
        }
        assert_eq!(accounts(&s.finish(), op), due, "writer {writer}");
    }
}

/// An exclusion that the recovery ledger refuses to count certifies no omission, and it
/// still forbids the entry, as the ledger has it forbid a readmission. Where the interval of
/// the unanswered invalidation spares the entry's version, no order takes the entry out: it
/// is lost at its capture under the refused exclusion, and under a counted one the account
/// holds no member.
#[test]
fn an_exclusion_that_the_ledger_refuses_to_count_forbids_the_entry_and_certifies_no_omission() {
    let revived = "a recovery-safe exclusion was revived after restart";
    let lost = "a retained entry outside every damage set was lost on host loss";
    let (cut, t1) = (CutId(1), Tenure { g: 1, a: 0 });
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let recorded = |boundary, spared, restored| {
        let mut s = Script::new();
        let mut publication = s.begin_publish(K, A, BODY, None);
        if spared {
            publication.set_version(3);
        }
        s.close(publication, Some(ACK));
        let op = s.captured(qualified(1, None, 0), (K, A), cut, (0, 1));
        if spared {
            invalidate_version(&mut s, 7, timed_out);
        } else {
            s.invalidate(K, timed_out);
        }
        let evidence = Qualified {
            boundary,
            ..qualified(2, None, 0)
        };
        s.exclusion(evidence, K, A, 17);
        s.activate(qualified(3, None, 0), Some(t1), Some(cut));
        s.in_tenure(Some(t1));
        if restored {
            s.restore(K, A, cut);
            hit(&mut s, K, A);
        } else {
            s.lookup(K, MISSING, None);
        }
        (s.finish(), op)
    };
    for (boundary, spared, restored, due) in [
        (BOUNDARY, false, false, Ok(vec![(0, 0)])),
        ("submission", false, false, Err(None)),
        (BOUNDARY, false, true, Err(Some(revived))),
        ("submission", false, true, Err(Some(revived))),
        (BOUNDARY, true, false, Ok(vec![(0, 0)])),
    ] {
        let (history, op) = recorded(boundary, spared, restored);
        let of = (boundary, spared, restored);
        assert_eq!(accounts(&history, op), due, "{of:?}");
    }
    let (history, op) = recorded("submission", true, false);
    let Verdict::Violation(violation) = check(&history) else {
        panic!("a refused exclusion accounts for an entry that no interval holds");
    };
    assert_eq!((violation.op, violation.rule.text()), (op, lost));
}

/// The tenure that a recorded removal had leave an entry out captures it again, and the next
/// tenure loads that capture and misses. An exclusion with a frozen identity speaks of the first
/// load alone, so the second one owes the entry, and it is lost at the second capture. One with
/// none is the reading of a page that covers the entry for good, and neither account has a
/// member. Nothing weighs the second capture against the first omission.
#[test]
fn a_capture_behind_a_removal_read_from_the_media_is_owed_to_the_load_of_it() {
    let lost = "a retained entry outside every damage set was lost on host loss";
    let (t1, t2) = (Tenure { g: 1, a: 0 }, Tenure { g: 2, a: 0 });
    for frozen in [true, false] {
        let mut s = Script::new();
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(3);
        s.close(publication, Some(ACK));
        s.captured(RECOVERED, (K, A), CutId(1), (0, 1));
        let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
        invalidate_version(&mut s, 7, timed_out);
        if frozen {
            s.exclusion(RECOVERED, K, A, 1);
        } else {
            s.fact(RECOVERED, K, A, DurableFact::RecoveryExclusion);
        }
        s.activate(RECOVERED, Some(t1), Some(CutId(1)));
        let op = s.captured(RECOVERED, (K, A), CutId(2), (0, 1));
        s.activate(RECOVERED, Some(t2), Some(CutId(2)));
        s.in_tenure(Some(t2));
        s.lookup(K, MISSING, None);
        let history = s.finish();
        if !frozen {
            assert_eq!(accounts(&history, op), Ok(vec![(0, 0), (0, 0)]));
            continue;
        }
        let Verdict::Violation(violation) = check(&history) else {
            panic!("the second load leaves out what its cut captured");
        };
        assert_eq!((violation.op, violation.rule.text()), (op, lost));
    }
}

/// A binding says that no cover and no removal of the entry stood when it was read, and an
/// exclusion says that one did. With both facts nobody knows which of them speaks of the
/// judged load, so the entry is unknown, in either order of their rows and of their fences.
/// That holds as well where the product did right: the first load serves the entry, the
/// INVALIDATE comes again with no answer and its page write commits, and the second load
/// leaves the entry out. No row shows that the exclusion is the later truth, and a load that
/// lost the entry by itself beside a false exclusion would give the same rows.
#[test]
fn a_binding_disputes_an_exclusion_whichever_of_the_two_was_read_first() {
    use super::evidence::DurableFact::{Binding, RecoveryExclusion};
    let (cut, t1, t2) = (CutId(1), Tenure { g: 1, a: 0 }, Tenure { g: 2, a: 0 });
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    type Loads<'a> = [(&'a [DurableFact], bool); 2];
    let cases: [(Loads<'_>, _); 5] = [
        (
            [(&[Binding], true), (&[RecoveryExclusion], false)],
            Err(None),
        ),
        (
            [(&[Binding], true), (&[Binding], true)],
            Ok(vec![(1, 1), (1, 1)]),
        ),
        (
            [(&[Binding], true), (&[RecoveryExclusion, Binding], false)],
            Err(None),
        ),
        (
            [(&[Binding], true), (&[Binding, RecoveryExclusion], false)],
            Err(None),
        ),
        (
            [(&[RecoveryExclusion], false), (&[Binding], false)],
            Err(None),
        ),
    ];
    for (loads, due) in cases {
        let mut s = Script::new();
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(3);
        s.close(publication, Some(ACK));
        let op = s.captured(RECOVERED, (K, A), cut, (0, 1));
        for (tenure, (facts, served)) in [t1, t2].into_iter().zip(loads) {
            invalidate_version(&mut s, 3, timed_out);
            s.in_tenure(None);
            for &fact in facts {
                s.fact(RECOVERED, K, A, fact);
            }
            s.activate(RECOVERED, Some(tenure), Some(cut));
            s.in_tenure(Some(tenure));
            if served {
                s.restore(K, A, cut);
                hit(&mut s, K, A);
            } else {
                s.lookup(K, MISSING, None);
            }
        }
        assert_eq!(accounts(&s.finish(), op), due, "{loads:?}");
    }
}

/// The activated tenure's effect on a member after the member's restore
/// removes nothing from the retained set. An acknowledged invalidation, a
/// recorded eviction or a publication of another label that ends the member
/// before a lookup of its key leaves it unserved, and the judgment fails it,
/// though `check` passes the miss and the hit of the new label. The same
/// invalidation after a hit of the member leaves it served, also where it overlaps
/// the next lookup. In a tenure that
/// never restores the entry, such an invalidation was sent behind the activation, and
/// so behind the end of the load that left the entry out. It accounts for nothing, and
/// the entry is lost, whichever of it and the first miss of the key came first.
#[test]
fn an_effect_after_the_restore_leaves_an_unserved_member_failing() {
    use super::preservation::preserved;
    let (cut, t1) = (CutId(1), Tenure { g: 1, a: 0 });
    let unserved = "a retained entry outside every damage set was never served after host loss";
    let recorded = |restored: bool, after: fn(&mut Script)| {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), cut, (0, 1));
        s.activate(RECOVERED, Some(t1), Some(cut));
        s.in_tenure(Some(t1));
        if restored {
            s.restore(K, A, cut);
        }
        after(&mut s);
        s.finish()
    };
    let judged = |restored: bool, after: fn(&mut Script)| {
        let history = recorded(restored, after);
        let verdict = check(&history);
        assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
        preserved(&history)
    };
    let ended: [fn(&mut Script); 3] = [
        |s| {
            s.invalidate(K, ACK);
            s.lookup(K, MISSING, None);
        },
        |s| {
            s.evict(K, A);
            s.lookup(K, MISSING, None);
        },
        |s| {
            s.publish_replacing(K, B, BODY);
            hit(s, K, B);
        },
    ];
    for (arm, after) in ended.into_iter().enumerate() {
        let verdict = judged(true, after).unwrap_err();
        assert_eq!(
            verdict.violated(),
            Some((Obligation::Restart, unserved)),
            "arm {arm}"
        );
    }

    for after in [
        |s: &mut Script| {
            hit(s, K, A);
            s.invalidate(K, ACK);
            s.lookup(K, MISSING, None);
        },
        |s: &mut Script| {
            hit(s, K, A);
            let open = s.begin_invalidate(K);
            s.lookup(K, MISSING, None);
            s.close(open, Some(ACK));
        },
    ] {
        let served = judged(true, after).unwrap();
        assert_eq!((served[0].members, served[0].served), (1, 1));
    }

    let unrestored: [fn(&mut Script); 3] = [
        |s| {
            s.lookup(K, MISSING, None);
            s.invalidate(K, ACK);
        },
        |s| {
            s.invalidate(K, ACK);
            s.lookup(K, MISSING, None);
        },
        |s| {
            let open = s.begin_invalidate(K);
            s.lookup(K, MISSING, None);
            s.close(open, Some(ACK));
        },
    ];
    let lost = "a retained entry outside every damage set was lost on host loss";
    for (arm, after) in unrestored.into_iter().enumerate() {
        let history = recorded(false, after);
        for verdict in [check(&history), preserved(&history).unwrap_err()] {
            assert_eq!(
                verdict.violated(),
                Some((Obligation::Restart, lost)),
                "arm {arm}"
            );
        }
    }
}

/// The client high-water rule spans every key of the shard. A client that
/// accepts T2's answer on one key and then T1's on another passes `check`
/// over each key alone, and `check_clients` over all keys fails it.
#[test]
fn client_acceptance_is_judged_across_every_key() {
    use super::checker::check_clients;
    let (t1, t2, l) = (Tenure { g: 1, a: 0 }, Tenure { g: 2, a: 0 }, KeyId(2));
    let history = |keys: &[KeyId]| {
        let mut s = Script::new();
        s.activate(RECOVERED, Some(t1), None);
        s.activate(RECOVERED, Some(t2), None);
        s.by_client(Some(ClientId(1)));
        for (key, tenure) in [(K, t2), (J, t1), (l, t1)] {
            if keys.contains(&key) {
                s.in_tenure(Some(tenure));
                s.lookup(key, MISSING, None);
            }
        }
        s.finish()
    };
    for keys in [&[K][..], &[J, l][..]] {
        assert!(matches!(check(&history(keys)), Verdict::Pass(_)));
        assert_eq!(check_clients(&history(keys)), Ok(()));
    }
    let rule = "a client accepted a response tagged below its high-water";
    let whole = check_clients(&history(&[K, J, l])).unwrap_err();
    assert_eq!(whole.violated(), Some((Obligation::History, rule)));
}

/// The client judgment admits a history under the domain rules of `check`
/// with the key bound alone lifted. One label under two keys is malformed in
/// `check` and in `check_clients`. Across three keys, where each group of
/// `MAX_KEYS` keys passes `check` because the label's two keys lie in
/// different groups, `check_clients` over the whole history refuses the
/// label, and the same keys under distinct labels pass it.
#[test]
fn the_client_judgment_refuses_a_label_under_keys_of_two_groups() {
    use super::checker::check_clients;
    use super::row::Field;
    let l = KeyId(2);
    let history = |labels: &[(KeyId, Label)]| {
        let mut s = Script::new();
        let ops: Vec<_> = (labels.iter())
            .map(|&(key, label)| s.publish(key, label, BODY))
            .collect();
        (s.finish(), *ops.last().unwrap())
    };
    let malformed = |op| {
        Verdict::Inconclusive(Inconclusive::Malformed {
            op,
            field: Field::Label,
        })
    };

    let (pair, second) = history(&[(K, A), (J, A)]);
    assert_eq!(check(&pair), malformed(second));
    assert_eq!(check_clients(&pair), Err(malformed(second)));

    for group in [&[(K, A), (J, C)][..], &[(l, A)][..]] {
        assert!(matches!(check(&history(group).0), Verdict::Pass(_)));
    }
    let (wide, third) = history(&[(K, A), (J, C), (l, A)]);
    assert_eq!(check_clients(&wide), Err(malformed(third)));
    let (distinct, _) = history(&[(K, A), (J, C), (l, B)]);
    assert_eq!(check_clients(&distinct), Ok(()));
}

/// A client's high-water keeps what a live client reported on a rejected
/// answer: an observed rejection recording high-water T2, then a scripted
/// answer of the same client, records T2 again and passes.
#[test]
fn an_observed_rejection_keeps_the_high_water_it_reported() {
    use super::clients::Acceptance;
    let (t1, t2) = (Tenure { g: 1, a: 0 }, Tenure { g: 2, a: 0 });
    let mut s = Script::new();
    s.activate(RECOVERED, Some(t1), None);
    s.activate(RECOVERED, Some(t2), None);
    s.by_client(Some(ClientId(1)));
    s.in_tenure(Some(t1));
    s.observe_next(Acceptance {
        high_water: Some(t2),
        accepted: false,
    });
    s.lookup(K, MISSING, None);
    s.in_tenure(Some(t2));
    s.lookup(K, MISSING, None);
    let history = s.finish();
    let recorded: Vec<_> = (history.rows().iter())
        .filter_map(|row| row.acceptance)
        .map(|acceptance| acceptance.high_water)
        .collect();
    assert_eq!(recorded, [Some(t2), Some(t2)]);
    assert!(
        matches!(check(&history), Verdict::Pass(_)),
        "{:?}",
        check(&history)
    );
}

/// A provider witness names its key: scripted for K, it waits across a
/// publication of J, which records none, and sits on K's next publication.
#[test]
fn a_provider_witness_attaches_to_a_publication_of_its_own_key_alone() {
    let mut s = Script::new();
    s.untrusted_next(K);
    s.publish(J, C, BODY);
    s.publish(K, A, BODY);
    let history = s.finish();
    let witnessed: Vec<_> = (history.rows().iter())
        .filter(|row| row.provider.is_some())
        .map(|row| (row.kind, row.key(), row.label))
        .collect();
    assert_eq!(witnessed, [(ActionKind::Publish, Some(K), Some(A))]);
}

/// A provider witness on a replacement names the label the replacement
/// publishes. The script hands a waiting witness to its key's next
/// replacement, the row is well formed, and the entry of the replacing
/// label is live-only: its omission passes and a restore of it fails. With
/// no witness the same omission fails as lost and the restore passes.
#[test]
fn a_provider_witness_on_a_replacement_makes_the_replacing_entry_live_only() {
    use super::tenure_golden::{CUT, T1};
    let replaced = |witness: bool, restore: bool| {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        if witness {
            s.untrusted_next(K);
        }
        s.publish_replacing(K, B, BODY);
        s.captured(RECOVERED, (K, B), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if restore {
            s.restore(K, B, CUT);
        }
        s.lookup(K, MISSING, None);
        s.finish()
    };
    let omitted = replaced(true, false);
    let witnessed: Vec<_> = (omitted.rows().iter())
        .filter(|row| row.provider.is_some())
        .map(|row| (row.kind, row.key(), row.label))
        .collect();
    assert_eq!(witnessed, [(ActionKind::Replace, Some(K), Some(B))]);
    let verdict = check(&omitted);
    assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
    assert_eq!(
        assert_violates(&replaced(true, true), Obligation::Restart),
        "a recovery restored a live-only entry"
    );
    assert_eq!(
        assert_violates(&replaced(false, false), Obligation::Restart),
        "a retained entry outside every damage set was lost on host loss"
    );
    let verdict = check(&replaced(false, true));
    assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
}

/// A provider witness that no publication of its key took fails the script
/// at its end: the history would hold no witness for it.
#[test]
#[should_panic(expected = "a provider witness waits for a publication")]
fn a_provider_witness_that_no_publication_took_fails_the_script_at_its_end() {
    let mut s = Script::new();
    s.untrusted_next(K);
    s.publish(J, C, BODY);
    s.finish();
}

/// The script holds one waiting witness: a second one ahead of the first
/// one's publication is refused.
#[test]
#[should_panic(expected = "still waits for its publication")]
fn a_second_provider_witness_ahead_of_the_first_ones_publication_is_refused() {
    let mut s = Script::new();
    s.untrusted_next(K);
    s.untrusted_next(J);
}

/// A binding that settles an unanswered invalidation makes no member of an entry
/// that an acknowledged one takes out in only some legal orders of its key: the two
/// overlap, so either may have taken effect first. Where the acknowledged one ended
/// ahead of the publication, the binding decides.
#[test]
fn a_binding_settles_no_acknowledged_cover_that_only_some_orders_place_behind_the_landing() {
    use super::preservation::{NEVER_SERVED, preserved};
    for (overlaps, bound) in [(true, true), (true, false), (false, true)] {
        let mut s = Script::new();
        let cover = s.begin_invalidate(K);
        if overlaps {
            s.publish(K, A, BODY);
            s.close(cover, Some(ACK));
        } else {
            s.close(cover, Some(ACK));
            s.publish(K, A, BODY);
        }
        let op = s.captured(RECOVERED, (K, A), CutId(0), (0, 1));
        s.invalidate(K, Outcome::NoInformation(NoInformation::TimedOut));
        if bound {
            s.fact(RECOVERED, K, A, DurableFact::Binding);
        }
        s.activate(RECOVERED, Some(Tenure { g: 1, a: 0 }), Some(CutId(0)));
        s.lookup(K, MISSING, None);
        let judged = preserved(&s.finish());
        if overlaps {
            let unknown = Inconclusive::UnknownExclusion { op };
            assert_eq!(judged, Err(Verdict::Inconclusive(unknown)), "{bound}");
        } else {
            let failed = judged.expect_err("an unserved member").violated();
            assert_eq!(failed, Some((Obligation::Restart, NEVER_SERVED)));
        }
    }
}

/// A binding says that no settled invalidation covered the entry. It does not say that
/// they landed nowhere. B has not expired, so its end shows that the first invalidation
/// landed, on a version that is not A's, and the second one is held from A by the binding
/// alone: A is a member, and no lookup serves it. With no binding the second may have taken
/// A out. In the last two the one invalidation that B's end shows covers both versions, so
/// the rows contradict the binding, and nothing is decided. That holds as well where A's
/// publication got no answer: its capture shows that it landed, so an order that refuses it
/// explains nothing. No recorder of the tree writes such rows.
#[test]
fn a_binding_holds_a_settled_invalidation_from_its_own_entry_alone() {
    use super::preservation::{NEVER_SERVED, preserved};
    let (first, second) = (Cover::Range { lo: 1, hi: 1 }, Cover::Range { lo: 2, hi: 2 });
    for (covers, bound, answered, settled) in [
        (&[first, second][..], true, true, true),
        (&[first, second][..], false, true, false),
        (&[second][..], true, true, true),
        (&[Cover::All][..], true, true, false),
        (&[Cover::All][..], true, false, false),
    ] {
        let mut s = Script::new();
        let mut earlier = s.begin_publish(K, B, BODY, Some(5));
        earlier.set_version(1);
        s.close(earlier, Some(ACK));
        let mut later = s.begin_publish(K, A, BODY, None);
        later.set_version(2);
        let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
        s.close(later, Some(if answered { ACK } else { timed_out }));
        let op = s.captured(RECOVERED, (K, A), CutId(0), (0, 1));
        for (at, &cover) in covers.iter().enumerate() {
            let mut unanswered = s.begin_invalidate(K);
            unanswered.set_covers(cover);
            s.close_custody(unanswered, Outcome::NoInformation(NoInformation::TimedOut));
            if at == 0 && cover != second {
                s.ended(K, B, VisibilityCause::Expiry);
            }
        }
        if bound {
            s.fact(RECOVERED, K, A, DurableFact::Binding);
        }
        s.activate(RECOVERED, Some(Tenure { g: 1, a: 0 }), Some(CutId(0)));
        s.lookup(K, MISSING, None);
        let history = s.finish();
        assert!(matches!(check(&history), Verdict::Pass(_)), "{covers:?}");
        let judged = preserved(&history).expect_err("an unserved member");
        if settled {
            let failed = Some((Obligation::Restart, NEVER_SERVED));
            assert_eq!(judged.violated(), failed, "{covers:?}");
        } else {
            let unknown = Verdict::Inconclusive(Inconclusive::UnknownExclusion { op });
            assert_eq!(judged, unknown, "{covers:?}, {bound}");
        }
    }
}
