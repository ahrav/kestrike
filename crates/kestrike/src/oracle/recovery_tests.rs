//! Abstract recovery goldens and rejection witnesses: the evidence ledger
//! under each hypothesis, admission and authority facts, and restart.

use super::action::ActionKind;
use super::checker::check;
use super::coverage::Cover;
use super::evidence::{Decision, DurableFact, Evidence};
use super::golden::*;
use super::history::History;
use super::ids::{ClientId, ClockSample, CutId, KeyId, Label, OpId, Tenure};
use super::obligation::Obligation;
use super::outcome::{Failure, NoInformation, Outcome};
use super::script::{Open, Script};
use super::tenure::Place;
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
/// its recorded expiry, a slot release or eviction recorded after the
/// capture and before the activation, or the recovering tenure's own
/// invalidation before it restores the entry each exclude it; an eviction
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
        Retained::InvalidatedBeforeRestore,
        Retained::Damaged,
        Retained::DamagedRowUnit,
        Retained::DamagedAfterUnansweredLookup,
        Retained::LaterDuplicateThenPendingInvalidation,
        Retained::PublishedAgainAfterInvalidationRestored,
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
            lost,
        ),
        (Retained::RefusedRestore, Obligation::Restart, lost),
        (Retained::RefusedDamage, Obligation::Restart, lost),
        (Retained::DamagedOtherLost, Obligation::Restart, lost),
        (Retained::DamagedAfterServing, Obligation::Restart, lost),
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
    let mut s = Script::new();
    witnessed_attempt(&mut s, None);
    for &version in plain {
        attempt(&mut s, version, None);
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
/// A hit with no restore. It fails where the label's one publication of the
/// activated tenure was invoked behind the hit's response, with a complete
/// delivery as with a bare lookup, and an expired lookup and a lookup of
/// another key that acquired the entry as its colliding candidate fail as a
/// hit does. It passes where a publication of the activated tenure can supply
/// it, one invoked inside the lookup's
/// interval among them, and where the publishing tenure answered it. A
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
    let passes = |history: History| {
        let verdict = check(&history);
        assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
    };
    let fails = |history: History| {
        assert_eq!(assert_violates(&history, Obligation::Restart), live_only);
    };

    let pending = |s: &mut Script| invalidate_version(s, 2, TIMED_OUT);
    let covered = |s: &mut Script| invalidate_version(s, 2, ACK);
    passes(witnessed_beside(&[2], pending, OMITS));
    passes(witnessed_beside(&[2], pending, RESTORES));
    passes(witnessed_beside(&[2], covered, OMITS));
    fails(witnessed_beside(&[2], covered, RESTORES));
    let covered_then_evicted = |s: &mut Script| {
        covered(s);
        s.evict(K, A);
    };
    passes(witnessed_beside(&[2], covered_then_evicted, OMITS));
    fails(witnessed_beside(&[2], covered_then_evicted, RESTORES));
    let covered_beside_a_pending_invalidation_of_the_witnessed = |s: &mut Script| {
        covered(s);
        invalidate_version(s, 1, TIMED_OUT);
    };
    passes(witnessed_beside(
        &[2],
        covered_beside_a_pending_invalidation_of_the_witnessed,
        OMITS,
    ));
    fails(witnessed_beside(
        &[2],
        covered_beside_a_pending_invalidation_of_the_witnessed,
        RESTORES,
    ));
    fails(witnessed_beside(&[2], covered, |s| {
        hit(s, K, A);
        s.invalidate(K, ACK);
    }));

    let beside_an_unversioned = |ahead_of_the_fill: bool| {
        let mut s = Script::new();
        let early = ahead_of_the_fill.then(|| s.begin_invalidate(K));
        let trusted = s.begin_publish(K, A, BODY, None);
        s.close_custody(trusted, TIMED_OUT);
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
        s.close_custody(witnessed, TIMED_OUT);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        s.finish()
    };
    fails(beside_an_unversioned(false));
    passes(beside_an_unversioned(true));

    // The hit's shapes: what T1 does behind its activation from the cut that
    // captured A from one timed-out, witnessed publication.
    let read = |successor: Rows| {
        let mut s = Script::new();
        s.untrusted_next(K);
        let witnessed = s.begin_publish(K, A, BODY, None);
        s.close_custody(witnessed, TIMED_OUT);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        successor(&mut s);
        s.finish()
    };
    fails(read(|s| {
        hit(s, K, A);
        let later = s.begin_publish(K, A, BODY, None);
        s.close_custody(later, TIMED_OUT);
    }));
    fails(read(|s| {
        s.lookup(K, Outcome::Expired, Some(A));
    }));
    fails(read(|s| {
        s.candidate_lookup(J, K, HIT, Some(A));
    }));
    passes(read(|s| {
        let fresh = s.begin_publish(K, A, BODY, None);
        s.close_custody(fresh, TIMED_OUT);
        hit(s, K, A);
    }));
    passes(read(|s| {
        s.publish(K, B, BODY);
        hit(s, K, B);
    }));
    passes(read(|s| {
        let lookup = s.begin_lookup(K, ClockSample::Seconds(1));
        let fresh = s.begin_publish(K, A, BODY, None);
        s.end_lookup(lookup, HIT, Some(A));
        s.close_custody(fresh, TIMED_OUT);
    }));
    let restored_and_read = read(|s| {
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
    fails(read(|s| {
        s.activate(RECOVERED, Some(T2), Some(CUT));
        let above = s.begin_publish(K, A, BODY, None);
        s.close_custody(above, TIMED_OUT);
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

/// An acknowledged invalidation rules out as the origin each publication
/// without the witness that its interval holds, read one by one, and rules
/// out none where the activated tenure acknowledges it behind its restore of
/// the entry.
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
    let passes = |history: History| {
        let verdict = check(&history);
        assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
    };

    let one_of_two_kept = |s: &mut Script| invalidate_version(s, 2, ACK);
    assert_eq!(
        assert_violates(
            &witnessed_beside(&[2, 3], one_of_two_kept, OMITS),
            Obligation::Restart
        ),
        "a retained entry outside every damage set was lost on host loss"
    );
    passes(witnessed_beside(&[2, 3], one_of_two_kept, RESTORES));
    let one_of_two_covered = |s: &mut Script| {
        invalidate_version(s, 2, ACK);
        invalidate_version(s, 3, TIMED_OUT);
    };
    passes(witnessed_beside(&[2, 3], one_of_two_covered, OMITS));
    passes(witnessed_beside(&[2, 3], one_of_two_covered, RESTORES));
    let each_covered = |s: &mut Script| {
        invalidate_version(s, 2, ACK);
        invalidate_version(s, 3, ACK);
    };
    passes(witnessed_beside(&[2, 3], each_covered, OMITS));
    assert_eq!(
        assert_violates(
            &witnessed_beside(&[2, 3], each_covered, RESTORES),
            Obligation::Restart
        ),
        live_only
    );

    let pending = |s: &mut Script| invalidate_version(s, 2, TIMED_OUT);
    let beside_an_interval_of_no_version = |s: &mut Script| {
        pending(s);
        invalidate_version(s, 3, ACK);
    };
    passes(witnessed_beside(
        &[2],
        beside_an_interval_of_no_version,
        RESTORES,
    ));
    passes(witnessed_beside(&[2], pending, |s| {
        s.restore(K, A, CUT);
        invalidate_version(s, 2, ACK);
    }));
}

/// What [`judges`] expects of a history.
#[derive(Debug, Clone, Copy)]
enum Due {
    Passes,
    /// The capture of A fails: the successor lost a retained entry.
    Lost,
    /// The last row of A of this kind fails: it shows that T1 held A, which
    /// only the live-only member explains.
    LiveOnly(ActionKind),
    /// The check and the account answer `Inconclusive::Republished` at a
    /// capture of K, or at the later attempt at a label that no capture
    /// names, for one of the eight reasons that leave a key undecided
    /// ([`super::retention`]). Beside a witnessed publication of a captured
    /// label that the cut can hold, a captured label of K has an
    /// acknowledged publication that the cut cannot hold; or a cancelled or
    /// timed-out one stands ahead of a use of it. Beside a witness that a
    /// cut of K can hold, an earlier activated tenure restores, uses or
    /// ends a captured label of K. With any witness or none, an
    /// acknowledged publication with the witness stands below an activated
    /// tenure that uses or restores its label; a row of the activated
    /// tenure stands on no publication that the cut can hold, beside one
    /// that it cannot; or what excuses the missing restore of a label
    /// supplies no use of it, where damage excuses a required entry, the
    /// capture names no publication behind no acknowledged invalidation
    /// with no version, or ends or an eviction behind the
    /// tenure's first restore alone name the label; or behind such an
    /// excuse a cancelled or timed-out publication without the witness
    /// alone could supply the use; or an eviction that can be a recovery's
    /// refusal leaves an entry one class where it is recorded and another
    /// where it is set aside; or a label was attempted again behind what
    /// took its earlier publication out, and the readings of the rows part.
    Undecided,
}

/// Asserts that `check` decides `history` as `due` says: by the obligation,
/// the rule and the operation it names.
#[track_caller]
fn judges(case: &str, history: &History, due: Due) {
    let lost = "a retained entry outside every damage set was lost on host loss";
    let live_only = "a recovery restored a live-only entry";
    let last = |kind: ActionKind| {
        let named = (history.rows().iter())
            .rfind(|row| row.kind == kind && row.acquired_key() == Some(K) && row.label == Some(A));
        named.map(|row| row.op).expect("a row of A")
    };
    let verdict = check(history);
    let expected = match due {
        Due::Passes => None,
        Due::Lost => Some((Obligation::Restart, lost, last(ActionKind::Captured))),
        Due::LiveOnly(kind) => Some((Obligation::Restart, live_only, last(kind))),
        Due::Undecided => {
            let Verdict::Inconclusive(Inconclusive::Republished { op }) = verdict else {
                panic!("{case}: {verdict:?}");
            };
            let named = (history.rows().iter()).any(|row| {
                let kind = matches!(
                    row.kind,
                    ActionKind::Captured | ActionKind::Publish | ActionKind::Replace
                );
                row.op == op && kind && row.acquired_key() == Some(K)
            });
            assert!(named, "{case}");
            let account = super::preservation::preserved(history).err();
            assert_eq!(account, Some(verdict), "{case}, the account");
            return;
        }
    };
    let failed = match verdict {
        Verdict::Pass(_) => None,
        Verdict::Violation(failed) => Some((failed.obligation, failed.rule.text(), failed.op)),
        verdict @ Verdict::Inconclusive(_) => panic!("{case}: {verdict:?}"),
    };
    assert_eq!(failed, expected, "{case}");
}

type Rows = fn(&mut Script);

/// [`Rows`] that borrow what their case varies.
type RowsOf<'c> = &'c dyn Fn(&mut Script);

const TIMED_OUT: Outcome = Outcome::NoInformation(NoInformation::TimedOut);

/// A publication of A at `version` from a fill of its own, timed out. It
/// carries the provider witness where the script holds one for K.
fn attempt(s: &mut Script, version: u64, deadline: Option<u64>) {
    let mut publication = s.begin_publish(K, A, BODY, deadline);
    publication.set_version(version);
    s.close_custody(publication, TIMED_OUT);
}

/// [`attempt`] at version one with the provider witness.
fn witnessed_attempt(s: &mut Script, deadline: Option<u64>) {
    s.untrusted_next(K);
    attempt(s, 1, deadline);
}

fn hit_at(s: &mut Script, seconds: u64) {
    let lookup = s.begin_lookup(K, ClockSample::Seconds(seconds));
    s.end_lookup(lookup, HIT, Some(A));
}

/// What a tenure does about A: nothing, or a restore from the cut.
const OMITS: Rows = |_| {};
const RESTORES: Rows = |s| {
    s.restore(K, A, super::tenure_golden::CUT);
};

/// A retry of A without the witness that no legal order lands, beside the
/// publication with it.
///
/// In the first shape a hit of A completes between the two attempts, so the
/// witnessed one landed and the retry can only be refused.
///
/// In the second the retry samples the clock at `seconds`, behind a miss of
/// T0 at second five, and its landing window ends in T1. At second one it
/// fits no clock of T0, and T1 revoked its fill, so it lands nowhere; at
/// second five it may land in T0. A miss of either key bounds the retry's
/// sample, since one tenure's keys share its clock.
///
/// In the third a timed-out invalidation revoked the retry's fill, which the
/// early end of B by expiry proves, and nothing reads A. Without that end
/// the invalidation may have been refused, and the retry keeps A owed.
///
/// In the last, one of two attempts without the witness explains a hit of A
/// and a timed-out invalidation may have removed it, and the other would
/// keep A and cannot explain the hit. No one publication both landed and
/// keeps A, so its omission passes.
#[test]
fn a_retry_that_no_legal_order_lands_is_no_origin_of_a_captured_entry() {
    use super::tenure_golden::{CUT, T1};
    let behind_a_hit = |successor: Rows| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        hit(&mut s, K, A);
        attempt(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        successor(&mut s);
        s.finish()
    };
    let restored_live_only = Due::LiveOnly(ActionKind::Restore);
    judges("behind a hit, omitted", &behind_a_hit(OMITS), Due::Passes);
    let restored = behind_a_hit(RESTORES);
    judges("behind a hit, restored", &restored, restored_live_only);

    let sampled = |missed: KeyId, seconds: u64, successor: Rows| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        let miss = s.begin_lookup(missed, ClockSample::Seconds(5));
        s.end_lookup(miss, MISSING, None);
        let mut retry = s.begin_publish(K, A, BODY, None);
        retry.set_version(2);
        retry.set_clock(ClockSample::Seconds(seconds));
        retry.set_target(Place::AtLeast(Tenure::INITIAL));
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        successor(&mut s);
        s.close_custody(retry, TIMED_OUT);
        s.finish()
    };
    for missed in [K, J] {
        for (seconds, successor, due) in [
            (1, OMITS, Due::Passes),
            (1, RESTORES, restored_live_only),
            (5, OMITS, Due::Lost),
            (5, RESTORES, Due::Passes),
        ] {
            let case = format!("a miss of {missed:?}, a sample at {seconds}, due {due:?}");
            judges(&case, &sampled(missed, seconds, successor), due);
        }
    }

    let revoked = |proved: bool, successor: Rows| {
        let mut s = Script::new();
        let other = s.begin_publish(K, B, BODY, Some(100));
        s.close(other, Some(ACK));
        let retried = s.fill(K, A, BODY);
        let invalidation = s.begin_invalidate(K);
        s.close_custody(invalidation, TIMED_OUT);
        if proved {
            s.ended(K, B, super::outcome::VisibilityCause::Expiry);
        }
        let retry = s.open(retried, ActionKind::Publish, K, Some(A));
        s.close_custody(retry, TIMED_OUT);
        witnessed_attempt(&mut s, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        successor(&mut s);
        s.finish()
    };
    let proved = revoked(true, OMITS);
    judges("a revoked fill, omitted", &proved, Due::Passes);
    let restored = revoked(true, RESTORES);
    judges("a revoked fill, restored", &restored, restored_live_only);
    let unproved = revoked(false, OMITS);
    judges("no proof of the revocation", &unproved, Due::Lost);

    let split = |removable: bool| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        attempt(&mut s, 2, None);
        hit(&mut s, K, A);
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if removable {
            invalidate_version(&mut s, 2, TIMED_OUT);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.finish()
    };
    judges("two attempts, one removable", &split(true), Due::Passes);
    judges("two attempts, none removable", &split(false), Due::Lost);
}

/// A publication of A without the witness that an invalidation takes out in
/// every legal order, beside the witnessed one it leaves.
///
/// A timed-out invalidation of versions two and three landed where the end
/// of B, at version three, by expiry precedes B's deadline: only a cover
/// explains that end. Without the end it may not have landed.
///
/// An invalidation that T1 acknowledges ahead of its restore or its hit of
/// A covers version two ahead of that use. Behind the use it covers
/// nothing the use read.
///
/// An unversioned invalidation that overlaps the publication covers it or,
/// ahead of it, revokes its fill where that fill was acknowledged before the
/// invalidation was invoked. A fill acknowledged behind that invocation may
/// follow the invalidation, and its publication then stands uncovered.
#[test]
fn a_publication_taken_out_in_every_legal_order_is_no_origin_of_a_restore_or_a_hit() {
    use super::outcome::VisibilityCause;
    use super::tenure_golden::{CUT, T1};
    let beside_b = |proved: bool| {
        let mut s = Script::new();
        let mut other = s.begin_publish(K, B, BODY, Some(100));
        other.set_version(3);
        s.close(other, Some(ACK));
        witnessed_attempt(&mut s, None);
        attempt(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let mut invalidation = s.begin_invalidate(K);
        invalidation.set_covers(Cover::Range { lo: 2, hi: 3 });
        s.close_custody(invalidation, TIMED_OUT);
        if proved {
            s.ended(K, B, VisibilityCause::Expiry);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        s.finish()
    };
    let restored_live_only = Due::LiveOnly(ActionKind::Restore);
    judges("a proved landing", &beside_b(true), restored_live_only);
    judges("no proof of the landing", &beside_b(false), Due::Passes);

    let t1: [(&str, Rows, Due); 4] = [
        (
            "covered ahead of the restore",
            |s| {
                invalidate_version(s, 2, ACK);
                s.restore(K, A, CUT);
            },
            restored_live_only,
        ),
        (
            "covered behind the restore",
            |s| {
                s.restore(K, A, CUT);
                invalidate_version(s, 2, ACK);
            },
            Due::Passes,
        ),
        (
            "covered ahead of the hit",
            |s| {
                invalidate_version(s, 2, ACK);
                hit_at(s, 1);
            },
            Due::LiveOnly(ActionKind::Lookup),
        ),
        (
            "covered behind the hit",
            |s| {
                hit_at(s, 1);
                invalidate_version(s, 2, ACK);
            },
            Due::Passes,
        ),
    ];
    for (case, successor, due) in t1 {
        judges(case, &witnessed_beside(&[2], OMITS, successor), due);
    }

    let overlapped = |filled_ahead: bool| {
        let mut s = Script::new();
        let begin = |s: &mut Script| s.begin_publish(K, A, BODY, None);
        let (publication, invalidation) = if filled_ahead {
            let publication = begin(&mut s);
            (publication, s.begin_invalidate(K))
        } else {
            let invalidation = s.begin_invalidate(K);
            (begin(&mut s), invalidation)
        };
        s.close(invalidation, Some(ACK));
        s.close_custody(publication, TIMED_OUT);
        s.untrusted_next(K);
        let witnessed = begin(&mut s);
        s.close_custody(witnessed, TIMED_OUT);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        s.finish()
    };
    let filled_ahead = overlapped(true);
    judges(
        "filled ahead of the cover",
        &filled_ahead,
        restored_live_only,
    );
    judges("filled inside the cover", &overlapped(false), Due::Passes);
}

/// A timed-out invalidation of the publication without the witness, and a
/// hit of A behind it. Where that publication is the one that landed, the
/// hit read it, so the invalidation did not take hold and the entry stays
/// owed. With no hit the invalidation may have removed it.
#[test]
fn a_hit_behind_an_invalidation_keeps_the_publication_it_would_cover() {
    let invalidated = |s: &mut Script| invalidate_version(s, 2, TIMED_OUT);
    let then_read = |s: &mut Script| {
        invalidated(s);
        hit(s, K, A);
    };
    let read = witnessed_beside(&[2], then_read, OMITS);
    judges("a hit behind it", &read, Due::Lost);
    let unread = witnessed_beside(&[2], invalidated, OMITS);
    judges("no hit", &unread, Due::Passes);
}

/// A plain acknowledged A is captured, and T1 omits it. T1 fills B, an
/// unversioned invalidation of the key times out with its custody ended,
/// and B's publication from that fill times out behind it.
///
/// The invalidation can land only between the fill and the publication,
/// where it revokes the fill, so no order that lands it publishes B. A
/// visibility end of B needs B published: the key model fails a removal of
/// a label the key never held. So beside an end of B, of each of the three
/// causes, the invalidation was refused, nothing removed A, and the omission
/// is a loss. With no end of B the invalidation may have landed with B's
/// publication refused, and the omission passes.
#[test]
fn an_invalidation_that_would_revoke_the_fill_of_an_ended_label_removes_nothing() {
    use super::outcome::VisibilityCause;
    let published = |s: &mut Script| {
        s.publish(K, A, BODY);
    };
    let ends = [
        (Some(VisibilityCause::GraceEnd), Due::Lost),
        (Some(VisibilityCause::CollisionCollateral), Due::Lost),
        (Some(VisibilityCause::Eviction), Due::Lost),
        (None, Due::Passes),
    ];
    for (ended, due) in ends {
        let history = around_the_capture(published, OMITS, |s| {
            let filled = s.fill(K, B, BODY);
            let invalidation = s.begin_invalidate(K);
            s.close_custody(invalidation, TIMED_OUT);
            let publication = s.open(filled, ActionKind::Publish, K, Some(B));
            s.close_custody(publication, TIMED_OUT);
            if let Some(cause) = ended {
                s.ended(K, B, cause);
            }
        });
        judges(&format!("B ended by {ended:?}"), &history, due);
    }
}

/// B, with a deadline at second five and no sample of its own, stays open
/// across a plain acknowledged A, which is captured and which T1 omits. B
/// supersedes A only where it takes effect behind A.
///
/// One tenure samples one clock, so an operation that starts behind a
/// sample takes effect at that second or later, whatever key the sample is
/// of, and a publication takes no effect at or past its deadline. Where a
/// miss of J sampled at second five ends ahead of A's start, B behind A
/// would take effect at second five or later. So B took effect ahead of A,
/// superseded nothing, and the omission is a loss. A miss sampled at second
/// four leaves B a second ahead of its deadline, and the omission passes.
/// Where A starts ahead of the miss's response, one order places A and then
/// B ahead of the sample, and the omission passes.
#[test]
fn a_sample_of_another_key_at_its_deadline_holds_a_publication_ahead_of_the_entry() {
    use super::tenure_golden::{CUT, T1};
    for (case, miss_at, across, due) in [
        ("a miss at 5 ahead of A", 5, false, Due::Lost),
        ("a miss at 4 ahead of A", 4, false, Due::Passes),
        ("a miss at 5 across the start of A", 5, true, Due::Passes),
    ] {
        let mut s = Script::new();
        let b = s.begin_publish(K, B, BODY, Some(5));
        let early = across.then(|| s.begin_publish(K, A, BODY, None));
        let read = s.begin_lookup(J, ClockSample::Seconds(miss_at));
        s.end_lookup(read, MISSING, None);
        let a = early.unwrap_or_else(|| s.begin_publish(K, A, BODY, None));
        s.close(a, Some(ACK));
        s.close(b, Some(ACK));
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        judges(case, &s.finish(), due);
    }
}

/// A history in which T0 records `ahead` ahead of the capture of A and
/// `behind` behind it, and T1 activates from the cut and records `t1`.
fn around_the_capture(
    ahead: impl Fn(&mut Script),
    behind: impl Fn(&mut Script),
    t1: impl Fn(&mut Script),
) -> History {
    use super::tenure_golden::{CUT, T1};
    let mut s = Script::new();
    ahead(&mut s);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    behind(&mut s);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    t1(&mut s);
    s.finish()
}

/// A publication of B at `version` from a fill of its own, timed out.
fn attempt_of_b(s: &mut Script, version: u64, deadline: Option<u64>) {
    let mut publication = s.begin_publish(K, B, BODY, deadline);
    publication.set_version(version);
    s.close_custody(publication, TIMED_OUT);
}

/// A captured entry with no witness on any row is owed under the attempt
/// that some legal order lands, and under no other one.
///
/// A hit of A between two attempts shows that the first landed. The second
/// can only be refused, so it keeps nothing that an invalidation of the
/// first one's version removed. A hit behind a timed-out invalidation of
/// each attempt shows that the attempt that landed stayed uncovered, and
/// the other one is no other reading of the hit. Where the first attempt was
/// covered for certain ahead of the second, a hit behind a timed-out cover
/// of the second read the second. A hit of B between two attempts at it
/// shows that the second one, behind the capture of A, was refused as the
/// rows stand; A's timed-out attempt may have superseded B ahead of it,
/// so the key is undecided. Each has its control beside it.
#[test]
fn with_no_witness_an_entry_is_owed_under_the_attempt_that_lands() {
    fn read_between(s: &mut Script) {
        attempt(s, 1, None);
        hit(s, K, A);
        attempt(s, 2, None);
    }
    fn twice(s: &mut Script) {
        attempt(s, 1, None);
        attempt(s, 2, None);
    }
    fn may_cover_each(s: &mut Script) {
        invalidate_version(s, 1, TIMED_OUT);
        invalidate_version(s, 2, TIMED_OUT);
    }
    fn behind_b(s: &mut Script) {
        attempt_of_b(s, 8, None);
        attempt(s, 1, None);
    }
    fn covered_between(s: &mut Script) {
        attempt(s, 1, None);
        invalidate_version(s, 1, ACK);
        attempt(s, 2, None);
    }
    const RETRIES_B: Rows = |s| attempt_of_b(s, 9, None);
    let cases: [(&str, Rows, Rows, Due); 8] = [
        (
            "a retry behind a hit, version one covered",
            read_between,
            |s| invalidate_version(s, 1, ACK),
            Due::Passes,
        ),
        (
            "a retry behind a hit, nothing covered",
            read_between,
            OMITS,
            Due::Lost,
        ),
        (
            "two attempts, each may be covered, a hit",
            twice,
            |s| {
                may_cover_each(s);
                hit(s, K, A);
            },
            Due::Lost,
        ),
        (
            "two attempts, each may be covered",
            twice,
            may_cover_each,
            Due::Passes,
        ),
        (
            "the first covered, the second may be, a hit",
            covered_between,
            |s| {
                invalidate_version(s, 2, TIMED_OUT);
                hit(s, K, A);
            },
            Due::Lost,
        ),
        (
            "the first covered, the second may be",
            covered_between,
            |s| invalidate_version(s, 2, TIMED_OUT),
            Due::Passes,
        ),
        (
            "a retry of B behind a hit of B",
            |s| {
                attempt_of_b(s, 8, None);
                hit(s, K, B);
                attempt(s, 1, None);
            },
            RETRIES_B,
            Due::Undecided,
        ),
        ("a retry of B", behind_b, RETRIES_B, Due::Passes),
    ];
    for (case, ahead, behind, due) in cases {
        judges(case, &around_the_capture(ahead, behind, OMITS), due);
    }
}

/// An effect excuses an omission only where one legal order holds it beside
/// the publication that the cut captured, at a place where it removes A.
/// Each history stands with a witnessed attempt beside the plain one and
/// without it.
///
/// A hit of B places B's publication ahead of both attempts at A, however
/// late its acknowledgment comes. A retry of B behind the
/// capture was refused as the rows stand; A's timed-out attempt may have
/// superseded B ahead of the retry, so the key is undecided where B is
/// read. A hit of A invoked ahead of a
/// timed-out cover still reads A behind it where a miss orders the two: the
/// cover ended ahead of the miss, and the miss read an earlier second. So
/// the cover did not take hold. A hit of B that read an earlier second than
/// A's plain attempt places B ahead of that attempt in the same way. Without
/// the hit or the miss each effect may
/// have removed A.
///
/// A cover that T1 acknowledges across its restore of A can only follow the
/// restore, so A is a member of the account, and one that T1 never served
/// fails it. Where T1 restores nothing the same cover removes A. A
/// publication of B that overlaps the attempts in T0 may have superseded A
/// ahead of the restore, which T1 may still make from its cut. So it keeps A
/// out of the account, and one that timed out leaves the exclusion unknown.
#[test]
fn an_effect_excuses_an_omission_only_beside_the_landed_publication() {
    use super::preservation::{NEVER_SERVED, preserved};
    use super::tenure_golden::{CUT, T1};
    let attempts = |s: &mut Script, witnessed: bool| {
        if witnessed {
            witnessed_attempt(s, None);
        }
        attempt(s, 2, None);
    };
    for witnessed in [true, false] {
        let name = |case: &str| format!("{case}, witnessed {witnessed}");
        let omitted = |ahead: &dyn Fn(&mut Script), behind: &dyn Fn(&mut Script)| {
            let mut s = Script::new();
            ahead(&mut s);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            behind(&mut s);
            s.activate(RECOVERED, Some(T1), Some(CUT));
            s.finish()
        };
        for (read, due) in [(true, Due::Lost), (false, Due::Passes)] {
            let late = |s: &mut Script| {
                let mut other = s.begin_publish(K, B, BODY, None);
                other.set_version(8);
                if read {
                    hit(s, K, B);
                }
                attempts(s, witnessed);
                s.close(other, Some(ACK));
            };
            let acknowledged = omitted(&late, &|_| {});
            judges(&name("B acknowledged late"), &acknowledged, due);
            let ahead = |s: &mut Script| {
                attempt_of_b(s, 8, None);
                if read {
                    hit(s, K, B);
                }
                attempts(s, witnessed);
            };
            let retried = omitted(&ahead, &|s| attempt_of_b(s, 9, None));
            // Behind a hit of B the retry of B was refused as the rows
            // stand; A's timed-out attempt may have superseded B ahead
            // of it, and then the retry may have superseded A.
            let parted = if read { Due::Undecided } else { due };
            judges(&name("a retry of B"), &retried, parted);

            let ordered = |s: &mut Script| {
                let lookup = s.begin_lookup(K, ClockSample::Seconds(6));
                invalidate_version(s, 2, TIMED_OUT);
                if read {
                    let miss = s.begin_lookup(K, ClockSample::Seconds(5));
                    s.end_lookup(miss, MISSING, None);
                }
                s.end_lookup(lookup, HIT, Some(A));
            };
            let covered = omitted(&|s| attempts(s, witnessed), &ordered);
            judges(&name("a cover ahead of a hit"), &covered, due);

            let dated = |s: &mut Script| {
                let mut other = s.begin_publish(K, B, BODY, None);
                other.set_version(8);
                let lookup = read.then(|| s.begin_lookup(K, ClockSample::Seconds(1)));
                if witnessed {
                    witnessed_attempt(s, None);
                }
                let mut plain = s.begin_publish(K, A, BODY, None);
                plain.set_version(2);
                plain.set_clock(ClockSample::Seconds(2));
                if let Some(lookup) = lookup {
                    s.end_lookup(lookup, HIT, Some(B));
                }
                s.close(other, Some(ACK));
                s.close_custody(plain, TIMED_OUT);
            };
            let dated = omitted(&dated, &|_| {});
            judges(&name("B read a second ahead of A"), &dated, due);
        }

        let account = |restores: bool| {
            let mut s = Script::new();
            attempts(&mut s, witnessed);
            let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
            s.activate(RECOVERED, Some(T1), Some(CUT));
            let mut cover = s.begin_invalidate(K);
            cover.set_covers(Cover::Range { lo: 2, hi: 2 });
            if restores {
                RESTORES(&mut s);
            }
            s.close(cover, Some(ACK));
            let history = s.finish();
            judges(&name("a cover across the restore"), &history, Due::Passes);
            let members = preserved(&history).map(|accounts| accounts[0].members);
            (members, captured)
        };
        let (restored, captured) = account(true);
        let Err(Verdict::Violation(failed)) = restored else {
            panic!("{}: {restored:?}", name("never served"));
        };
        assert_eq!((failed.rule.text(), failed.op), (NEVER_SERVED, captured));
        assert_eq!(account(false).0, Ok(0), "{}", name("nothing restored"));

        let superseded = |acknowledged: bool| {
            let mut s = Script::new();
            let mut other = s.begin_publish(K, B, BODY, None);
            other.set_version(8);
            attempts(&mut s, witnessed);
            if acknowledged {
                s.close(other, Some(ACK));
            } else {
                s.close_custody(other, TIMED_OUT);
            }
            let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
            s.activate(RECOVERED, Some(T1), Some(CUT));
            RESTORES(&mut s);
            let history = s.finish();
            judges(&name("B across A, A restored"), &history, Due::Passes);
            let members = preserved(&history).map(|accounts| accounts[0].members);
            (members, captured)
        };
        // With the witness A is attempted twice, and B's acknowledged
        // publication stands across both: a point gives a reading, and
        // the account is withheld.
        let parted = |account: &Result<u32, Verdict>| {
            matches!(
                account,
                Err(Verdict::Inconclusive(Inconclusive::Republished { .. }))
            )
        };
        let (members, _) = superseded(true);
        if witnessed {
            assert!(parted(&members), "{}: {members:?}", name("superseded"));
        } else {
            assert_eq!(members, Ok(0), "{}", name("superseded"));
        }
        let (exclusion, op) = superseded(false);
        if witnessed {
            let case = name("may be superseded");
            assert!(parted(&exclusion), "{case}: {exclusion:?}");
        } else {
            let unknown = Verdict::Inconclusive(Inconclusive::UnknownExclusion { op });
            assert_eq!(exclusion, Err(unknown), "{}", name("may be superseded"));
        }
    }
}

/// A witnessed publication whose fill a timed-out invalidation revoked,
/// which the early end of B by expiry proves, though the publication's own
/// clock fits. It landed in no legal order, so it makes no entry live-only:
/// the capture stands for a publication that the history does not name, and
/// the omission of A is a loss. Where a second timed-out invalidation behind
/// the capture may have removed A, the omission passes and the preservation
/// account ends in an unknown exclusion. Without the end of B the witnessed
/// publication may have landed, and A is live-only in both.
#[test]
fn a_witnessed_publication_from_a_revoked_fill_makes_no_entry_live_only() {
    use super::outcome::VisibilityCause;
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1};
    let history = |proved: bool, removable: bool| {
        let mut s = Script::new();
        let other = s.begin_publish(K, B, BODY, Some(100));
        s.close(other, Some(ACK));
        let filled = s.fill(K, A, BODY);
        let revoking = s.begin_invalidate(K);
        s.close_custody(revoking, TIMED_OUT);
        if proved {
            s.ended(K, B, VisibilityCause::Expiry);
        }
        s.untrusted_next(K);
        let witnessed = s.open(filled, ActionKind::Publish, K, Some(A));
        s.close_custody(witnessed, TIMED_OUT);
        let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if removable {
            let removing = s.begin_invalidate(K);
            s.close_custody(removing, TIMED_OUT);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        (s.finish(), captured)
    };
    judges("a revoked fill", &history(true, false).0, Due::Lost);
    judges("no proof of it", &history(false, false).0, Due::Passes);
    let account = |proved: bool| {
        let (history, captured) = history(proved, true);
        judges("may be removed", &history, Due::Passes);
        let members = preserved(&history).map(|accounts| accounts[0].members);
        (members, captured)
    };
    let (exclusion, captured) = account(true);
    let unknown = Inconclusive::UnknownExclusion { op: captured };
    assert_eq!(exclusion, Err(Verdict::Inconclusive(unknown)));
    assert_eq!(account(false).0, Ok(0));
}

/// A history whose cut captured C, and A from one timed-out publication
/// that carries the witness and a deadline at second five. `t0` scripts what
/// the publishing tenure records behind the captures and `t1` what T1
/// records behind its activation from the cut.
fn live_only_beside_c(t0: Rows, t1: impl FnOnce(&mut Script)) -> History {
    use super::tenure_golden::{CUT, T1};
    let mut s = Script::new();
    witnessed_attempt(&mut s, Some(5));
    s.publish(J, C, BODY);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (J, C), CUT, (0, 2));
    t0(&mut s);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    t1(&mut s);
    s.finish()
}

fn restore_c(s: &mut Script) {
    s.restore(J, C, super::tenure_golden::CUT);
}

/// A removal of A that `begin` opens under a fill of B, across the restore
/// of C. The fill stays current until its publication is refused behind the
/// restore, and the removal closes behind that.
fn under_a_fill(s: &mut Script, begin: impl Fn(&mut Script) -> Open) {
    let filled = s.fill(K, B, BODY);
    let removal = begin(s);
    restore_c(s);
    let publication = s.open(filled, ActionKind::Publish, K, Some(B));
    s.close(publication, Some(REFUSED));
    s.close(removal, None);
}

/// A hit of a live-only entry in T1, which restores nothing of its key,
/// behind the invocation of a publication of A that timed out in T1.
///
/// The publication cannot have supplied the hit where its deadline passed
/// at the hit's sample, where its own sample lies behind the hit's, where an
/// invalidation covered it ahead of the hit, or where a use of A in T0 proves
/// that the witnessed publication landed, since a label publishes once. Each
/// has its control, in which the publication may supply the hit.
///
/// The same holds where the cut could hold a plain publication as well,
/// which T0 covered: the hit does not read it, and T1's attempt that cannot
/// supply the hit does not let it stand for the captured one. Where T0
/// covered the witnessed publication itself, a retry of T0 behind the
/// capture stands where it could explain the hit. The label is then read
/// twice beside a witness, and A is undecided, whether or not T1's attempt
/// can supply the hit.
#[test]
fn a_publication_that_cannot_supply_a_hit_does_not_explain_it() {
    use super::outcome::VisibilityCause;
    fn overlapped(s: &mut Script, sample: u64) {
        restore_c(s);
        let lookup = s.begin_lookup(K, ClockSample::Seconds(1));
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(3);
        publication.set_clock(ClockSample::Seconds(sample));
        s.end_lookup(lookup, HIT, Some(A));
        s.close_custody(publication, TIMED_OUT);
    }
    fn covered(s: &mut Script, version: u64) {
        restore_c(s);
        attempt(s, 3, None);
        invalidate_version(s, version, ACK);
        hit_at(s, 1);
    }
    fn dated(s: &mut Script, seconds: u64) {
        restore_c(s);
        attempt(s, 3, Some(5));
        hit_at(s, seconds);
    }
    fn read_twice(s: &mut Script) {
        dated(s, 1);
        hit_at(s, 2);
    }
    fn of_b(s: &mut Script) {
        s.publish(K, B, BODY);
        hit(s, K, B);
    }
    let read = Due::LiveOnly(ActionKind::Lookup);
    let hits: [(&str, Rows, Rows, Due); 13] = [
        ("past its deadline", OMITS, |s| dated(s, 5), read),
        ("ahead of its deadline", OMITS, |s| dated(s, 4), Due::Passes),
        ("sampled behind the hit", OMITS, |s| overlapped(s, 2), read),
        (
            "sampled with the hit",
            OMITS,
            |s| overlapped(s, 1),
            Due::Passes,
        ),
        ("covered ahead of the hit", OMITS, |s| covered(s, 3), read),
        (
            "beside a cover of version four",
            OMITS,
            |s| covered(s, 4),
            Due::Passes,
        ),
        ("a hit in T0", |s| hit_at(s, 1), |s| dated(s, 1), read),
        (
            "an eviction in T0",
            |s| s.evict(K, A),
            |s| dated(s, 1),
            read,
        ),
        (
            "an expiry in T0",
            |s| s.expire(K, A, 5),
            |s| dated(s, 1),
            read,
        ),
        (
            "a visibility end in T0",
            |s| s.ended(K, A, VisibilityCause::Eviction),
            |s| dated(s, 1),
            read,
        ),
        ("a hit of B in T0", of_b, |s| dated(s, 1), Due::Passes),
        ("no use in T0", OMITS, |s| dated(s, 1), Due::Passes),
        ("two hits, no use in T0", OMITS, read_twice, Due::Passes),
    ];
    for (case, t0, t1, due) in hits {
        judges(case, &live_only_beside_c(t0, t1), due);
    }
    for (sample, uncovered) in [(2, read), (1, Due::Passes)] {
        let overlapped = |s: &mut Script| {
            let lookup = s.begin_lookup(K, ClockSample::Seconds(1));
            let mut publication = s.begin_publish(K, A, BODY, None);
            publication.set_version(3);
            publication.set_clock(ClockSample::Seconds(sample));
            s.end_lookup(lookup, HIT, Some(A));
            s.close_custody(publication, TIMED_OUT);
        };
        let plain = |s: &mut Script| invalidate_version(s, 2, ACK);
        let history = witnessed_beside(&[2], plain, overlapped);
        let case = format!("beside a covered publication, sampled at {sample}");
        judges(&case, &history, uncovered);
        let witnessed = |s: &mut Script| {
            invalidate_version(s, 1, ACK);
            attempt(s, 2, None);
        };
        let history = witnessed_beside(&[], witnessed, overlapped);
        judges(
            &format!("itself covered, sampled at {sample}"),
            &history,
            Due::Undecided,
        );
        // With no witness the label is read once: T1's attempt explains
        // the hit only where some legal order lands it.
        let mut s = Script::new();
        attempt(&mut s, 1, None);
        s.captured(RECOVERED, (K, A), super::tenure_golden::CUT, (0, 1));
        witnessed(&mut s);
        let tenure = Some(super::tenure_golden::T1);
        s.activate(RECOVERED, tenure, Some(super::tenure_golden::CUT));
        overlapped(&mut s);
        let case = format!("no witness, itself covered, sampled at {sample}");
        let due = if sample == 2 { Due::Lost } else { Due::Passes };
        judges(&case, &s.finish(), due);
    }
}

/// What explains two labels of one key holds in one legal order.
///
/// The cut captured A and B of K, each from one witnessed publication. T1
/// attempts A at version three and B at version four with a deadline at
/// second 100, and reads B. A timed-out cover follows, B's visibility ends by
/// expiry ahead of its deadline, and T1 reads A. T1's attempt at B explains
/// the reading of B only where the cover landed ahead of the early end. A
/// cover of versions three and four then takes T1's attempt at A out, and
/// the reading of A is the live-only member's. With that cover refused the
/// end is the live-only B's. Without the end, with a cover of version four
/// alone, and with a second attempt at A that the cover leaves, one order
/// explains both. B's early end asks the same of the cover where T1 never
/// reads B.
///
/// The same holds where the tenure restores A, which T0 attempted at version
/// three without the witness as well, and where T1 dropped the cut and the
/// tenure behind it reads both.
///
/// It holds as well where no attempt at A carries the witness. The restore of
/// A shows that version three stands uncovered, since the cut can hold no
/// other. A retry that T0 made behind the capture was refused, and it does
/// not explain the restore in its place. One that T0 made ahead of the
/// capture can. With no retry the reading of B fails by itself. With a cover
/// of version four alone, and with A restored ahead of the cover, one order
/// explains both.
#[test]
fn two_labels_of_one_key_are_explained_in_one_legal_order() {
    use super::outcome::{LoadCause, VisibilityCause};
    use super::tenure_golden::{CUT, T1, T2};
    let live_only = "a recovery restored a live-only entry";
    fn reads_b(s: &mut Script) {
        attempt_of_b(s, 4, Some(100));
        let read = s.begin_lookup(K, ClockSample::Seconds(1));
        s.end_lookup(read, HIT, Some(B));
    }
    fn may_cover(s: &mut Script, lo: u64, hi: u64) {
        let mut cover = s.begin_invalidate(K);
        cover.set_covers(Cover::Range { lo, hi });
        s.close_custody(cover, TIMED_OUT);
    }
    fn ends_b(s: &mut Script) {
        s.ended(K, B, VisibilityCause::Expiry);
    }
    const OF_A: Rows = |s| attempt(s, 3, None);
    const EITHER: Rows = |s| {
        may_cover(s, 3, 4);
        ends_b(s);
    };
    const NO_END: Rows = |s| may_cover(s, 3, 4);
    const COVERS_B: Rows = |s| {
        may_cover(s, 4, 4);
        ends_b(s);
    };
    const TWICE: Rows = |s| {
        OF_A(s);
        attempt(s, 5, None);
    };
    let captured = |plain: Rows| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        plain(&mut s);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s
    };
    let cases = [
        ("a cover of both", OF_A, EITHER, true),
        ("no early end", OF_A, NO_END, false),
        ("a cover of B alone", OF_A, COVERS_B, false),
        ("a second attempt at A", TWICE, EITHER, false),
    ];
    for (case, of_a, behind, fails) in cases {
        let due = |kind| {
            if fails {
                Due::LiveOnly(kind)
            } else {
                Due::Passes
            }
        };
        let reads = |s: &mut Script| {
            of_a(s);
            reads_b(s);
            behind(s);
            hit_at(s, 1);
        };
        let mut s = captured(OMITS);
        reads(&mut s);
        let used = due(ActionKind::Lookup);
        judges(&format!("{case}, both read"), &s.finish(), used);

        let mut s = captured(of_a);
        reads_b(&mut s);
        behind(&mut s);
        RESTORES(&mut s);
        let restored = due(ActionKind::Restore);
        judges(&format!("{case}, A restored"), &s.finish(), restored);

        let mut s = captured(OMITS);
        s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        s.activate(RECOVERED, Some(T2), None);
        reads(&mut s);
        let history = s.finish();
        let read = (history.rows().iter()).rfind(|row| row.label == Some(A));
        let revived = "a recovery-safe exclusion was revived after restart";
        let failed = match check(&history) {
            Verdict::Pass(_) => None,
            Verdict::Violation(failed) => Some((failed.rule.text(), failed.op)),
            verdict @ Verdict::Inconclusive(_) => panic!("{case}, dropped: {verdict:?}"),
        };
        let expected = fails.then(|| (revived, read.expect("the hit of A").op));
        assert_eq!(failed, expected, "{case}, dropped");
    }
    let mut s = captured(OMITS);
    OF_A(&mut s);
    attempt_of_b(&mut s, 4, Some(100));
    EITHER(&mut s);
    hit_at(&mut s, 1);
    let read = Due::LiveOnly(ActionKind::Lookup);
    judges("a cover of both, B ended and never read", &s.finish(), read);

    const RETRIES_A: Rows = |s| attempt(s, 6, None);
    let read = Some((ActionKind::Lookup, Some(B)));
    // Where A is retried behind the capture, B's timed-out attempt stands
    // between A's two attempts, and the reading at it refuses the first:
    // the key is undecided (`parts`), also where a pass is due.
    for (case, ahead, behind, covers, due, parts) in [
        (
            "a retry behind the capture",
            OMITS,
            RETRIES_A,
            EITHER,
            None,
            true,
        ),
        ("no retry", OMITS, OMITS, EITHER, read, false),
        ("a retry ahead of it", RETRIES_A, OMITS, EITHER, None, false),
        ("a cover of B alone", OMITS, RETRIES_A, COVERS_B, None, true),
    ] {
        for restores_first in [false, true] {
            let mut s = Script::new();
            OF_A(&mut s);
            ahead(&mut s);
            s.untrusted_next(K);
            attempt_of_b(&mut s, 2, None);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            s.captured(RECOVERED, (K, B), CUT, (0, 2));
            behind(&mut s);
            s.activate(RECOVERED, Some(T1), Some(CUT));
            if restores_first {
                RESTORES(&mut s);
            }
            reads_b(&mut s);
            covers(&mut s);
            if !restores_first {
                RESTORES(&mut s);
            }
            let history = s.finish();
            let case = format!("no witness of A, {case}, A restored first {restores_first}");
            let failed = match check(&history) {
                Verdict::Pass(_) => None,
                Verdict::Violation(failed) => {
                    assert_eq!(failed.rule.text(), live_only, "{case}");
                    let row = history.rows().iter().rfind(|row| row.op == failed.op);
                    row.map(|row| (row.kind, row.label))
                }
                Verdict::Inconclusive(Inconclusive::Republished { op }) => {
                    // A's retry may have landed behind B's timed-out
                    // attempt, which may have superseded the first one.
                    let capture = (history.rows().iter())
                        .find(|row| row.kind == ActionKind::Captured && row.label == Some(A));
                    assert_eq!(Some(op), capture.map(|row| row.op), "{case}");
                    assert!(parts, "{case}");
                    continue;
                }
                verdict @ Verdict::Inconclusive(_) => panic!("{case}: {verdict:?}"),
            };
            assert!(!parts, "{case}");
            assert_eq!(failed, due.filter(|_| !restores_first), "{case}");
        }
    }

    // No attempt at A that the cut can hold lands beside its cover, and
    // T0's retry behind the capture stands where it could explain the
    // restore. A is then read twice beside a witness, and K is undecided.
    let mut s = Script::new();
    witnessed_attempt(&mut s, None);
    s.untrusted_next(K);
    attempt_of_b(&mut s, 2, None);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, B), CUT, (0, 2));
    invalidate_version(&mut s, 1, ACK);
    attempt(&mut s, 3, None);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    RESTORES(&mut s);
    reads_b(&mut s);
    judges(
        "A restored, its one attempt covered ahead of a retry",
        &s.finish(),
        Due::Undecided,
    );
}

/// A label whose every visibility end is excused joins the other labels of
/// its key in one legal order.
///
/// The cut captured A and B of K, each from one witnessed publication, so
/// both are live-only. T1 retries A at version three, a cover of versions
/// two and three follows, B ends by expiry, and T1 reads A. The end of B
/// reports the cover only where the cover landed, and the cover then took
/// the retry of A out ahead of the hit, which is the live-only A's. With the
/// cover refused the end selected the live-only B. So the history fails
/// whichever way a timed-out cover went, at the later of the two rows. It
/// fails at the hit with the cover acknowledged, and at the end with no
/// cover. An acknowledged cover that opens ahead of the end and closes
/// behind the hit took hold ahead of the end where the end reports it, so it
/// stands ahead of the hit as well, and the hit fails.
///
/// A cover of version two alone leaves the retry, so one order lands the
/// cover and the retry, and the history passes with no member in its
/// account. So it does where such a cover follows a timed-out cover of both:
/// the end may report the second with the first refused. It passes as well
/// without the end of B, where no row asks for the cover, and without the
/// hit of A, where no row asks for the retry.
///
/// In the second form T0 attempts A at version three without the witness as
/// well, and T1 restores A in place of the retry and the hit. The restore
/// stands on version three, which the cover of both takes out where the end
/// of B reports it: the history fails at the restore. With a cover of
/// version two alone, and with no end of B, it passes.
#[test]
fn an_excused_end_joins_the_use_of_another_label_in_one_legal_order() {
    use super::outcome::VisibilityCause;
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1};
    let live_only = "a recovery restored a live-only entry";
    let both = Cover::Range { lo: 2, hi: 3 };
    let of_b = Cover::Range { lo: 2, hi: 2 };
    // The history where T1 restores A (`restored`) or retries and reads it,
    // with the cover closed ahead of the end of B or behind the use of A
    // (`across`), and with a timed-out cover of B's version alone behind it
    // (`spare`).
    let history = |restored: bool, cover: Option<(Cover, Outcome, bool)>, spare, ends, uses| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        if restored {
            attempt(&mut s, 3, None);
        }
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if !restored {
            attempt(&mut s, 3, None);
        }
        let close = |s: &mut Script, cover: Open, outcome: Outcome| {
            if outcome == ACK {
                s.close(cover, Some(ACK));
            } else {
                s.close_custody(cover, outcome);
            }
        };
        let mut open = None;
        if let Some((covers, outcome, across)) = cover {
            let mut invalidation = s.begin_invalidate(K);
            invalidation.set_covers(covers);
            if across {
                open = Some((invalidation, outcome));
            } else {
                close(&mut s, invalidation, outcome);
            }
        }
        if spare {
            invalidate_version(&mut s, 2, TIMED_OUT);
        }
        if ends {
            s.ended(K, B, VisibilityCause::Expiry);
        }
        if uses && restored {
            s.restore(K, A, CUT);
        } else if uses {
            let read = s.begin_lookup(K, ClockSample::Seconds(1));
            s.end_lookup(read, HIT, Some(A));
        }
        if let Some((invalidation, outcome)) = open {
            close(&mut s, invalidation, outcome);
        }
        s.finish()
    };
    let hit = Some(ActionKind::Lookup);
    let end = Some(ActionKind::VisibilityEnded);
    let restore = Some(ActionKind::Restore);
    let timed = |covers| Some((covers, TIMED_OUT, false));
    let acked = |covers| Some((covers, ACK, false));
    let across = |covers| Some((covers, ACK, true));
    let cases = [
        (
            "a timed-out cover of both",
            false,
            timed(both),
            true,
            true,
            hit,
        ),
        (
            "an acknowledged cover of both",
            false,
            acked(both),
            true,
            true,
            hit,
        ),
        ("no cover", false, None, true, true, end),
        (
            "a cover of both across the end and the hit",
            false,
            across(both),
            true,
            true,
            hit,
        ),
        (
            "a timed-out cover of B alone",
            false,
            timed(of_b),
            true,
            true,
            None,
        ),
        ("no end of B", false, timed(both), false, true, None),
        ("no hit of A", false, timed(both), true, false, None),
        (
            "A restored behind a timed-out cover of both",
            true,
            timed(both),
            true,
            true,
            restore,
        ),
        (
            "A restored behind a timed-out cover of B alone",
            true,
            timed(of_b),
            true,
            true,
            None,
        ),
        (
            "A restored, no end of B",
            true,
            timed(both),
            false,
            true,
            None,
        ),
    ];
    let judged = |case: &str, history: &History, shown: Option<ActionKind>| {
        let told = |verdict: Verdict| match verdict {
            Verdict::Violation(failed) => (failed.rule.text(), failed.op),
            verdict => panic!("{case}: {verdict:?}"),
        };
        let failed = match check(history) {
            Verdict::Pass(_) => None,
            verdict => Some(told(verdict)),
        };
        let due = shown.map(|kind| {
            let row = history.rows().iter().rfind(|row| row.kind == kind);
            (live_only, row.expect("the row that shows the member").op)
        });
        assert_eq!(failed, due, "{case}");
        let account = preserved(history).map_err(told).map(|accounts| {
            let counts = accounts
                .iter()
                .map(|account| (account.members, account.served));
            counts.collect::<Vec<_>>()
        });
        assert_eq!(
            account,
            due.map_or(Ok(vec![(0, 0)]), Err),
            "{case}, the account"
        );
    };
    for (case, restored, cover, ends, uses, shown) in cases {
        judged(case, &history(restored, cover, false, ends, uses), shown);
    }
    let spared = history(false, timed(both), true, true, true);
    judged(
        "a timed-out cover of both, then one of B alone",
        &spared,
        None,
    );
}

/// An end by eviction that counts as the recovery's refusal joins the other
/// labels of its key in one legal order as well.
///
/// The cut captured A and B of K, each from one witnessed publication, and
/// T1 reads A behind a publication of A at version three. Where T1 restores
/// nothing, an end of B by eviction is the recovery's refusal of B. It
/// shares no row with the publication that supplies the hit, so one order
/// holds both, and the history passes. It passes as well with a timed-out
/// cover of versions two and three ahead of the end: one order refuses the
/// cover, evicts B and lands the publication.
///
/// In the second form the cut captured C of another key too. T1 restores C
/// and serves it while the end of B is open, and the timed-out cover of both
/// versions stands ahead of the end. Where the publication of A is made
/// ahead of the cover, one order refuses the cover and evicts B ahead of the
/// restore, so the history passes. Where A's fill is made ahead of the cover
/// and its publication behind the restore, no order holds both labels. With
/// the cover landed, the end reports it, and the cover took version three
/// from the fill, so the hit is the live-only A's. With the cover refused,
/// the eviction waited for the fill past the restore, so it selected the
/// live-only B. The history fails at the hit, the later of the two rows.
#[test]
fn a_refusal_by_eviction_joins_the_use_of_another_label_in_one_legal_order() {
    use super::outcome::VisibilityCause::Eviction;
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1};
    // The captures of A and of B, and of C where T1 restores it, behind
    // T1's activation from the cut.
    let captured = |with_c: bool| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        if with_c {
            s.publish(J, C, BODY);
            s.captured(RECOVERED, (J, C), CUT, (0, 3));
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s
    };
    let cover_both = |s: &mut Script| {
        let mut invalidation = s.begin_invalidate(K);
        invalidation.set_covers(Cover::Range { lo: 2, hi: 3 });
        s.close_custody(invalidation, TIMED_OUT);
    };
    // T1 restores nothing.
    let refused = |covered: bool| {
        let mut s = captured(false);
        attempt(&mut s, 3, None);
        if covered {
            cover_both(&mut s);
        }
        s.ended(K, B, Eviction);
        hit_at(&mut s, 1);
        s.finish()
    };
    // The end of B is open across T1's restore of C.
    let across = |filled_ahead: bool| {
        let mut s = captured(true);
        let fill = filled_ahead.then(|| s.fill(K, A, BODY));
        if fill.is_none() {
            attempt(&mut s, 3, None);
        }
        cover_both(&mut s);
        let end = s.begin_ended(K, B, Eviction);
        restore_c(&mut s);
        let served = s.lookup(J, HIT, Some(C));
        s.deliver(served, J, C, BODY, Outcome::Complete, bytes(J, C, BODY));
        if let Some(fill) = fill {
            let mut publication = s.open(fill, ActionKind::Publish, K, Some(A));
            publication.set_version(3);
            s.close_custody(publication, TIMED_OUT);
        }
        s.close(end, None);
        hit_at(&mut s, 1);
        s.finish()
    };
    let account = |history: &History| {
        let told = |verdict| match verdict {
            Verdict::Violation(failed) => (failed.rule.text(), failed.op),
            verdict => panic!("{verdict:?}"),
        };
        preserved(history).map_err(told).map(|accounts| {
            let counts = accounts
                .iter()
                .map(|account| (account.members, account.served));
            counts.collect::<Vec<_>>()
        })
    };
    let passes = [
        ("refused, no cover", refused(false), (0, 0)),
        ("refused, a timed-out cover of both", refused(true), (0, 0)),
        ("refused across the restore of C", across(false), (1, 1)),
    ];
    for (case, history, counts) in passes {
        judges(case, &history, Due::Passes);
        assert_eq!(account(&history), Ok(vec![counts]), "{case}, the account");
    }
    let held = across(true);
    let case = "held behind the restore of C by A's fill";
    judges(case, &held, Due::LiveOnly(ActionKind::Lookup));
    let hit =
        (held.rows().iter()).rfind(|row| row.kind == ActionKind::Lookup && row.label == Some(A));
    let shown = (
        "a recovery restored a live-only entry",
        hit.expect("the hit of A").op,
    );
    assert_eq!(account(&held), Err(shown), "{case}, the account");
}

/// A publication of the tenure explains the ends of a live-only label as an
/// order that excuses them does, and either joins the other label of its
/// key.
///
/// The cut captured A and B of K, each from one witnessed publication. T1
/// retries A at version three, a timed-out cover of versions two and three
/// follows, T1 attempts B at version four, B ends by a grace, and T1 reads
/// A. One order lands the cover, which excuses the end and takes the retry
/// out. Another refuses the cover and lands versions three and four: the end
/// selects version four, and the hit reads version three, which stays
/// eligible beside the later one. That order shows no entry of the cut, so
/// the history passes. It passes as well where T0 attempts A at version
/// three without the witness and T1 restores A in place of the retry and the
/// hit, with a cover of version three alone, which excuses no end, and with
/// no cover.
///
/// An end that the attempt cannot explain rests on the cover: an end by
/// expiry, since the attempt has no deadline and the cover leaves version
/// four out, and an end ahead of the attempt's invocation. Each fails at the
/// hit of A.
#[test]
fn a_publication_of_the_tenure_explains_an_excused_end_in_the_joint_order() {
    use super::outcome::VisibilityCause::{Expiry, GraceEnd};
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1};
    let both = Some(Cover::Range { lo: 2, hi: 3 });
    let of_a = Some(Cover::Range { lo: 3, hi: 3 });
    // The history where T1 restores A (`restored`) or retries and reads it,
    // with its attempt of B ahead of the end of B or behind it (`behind`).
    let history = |cover: Option<Cover>, cause, restored: bool, behind: bool| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        if restored {
            attempt(&mut s, 3, None);
        }
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if !restored {
            attempt(&mut s, 3, None);
        }
        if let Some(cover) = cover {
            let mut invalidation = s.begin_invalidate(K);
            invalidation.set_covers(cover);
            s.close_custody(invalidation, TIMED_OUT);
        }
        if !behind {
            attempt_of_b(&mut s, 4, None);
        }
        s.ended(K, B, cause);
        if behind {
            attempt_of_b(&mut s, 4, None);
        }
        if restored {
            s.restore(K, A, CUT);
        } else {
            hit_at(&mut s, 1);
        }
        s.finish()
    };
    let account = |history: &History| {
        let told = |verdict| match verdict {
            Verdict::Violation(failed) => (failed.rule.text(), failed.op),
            verdict => panic!("{verdict:?}"),
        };
        preserved(history).map_err(told).map(|accounts| {
            let counts = accounts
                .iter()
                .map(|account| (account.members, account.served));
            counts.collect::<Vec<_>>()
        })
    };
    let passes = [
        (
            "B attempted ahead of its end",
            history(both, GraceEnd, false, false),
        ),
        ("the same, A restored", history(both, GraceEnd, true, false)),
        (
            "a cover of version three alone",
            history(of_a, GraceEnd, false, false),
        ),
        ("no cover", history(None, GraceEnd, false, false)),
    ];
    for (case, history) in passes {
        judges(case, &history, Due::Passes);
        assert_eq!(account(&history), Ok(vec![(0, 0)]), "{case}, the account");
    }
    let fails = [
        ("B ended by expiry", history(both, Expiry, false, false)),
        (
            "B attempted behind its end",
            history(both, GraceEnd, false, true),
        ),
    ];
    for (case, history) in fails {
        judges(case, &history, Due::LiveOnly(ActionKind::Lookup));
        let hit = (history.rows().iter())
            .rfind(|row| row.kind == ActionKind::Lookup)
            .expect("the hit of A");
        let shown = ("a recovery restored a live-only entry", hit.op);
        assert_eq!(account(&history), Err(shown), "{case}, the account");
    }
}

/// A captured label that the tenure uses with no restore joins the other
/// label of its key in one legal order, as a restored one does.
///
/// T0 attempts A at version one with the witness and at version three
/// without it, and B at version two with the witness, and the cut captures
/// both. A owes nothing, since either attempt may be the cut's, and B is
/// live-only. T1 records a timed-out cover of versions two and three, an end
/// of B by expiry and a hit of A, and restores nothing. A label publishes
/// once. Where version three is A's, the hit needs the cover refused, and
/// the end then selected the live-only B. Where version one is A's, the hit
/// is the live-only A's. So the history fails at the hit.
///
/// With a cover of version two alone, one order lands it and version three,
/// and the history passes. It passes as well where T1 attempts A at version
/// five ahead of the cover of both: the cover lands, and the hit reads T1's
/// own A.
#[test]
fn a_use_with_no_restore_joins_the_excused_end_of_another_label() {
    use super::outcome::VisibilityCause::Expiry;
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1};
    let history = |cover: Cover, own: bool| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        attempt(&mut s, 3, None);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if own {
            attempt(&mut s, 5, None);
        }
        let mut invalidation = s.begin_invalidate(K);
        invalidation.set_covers(cover);
        s.close_custody(invalidation, TIMED_OUT);
        s.ended(K, B, Expiry);
        hit_at(&mut s, 1);
        s.finish()
    };
    let account = |history: &History| {
        let told = |verdict| match verdict {
            Verdict::Violation(failed) => (failed.rule.text(), failed.op),
            verdict => panic!("{verdict:?}"),
        };
        preserved(history).map_err(told).map(|accounts| {
            let counts = accounts
                .iter()
                .map(|account| (account.members, account.served));
            counts.collect::<Vec<_>>()
        })
    };
    let both = Cover::Range { lo: 2, hi: 3 };
    let used = history(both, false);
    judges("a cover of both", &used, Due::LiveOnly(ActionKind::Lookup));
    let hit = (used.rows().iter()).rfind(|row| row.kind == ActionKind::Lookup);
    let shown = (
        "a recovery restored a live-only entry",
        hit.expect("the hit of A").op,
    );
    assert_eq!(account(&used), Err(shown), "a cover of both, the account");
    let passes = [
        (
            "a cover of version two alone",
            history(Cover::Range { lo: 2, hi: 2 }, false),
        ),
        ("A attempted by T1 as well", history(both, true)),
    ];
    for (case, history) in passes {
        judges(case, &history, Due::Passes);
        assert_eq!(account(&history), Ok(vec![(0, 0)]), "{case}, the account");
    }
}

/// The recovery's refusal of a captured label that owes nothing is no use of
/// it in the joint order.
///
/// The captures are those of the case above: A from a witnessed attempt at
/// version one and a plain one at version three, B from a witnessed attempt
/// at version two. T1 records a timed-out cover of versions two and three,
/// an end of B by expiry and an eviction of A. Where T1 restores nothing,
/// the eviction is the recovery's refusal: one order lands versions one and
/// two and the cover, the end reports the cover, and T1 refuses version one.
/// The history passes, also where an end of A by a grace follows and reports
/// the refusal.
///
/// Behind T1's restore of C the eviction selects a member. Version one is
/// the live-only A's, and version three needs the cover refused, which
/// leaves the end to select the live-only B. The history fails at the
/// eviction. With a cover of version two alone it passes: one order lands
/// the cover and version three, which T1 may hold and evict.
///
/// A restore of A behind the refusal stands on version three, as every
/// restore of the label does, so the order that refuses version one explains
/// nothing of it: the history fails at the restore.
#[test]
fn a_refusal_of_a_label_that_owes_nothing_is_no_use_of_it() {
    use super::outcome::VisibilityCause::{Expiry, GraceEnd};
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1};
    // The history where the eviction of A stands behind T1's restore of C
    // (`behind`), which T1 serves, or in a tenure that restores nothing but A
    // behind the eviction. `then` is what follows the eviction: a restore of
    // A, or an end of A by a grace.
    let history = |cover: Cover, behind: bool, then: Option<ActionKind>| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        attempt(&mut s, 3, None);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        if behind {
            s.publish(J, C, BODY);
            s.captured(RECOVERED, (J, C), CUT, (0, 3));
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if behind {
            restore_c(&mut s);
            let served = s.lookup(J, HIT, Some(C));
            s.deliver(served, J, C, BODY, Outcome::Complete, bytes(J, C, BODY));
        }
        let mut invalidation = s.begin_invalidate(K);
        invalidation.set_covers(cover);
        s.close_custody(invalidation, TIMED_OUT);
        s.ended(K, B, Expiry);
        s.evict(K, A);
        match then {
            Some(ActionKind::Restore) => {
                s.restore(K, A, CUT);
            }
            Some(_) => s.ended(K, A, GraceEnd),
            None => {}
        }
        s.finish()
    };
    let account = |history: &History| {
        let told = |verdict| match verdict {
            Verdict::Violation(failed) => (failed.rule.text(), failed.op),
            verdict => panic!("{verdict:?}"),
        };
        preserved(history).map_err(told).map(|accounts| {
            let counts = accounts
                .iter()
                .map(|account| (account.members, account.served));
            counts.collect::<Vec<_>>()
        })
    };
    let both = Cover::Range { lo: 2, hi: 3 };
    let of_b = Cover::Range { lo: 2, hi: 2 };
    let passes = [
        ("refused", history(both, false, None), (0, 0)),
        (
            "refused, then ended by a grace",
            history(both, false, Some(ActionKind::VisibilityEnded)),
            (0, 0),
        ),
        (
            "held, a cover of version two alone",
            history(of_b, true, None),
            (1, 1),
        ),
    ];
    for (case, history, counts) in passes {
        judges(case, &history, Due::Passes);
        assert_eq!(account(&history), Ok(vec![counts]), "{case}, the account");
    }
    let fails = [
        ("held", history(both, true, None), ActionKind::Evict),
        (
            "refused, then restored",
            history(both, false, Some(ActionKind::Restore)),
            ActionKind::Restore,
        ),
    ];
    for (case, history, kind) in fails {
        judges(case, &history, Due::LiveOnly(kind));
        let row = (history.rows().iter()).rfind(|row| row.kind == kind);
        let shown = (
            "a recovery restored a live-only entry",
            row.expect("the row that shows the member").op,
        );
        assert_eq!(account(&history), Err(shown), "{case}, the account");
    }
}

/// A key whose label is read twice beside a witness is undecided.
///
/// The key model lands a label once. Where the cut can hold a witnessed
/// publication of a captured label of K, and a captured label of K is
/// published again behind its capture, a row of that label names the cut's
/// publication in one reading and the later one in another, and no one
/// legal order holds both. The check then answers
/// `Inconclusive::Republished` at a capture of K, and the account answers
/// the same, whatever the rows of the activated tenure are. Each history
/// below is undecided; the table says what one legal order of both
/// readings would decide.
///
/// T0 attempts A at version one with the witness and at version three
/// without it, and B at version two with the witness, and the cut captures
/// them. In the first form T1 publishes A at version five, covers versions
/// two and three, ends B by expiry and restores A, and an acknowledged
/// cover of versions one to three and a hit of A follow. In the second form
/// T0 acknowledges a cover of version one and then A at version five behind
/// the capture of A, and T1 times out a cover, ends B by expiry and
/// restores A. The other forms hold A alone, with T0's or T1's second
/// publication at version five, and one holds C of another key.
///
/// | History | One legal order |
/// |---|---|
/// | first form, T1's publication timed out | fails at the restore: the end of B needs the cover that takes version three out |
/// | the same, acknowledged; up to the restore; the first cover acknowledged; no row of B | fails at the restore |
/// | the same, the first cover acknowledged and T1's publication timed out | fails at the restore |
/// | the same, acknowledged, no first cover | fails at the end of B |
/// | second form, with the witness | fails at the restore: no recovery holds version five |
/// | second form, without the witness | passes: the restore stands on version five |
/// | second form, with the witness, a cover of version two alone | passes |
/// | second form, without the witness, a cover of two to five, or of four and five | fails at the end of B |
/// | T0 publishes again with the witness, or T1 without it, omitted | passes: nothing can be restored |
/// | T0 publishes again with the witness, T1 restores, covers two and three, hits | fails at the restore |
/// | the same without the witness, or with no hit | passes |
/// | T0 covers two and three and publishes again with the witness, T1 hits | fails at the hit |
/// | the same without the witness | a loss |
/// | T0 publishes again without the witness and covers version five, omitted | passes |
/// | the same with the cover timed out and a hit of A by T0 behind it | a loss |
/// | the same with the hit ahead of the cover | passes |
/// | the same with the cover timed out, restored | passes |
/// | T0 publishes again without the witness, times out a cover of one to five, A ends by expiry, omitted | passes: the end proves the cover |
/// | T1 acknowledges version five with the witness and omits A, T2 restores A | fails: T1 owed version three |
/// | T1 attempts A at version five, covers versions one to three and restores A, with an end of B or without | fails at the restore: every version that the cut can hold is covered |
/// | T1 attempts A at version five, restores A, covers two and three, hits A; or attempts it behind the cover | passes: the restore is version three's and the hit version five's |
/// | A at version three and B with the witness, T1 attempts A at version five, restores A, times out a cover of two and three, ends B, hits A; or attempts A behind the cover | passes, by the same two |
/// | A at version three and B with the witness, T0 behind the captures attempts A at version five, times out a cover of two and three, hits and evicts A, T1 ends B | fails at the end of B: the hit is the cut's, so the cover did not land |
/// | A and B with the witness, T1 attempts A at version three, times out a cover of two and three and hits A, T2 activates from the same cut and ends B | fails at the end of B: the hit needs version three uncovered |
/// | A at version three alone, T0 behind the capture covers it and acknowledges version five with the witness, T1 hits A | fails at the hit: no load holds version five |
/// | A at version three, B with the witness and at version four without it, T1 acknowledges A at version five and restores both; or T0 covers version four | passes: the restore of B is version four's; fails at the restore of B behind the cover |
/// | A with the witness, which T0 covers, T1 acknowledges A at version five and restores A | fails at the restore: the cut holds version one alone, and it is covered |
/// | A with the witness, B acknowledged at version four, T1 acknowledges A at version five and omits B | a loss: B is required |
/// | A with the witness, T0 behind the capture opens a retry that samples a second of its tenure and times out in T1, T1 hits A | passes where the retry landed |
/// | A at version three and B with the witness, T0 publishes A again with the witness, T1 times out a cover of two and three, ends B, hits A | fails: the end of B needs the cover that takes version three from under the hit |
/// | C of another key, T0 publishes A again with the witness, T1 evicts A across its restore of C | passes: the eviction can be the recovery's refusal |
///
/// A restore of the second publication behind an acknowledged cover of it
/// fails by the key's own rule, which goes ahead. A restore fails in an
/// undecided key as well where every publication of its label below the
/// activated tenure carries the witness and the cut can hold one that
/// lands: B with the witness alone beside A that T1 acknowledges again, and
/// A with the witness alone that T1 acknowledges again ahead of its
/// restore. With no witness that the
/// cut can hold, a label that is published again is read as before: two
/// labels without it, each acknowledged again behind the capture and
/// restored, pass. With no second publication the forms are decided: the
/// first fails at the restore, with its cover timed out or acknowledged,
/// and the second fails at the end of B. The first form up to the restore
/// is decided too, with T1's publication timed out: version three lands
/// there, and no use follows that the publication could explain. Beside an
/// acknowledged cover two activations of one cut are undecided: the cover
/// rules T1's attempt at version three out in either order of T0's
/// attempts, so a failure is due at T1's hit, and the reading at T0's
/// timed-out attempt at B leaves it open.
/// An acknowledged publication with the witness leaves the key decided
/// where no row of T1 names the label and where T1 made it itself, and with
/// no witness a pair that the joint order gives up passes as before. A
/// retry behind the capture whose sample fits no clock of its tenure lands
/// nowhere, so the label is read once and T1's hit is a live-only read.
#[test]
fn a_key_whose_label_is_read_twice_beside_a_witness_is_undecided() {
    use super::outcome::VisibilityCause::Expiry;
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1, T2};
    fn closes(s: &mut Script, open: Open, outcome: Outcome) {
        if outcome == ACK {
            s.close(open, Some(ACK));
        } else {
            s.close_custody(open, outcome);
        }
    }
    fn covers(s: &mut Script, (lo, hi): (u64, u64), outcome: Outcome) {
        let mut invalidation = s.begin_invalidate(K);
        invalidation.set_covers(Cover::Range { lo, hi });
        closes(s, invalidation, outcome);
    }
    // A publication of A at version five, with the witness where `witnessed`.
    fn again(s: &mut Script, witnessed: bool, outcome: Outcome) {
        if witnessed {
            s.untrusted_next(K);
        }
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(5);
        closes(s, publication, outcome);
    }
    // The first form with T1's publication of A closed as `own` where it
    // stands, its first cover as `first`, the later cover and the hit where
    // `read`, and the rows of B where `with_b`.
    let above = |own: Option<Outcome>, first: Option<Outcome>, read: bool, with_b: bool| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        attempt(&mut s, 3, None);
        if with_b {
            s.untrusted_next(K);
            attempt_of_b(&mut s, 2, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if with_b {
            s.captured(RECOVERED, (K, B), CUT, (0, 2));
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if let Some(own) = own {
            again(&mut s, false, own);
        }
        if let Some(first) = first {
            covers(&mut s, (2, 3), first);
        }
        if with_b {
            s.ended(K, B, Expiry);
        }
        s.restore(K, A, CUT);
        if read {
            covers(&mut s, (1, 3), ACK);
            hit_at(&mut s, 1);
        }
        s.finish()
    };
    // The second form with T0's publication behind the capture of A, with
    // the witness or without it, and T1's cover as `cover`.
    let behind = |second: Option<bool>, cover: (u64, u64)| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, (1, 1), ACK);
        if let Some(witnessed) = second {
            again(&mut s, witnessed, ACK);
        }
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        covers(&mut s, cover, TIMED_OUT);
        s.ended(K, B, Expiry);
        s.restore(K, A, CUT);
        s.finish()
    };
    // T1's attempt of A, an acknowledged cover of every version that the
    // cut can hold, and the restore of A, behind an end of B where `with_b`.
    let covered_at_the_restore = |with_b: bool| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        attempt(&mut s, 3, None);
        if with_b {
            s.untrusted_next(K);
            attempt_of_b(&mut s, 2, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if with_b {
            s.captured(RECOVERED, (K, B), CUT, (0, 2));
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        again(&mut s, false, TIMED_OUT);
        covers(&mut s, (1, 3), ACK);
        if with_b {
            s.ended(K, B, Expiry);
        }
        s.restore(K, A, CUT);
        s.finish()
    };
    // A at version three and B with the witness. T1 attempts A at version
    // five ahead of its restore of A or behind the cover, times out a cover
    // of two and three, ends B and hits A.
    let restored_and_read = |behind: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if !behind {
            again(&mut s, false, TIMED_OUT);
        }
        s.restore(K, A, CUT);
        covers(&mut s, (2, 3), TIMED_OUT);
        if behind {
            again(&mut s, false, TIMED_OUT);
        }
        s.ended(K, B, Expiry);
        hit_at(&mut s, 1);
        s.finish()
    };
    // The same cut. T0 attempts A at version five behind the captures,
    // times out a cover of two and three, hits A and evicts it, and T1 ends
    // B.
    let read_by_t0 = {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        again(&mut s, false, TIMED_OUT);
        covers(&mut s, (2, 3), TIMED_OUT);
        hit_at(&mut s, 1);
        s.evict(K, A);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.ended(K, B, Expiry);
        s.finish()
    };
    // A and B with the witness. T1 attempts A at version three, closes a
    // cover of two and three as `cover` and hits A; T2 activates from the
    // same cut and ends B.
    let activated_twice = |cover: Outcome| {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        attempt(&mut s, 3, None);
        covers(&mut s, (2, 3), cover);
        hit_at(&mut s, 1);
        s.activate(RECOVERED, Some(T2), Some(CUT));
        s.ended(K, B, Expiry);
        s.finish()
    };
    // A at version three and B with the witness, and B at version four
    // without it where `plain` holds one, which T0 covers behind the
    // captures where it holds `true`. T1 acknowledges A at version five and
    // restores both.
    let both_restored = |plain: Option<bool>| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        if plain.is_some() {
            attempt_of_b(&mut s, 4, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        if plain == Some(true) {
            covers(&mut s, (4, 4), ACK);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        again(&mut s, false, ACK);
        s.restore(K, A, CUT);
        s.restore(K, B, CUT);
        s.finish()
    };
    // A at version three alone, which T0 covers behind the capture. T0
    // there, or T1 where `own`, acknowledges version five with the witness,
    // and T1 hits A where `read`.
    let unloadable = |own: bool, read: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, (3, 3), ACK);
        if !own {
            again(&mut s, true, ACK);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if own {
            again(&mut s, true, ACK);
        }
        if read {
            hit_at(&mut s, 1);
        }
        s.finish()
    };
    let hidden = {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        let mut publication = s.begin_publish(K, B, BODY, None);
        publication.set_version(4);
        s.close(publication, Some(ACK));
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        again(&mut s, false, ACK);
        s.finish()
    };
    // A with the witness, and a publication of C that samples second five.
    // T0 opens a retry of A behind the capture that samples `seconds` and
    // times out in T1, which hits A, or acknowledges A at version five and
    // restores A where `restored`.
    let retried = |seconds: u64, restored: bool| {
        let mut s = Script::new();
        let mut other = s.begin_publish(J, C, BODY, None);
        other.set_clock(ClockSample::Seconds(5));
        s.close_custody(other, TIMED_OUT);
        witnessed_attempt(&mut s, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let mut retry = s.begin_publish(K, A, BODY, None);
        retry.set_version(2);
        retry.set_clock(ClockSample::Seconds(seconds));
        retry.set_target(Place::AtLeast(Tenure::INITIAL));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.close_custody(retry, TIMED_OUT);
        if restored {
            again(&mut s, false, ACK);
            s.restore(K, A, CUT);
        } else {
            hit_at(&mut s, 1);
        }
        s.finish()
    };
    let between = {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        again(&mut s, true, ACK);
        s.activate(RECOVERED, Some(T2), Some(CUT));
        s.restore(K, A, CUT);
        s.finish()
    };
    let used = {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        again(&mut s, true, ACK);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        covers(&mut s, (2, 3), TIMED_OUT);
        s.ended(K, B, Expiry);
        hit_at(&mut s, 1);
        s.finish()
    };
    let refused = live_only_beside_c(
        |s| again(s, true, ACK),
        |s| {
            let eviction = s.begin_evict(K, A);
            restore_c(s);
            s.close(eviction, None);
        },
    );
    let restores = |s: &mut Script| {
        s.restore(K, A, CUT);
    };
    let restores_and_reads = |s: &mut Script, hit: bool| {
        s.restore(K, A, CUT);
        covers(s, (2, 3), ACK);
        if hit {
            hit_at(s, 1);
        }
    };
    let covered_then = |s: &mut Script, witnessed: bool| {
        covers(s, (2, 3), ACK);
        again(s, witnessed, ACK);
    };
    let then_covered = |s: &mut Script, cover: Outcome, hit: Option<bool>| {
        again(s, false, ACK);
        if hit == Some(false) {
            hit_at(s, 1);
        }
        covers(s, (5, 5), cover);
        if hit == Some(true) {
            hit_at(s, 1);
        }
    };
    let undecided = [
        ("S", above(Some(TIMED_OUT), Some(TIMED_OUT), true, true)),
        (
            "S, acknowledged",
            above(Some(ACK), Some(TIMED_OUT), true, true),
        ),
        (
            "S, acknowledged, up to the restore",
            above(Some(ACK), Some(TIMED_OUT), false, true),
        ),
        (
            "S, acknowledged, the first cover acknowledged",
            above(Some(ACK), Some(ACK), true, true),
        ),
        (
            "S, acknowledged, the first cover acknowledged, no row of B",
            above(Some(ACK), Some(ACK), true, false),
        ),
        (
            "S, the first cover acknowledged",
            above(Some(TIMED_OUT), Some(ACK), true, true),
        ),
        (
            "S, acknowledged, no first cover",
            above(Some(ACK), None, true, true),
        ),
        ("P", behind(Some(true), (2, 3))),
        ("P, without the witness", behind(Some(false), (2, 3))),
        ("P, a cover of version two", behind(Some(true), (2, 2))),
        (
            "P, without the witness, a cover of two to five",
            behind(Some(false), (2, 5)),
        ),
        (
            "P, without the witness, a cover of four and five",
            behind(Some(false), (4, 5)),
        ),
        (
            "T0 again with the witness, omitted",
            witnessed_beside(&[], |s| again(s, true, ACK), OMITS),
        ),
        (
            "T1 again, omitted",
            witnessed_beside(&[], OMITS, |s| again(s, false, ACK)),
        ),
        (
            "T0 again with the witness, restored, covered, read",
            witnessed_beside(
                &[3],
                |s| again(s, true, ACK),
                |s| restores_and_reads(s, true),
            ),
        ),
        (
            "T0 again without the witness, restored, covered, read",
            witnessed_beside(
                &[3],
                |s| again(s, false, ACK),
                |s| restores_and_reads(s, true),
            ),
        ),
        (
            "T0 again with the witness, restored, covered",
            witnessed_beside(
                &[3],
                |s| again(s, true, ACK),
                |s| restores_and_reads(s, false),
            ),
        ),
        (
            "covered, T0 again with the witness, read",
            witnessed_beside(&[3], |s| covered_then(s, true), |s| hit_at(s, 1)),
        ),
        (
            "covered, T0 again without the witness, read",
            witnessed_beside(&[3], |s| covered_then(s, false), |s| hit_at(s, 1)),
        ),
        (
            "T0 again without the witness, then covered, omitted",
            witnessed_beside(&[], |s| then_covered(s, ACK, None), OMITS),
        ),
        (
            "T0 again without the witness, then may be covered, omitted",
            witnessed_beside(&[], |s| then_covered(s, TIMED_OUT, None), OMITS),
        ),
        (
            "T0 again without the witness, may be covered, read behind the cover",
            witnessed_beside(&[], |s| then_covered(s, TIMED_OUT, Some(true)), OMITS),
        ),
        (
            "T0 again without the witness, read, then may be covered",
            witnessed_beside(&[], |s| then_covered(s, TIMED_OUT, Some(false)), OMITS),
        ),
        (
            "T0 again without the witness, may be covered, restored",
            witnessed_beside(&[], |s| then_covered(s, TIMED_OUT, None), restores),
        ),
        (
            "T0 again without the witness, an end that proves a cover",
            witnessed_beside(
                &[3],
                |s| {
                    again(s, false, ACK);
                    covers(s, (1, 5), TIMED_OUT);
                    s.ended(K, A, Expiry);
                },
                OMITS,
            ),
        ),
        ("a tenure between publishes again", between),
        (
            "a restore behind a cover of every version of the cut",
            covered_at_the_restore(false),
        ),
        (
            "a restore behind a cover of every version of the cut, B ended",
            covered_at_the_restore(true),
        ),
        (
            "T1 attempts, restores, covers, reads",
            witnessed_beside(&[3], OMITS, |s| {
                again(s, false, TIMED_OUT);
                restores_and_reads(s, true);
            }),
        ),
        (
            "T1 restores, covers, attempts, reads",
            witnessed_beside(&[3], OMITS, |s| {
                restores_and_reads(s, false);
                again(s, false, TIMED_OUT);
                hit_at(s, 1);
            }),
        ),
        (
            "beside B's witness, T1 attempts, restores, may cover, reads",
            restored_and_read(false),
        ),
        (
            "beside B's witness, T1 restores, may cover, attempts, reads",
            restored_and_read(true),
        ),
        (
            "beside B's witness, T0 attempts again and reads",
            read_by_t0,
        ),
        ("two activations", activated_twice(TIMED_OUT)),
        (
            "an acknowledged publication that no load holds",
            unloadable(false, true),
        ),
        (
            "B restored beside a plain publication of it",
            both_restored(Some(false)),
        ),
        (
            "B restored beside a covered plain publication of it",
            both_restored(Some(true)),
        ),
        (
            "A with a covered witness, acknowledged again by T1, restored",
            witnessed_beside(
                &[],
                |s| covers(s, (1, 1), ACK),
                |s| {
                    again(s, false, ACK);
                    restores(s);
                },
            ),
        ),
        ("an omission of the key's other label", hidden),
        (
            "a retry behind the capture whose sample fits",
            retried(5, false),
        ),
        ("a used label beside the other's witness", used),
        ("an eviction across the restore of another key", refused),
    ];
    for (case, history) in &undecided {
        judges(case, history, Due::Undecided);
    }
    let covered = witnessed_beside(&[], |s| then_covered(s, ACK, None), restores);
    let Verdict::Violation(failed) = check(&covered) else {
        panic!("a restore of a covered publication is no failure");
    };
    assert_eq!(failed.obligation, Obligation::History);
    assert_eq!(
        failed.rule.text(),
        "a recorded restore of a covered version"
    );
    // No witness that the cut can hold: both labels plain, both acknowledged
    // again behind the capture, both restored.
    let plain = {
        let mut s = Script::new();
        attempt(&mut s, 1, None);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        again(&mut s, false, ACK);
        let mut publication = s.begin_publish(K, B, BODY, None);
        publication.set_version(6);
        s.close(publication, Some(ACK));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        s.restore(K, B, CUT);
        s.finish()
    };
    judges("no witness, both published again", &plain, Due::Passes);
    // No witness, and a pair that the joint order gives up: version three
    // is covered under the hit, which T1's attempt explains.
    let given_up = {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        again(&mut s, false, TIMED_OUT);
        s.restore(K, A, CUT);
        s.restore(K, B, CUT);
        covers(&mut s, (3, 3), ACK);
        hit_at(&mut s, 1);
        s.finish()
    };
    judges("no witness, a pair given up", &given_up, Due::Passes);
    // The acknowledged publication with the witness is asked for where the
    // activated tenure names the label and the publication stands below it.
    for (case, history) in [
        ("no row of T1 names the label", unloadable(false, false)),
        (
            "T1's own publication with the witness",
            unloadable(true, true),
        ),
    ] {
        judges(case, &history, Due::Passes);
    }
    let shows = [
        // T1's attempt explains no row here, and version three lands.
        (
            "S up to the restore",
            above(Some(TIMED_OUT), Some(TIMED_OUT), false, true),
            (ActionKind::Restore, A),
        ),
        (
            "S with no publication of T1, up to the restore",
            above(None, Some(TIMED_OUT), false, true),
            (ActionKind::Restore, A),
        ),
        (
            "S with no publication of T1, the first cover acknowledged",
            above(None, Some(ACK), false, true),
            (ActionKind::Restore, A),
        ),
        (
            "P with no second publication",
            behind(None, (2, 3)),
            (ActionKind::VisibilityEnded, B),
        ),
        // The retry lands nowhere, so the label is read once.
        (
            "a retry behind the capture whose sample fits no clock",
            retried(1, false),
            (ActionKind::Lookup, A),
        ),
        // The same retry is no publication below the tenure, so the restore
        // fails as it does with no retry.
        (
            "a retry that fits no clock, acknowledged again by T1, restored",
            retried(1, true),
            (ActionKind::Restore, A),
        ),
        (
            "B with the witness alone, restored in an undecided key",
            both_restored(None),
            (ActionKind::Restore, B),
        ),
        (
            "A with the witness alone, acknowledged again by T1, restored",
            witnessed_beside(&[], OMITS, |s| {
                again(s, false, ACK);
                restores(s);
            }),
            (ActionKind::Restore, A),
        ),
    ];
    for (case, history, (kind, label)) in &shows {
        let row =
            (history.rows().iter()).rfind(|row| row.kind == *kind && row.label == Some(*label));
        let due = (
            "a recovery restored a live-only entry",
            row.expect("the row").op,
        );
        let told = |verdict| match verdict {
            Verdict::Violation(failed) => Some((failed.rule.text(), failed.op)),
            _ => None,
        };
        assert_eq!(told(check(history)), Some(due), "{case}");
        let account = preserved(history).map(|_| None).unwrap_or_else(told);
        assert_eq!(account, Some(due), "{case}, the account");
    }
    // T1's acknowledged cover rules its attempt at version three out, so
    // a failure is due at the hit. The reading at T0's timed-out attempt
    // at B refuses the witnessed attempt and leaves the key undecided.
    judges(
        "two activations beside an acknowledged cover",
        &activated_twice(ACK),
        Due::Undecided,
    );
}

/// A restore or a use of the activated tenure that stands on no publication
/// that the cut can hold, beside a publication that the cut cannot hold,
/// leaves the key undecided with any witness or none. Beside a witness of
/// the cut, so does a row of an earlier activated tenure that restores, uses
/// or ends a captured label of the key.
///
/// The restore: T0 attempts A at version one without the witness, the cut
/// captures A and T0 acknowledges a cover of version one. T1 publishes A at
/// version two and restores A, with a hit behind the restore or without.
/// The cut holds version one alone, which is covered in every order, and
/// the restore does not name version two. With the first publication
/// acknowledged, and with no second publication, the key's own rule fails
/// the restore. Where T0 makes the second publication behind the capture
/// without the witness, a recovery can hold it by the certified suffix and
/// the restore passes. With the witness no recovery can, and the restore
/// fails where that publication timed out: version one is covered for
/// certain and every later publication carries the witness. Acknowledged,
/// it leaves the key undecided ahead of that, and so does an attempt
/// without the witness behind it.
///
/// Two labels: T0 attempts A at version three, the cut captures A, T0
/// acknowledges an unversioned invalidation, attempts A at version five
/// with the witness and acknowledges B, and the cut captures B. T1 restores
/// and hits both, and the restore of A fails in the same way; where T1
/// restores B alone and hits both, the hit of A fails. Without the
/// invalidation version three lands and the history passes.
///
/// The use: T0 covers version three behind the capture, T1 attempts A at
/// version five with the witness, and T2 activates from the same cut and
/// hits A. No load of T2 holds T1's attempt. Acknowledged, the attempt
/// leaves the key undecided as well. Without the witness it may have landed
/// and explains the hit. Made by T0 behind the capture, with one
/// activation, nothing but it explains the hit, and no load holds it: the
/// hit fails as a use of a live-only entry, also where B's acknowledged
/// publication takes the entry out. Acknowledged there, it leaves the key
/// undecided, and with no attempt at all the key's own rule fails the hit.
///
/// Two activations beside a witness: the cut captures A at version three
/// and B at version two with the witness. T1 times out a cover of versions
/// two and three and restores A, behind an attempt of A at version five or
/// without one, and T2 ends B by expiry. Beside a witnessed version one of
/// A the same rows are undecided, and so are T1's cover and end of B with
/// T2's restore of A, where no label is published again. With every row of
/// the key in T2 the later of the restore and the end fails. Over two cuts,
/// T1 restores A from the first and attempts B with the witness, a second
/// cut captures both, and T2 activates from it and ends B. With B without
/// the witness the key is decided without T1's attempt of A, where B is
/// lost. Behind that attempt the key is undecided, where a loss of B at T2
/// is due: A was attempted again, and a point is asked for T2's omission
/// of it.
///
/// Something of the key must be open for two activations to read it in two
/// ways. With B's one attempt with the witness and A's one without it, T1's
/// restore of A and no row of A in T2, nothing is open and the omission is
/// a loss; with a second attempt of A, or a timed-out cover, the key is
/// undecided. An acknowledged A that T1 restores and a hit of B by T2 fail
/// as a live-only read, and behind a timed-out cover the key is undecided
/// and hides that read.
///
/// A capture that names no publication stands on nothing behind an
/// acknowledged invalidation with no version: T1 attempts A and restores
/// it, or attempts A with the witness and T2 hits A. With a cover of
/// versions the key's own rule fails the row, and with no invalidation the
/// restore passes and the hit of T2 is a loss.
///
/// A cover of T0 that only a row of T1 proves: T0 times out a cover of
/// versions one to three behind the capture of A at version one, T1
/// acknowledges B at version three with a deadline, ends B by expiry ahead
/// of it, attempts A at version seven and restores A. The end shows that
/// the cover landed. Without the end the restore passes.
///
/// A cover of the activated tenure beside a publication below it: T0
/// attempts A at version five with the witness behind the capture, and T1
/// acknowledges a cover of version one and restores A; or T1 makes the
/// attempt and restores A, and T2 acknowledges the cover and hits A. No
/// load holds the attempt and the tenure's own cover takes version one out.
/// With the attempt without the witness the key is undecided as well. The
/// attempt was made while version one stood, so by one reading it could
/// only be refused, and a restore behind the tenure's own acknowledged
/// cover stands on nothing else. The same holds
/// where T1 restores A ahead of its cover and T2 restores A from the same
/// cut.
///
/// Two cuts that hold different labels: T1 restores A from the first cut
/// behind an attempt of its own and a timed-out cover, attempts B with the
/// witness, and a second cut captures B alone; T2 activates from it and
/// ends B. Or the first cut captures B with the witness, T1 attempts A
/// with the witness, times out a cover, ends B and attempts A without the
/// witness, a second cut captures A alone, and T2 restores A. Or the
/// witness stands in the first cut alone: T1 times out a cover, ends B and
/// attempts A, a second cut captures A, and T2 attempts A, restores it and
/// hits it. In each an earlier activated tenure names a label that some cut
/// captured, and some cut of the key holds a witness. Without T1's witnessed
/// attempt of A the second history fails at T1's end of B, and with both
/// labels in one cut and one activation so does the third.
///
/// What excuses a missing restore supplies no use: T0 attempts A at
/// version three, the cut captures A, T0 acknowledges an invalidation with
/// no version and attempts A at version five with the witness. T1 hits A
/// and restores nothing. No load holds version five and nothing else
/// explains the hit, so it fails as a use of a live-only entry: with A's
/// row unit damaged, with no damage, behind B's acknowledged or timed-out
/// publication, behind both, and behind an end of A by a grace in T0. With
/// version three acknowledged the key's own rule fails the hit, and with no
/// hit or behind an attempt of T1's own the history passes. With the
/// attempt without the witness the key is undecided: the certified suffix
/// can hold that attempt, and no row shows that a load brought it. With no
/// invalidation version three lands and damage excuses its restore: a hit
/// is then undecided, unless T1's own attempt, which lands alone, can
/// supply it, as one invoked ahead of the hit's response can that no cover
/// of T1 takes out, and with no use the history passes.
///
/// Other rows of T1 behind T0's cover of version three, B's acknowledged
/// publication and the witnessed attempt. A recorded expiry fails as the
/// hit does. An eviction where T1 restores nothing has two readings: it
/// refuses the cut's entry, or it evicts a publication that the cut cannot
/// hold, and the entry is classed in both. Behind B's publication it is
/// owed nothing in both, and the history passes. Without B the reading
/// that records the eviction fails it and the other passes, so the key is
/// undecided, where a pass is due: the acknowledged cover took version
/// three out, and the eviction is the refusal of the witnessed attempt.
/// Behind T1's
/// restore of another key's entry the eviction shows the entry held, and
/// the key is undecided. With no attempt behind the capture the key's own
/// rule fails the eviction. Where the capture names no publication, the hit
/// fails behind a cover with no version, which takes out whatever the cut
/// captured, and is undecided behind a cover of versions. T1's own
/// acknowledged publication supplies its hit: the history passes behind
/// the covered version and the witnessed attempt, and where the capture
/// names no publication and B superseded the entry; without B that
/// omission is a loss. A publication of T1 without the witness supplies
/// T2's hit, and the history passes. T0's own behind the witnessed attempt
/// could supply T1's hit, and the key is undecided. With no
/// cover version three lands: T1's restore and hit of it pass, and so does
/// an eviction with no restore where damage excuses the entry. With no
/// witnessed attempt an eviction behind a timed-out cover of version three
/// stays the stale refusal of a required entry.
///
/// An eviction beside a publication that the cut cannot hold, where T1
/// restores nothing. In both readings a cancelled or timed-out
/// invalidation excuses the omission only where some legal order of the
/// rows as they stand lands it. The two readings agree where the entry is
/// required in both, and the eviction is the stale refusal: behind a
/// timed-out cover of versions three to five, or one with no version
/// behind the witnessed attempt, T0's or T1's own ahead of the eviction;
/// behind one with no version between the fill of the attempt and the
/// attempt, whose fill it ended where it landed, or open across an attempt
/// from an earlier fill, which it followed or whose fill it ended, also
/// where it opens ahead of version three or was acknowledged; where
/// an acknowledged cover took out what the timed-out cover left, T1's
/// cover of the one attempt, or T0's cover of one of two attempts beside a
/// timed-out cover that reaches the other; where a hit of the other label
/// stands behind the fill inside an invalidation with no version; behind
/// a timed-out cover that reaches an acknowledged attempt at version seven
/// as well, where a hit is a loss, also where only the clock places the
/// hit behind the cover; and with no cover at all. They agree where the
/// omission is excused in both, and the history passes: where an
/// acknowledged publication at version seven explains the eviction and no
/// timed-out cover reaches it, T0's behind a timed-out cover of three to
/// five or T1's own, or one filled and made inside an invalidation with no
/// version, behind a hit of the other label too; and where a cover of
/// three to five stands behind T1's eviction, or is open across it, T1's
/// own or T0's. Elsewhere they part, and the key is undecided. A pass is
/// due where one legal order takes the cut's version out and leaves a
/// publication for T1 to evict: beside a cover of version three, timed out
/// or acknowledged, beside two timed-out covers, beside an invalidation
/// with no version that the attempt was filled and made inside, beside two
/// witnessed attempts, beside a timed-out attempt at version seven without
/// the witness behind T0's cover or by T1, with a witnessed attempt or
/// with none, and where the capture names no publication behind a
/// timed-out invalidation with no version and an attempt. A use of A
/// that ended ahead of the invalidation's invocation, a hit or an expired
/// lookup by T0 or a restore by a tenure between, changes none of these:
/// it says nothing against a landing behind it. Neither does a use that
/// the invalidation overlaps, a hit or an expired lookup by T0 inside its
/// window or open across it: the landing can come behind the use's start.
/// Where a restore that would fail by itself stands beside such an
/// eviction, the key is undecided all the same. A
/// plain attempt
/// that ended ahead of T0's cover met
/// the cut's
/// version standing, and whether it could land is the question that the
/// module leaves open. A fill that holds the eviction behind the restore
/// of another key's entry leaves the key undecided as well. Where an
/// acknowledged cover takes the witnessed attempt out, version three
/// stands under the eviction: a timed-out cover of it took no hold, and
/// the eviction is the stale refusal, and with that cover acknowledged the
/// key's own rule fails the eviction. A plain
/// attempt of T0 that an acknowledged
/// cover of versions three to five takes out supplies nothing: behind it
/// and a witnessed attempt at version six, a hit or a restore by T1 fails,
/// with B's acknowledged publication, with damage and with neither. Under
/// a cover of version three alone, or one of versions three to five that
/// timed out, the plain attempt is not out for certain: it alone could
/// supply the hit, and the key is undecided. An acknowledged invalidation
/// with no version covers for certain only what every order places ahead
/// of it: a plain attempt that was filled and invoked inside it may stand,
/// and behind it and the witnessed attempt T1's restore is undecided, and
/// so is its hit behind B's acknowledged publication.
///
/// Rows of a later tenure. T2 activates from the same cut and evicts A,
/// where T1 names A nowhere or evicts it too: each eviction can be its
/// recovery's refusal of the witnessed attempt, so a pass is due, and each
/// fails where it is read as an eviction of the cut's entry, so the key is
/// undecided. Or T1 attempts A at version
/// seven, a second cut captures A behind that, and T2 activates from it
/// and restores A: the restore is that attempt's, T1 owed nothing, and the
/// history passes, with T0's witnessed attempt and without it. With the
/// witness on T1's attempt the restore fails. Where T2 restores from the
/// first cut, with a second capture behind T1's attempt or with none, the
/// restore is the attempt's as well and T1 owed nothing; T2's own restore
/// stands on nothing that the cut's first capture can hold, and the key is
/// undecided. Where a second cut was taken ahead of T1's attempt, it can
/// hold the witnessed version alone, and T2's restore of it fails.
#[test]
fn a_row_that_stands_on_nothing_and_a_key_that_two_activations_use_are_undecided() {
    use super::outcome::VisibilityCause::{Expiry, GraceEnd};
    use super::tenure_golden::{CUT, T1, T2};
    // A publication of `label` at `version`, with the witness where
    // `witnessed`.
    fn publishes(s: &mut Script, label: Label, version: u64, witnessed: bool, outcome: Outcome) {
        if witnessed {
            s.untrusted_next(K);
        }
        let mut publication = s.begin_publish(K, label, BODY, None);
        publication.set_version(version);
        if outcome == ACK {
            s.close(publication, Some(ACK));
        } else {
            s.close_custody(publication, outcome);
        }
    }
    fn covers(s: &mut Script, range: Option<(u64, u64)>, outcome: Outcome) {
        let mut invalidation = s.begin_invalidate(K);
        if let Some((lo, hi)) = range {
            invalidation.set_covers(Cover::Range { lo, hi });
        }
        if outcome == ACK {
            s.close(invalidation, Some(ACK));
        } else {
            s.close_custody(invalidation, outcome);
        }
    }
    // The restore: T0's publication of version one closed as `first`, a
    // second publication `(by T1, witnessed, outcome)`, and a hit behind
    // the restore where `read`.
    let restored = |first: Outcome, second: Option<(bool, bool, Outcome)>, read: bool| {
        let mut s = Script::new();
        publishes(&mut s, A, 1, false, first);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, Some((1, 1)), ACK);
        if let Some((false, witnessed, outcome)) = second {
            publishes(&mut s, A, 2, witnessed, outcome);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if let Some((true, witnessed, outcome)) = second {
            publishes(&mut s, A, 2, witnessed, outcome);
        }
        s.restore(K, A, CUT);
        if read {
            hit(&mut s, K, A);
        }
        s.finish()
    };
    for outcome in [ACK, TIMED_OUT] {
        for read in [false, true] {
            let case = format!("covered, published again by T1 ({outcome:?}), a hit {read}");
            let history = restored(TIMED_OUT, Some((true, false, outcome)), read);
            judges(&case, &history, Due::Undecided);
        }
        let case = format!("covered, published again by T0 with the witness ({outcome:?})");
        let history = restored(TIMED_OUT, Some((false, true, outcome)), false);
        // No load holds the witnessed publication, and the cut's own is
        // covered for certain: the restore fails, unless the publication is
        // acknowledged, which leaves the key undecided ahead of it.
        let due = if outcome == ACK {
            Due::Undecided
        } else {
            Due::LiveOnly(ActionKind::Restore)
        };
        judges(&case, &history, due);
        let case = format!("covered, published again by T0 without the witness ({outcome:?})");
        let history = restored(TIMED_OUT, Some((false, false, outcome)), false);
        judges(&case, &history, Due::Passes);
    }
    // Behind the witnessed publication T0 attempts A once more without the
    // witness. The certified suffix can hold that attempt, so by one
    // reading it stands under the restore, and the key is undecided.
    let mut s = Script::new();
    publishes(&mut s, A, 3, false, TIMED_OUT);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    covers(&mut s, Some((3, 3)), ACK);
    publishes(&mut s, A, 5, true, TIMED_OUT);
    publishes(&mut s, A, 6, false, TIMED_OUT);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    judges(
        "covered, published again by T0 with the witness and without it",
        &s.finish(),
        Due::Undecided,
    );
    // Two labels, with T0's unversioned invalidation where `covered` and
    // T1's restore of A where `restored`.
    let two_labels = |covered: bool, restored: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if covered {
            covers(&mut s, None, ACK);
        }
        publishes(&mut s, A, 5, true, TIMED_OUT);
        publishes(&mut s, B, 2, false, ACK);
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, B, CUT);
        if restored {
            s.restore(K, A, CUT);
        }
        hit(&mut s, K, B);
        hit(&mut s, K, A);
        s.finish()
    };
    for (case, covered, restored, due) in [
        (
            "two labels, invalidated",
            true,
            true,
            Due::LiveOnly(ActionKind::Restore),
        ),
        ("two labels, no invalidation", false, true, Due::Passes),
        (
            "two labels, invalidated, A not restored",
            true,
            false,
            Due::LiveOnly(ActionKind::Lookup),
        ),
    ] {
        judges(case, &two_labels(covered, restored), due);
    }
    // The use: T0's acknowledged publication of B at version four behind
    // the cover where `superseded`, an attempt of A at version five `(by
    // T1, witnessed, outcome)`, and T2's activation where `twice`.
    let used = |superseded: bool, later: Option<(bool, bool, Outcome)>, twice: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, Some((3, 3)), ACK);
        if superseded {
            publishes(&mut s, B, 4, false, ACK);
        }
        if let Some((false, witnessed, outcome)) = later {
            publishes(&mut s, A, 5, witnessed, outcome);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if let Some((true, witnessed, outcome)) = later {
            publishes(&mut s, A, 5, witnessed, outcome);
        }
        if twice {
            s.activate(RECOVERED, Some(T2), Some(CUT));
        }
        hit_at(&mut s, 1);
        s.finish()
    };
    for (case, superseded, later, twice, due) in [
        (
            "T1's attempt with the witness, a hit by T2",
            false,
            Some((true, true, TIMED_OUT)),
            true,
            Due::Undecided,
        ),
        (
            "the same, acknowledged",
            false,
            Some((true, true, ACK)),
            true,
            Due::Undecided,
        ),
        (
            "T1's attempt without the witness, a hit by T2",
            false,
            Some((true, false, TIMED_OUT)),
            true,
            Due::Passes,
        ),
        (
            "T0's attempt with the witness behind the capture, a hit by T1",
            false,
            Some((false, true, TIMED_OUT)),
            false,
            Due::LiveOnly(ActionKind::Lookup),
        ),
        (
            "the same behind B's acknowledged publication",
            true,
            Some((false, true, TIMED_OUT)),
            false,
            Due::LiveOnly(ActionKind::Lookup),
        ),
        (
            "the same, T0's attempt acknowledged",
            true,
            Some((false, true, ACK)),
            false,
            Due::Undecided,
        ),
    ] {
        judges(case, &used(superseded, later, twice), due);
    }
    // Two activations beside the witness of B: A at version one with the
    // witness where `first`, T1's attempt of A at version five where
    // `later`, and the rows of the key as `rows` lays them out.
    #[derive(Clone, Copy, PartialEq)]
    enum Split {
        RestoreThenEnd,
        EndThenRestore,
        RestoreAndEndInT2,
        EndAndRestoreInT2,
    }
    let split = |first: bool, later: bool, rows: Split| {
        let mut s = Script::new();
        if first {
            witnessed_attempt(&mut s, None);
        }
        attempt(&mut s, 3, None);
        publishes(&mut s, B, 2, true, TIMED_OUT);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let idle = matches!(rows, Split::RestoreAndEndInT2 | Split::EndAndRestoreInT2);
        if idle {
            s.activate(RECOVERED, Some(T2), Some(CUT));
        }
        if later {
            attempt(&mut s, 5, None);
        }
        covers(&mut s, Some((2, 3)), TIMED_OUT);
        let restore_first = matches!(rows, Split::RestoreThenEnd | Split::RestoreAndEndInT2);
        if restore_first {
            s.restore(K, A, CUT);
        } else {
            s.ended(K, B, Expiry);
        }
        if !idle {
            s.activate(RECOVERED, Some(T2), Some(CUT));
        }
        if restore_first {
            s.ended(K, B, Expiry);
        } else {
            s.restore(K, A, CUT);
        }
        s.finish()
    };
    for (case, first, later, rows) in [
        (
            "T1 restores A behind its attempt, T2 ends B",
            false,
            true,
            Split::RestoreThenEnd,
        ),
        (
            "T1 restores A, T2 ends B",
            false,
            false,
            Split::RestoreThenEnd,
        ),
        (
            "the same beside a witnessed A",
            true,
            false,
            Split::RestoreThenEnd,
        ),
        (
            "T1 ends B, T2 restores A, beside a witnessed A",
            true,
            false,
            Split::EndThenRestore,
        ),
    ] {
        judges(case, &split(first, later, rows), Due::Undecided);
    }
    // Over two cuts, with B with the witness where `witnessed`.
    let second = CutId(CUT.0 + 1);
    let two_cuts = |later: bool, witnessed: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if later {
            attempt(&mut s, 5, None);
        }
        covers(&mut s, Some((3, 4)), TIMED_OUT);
        s.restore(K, A, CUT);
        publishes(&mut s, B, 4, witnessed, TIMED_OUT);
        s.captured(RECOVERED, (K, A), second, (0, 1));
        s.captured(RECOVERED, (K, B), second, (0, 2));
        s.activate(RECOVERED, Some(T2), Some(second));
        s.ended(K, B, Expiry);
        s.finish()
    };
    for later in [true, false] {
        let case = format!("two cuts, T1's attempt {later}");
        judges(&case, &two_cuts(later, true), Due::Undecided);
    }
    // With no witness T1's attempt stands behind the first cut's capture
    // and T2 names A nowhere: T1's start is asked for the omission, and
    // the key is undecided.
    judges(
        "two cuts, no witness, T1's attempt",
        &two_cuts(true, false),
        Due::Undecided,
    );
    // Two cuts that hold different labels. T1 restores A from the first
    // behind its attempt where `later`, and evicts A where `evicts`; the
    // second cut captures B alone.
    let other_labels = |later: bool, evicts: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if later {
            attempt(&mut s, 5, None);
        }
        covers(&mut s, Some((3, 4)), TIMED_OUT);
        s.restore(K, A, CUT);
        if evicts {
            s.ended(K, A, super::outcome::VisibilityCause::Eviction);
        }
        publishes(&mut s, B, 4, true, TIMED_OUT);
        s.captured(RECOVERED, (K, B), second, (0, 2));
        s.activate(RECOVERED, Some(T2), Some(second));
        s.ended(K, B, Expiry);
        s.finish()
    };
    for (case, later, evicts) in [
        ("the second cut holds B alone", true, false),
        ("the same with no attempt of T1", false, false),
        ("the same with an eviction of A by T1", true, true),
    ] {
        judges(case, &other_labels(later, evicts), Due::Undecided);
    }
    // The first cut captures B with the witness and the second A alone,
    // behind T1's witnessed attempt of A where `witnessed`.
    let ended_below = |witnessed: bool| {
        let mut s = Script::new();
        publishes(&mut s, B, 2, true, TIMED_OUT);
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if witnessed {
            witnessed_attempt(&mut s, None);
        }
        covers(&mut s, Some((2, 3)), TIMED_OUT);
        s.ended(K, B, Expiry);
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), second, (0, 1));
        s.activate(RECOVERED, Some(T2), Some(second));
        s.restore(K, A, second);
        s.finish()
    };
    judges(
        "an end of B below a cut of A alone",
        &ended_below(true),
        Due::Undecided,
    );
    // The witness in the first cut alone, over two cuts where `two`, and
    // the same rows over one cut and one activation.
    let witness_of_an_earlier_cut = |two: bool| {
        let mut s = Script::new();
        publishes(&mut s, B, 2, true, TIMED_OUT);
        if !two {
            attempt(&mut s, 3, None);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
        }
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        covers(&mut s, Some((2, 3)), TIMED_OUT);
        s.ended(K, B, Expiry);
        let cut = if two {
            attempt(&mut s, 3, None);
            s.captured(RECOVERED, (K, A), second, (0, 1));
            s.activate(RECOVERED, Some(T2), Some(second));
            attempt(&mut s, 5, None);
            second
        } else {
            CUT
        };
        s.restore(K, A, cut);
        hit(&mut s, K, A);
        s.finish()
    };
    judges(
        "a witness that an earlier cut alone can hold",
        &witness_of_an_earlier_cut(true),
        Due::Undecided,
    );
    // T1 restores A ahead of its cover of version one, beside T0's attempt
    // without the witness, and T2 restores A from the same cut. T2's
    // restore stands behind T1's acknowledged cover, and the attempt was
    // made while version one stood, so the key is undecided.
    let restored_twice = {
        let mut s = Script::new();
        attempt(&mut s, 1, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        attempt(&mut s, 5, None);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        covers(&mut s, Some((1, 1)), ACK);
        s.activate(RECOVERED, Some(T2), Some(CUT));
        s.restore(K, A, CUT);
        s.finish()
    };
    judges(
        "restored ahead of T1's cover, and by T2",
        &restored_twice,
        Due::Undecided,
    );
    // What stands behind T0's attempt of A at version five: nothing,
    // damage to A's row unit, a publication of B at version two, an
    // acknowledged one with the damage, or an end of A by a grace in T0.
    #[derive(Clone, Copy)]
    enum Behind {
        Nothing,
        Damage,
        Other(Outcome),
        OtherAndDamage,
        Ended,
    }
    // T0 publishes A at version three as `first` and acknowledges an
    // invalidation with no version behind the capture, or times the
    // publication out with no invalidation where `first` is `None`. It
    // attempts A at version five behind that, with the witness where
    // `witnessed`, and `behind` follows. T1 attempts A itself where `own`
    // and hits A where `read`.
    let damaged =
        |behind: Behind, first: Option<Outcome>, witnessed: bool, own: bool, read: bool| {
            let mut s = Script::new();
            publishes(&mut s, A, 3, false, first.unwrap_or(TIMED_OUT));
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            if first.is_some() {
                covers(&mut s, None, ACK);
            }
            publishes(&mut s, A, 5, witnessed, TIMED_OUT);
            match behind {
                Behind::Nothing => {}
                Behind::Damage => {
                    s.damaged(RECOVERED, Some(0));
                }
                Behind::Other(outcome) => publishes(&mut s, B, 2, false, outcome),
                Behind::OtherAndDamage => {
                    publishes(&mut s, B, 2, false, ACK);
                    s.damaged(RECOVERED, Some(0));
                }
                Behind::Ended => {
                    s.ended(K, A, GraceEnd);
                }
            }
            s.activate(RECOVERED, Some(T1), Some(CUT));
            if own {
                attempt(&mut s, 7, None);
            }
            if read {
                hit(&mut s, K, A);
            }
            s.finish()
        };
    let read_live_only = Due::LiveOnly(ActionKind::Lookup);
    for (case, behind, witnessed, own, read, due) in [
        (
            "damage, a hit",
            Behind::Damage,
            true,
            false,
            true,
            read_live_only,
        ),
        (
            "no damage, a hit",
            Behind::Nothing,
            true,
            false,
            true,
            read_live_only,
        ),
        (
            "damage, no hit",
            Behind::Damage,
            true,
            false,
            false,
            Due::Passes,
        ),
        (
            "damage, the attempt without the witness, a hit",
            Behind::Damage,
            false,
            false,
            true,
            Due::Undecided,
        ),
        (
            "damage, T1's own attempt, a hit",
            Behind::Damage,
            true,
            true,
            true,
            Due::Passes,
        ),
        (
            "B acknowledged behind the attempt, a hit",
            Behind::Other(ACK),
            true,
            false,
            true,
            read_live_only,
        ),
        (
            "B acknowledged and damage, a hit",
            Behind::OtherAndDamage,
            true,
            false,
            true,
            read_live_only,
        ),
        (
            "B timed out behind the attempt, a hit",
            Behind::Other(TIMED_OUT),
            true,
            false,
            true,
            read_live_only,
        ),
        (
            "B acknowledged, the attempt without the witness, a hit",
            Behind::Other(ACK),
            false,
            false,
            true,
            Due::Undecided,
        ),
        (
            "B acknowledged, T1's own attempt, a hit",
            Behind::Other(ACK),
            true,
            true,
            true,
            Due::Passes,
        ),
        (
            "an end of A by a grace in T0, a hit",
            Behind::Ended,
            true,
            false,
            true,
            read_live_only,
        ),
        (
            "an end of A by a grace in T0, no hit",
            Behind::Ended,
            true,
            false,
            false,
            Due::Passes,
        ),
    ] {
        let history = damaged(behind, Some(TIMED_OUT), witnessed, own, read);
        judges(case, &history, due);
    }
    // With no invalidation the entry is retained, and damage excuses its
    // omission where T1 uses the label nowhere. Where T1 hits it, damage
    // supplies no use: version three lands and is damaged, and no load
    // holds the attempt at five.
    judges(
        "damage, no invalidation, no use",
        &damaged(Behind::Damage, None, true, false, false),
        Due::Passes,
    );
    judges(
        "damage, no invalidation, a hit",
        &damaged(Behind::Damage, None, true, false, true),
        Due::Undecided,
    );
    // Behind the capture, T0's cover as `cover` gives it, B's acknowledged
    // publication where `other`, and T0's attempt of A at version five
    // with the witness and a deadline where `again`. The capture names A's
    // attempt at version three where `named`. T1 restores C of the other
    // key first where `restores`, and `row` follows.
    type Beside = (bool, Option<(u64, u64)>, bool, bool, bool);
    let superseded = |(named, cover, other, again, restores): Beside, row: Rows| {
        let mut s = Script::new();
        if restores {
            s.publish(J, C, BODY);
        }
        if named {
            attempt(&mut s, 3, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if restores {
            s.captured(RECOVERED, (J, C), CUT, (0, 2));
        }
        covers(&mut s, cover, ACK);
        if other {
            publishes(&mut s, B, 4, false, ACK);
        }
        if again {
            s.untrusted_next(K);
            let mut attempt = s.begin_publish(K, A, BODY, Some(5));
            attempt.set_version(5);
            s.close_custody(attempt, TIMED_OUT);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if restores {
            s.restore(J, C, CUT);
            hit(&mut s, J, C);
        }
        row(&mut s);
        s.finish()
    };
    let third = Some((3, 3));
    let shows: [(&str, Beside, Rows, Due); 6] = [
        (
            "a recorded expiry by T1",
            (true, third, true, true, false),
            |s| s.expire(K, A, 5),
            Due::LiveOnly(ActionKind::Expire),
        ),
        (
            "an eviction by T1, which restores nothing",
            (true, third, true, true, false),
            |s| s.evict(K, A),
            Due::Passes,
        ),
        (
            "the same with no publication of B",
            (true, third, false, true, false),
            |s| s.evict(K, A),
            Due::Undecided,
        ),
        (
            "an eviction by T1 behind its restore of another key's entry",
            (true, third, true, true, true),
            |s| s.evict(K, A),
            Due::Undecided,
        ),
        (
            "the capture names no publication, a cover with no version, a hit by T1",
            (false, None, true, true, false),
            |s| hit_at(s, 1),
            Due::LiveOnly(ActionKind::Lookup),
        ),
        (
            "the capture names no publication, a cover of versions, a hit by T1",
            (false, third, true, true, false),
            |s| hit_at(s, 1),
            Due::Undecided,
        ),
    ];
    for (case, beside, row, due) in shows {
        judges(case, &superseded(beside, row), due);
    }
    // A publication without the witness behind the witnessed attempt. T1's,
    // where T2 activates from the same cut and hits A, supplies the hit.
    // T0's own could, by the certified suffix, and no row shows that a
    // load brought it: behind B's publication, which excuses the omission,
    // the key is undecided.
    for (case, by_t1, due) in [
        (
            "a plain attempt of T0 behind the witnessed one, a hit",
            false,
            Due::Undecided,
        ),
        ("a plain attempt of T1, a hit by T2", true, Due::Passes),
    ] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, third, ACK);
        publishes(&mut s, B, 4, false, ACK);
        publishes(&mut s, A, 5, true, TIMED_OUT);
        if !by_t1 {
            publishes(&mut s, A, 6, false, TIMED_OUT);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if by_t1 {
            publishes(&mut s, A, 6, false, TIMED_OUT);
            s.activate(RECOVERED, Some(T2), Some(CUT));
        }
        hit_at(&mut s, 1);
        judges(case, &s.finish(), due);
    }
    // An eviction where T1 restores nothing has two readings: it refuses
    // the cut's entry, or it evicts a publication that the cut cannot
    // hold. T0's covers of `t0` stand
    // behind the witnessed attempt at version five, each closed as given,
    // and T1 restores nothing and evicts A, behind a cover of its own
    // where `ahead`. Read as a refusal, the eviction rules out each cover
    // that reaches every publication which may explain it and can land
    // behind it no longer. A version that an acknowledged cover took out
    // stands under nothing, and explains nothing.
    type Covered = (Option<(u64, u64)>, Outcome);
    let evicted = |t0: &[Covered], ahead: Option<Covered>| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        publishes(&mut s, A, 5, true, TIMED_OUT);
        for &(versions, outcome) in t0 {
            covers(&mut s, versions, outcome);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if let Some((versions, outcome)) = ahead {
            covers(&mut s, versions, outcome);
        }
        s.evict(K, A);
        s.finish()
    };
    let wide = Some((3, 5));
    // T0's cover of version three, closed as `first`, beside a cover of
    // T1's own ahead of its eviction. A pass is due in each: the cover may
    // have taken, or took, version three out, and the eviction is the
    // refusal of the witnessed attempt. The check abstains: read as the
    // eviction of the cut's entry, the same row fails.
    for (case, first, ahead) in [
        (
            "a timed-out cover of version three behind the witnessed attempt, an eviction",
            TIMED_OUT,
            None,
        ),
        (
            "an acknowledged cover of version three, T1's timed-out cover of three to five",
            ACK,
            Some((wide, TIMED_OUT)),
        ),
        (
            "a timed-out cover of version three, T1's refused cover of three to five",
            TIMED_OUT,
            Some((wide, REFUSED)),
        ),
    ] {
        let history = evicted(&[(third, first)], ahead);
        judges(case, &history, Due::Undecided);
    }
    // Read as a refusal, the eviction shows that an invalidation took no
    // hold only where that one covers the witnessed attempt for certain.
    // Beside a timed-out
    // cover of three to five, a timed-out cover of version three may have
    // taken the cut's version out; and so may a timed-out invalidation
    // with no version inside which the witnessed attempt was filled and
    // invoked. A pass is due in both, and the two readings part.
    judges(
        "timed-out covers of version three and of three to five, an eviction",
        &evicted(&[(third, TIMED_OUT), (wide, TIMED_OUT)], None),
        Due::Undecided,
    );
    let inside = {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let invalidation = s.begin_invalidate(K);
        publishes(&mut s, A, 5, true, TIMED_OUT);
        s.close_custody(invalidation, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.evict(K, A);
        s.finish()
    };
    judges(
        "the witnessed attempt inside a timed-out invalidation with no version, an eviction",
        &inside,
        Due::Undecided,
    );
    // Of two witnessed attempts, a timed-out cover of three to five leaves
    // the one at version six to explain the eviction, and may have taken
    // the cut's version out: a pass is due, and the readings part. A cover
    // of T1's own behind its eviction shows
    // nothing of the eviction, and may have taken that version out too. So
    // may a cover that is open across the eviction, T1's own or one of T0
    // that may land in T1: it can land behind the eviction. Those two
    // excuse the omission in both readings, and the history passes.
    for (case, second, behind, due) in [
        (
            "two witnessed attempts, a timed-out cover of three to five, an eviction",
            true,
            false,
            Due::Undecided,
        ),
        (
            "T1's timed-out cover of three to five behind its eviction",
            false,
            true,
            Due::Passes,
        ),
    ] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        publishes(&mut s, A, 5, true, TIMED_OUT);
        if second {
            publishes(&mut s, A, 6, true, TIMED_OUT);
            covers(&mut s, wide, TIMED_OUT);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.evict(K, A);
        if behind {
            covers(&mut s, wide, TIMED_OUT);
        }
        judges(case, &s.finish(), due);
    }
    for by_t0 in [false, true] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        publishes(&mut s, A, 5, true, TIMED_OUT);
        let open = |s: &mut Script| {
            let mut cover = s.begin_invalidate(K);
            cover.set_covers(Cover::Range { lo: 3, hi: 5 });
            cover.set_target(Place::AtLeast(Tenure::INITIAL));
            cover
        };
        let cover = if by_t0 {
            let cover = open(&mut s);
            s.activate(RECOVERED, Some(T1), Some(CUT));
            cover
        } else {
            s.activate(RECOVERED, Some(T1), Some(CUT));
            open(&mut s)
        };
        s.evict(K, A);
        s.close_custody(cover, TIMED_OUT);
        let case = format!("a cover of three to five open across the eviction, of T0 {by_t0}");
        judges(&case, &s.finish(), Due::Passes);
    }
    // A use rules a cover out in both readings where the cover reaches
    // every publication that may explain it. Behind a timed-out
    // cover of three to five, an attempt at version seven without the
    // witness may be what T1 evicts: T0's, or T1's own ahead of the
    // eviction, timed out or acknowledged, also where T1 acknowledges a
    // cover of version seven behind the eviction. So that cover may have
    // taken the cut's version out. An acknowledged version seven explains
    // the eviction in both readings, and the history passes. A timed-out
    // one explains it in one of them: a pass is due, and the readings
    // part.
    for (by_t1, acknowledged, covered) in [
        (false, false, false),
        (false, true, false),
        (false, true, true),
        (true, false, false),
        (true, true, false),
    ] {
        let outcome = if acknowledged { ACK } else { TIMED_OUT };
        let due = if acknowledged {
            Due::Passes
        } else {
            Due::Undecided
        };
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        publishes(&mut s, A, 5, true, TIMED_OUT);
        covers(&mut s, wide, TIMED_OUT);
        if !by_t1 {
            publishes(&mut s, A, 7, false, outcome);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if by_t1 {
            publishes(&mut s, A, 7, false, outcome);
        }
        s.evict(K, A);
        if covered {
            covers(&mut s, Some((7, 7)), ACK);
        }
        let case = format!(
            "a timed-out cover of three to five, version seven of T1 {by_t1}, \
             acknowledged {acknowledged}, covered behind {covered}, an eviction"
        );
        judges(&case, &s.finish(), due);
    }
    // A second attempt from a fill that stands ahead of T0's timed-out
    // cover, with the witness where `witnessed`. A cover of version three
    // leaves that attempt to explain the eviction: a pass is due, and the
    // readings part. An invalidation with no version ended the
    // fill where it landed, so nothing explains the eviction there: that
    // one is the stale refusal in both readings, among the failures below.
    let refilled = |cover: Option<(u64, u64)>, witnessed: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let filled = s.fill(K, A, BODY);
        covers(&mut s, cover, TIMED_OUT);
        if witnessed {
            s.untrusted_next(K);
        }
        let mut publication = s.open(filled, ActionKind::Publish, K, Some(A));
        publication.set_version(5);
        s.close_custody(publication, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.evict(K, A);
        s.finish()
    };
    judges(
        "a timed-out cover of version three behind the fill of the witnessed attempt",
        &refilled(third, true),
        Due::Undecided,
    );
    // An attempt at version seven around a timed-out invalidation with no
    // version, with the witness where `witnessed` and closed as `outcome`:
    // made inside it from a fill ahead of it, by T1 where `by_t1`, or
    // filled inside it as well where `inside`. T1 then evicts A, or hits
    // it where `read`. From the fill ahead, the invalidation followed the
    // attempt or ended its fill where it landed. Neither order leaves the
    // attempt for T1's row, so no order of the rows as they stand lands
    // the invalidation, and the cut's
    // version stands: the eviction is the stale refusal and the hit a
    // loss, in both readings, also where the attempt was acknowledged;
    // those are among the failures below. Filled inside it, the attempt
    // may stand behind it: an acknowledged one explains the eviction and
    // the history passes, and beside a timed-out one a pass is due and the
    // readings part.
    let across = |witnessed: bool, by_t1: bool, inside: bool, outcome: Outcome, read: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if by_t1 {
            s.activate(RECOVERED, Some(T1), Some(CUT));
        }
        let ahead = (!inside).then(|| s.fill(K, A, BODY));
        let invalidation = s.begin_invalidate(K);
        let filled = match ahead {
            Some(filled) => filled,
            None => s.fill(K, A, BODY),
        };
        if witnessed {
            s.untrusted_next(K);
        }
        let mut publication = s.open(filled, ActionKind::Publish, K, Some(A));
        publication.set_version(7);
        if outcome == ACK {
            s.close(publication, Some(ACK));
        } else {
            s.close_custody(publication, outcome);
        }
        s.close_custody(invalidation, TIMED_OUT);
        if !by_t1 {
            s.activate(RECOVERED, Some(T1), Some(CUT));
        }
        if read {
            hit(&mut s, K, A);
        } else {
            s.evict(K, A);
        }
        s.finish()
    };
    judges(
        "an attempt filled inside an invalidation with no version, an eviction",
        &across(false, false, true, TIMED_OUT, false),
        Due::Undecided,
    );
    judges(
        "an acknowledged attempt filled inside an invalidation with no version, an eviction",
        &across(false, false, true, ACK, false),
        Due::Passes,
    );
    // An acknowledged attempt at version seven and a timed-out
    // invalidation behind it that reaches it, a cover of `cover` or one
    // with no version. T1's row of A is the attempt's and shows that the
    // invalidation took no hold, so the cut's version stands: a hit is a
    // loss, an eviction the stale refusal, and an eviction behind T1's
    // restore of C a loss; those are among the failures below. Where `own`,
    // the attempt is T1's behind T0's invalidation. A cover of three to
    // seven reaches it all the same. One with no version can land ahead of
    // the attempt's fill and take the cut's version out: that hit passes.
    let reached = |cover: Option<(u64, u64)>, own: bool, ending: u8| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        if ending == 2 {
            s.publish(J, C, BODY);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if ending == 2 {
            s.captured(RECOVERED, (J, C), CUT, (0, 2));
        }
        if !own {
            publishes(&mut s, A, 7, false, ACK);
        }
        covers(&mut s, cover, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if own {
            publishes(&mut s, A, 7, false, ACK);
        }
        match ending {
            0 => {
                hit(&mut s, K, A);
            }
            1 => {
                s.evict(K, A);
            }
            _ => {
                s.restore(J, C, CUT);
                s.evict(K, A);
            }
        }
        s.finish()
    };
    judges(
        "T0's timed-out invalidation with no version, T1's acknowledged attempt, a hit",
        &reached(None, true, 0),
        Due::Passes,
    );
    // The capture names no publication. T0 times out an invalidation with
    // no version and an attempt at version five behind it, with the
    // witness where `witnessed`. The invalidation may have taken out what
    // the cut captured and the attempt be what T1 evicts, so a pass is
    // due. The reading that records the eviction fails it.
    for witnessed in [true, false] {
        let mut s = Script::new();
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, None, TIMED_OUT);
        publishes(&mut s, A, 5, witnessed, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.evict(K, A);
        let case = format!(
            "the capture names no publication, an invalidation with no version, \
             an attempt, witnessed {witnessed}, an eviction"
        );
        judges(&case, &s.finish(), Due::Undecided);
    }
    // A plain attempt at version seven that ends ahead of T0's cover of
    // version three met that version standing. By one reading it could
    // only be refused, and the stale refusal is due behind a timed-out
    // cover; by the other the certified suffix holds it. The readings of
    // the eviction part as well.
    for outcome in [ACK, TIMED_OUT] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        attempt(&mut s, 7, None);
        covers(&mut s, third, outcome);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.evict(K, A);
        let case = format!(
            "a plain attempt ahead of a cover of version three, acknowledged {}, an eviction",
            outcome == ACK
        );
        judges(&case, &s.finish(), Due::Undecided);
    }
    // The one attempt that could explain the eviction is out for certain
    // ahead of it: T1 acknowledges a cover of it. With the timed-out cover
    // of version three landed, the eviction would select a covered label,
    // so no order of the rows as they stand lands that cover. The cut's
    // version stands, and the eviction is the stale refusal in both
    // readings; these are among the failures below. The attempt is T0's
    // ahead of its timed-out cover of version three or behind it, or T1's
    // own, as `place` says.
    let covered_ahead = |version: u64, witnessed: bool, place: u8| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if place == 0 {
            publishes(&mut s, A, version, witnessed, TIMED_OUT);
        }
        covers(&mut s, third, TIMED_OUT);
        if place == 1 {
            publishes(&mut s, A, version, witnessed, TIMED_OUT);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if place == 2 {
            publishes(&mut s, A, version, witnessed, TIMED_OUT);
        }
        covers(&mut s, Some((version, version)), ACK);
        s.evict(K, A);
        s.finish()
    };
    // Of two attempts neither is left: T0 acknowledges a cover of the one
    // at version seven, and its timed-out cover of three to five reaches
    // the witnessed one at version five. No order lands that cover either.
    let both_out = |witnessed: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        publishes(&mut s, A, 5, true, TIMED_OUT);
        publishes(&mut s, A, 7, witnessed, TIMED_OUT);
        covers(&mut s, Some((7, 7)), ACK);
        covers(&mut s, wide, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.evict(K, A);
        s.finish()
    };
    // A hit of the other label pins an invalidation with no version. T0
    // acknowledges B at version two. Inside the invalidation the tenure,
    // T1 where `by_t1`, fills A and makes its attempt at version seven,
    // closed as `outcome`, and hits B: between the fill and the attempt, or
    // ahead of the fill where `early`. T1 then evicts A, or hits it where
    // `read`. Ahead of the hit of B the invalidation covers B, between the
    // fill and an acknowledged attempt it ends the fill, and behind the
    // attempt it covers the attempt. So with the hit behind the fill no
    // order of the rows as they stand lands it, and the cut's version
    // stands, also where the capture names no publication (`named` off):
    // those are among the failures below. With the hit ahead of the fill
    // the invalidation lands between the two, and the attempt explains
    // T1's row.
    let pinned = |named: bool, by_t1: bool, outcome: Outcome, read: bool, early: bool| {
        let mut s = Script::new();
        publishes(&mut s, B, 2, false, ACK);
        if named {
            attempt(&mut s, 3, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if by_t1 {
            s.activate(RECOVERED, Some(T1), Some(CUT));
        }
        let invalidation = s.begin_invalidate(K);
        if early {
            hit(&mut s, K, B);
        }
        let filled = s.fill(K, A, BODY);
        if !early {
            hit(&mut s, K, B);
        }
        let mut publication = s.open(filled, ActionKind::Publish, K, Some(A));
        publication.set_version(7);
        if outcome == ACK {
            s.close(publication, Some(ACK));
        } else {
            s.close_custody(publication, outcome);
        }
        s.close_custody(invalidation, TIMED_OUT);
        if !by_t1 {
            s.activate(RECOVERED, Some(T1), Some(CUT));
        }
        if read {
            hit(&mut s, K, A);
        } else {
            s.evict(K, A);
        }
        s.finish()
    };
    judges(
        "a hit of B ahead of the fill inside the invalidation, an acknowledged attempt",
        &pinned(true, false, ACK, false, true),
        Due::Passes,
    );
    judges(
        "a hit of B ahead of the fill inside the invalidation, a timed-out attempt",
        &pinned(true, false, TIMED_OUT, false, true),
        Due::Undecided,
    );
    // The clock places a hit behind an invalidation. T0 acknowledges A at
    // version seven. T1 opens a lookup at second nine, times out an
    // invalidation inside it that reaches version seven, misses at second
    // five behind it, and the lookup hits A. The miss stands behind the
    // invalidation and reads an earlier second than the hit, so the hit is
    // behind the invalidation, which took no hold: a loss, among the
    // failures below, also where the capture names no publication (`named`
    // off). Where the miss reads the later second (`late`), the hit can
    // stand ahead of the invalidation's landing, which took version seven
    // out behind it, and the omission passes as it does without the hit.
    let clocked = |named: bool, cover: Option<(u64, u64)>, late: bool| {
        let (first, behind) = if late { (5, 9) } else { (9, 5) };
        let mut s = Script::new();
        if named {
            attempt(&mut s, 3, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        publishes(&mut s, A, 7, false, ACK);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let lookup = s.begin_lookup(K, ClockSample::Seconds(first));
        covers(&mut s, cover, TIMED_OUT);
        let miss = s.begin_lookup(K, ClockSample::Seconds(behind));
        s.end_lookup(miss, MISSING, None);
        let read = s.end_lookup(lookup, HIT, Some(A));
        s.deliver(read, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
        s.finish()
    };
    judges(
        "a hit that the clock leaves ahead of a timed-out cover of three to seven",
        &clocked(true, Some((3, 7)), true),
        Due::Passes,
    );
    // An invalidation with no version that opens ahead of version three.
    // It opens, the tenure fills A, and version three, where `named`, and
    // the capture follow; the attempt at version seven from that fill is
    // closed as `outcome` and the invalidation as `landed`. Where the fill
    // stands ahead of version three, the invalidation lands ahead of the
    // fill, where it removes nothing, or it ends the fill or covers the
    // attempt. The reading lands it behind version three, and the rows as
    // they stand are asked for that landing, of an acknowledged
    // invalidation too: none has it, and the cut's version stands. Those
    // are among the failures below. Where the fill stands behind version
    // three (`late`), the invalidation lands between the two and the
    // attempt explains T1's row.
    let opened_ahead = |named: bool, late: bool, outcome: Outcome, landed: Outcome, read: bool| {
        let mut s = Script::new();
        let invalidation = s.begin_invalidate(K);
        let ahead = (!late).then(|| s.fill(K, A, BODY));
        if named {
            attempt(&mut s, 3, None);
        }
        let filled = match ahead {
            Some(filled) => filled,
            None => s.fill(K, A, BODY),
        };
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let mut publication = s.open(filled, ActionKind::Publish, K, Some(A));
        publication.set_version(7);
        if outcome == ACK {
            s.close(publication, Some(ACK));
        } else {
            s.close_custody(publication, outcome);
        }
        if landed == ACK {
            s.close(invalidation, Some(ACK));
        } else {
            s.close_custody(invalidation, landed);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if read {
            hit(&mut s, K, A);
        } else {
            s.evict(K, A);
        }
        s.finish()
    };
    judges(
        "an invalidation that opens ahead of version three, the fill behind it, an eviction",
        &opened_ahead(true, true, ACK, TIMED_OUT, false),
        Due::Passes,
    );
    judges(
        "the same with a timed-out attempt",
        &opened_ahead(true, true, TIMED_OUT, TIMED_OUT, false),
        Due::Undecided,
    );
    // The other label is filled and acknowledged inside the window, ahead
    // of version three, and hit behind the fill of A. To remove version
    // three the invalidation lands behind B's publication, and so behind
    // the hit of B, where it ends the fill of A or covers the attempt. It
    // can land at its start alone, where it removes nothing: among the
    // failures below.
    let walled = |read: bool| {
        let mut s = Script::new();
        let invalidation = s.begin_invalidate(K);
        publishes(&mut s, B, 2, false, ACK);
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let filled = s.fill(K, A, BODY);
        hit(&mut s, K, B);
        let mut publication = s.open(filled, ActionKind::Publish, K, Some(A));
        publication.set_version(7);
        s.close(publication, Some(ACK));
        s.close_custody(invalidation, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if read {
            hit(&mut s, K, A);
        } else {
            s.evict(K, A);
        }
        s.finish()
    };
    // A use of A that ended ahead of the cover says only that the cut's
    // version landed, which the capture says already: T0's hit or expired
    // lookup ahead of the capture, or a restore by T1 where a second cut
    // captures A behind it and T2 evicts. The rows as they stand are asked
    // without that use, so the attempt can still be what the eviction
    // selects. A pass is due, and the readings part as they do without it.
    for used in 0..3 {
        let mut s = Script::new();
        attempt(&mut s, 3, (used == 1).then_some(4));
        if used == 0 {
            hit(&mut s, K, A);
        }
        if used == 1 {
            let lookup = s.begin_lookup(K, ClockSample::Seconds(6));
            s.end_lookup(lookup, Outcome::Expired, Some(A));
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let last = if used == 2 {
            s.activate(RECOVERED, Some(T1), Some(CUT));
            s.restore(K, A, CUT);
            s.captured(RECOVERED, (K, A), second, (0, 1));
            (T2, second)
        } else {
            (T1, CUT)
        };
        publishes(&mut s, A, 5, true, TIMED_OUT);
        covers(&mut s, third, TIMED_OUT);
        s.activate(RECOVERED, Some(last.0), Some(last.1));
        s.evict(K, A);
        let case = format!("an earlier use of A, kind {used}, a timed-out cover, an eviction");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // A use of A that the invalidation overlaps can stand ahead of its
    // landing too, where the landing comes behind the use's start. T0's
    // hit of A, or its expired lookup of A, stands inside the window of a
    // timed-out invalidation that opened behind the capture, of version
    // three or with no version (`inside`); T0's hit is open across a
    // timed-out cover of version three; or T0's hit stands inside the
    // window of an invalidation with no version that opened ahead of
    // version three. Behind it T0 attempts A again, with the witness where
    // `witnessed`, and T1 evicts A. In one legal order the use read version
    // three, the invalidation took it out, and the attempt landed and is
    // what T1 evicts. The rows as they stand are asked once more with the
    // landing behind the use's start and the use ahead of it, and the
    // readings part as they do without the use.
    for witnessed in [false, true] {
        let again = |s: &mut Script| {
            if witnessed {
                s.untrusted_next(K);
            }
            attempt(s, 5, None);
            s.activate(RECOVERED, Some(T1), Some(CUT));
            s.evict(K, A);
        };
        for (cover, expired) in [(third, false), (None, false), (third, true)] {
            let mut s = Script::new();
            attempt(&mut s, 3, expired.then_some(4));
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            let mut invalidation = s.begin_invalidate(K);
            if let Some((lo, hi)) = cover {
                invalidation.set_covers(Cover::Range { lo, hi });
            }
            if expired {
                let lookup = s.begin_lookup(K, ClockSample::Seconds(6));
                s.end_lookup(lookup, Outcome::Expired, Some(A));
            } else {
                hit(&mut s, K, A);
            }
            s.close_custody(invalidation, TIMED_OUT);
            again(&mut s);
            let case = format!("a use inside {cover:?}, expired {expired}, witnessed {witnessed}");
            judges(&case, &s.finish(), Due::Undecided);
        }
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let lookup = s.begin_lookup(K, ClockSample::Seconds(1));
        covers(&mut s, third, TIMED_OUT);
        let read = s.end_lookup(lookup, HIT, Some(A));
        s.deliver(read, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
        again(&mut s);
        let case = format!("a hit across the timed-out cover, witnessed {witnessed}");
        judges(&case, &s.finish(), Due::Undecided);
        let mut s = Script::new();
        let invalidation = s.begin_invalidate(K);
        attempt(&mut s, 3, None);
        hit(&mut s, K, A);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.close_custody(invalidation, TIMED_OUT);
        again(&mut s);
        let case = format!("a hit inside a window that opened ahead, witnessed {witnessed}");
        judges(&case, &s.finish(), Due::Undecided);
        // A use that has to stand behind another row and still ahead of
        // the landing. T0 opens a lookup at second nine and misses at an
        // earlier second inside it: ahead of the cover, inside the cover's
        // window, or in a lookup that ends behind the window. The lookup
        // hits A. The hit stands behind the miss, and the cover can land
        // behind both. The places that are tried part the hit from the
        // landing behind the miss.
        for place in ["ahead of the cover", "inside the window", "ended behind it"] {
            let mut s = Script::new();
            attempt(&mut s, 3, None);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            let opened = |s: &mut Script| {
                let mut cover = s.begin_invalidate(K);
                cover.set_covers(Cover::Range { lo: 3, hi: 3 });
                cover
            };
            let cover = (place != "ahead of the cover").then(|| opened(&mut s));
            let lookup = s.begin_lookup(K, ClockSample::Seconds(9));
            let mut miss = Some(s.begin_lookup(K, ClockSample::Seconds(7)));
            if place != "ended behind it" {
                s.end_lookup(miss.take().expect("the miss"), MISSING, None);
            }
            if place == "ahead of the cover" {
                let cover = opened(&mut s);
                s.close_custody(cover, TIMED_OUT);
            }
            let read = s.end_lookup(lookup, HIT, Some(A));
            s.deliver(read, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
            if let Some(cover) = cover {
                s.close_custody(cover, TIMED_OUT);
            }
            if let Some(miss) = miss {
                s.end_lookup(miss, MISSING, None);
            }
            again(&mut s);
            let case = format!("a hit behind a miss {place}, witnessed {witnessed}");
            judges(&case, &s.finish(), Due::Undecided);
        }
    }
    // A restore beside an eviction that is read both ways. T0 times out A
    // at version three with the witness, the cut captures it, and T0 times
    // out A at version five with the witness. T1 restores A and
    // acknowledges a cover of version three, and T2 from the same cut
    // restores nothing and evicts A; or, in one activation (`held`), a
    // fill of B holds T1's eviction behind its restore and its cover.
    // Every publication of the label carries the witness, and the restore
    // would fail by itself. The eviction refuses the cut's entry or evicts
    // the later attempt, the entry's class parts, and the key is
    // undecided.
    for held in [false, true] {
        let mut s = Script::new();
        s.untrusted_next(K);
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.untrusted_next(K);
        attempt(&mut s, 5, None);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if held {
            let filled = s.fill(K, B, BODY);
            let eviction = s.begin_evict(K, A);
            s.restore(K, A, CUT);
            covers(&mut s, third, ACK);
            let mut publication = s.open(filled, ActionKind::Publish, K, Some(B));
            publication.set_version(4);
            s.close(publication, Some(REFUSED));
            s.close(eviction, None);
        } else {
            s.restore(K, A, CUT);
            covers(&mut s, third, ACK);
            s.activate(RECOVERED, Some(T2), Some(CUT));
            s.evict(K, A);
        }
        let case = format!("a restore beside an eviction read both ways, held {held}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // An end of the label by T0 behind the capture and ahead of the
    // activation ended the label, whichever publication it selected: an
    // eviction, an expiry, a visibility end by eviction or a slot's
    // release by eviction, a visibility end by the end of a grace or by
    // collision collateral, and a visibility end by expiry behind a sample
    // of the other key past the deadline. Beside T0's acknowledged attempt
    // at version seven T1 owes nothing.
    for how in 0..7 {
        let due = matches!(how, 1 | 6).then_some(4);
        let mut s = Script::new();
        if how == 6 {
            s.publish(J, C, BODY);
        }
        attempt(&mut s, 3, due);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let mut publication = s.begin_publish(K, A, BODY, due);
        publication.set_version(7);
        s.close(publication, Some(ACK));
        match how {
            0 => {
                s.evict(K, A);
            }
            1 => s.expire(K, A, 5),
            2 => s.ended(K, A, super::outcome::VisibilityCause::Eviction),
            3 => {
                s.hold_slot(0, (K, A));
                s.end_slot_visibility(0, (K, A), super::outcome::VisibilityCause::Eviction);
            }
            4 => s.ended(K, A, GraceEnd),
            5 => s.ended(K, A, super::outcome::VisibilityCause::CollisionCollateral),
            _ => {
                let lookup = s.begin_lookup(J, ClockSample::Seconds(10));
                s.end_lookup(lookup, HIT, Some(C));
                s.ended(K, A, Expiry);
            }
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let case = format!("T0's acknowledged attempt and its own end of A, kind {how}");
        judges(&case, &s.finish(), Due::Passes);
    }
    // An eviction by T0 that ends behind T1's activation removes nothing
    // for that activation and records nothing beside the acknowledged
    // attempt, behind a cover of version three closed as `outcome`.
    for outcome in [ACK, TIMED_OUT] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, third, outcome);
        publishes(&mut s, A, 7, false, ACK);
        let removal = s.begin_evict(K, A);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.close(removal, None);
        let case = format!(
            "T0's eviction that ends behind the activation, the cover acknowledged {}",
            outcome == ACK
        );
        judges(&case, &s.finish(), Due::Passes);
    }
    // An eviction that a fill holds behind the first restore. T0
    // acknowledges C of the other key and a cover of version three, and
    // attempts A at version five, with the witness where `witnessed`. T1
    // fills B, opens the eviction of A, restores C, has B's publication
    // refused and closes the eviction. The fill holds the eviction behind
    // the restore of C, where it selects what only the attempt explains.
    // The place of the eviction is read by the start of its interval, so
    // the one reading sets it aside and the other fails it.
    for witnessed in [true, false] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.publish(J, C, BODY);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (J, C), CUT, (0, 2));
        covers(&mut s, third, ACK);
        publishes(&mut s, A, 5, witnessed, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let filled = s.fill(K, B, BODY);
        let eviction = s.begin_evict(K, A);
        s.restore(J, C, CUT);
        let mut publication = s.open(filled, ActionKind::Publish, K, Some(B));
        publication.set_version(4);
        s.close(publication, Some(REFUSED));
        s.close(eviction, None);
        let case = format!("an eviction that a fill holds, witnessed {witnessed}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // The eviction is set aside beside any publication that the cut
    // cannot hold and no acknowledged cover reaches, with the witness or
    // without it. An attempt at version seven without the witness, T0's
    // behind `cover` or T1's own, may have landed behind that cover and be
    // what T1 evicts, beside T0's witnessed attempt at version five where
    // `witnessed` and with none. A pass is due in each, and the reading
    // that records the eviction fails each.
    for (cover, outcome, witnessed, by_t1) in [
        (third, ACK, false, false),
        (third, TIMED_OUT, false, false),
        (third, TIMED_OUT, false, true),
        (wide, ACK, true, false),
        (wide, ACK, false, false),
        (wide, TIMED_OUT, false, false),
        (wide, TIMED_OUT, false, true),
    ] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if witnessed {
            publishes(&mut s, A, 5, true, TIMED_OUT);
        }
        covers(&mut s, cover, outcome);
        if !by_t1 {
            attempt(&mut s, 7, None);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if by_t1 {
            attempt(&mut s, 7, None);
        }
        s.evict(K, A);
        let case = format!(
            "a cover of {cover:?}, acknowledged {}, witnessed {witnessed}, \
             a plain attempt of T1 {by_t1}, an eviction",
            outcome == ACK
        );
        judges(&case, &s.finish(), Due::Undecided);
    }
    // An acknowledged invalidation with no version covers for certain only
    // what every order places ahead of it. T0 attempts A at version five
    // without the witness inside it, and at version six with the witness
    // behind it. No order shows whether the plain attempt stands, so T1's
    // restore is undecided, and so is its hit behind B's acknowledged
    // publication.
    for read in [false, true] {
        let mut s = Script::new();
        attempt(&mut s, 1, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let invalidation = s.begin_invalidate(K);
        attempt(&mut s, 5, None);
        s.close(invalidation, Some(ACK));
        publishes(&mut s, A, 6, true, TIMED_OUT);
        if read {
            publishes(&mut s, B, 7, false, ACK);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if read {
            hit_at(&mut s, 1);
        } else {
            s.restore(K, A, CUT);
        }
        let case = format!("a plain attempt inside an acknowledged invalidation, a hit {read}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // An acknowledged publication without the witness supplies a use: T1's
    // own supplies its hit and T2's, where the capture names no
    // publication and B superseded the entry; T0's behind the capture
    // supplies T1's hit by the certified suffix, also beside a timed-out
    // one.
    for later in [false, true] {
        let mut s = Script::new();
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, third, ACK);
        publishes(&mut s, B, 4, false, ACK);
        publishes(&mut s, A, 5, true, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        publishes(&mut s, A, 7, false, ACK);
        if later {
            s.activate(RECOVERED, Some(T2), Some(CUT));
        }
        hit_at(&mut s, 1);
        let case = format!("no publication named, T1's acknowledged one, a hit by T2 {later}");
        judges(&case, &s.finish(), Due::Passes);
    }
    let supplied = {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, third, ACK);
        publishes(&mut s, B, 4, false, ACK);
        publishes(&mut s, A, 5, false, ACK);
        publishes(&mut s, A, 6, false, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        hit_at(&mut s, 1);
        s.finish()
    };
    judges(
        "T0's acknowledged attempt and a timed-out one without the witness, a hit",
        &supplied,
        Due::Passes,
    );
    // Damage excuses the restore of version three, and T1's own timed-out
    // attempt, which lands alone, can supply the hit where it is invoked
    // ahead of the hit's response. Behind the hit it supplies nothing, and
    // neither does one that T1's acknowledged cover of its version takes
    // out ahead of the hit.
    judges(
        "damage, no invalidation, T1's own attempt, a hit",
        &damaged(Behind::Damage, None, true, true, true),
        Due::Passes,
    );
    for (case, covered) in [
        (
            "damage, no invalidation, a hit, T1's own attempt behind it",
            false,
        ),
        (
            "damage, no invalidation, T1's own attempt under its cover, a hit",
            true,
        ),
    ] {
        let mut s = Script::new();
        publishes(&mut s, A, 3, false, TIMED_OUT);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        publishes(&mut s, A, 5, true, TIMED_OUT);
        s.damaged(RECOVERED, Some(0));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if covered {
            attempt(&mut s, 7, None);
            covers(&mut s, Some((7, 7)), ACK);
        }
        hit(&mut s, K, A);
        if !covered {
            attempt(&mut s, 7, None);
        }
        judges(case, &s.finish(), Due::Undecided);
    }
    // A plain attempt that an acknowledged cover takes out for certain
    // supplies nothing. T0 attempts A at version five, closes a cover of
    // `cover` as `outcome` and attempts A at version six with the witness;
    // `behind` follows, and T1 hits A or, where `restores`, restores it.
    type Closed = ((u64, u64), Outcome);
    let covered_attempt = |(cover, outcome): Closed, behind: Behind, restores: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        attempt(&mut s, 5, None);
        covers(&mut s, Some(cover), outcome);
        publishes(&mut s, A, 6, true, TIMED_OUT);
        match behind {
            Behind::Damage => {
                s.damaged(RECOVERED, Some(0));
            }
            Behind::Other(outcome) => publishes(&mut s, B, 7, false, outcome),
            _ => {}
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if restores {
            s.restore(K, A, CUT);
        } else {
            hit_at(&mut s, 1);
        }
        s.finish()
    };
    for (follows, behind) in [
        ("B acknowledged", Behind::Other(ACK)),
        ("damage", Behind::Damage),
        ("nothing", Behind::Nothing),
    ] {
        let case = format!("a plain attempt under a cover of three to five, {follows}, a hit");
        judges(
            &case,
            &covered_attempt(((3, 5), ACK), behind, false),
            read_live_only,
        );
        let case = format!("a plain attempt under a cover of three to five, {follows}, restored");
        let due = Due::LiveOnly(ActionKind::Restore);
        judges(&case, &covered_attempt(((3, 5), ACK), behind, true), due);
    }
    // Under a timed-out cover of versions three to five, or ahead of the
    // answer of an acknowledged cover of version three, the plain attempt
    // is not out for certain. It alone could supply the hit, and no row
    // shows that a load brought it: the key is undecided.
    judges(
        "a plain attempt under a timed-out cover of three to five, B acknowledged, a hit",
        &covered_attempt(((3, 5), TIMED_OUT), Behind::Other(ACK), false),
        Due::Undecided,
    );
    judges(
        "a plain attempt ahead of an acknowledged cover of version three, a hit",
        &covered_attempt(((3, 3), ACK), Behind::Other(ACK), false),
        Due::Undecided,
    );
    // Behind the acknowledged cover of version three and the witnessed
    // attempt, T1 acknowledges A at version seven and hits it: the omission
    // is right and T1's own publication supplies the hit.
    judges(
        "a covered version, a witnessed attempt, T1's acknowledged publication, a hit",
        &superseded((true, third, false, true, false), |s| {
            publishes(s, A, 7, false, ACK);
            hit_at(s, 1);
        }),
        Due::Passes,
    );
    // A refusal by a later tenure. T1 names A nowhere, or evicts it where
    // `first`, and T2 activates from the same cut and evicts A. Neither
    // restores anything, so each eviction can be its recovery's refusal of
    // the witnessed attempt, and a pass is due: the acknowledged cover
    // took version three out. Read as an eviction of the cut's entry, each
    // fails, so the readings part.
    for first in [false, true] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, third, ACK);
        publishes(&mut s, A, 5, true, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if first {
            s.evict(K, A);
        }
        s.activate(RECOVERED, Some(T2), Some(CUT));
        s.evict(K, A);
        let case = format!("an eviction by T2 from the same cut, one by T1 {first}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // A later tenure's restore from another cut. T1 names A nowhere and
    // attempts A at version seven; a second cut captures A behind that,
    // and T2 activates from it and restores A. The restore is the
    // attempt's, so T1 owed nothing, with T0's witnessed attempt where
    // `again` and without it. With the witness on T1's attempt no load
    // holds it, and T2's restore fails.
    let recaptured = |again: bool, witnessed: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, third, ACK);
        if again {
            publishes(&mut s, A, 5, true, TIMED_OUT);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        publishes(&mut s, A, 7, witnessed, TIMED_OUT);
        s.captured(RECOVERED, (K, A), second, (0, 1));
        s.activate(RECOVERED, Some(T2), Some(second));
        s.restore(K, A, second);
        s.finish()
    };
    for again in [true, false] {
        let case = format!("restored by T2 from a cut behind T1's attempt, T0's {again}");
        judges(&case, &recaptured(again, false), Due::Passes);
    }
    judges(
        "restored by T2 from a cut behind T1's witnessed attempt",
        &recaptured(true, true),
        Due::LiveOnly(ActionKind::Restore),
    );
    // The cut that T2 restores from, and where it captured A beside T1's
    // attempt at version seven: the first cut once more behind the attempt
    // (`Some(true)`), the first cut with no capture more (`None`), or a
    // second cut ahead of the attempt (`Some(false)`).
    let restored_from = |again: Option<bool>| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, third, ACK);
        publishes(&mut s, A, 5, true, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if again == Some(false) {
            s.captured(RECOVERED, (K, A), second, (0, 1));
        }
        publishes(&mut s, A, 7, false, TIMED_OUT);
        if again == Some(true) {
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
        }
        let from = if again == Some(false) { second } else { CUT };
        s.activate(RECOVERED, Some(T2), Some(from));
        s.restore(K, A, from);
        s.finish()
    };
    // A restore by a later tenure behind T1's attempt records nothing for
    // T1, whichever cut it names, so T1 owed nothing. T2's own restore is
    // then judged from its cut. From the first cut, with a second capture
    // behind the attempt or with none, it stands on nothing that the cut's
    // first capture can hold, beside the attempt, and the key is undecided.
    for again in [Some(true), None] {
        let case = format!("restored by T2 from the first cut, captured again {again:?}");
        judges(&case, &restored_from(again), Due::Undecided);
    }
    // A second cut taken ahead of T1's attempt can hold the witnessed
    // version alone, since version three was out for certain: its entry is
    // live-only, and T2's restore of it fails.
    judges(
        "restored by T2 from a second cut taken ahead of T1's attempt",
        &restored_from(Some(false)),
        Due::LiveOnly(ActionKind::Restore),
    );
    // With no cover the cut's version three lands. T1's restore and hit of
    // it stand beside the witnessed attempt, and so does an eviction that
    // can be the recovery's refusal where damage excuses the restore.
    for (case, damage) in [
        ("no invalidation, A restored and hit", false),
        ("no invalidation, damage, an eviction by T1", true),
    ] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        publishes(&mut s, A, 5, true, TIMED_OUT);
        if damage {
            s.damaged(RECOVERED, Some(0));
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if damage {
            s.evict(K, A);
        } else {
            s.restore(K, A, CUT);
            hit_at(&mut s, 1);
        }
        judges(case, &s.finish(), Due::Passes);
    }
    // Something of the key is open: a second attempt of A, or a timed-out
    // cover, beside T1's restore of A and T2's activation. Where `acked`,
    // T0 acknowledges A ahead of its attempt of B.
    let open = |second: bool, cover: bool, acked: bool, read: bool| {
        let mut s = Script::new();
        if acked {
            publishes(&mut s, A, 3, false, ACK);
        }
        publishes(&mut s, B, 2, true, TIMED_OUT);
        if !acked {
            attempt(&mut s, 3, None);
        }
        if second {
            attempt(&mut s, 4, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        if cover {
            covers(&mut s, Some((9, 9)), TIMED_OUT);
        }
        s.activate(RECOVERED, Some(T2), Some(CUT));
        if read {
            let lookup = s.begin_lookup(K, ClockSample::Seconds(1));
            s.end_lookup(lookup, HIT, Some(B));
        }
        s.finish()
    };
    judges("nothing open", &open(false, false, false, false), Due::Lost);
    judges(
        "a second attempt of A",
        &open(true, false, false, false),
        Due::Undecided,
    );
    judges(
        "a timed-out cover",
        &open(false, true, false, false),
        Due::Undecided,
    );
    judges(
        "a live-only read behind a timed-out cover",
        &open(false, true, true, true),
        Due::Undecided,
    );
    // A capture that names no publication, behind T0's invalidation
    // `(versions)`: T1's attempt and restore, or T1's attempt with the
    // witness and T2's hit where `twice`.
    let unnamed = |invalidation: Option<Option<(u64, u64)>>, twice: bool| {
        let mut s = Script::new();
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if let Some(range) = invalidation {
            covers(&mut s, range, ACK);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        publishes(&mut s, A, 5, twice, TIMED_OUT);
        if twice {
            s.activate(RECOVERED, Some(T2), Some(CUT));
            hit_at(&mut s, 1);
        } else {
            s.restore(K, A, CUT);
        }
        s.finish()
    };
    for twice in [false, true] {
        let case = format!("no publication named, invalidated, T2 {twice}");
        judges(&case, &unnamed(Some(None), twice), Due::Undecided);
    }
    judges(
        "no publication named, restored",
        &unnamed(None, false),
        Due::Passes,
    );
    judges(
        "no publication named, a hit by T2",
        &unnamed(None, true),
        Due::Lost,
    );
    // A cover of T0 that T1's end of B proves where `ends`.
    let proved = |ends: bool, later: bool| {
        let mut s = Script::new();
        attempt(&mut s, 1, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, Some((1, 3)), TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let mut publication = s.begin_publish(K, B, BODY, Some(100));
        publication.set_version(3);
        s.close(publication, Some(ACK));
        if ends {
            s.ended(K, B, Expiry);
        }
        if later {
            attempt(&mut s, 7, None);
        }
        s.restore(K, A, CUT);
        s.finish()
    };
    judges(
        "a cover that an end of B proves",
        &proved(true, true),
        Due::Undecided,
    );
    judges(
        "the same cover with no end of B",
        &proved(false, true),
        Due::Passes,
    );
    // A cover of version one by the activated tenure beside an attempt of A
    // at version five below it: T0's behind the capture, or T1's ahead of
    // its restore with the cover and a hit in T2 where `twice`. With the
    // witness no load holds the attempt. Without it the attempt was made
    // while version one stood, so by one reading it could only be refused.
    // The key is undecided in each.
    let own_cover = |witnessed: bool, twice: bool| {
        let mut s = Script::new();
        attempt(&mut s, 1, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if !twice {
            publishes(&mut s, A, 5, witnessed, TIMED_OUT);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if twice {
            publishes(&mut s, A, 5, witnessed, TIMED_OUT);
            s.restore(K, A, CUT);
            s.activate(RECOVERED, Some(T2), Some(CUT));
        }
        covers(&mut s, Some((1, 1)), ACK);
        if twice {
            hit_at(&mut s, 1);
        } else {
            s.restore(K, A, CUT);
        }
        s.finish()
    };
    for twice in [false, true] {
        let case = format!("the tenure's own cover beside a witnessed attempt, T2 {twice}");
        judges(&case, &own_cover(true, twice), Due::Undecided);
        let case = format!("the tenure's own cover beside a plain attempt, T2 {twice}");
        judges(&case, &own_cover(false, twice), Due::Undecided);
    }
    // The nearest histories that fail, each at the row named.
    let covered = "a recorded restore of a covered version";
    let covered_hit = "a hit of a version an acknowledged invalidation covered";
    let live_only = "a recovery restored a live-only entry";
    let lost = "a retained entry outside every damage set was lost on host loss";
    let selected = "a removal selected a label an invalidation covered";
    let stale = "a recovery-time stale refusal stood in for a recorded eviction";
    let fails = [
        (
            "an eviction by T1 with no attempt of T0 behind the capture",
            superseded((true, third, false, false, false), |s| s.evict(K, A)),
            (selected, ActionKind::Evict, A),
        ),
        (
            "no cover, T1's acknowledged publication, an eviction",
            {
                let mut s = Script::new();
                attempt(&mut s, 3, None);
                s.captured(RECOVERED, (K, A), CUT, (0, 1));
                s.activate(RECOVERED, Some(T1), Some(CUT));
                publishes(&mut s, A, 7, false, ACK);
                s.evict(K, A);
                s.finish()
            },
            (stale, ActionKind::Captured, A),
        ),
        (
            "a timed-out invalidation with no version behind the fill of the witnessed attempt",
            refilled(None, true),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same with no witness on the attempt",
            refilled(None, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "an attempt across an invalidation with no version, from a fill ahead of it",
            across(false, false, false, TIMED_OUT, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same by T1",
            across(false, true, false, TIMED_OUT, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same with the witness",
            across(true, false, false, TIMED_OUT, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same acknowledged",
            across(false, false, false, ACK, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same acknowledged, by T1",
            across(false, true, false, ACK, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same acknowledged, a hit",
            across(false, false, false, ACK, true),
            (lost, ActionKind::Captured, A),
        ),
        (
            "the same acknowledged, by T1, a hit",
            across(false, true, false, ACK, true),
            (lost, ActionKind::Captured, A),
        ),
        (
            "an acknowledged attempt, a timed-out cover of three to seven, a hit",
            reached(Some((3, 7)), false, 0),
            (lost, ActionKind::Captured, A),
        ),
        (
            "the same with an eviction",
            reached(Some((3, 7)), false, 1),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same with an eviction behind the restore of C",
            reached(Some((3, 7)), false, 2),
            (lost, ActionKind::Captured, A),
        ),
        (
            "an acknowledged attempt, a timed-out invalidation with no version, a hit",
            reached(None, false, 0),
            (lost, ActionKind::Captured, A),
        ),
        (
            "the same with an eviction",
            reached(None, false, 1),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same with an eviction behind the restore of C",
            reached(None, false, 2),
            (lost, ActionKind::Captured, A),
        ),
        (
            "T0's timed-out cover of three to seven, T1's acknowledged attempt, a hit",
            reached(Some((3, 7)), true, 0),
            (lost, ActionKind::Captured, A),
        ),
        (
            "T1's cover of the one attempt at version five, with the witness, an eviction",
            covered_ahead(5, true, 0),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same without the witness",
            covered_ahead(5, false, 0),
            (stale, ActionKind::Captured, A),
        ),
        (
            "T1's cover of T0's attempt at version seven behind the timed-out cover",
            covered_ahead(7, false, 1),
            (stale, ActionKind::Captured, A),
        ),
        (
            "T1's cover of its own attempt at version seven",
            covered_ahead(7, false, 2),
            (stale, ActionKind::Captured, A),
        ),
        (
            "T0's cover of one of two attempts, a timed-out cover of the other",
            both_out(true),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same with no witness on the covered attempt",
            both_out(false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "a hit of B behind the fill inside the invalidation, an eviction",
            pinned(true, false, ACK, false, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same with a hit",
            pinned(true, false, ACK, true, false),
            (lost, ActionKind::Captured, A),
        ),
        (
            "the same by T1, an eviction",
            pinned(true, true, ACK, false, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same with a timed-out attempt, an eviction",
            pinned(true, false, TIMED_OUT, false, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same where the capture names no publication, an eviction",
            pinned(false, false, ACK, false, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same where the capture names no publication, a hit",
            pinned(false, false, ACK, true, false),
            (lost, ActionKind::Captured, A),
        ),
        (
            "a hit that the clock places behind a timed-out cover of three to seven",
            clocked(true, Some((3, 7)), false),
            (lost, ActionKind::Captured, A),
        ),
        (
            "a hit that the clock places behind a timed-out invalidation with no version",
            clocked(true, None, false),
            (lost, ActionKind::Captured, A),
        ),
        (
            "the same where the capture names no publication",
            clocked(false, None, false),
            (lost, ActionKind::Captured, A),
        ),
        (
            "an invalidation that opens ahead of the fill and of version three, an eviction",
            opened_ahead(true, false, ACK, TIMED_OUT, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same with a hit",
            opened_ahead(true, false, ACK, TIMED_OUT, true),
            (lost, ActionKind::Captured, A),
        ),
        (
            "the same with the invalidation acknowledged, an eviction",
            opened_ahead(true, false, ACK, ACK, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same with a timed-out attempt, an eviction",
            opened_ahead(true, false, TIMED_OUT, TIMED_OUT, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same where the capture names no publication, an eviction",
            opened_ahead(false, false, ACK, TIMED_OUT, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same where the capture names no publication, the invalidation acknowledged",
            opened_ahead(false, false, ACK, ACK, false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "B acknowledged inside the window and hit behind the fill of A, a hit",
            walled(true),
            (lost, ActionKind::Captured, A),
        ),
        (
            "the same with an eviction",
            walled(false),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the same behind a timed-out cover of version three",
            {
                let mut s = Script::new();
                attempt(&mut s, 3, None);
                s.captured(RECOVERED, (K, A), CUT, (0, 1));
                covers(&mut s, third, TIMED_OUT);
                s.activate(RECOVERED, Some(T1), Some(CUT));
                s.evict(K, A);
                s.finish()
            },
            (stale, ActionKind::Captured, A),
        ),
        (
            "a timed-out cover of three to five behind the witnessed attempt, an eviction",
            evicted(&[(wide, TIMED_OUT)], None),
            (stale, ActionKind::Captured, A),
        ),
        (
            "a timed-out cover with no version behind the witnessed attempt, an eviction",
            evicted(&[(None, TIMED_OUT)], None),
            (stale, ActionKind::Captured, A),
        ),
        (
            "T1's timed-out cover of three to five ahead of its eviction",
            evicted(&[], Some((wide, TIMED_OUT))),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the witnessed attempt covered for certain, a timed-out cover of version three",
            evicted(&[(Some((5, 5)), ACK), (third, TIMED_OUT)], None),
            (stale, ActionKind::Captured, A),
        ),
        (
            "the witnessed attempt and version three covered for certain, an eviction",
            evicted(&[(Some((5, 5)), ACK), (third, ACK)], None),
            (selected, ActionKind::Evict, A),
        ),
        (
            "the capture names no publication, T1's acknowledged publication, no B, a hit",
            superseded((false, third, false, true, false), |s| {
                publishes(s, A, 7, false, ACK);
                hit_at(s, 1);
            }),
            (lost, ActionKind::Captured, A),
        ),
        (
            "covered, acknowledged, published again by T1",
            restored(ACK, Some((true, false, TIMED_OUT)), false),
            (covered, ActionKind::Restore, A),
        ),
        (
            "covered, no second publication",
            restored(TIMED_OUT, None, false),
            (covered, ActionKind::Restore, A),
        ),
        (
            "no attempt, a hit by T2",
            used(false, None, true),
            (covered_hit, ActionKind::Lookup, A),
        ),
        (
            "every row in T2, the restore ahead of the end",
            split(false, true, Split::RestoreAndEndInT2),
            (live_only, ActionKind::VisibilityEnded, B),
        ),
        (
            "every row in T2, beside a witnessed A",
            split(true, false, Split::RestoreAndEndInT2),
            (live_only, ActionKind::VisibilityEnded, B),
        ),
        (
            "every row in T2, the end ahead of the restore",
            split(true, false, Split::EndAndRestoreInT2),
            (live_only, ActionKind::Restore, A),
        ),
        (
            "two cuts, no witness, no attempt",
            two_cuts(false, false),
            (lost, ActionKind::Captured, B),
        ),
        (
            "an end of B below a cut of A alone, no witnessed attempt of A",
            ended_below(false),
            (live_only, ActionKind::VisibilityEnded, B),
        ),
        (
            "the witness and both labels in one cut and one activation",
            witness_of_an_earlier_cut(false),
            (live_only, ActionKind::VisibilityEnded, B),
        ),
        (
            "damage, an acknowledged version three, a hit",
            damaged(Behind::Damage, Some(ACK), true, false, true),
            (covered_hit, ActionKind::Lookup, A),
        ),
        (
            "T0's acknowledged publication behind the capture, T1's invalidation with no version",
            {
                let mut s = Script::new();
                attempt(&mut s, 1, None);
                s.captured(RECOVERED, (K, A), CUT, (0, 1));
                publishes(&mut s, A, 5, false, ACK);
                s.activate(RECOVERED, Some(T1), Some(CUT));
                covers(&mut s, None, ACK);
                s.restore(K, A, CUT);
                s.finish()
            },
            (covered, ActionKind::Restore, A),
        ),
        (
            "nothing open, an acknowledged A, a hit of B by T2",
            open(false, false, true, true),
            (live_only, ActionKind::Lookup, B),
        ),
        (
            "no publication named, a cover of versions, restored",
            unnamed(Some(Some((1, 9))), false),
            (covered, ActionKind::Restore, A),
        ),
        (
            "no publication named, a cover of versions, a hit by T2",
            unnamed(Some(Some((1, 9))), true),
            (covered_hit, ActionKind::Lookup, A),
        ),
        (
            "a cover that an end of B proves, no attempt of T1",
            proved(true, false),
            (covered, ActionKind::Restore, A),
        ),
    ];
    for (case, history, (rule, kind, label)) in &fails {
        let row =
            (history.rows().iter()).rfind(|row| row.kind == *kind && row.label == Some(*label));
        let due = (*rule, row.expect("the row").op);
        let told = |verdict| match verdict {
            Verdict::Violation(failed) => Some((failed.rule.text(), failed.op)),
            _ => None,
        };
        assert_eq!(told(check(history)), Some(due), "{case}");
        let account = super::preservation::preserved(history);
        assert_eq!(
            account.map(|_| None).unwrap_or_else(told),
            Some(due),
            "{case}, the account"
        );
    }
}

/// Histories that pass where a failure is due, each beside the nearest
/// history that takes its due verdict, and histories that fail where a
/// pass may be due. They register what the check leaves
/// ([`super::retention`]): a check that joins an omission with another
/// label's use, and that holds a publication open across a capture to land
/// ahead of it, turns the passing arms.
///
/// In the first history the cut captures A at version three without the
/// witness and B at version two with it. T1 attempts B at version four and
/// hits B, and no row of T1 names A. With version two landed the hit is the
/// live-only B's, and with it refused nothing removed A, which T1 omits, so
/// a failure is due. The history passes, and fails at the hit without T1's
/// attempt. Behind a timed-out cover of versions three and four, which
/// takes T1's attempt out where it removes A, `check` passes the history as
/// well and the account leaves it undecided.
///
/// In the second history the cut captures B at version two without the
/// witness. T0 attempts A at version one with the witness and opens an
/// attempt at version three without it, sampled at second five, and the cut
/// captures A while that attempt is open. A lookup behind the capture
/// misses at second three, the attempt times out, and T1 restores and hits
/// both labels. Version three cannot land ahead of a miss that samples an
/// earlier second behind the capture, so the cut captured the witnessed
/// version, and a failure at the restore of A is due. The history passes.
/// It passes rightly with the miss sampled at second five.
///
/// In the third history no publication carries the witness. T0 attempts A
/// at version one and the cut captures A. T1 acknowledges a cover of
/// version one, attempts A at version two, restores A and hits it. The cut
/// holds version one alone, which T1 covered ahead of its restore, and
/// T1's own attempt supplies no restore from the cut: the key is undecided.
/// Without the attempt the key's own rule fails
/// the restore. The arm `AheadOfTheServedCapture` of
/// `an_unversioned_invalidation_above_the_landing_tenure_leaves_the_capture_unvouched`
/// ([`super::drop_tests`]) holds the same rows, with an
/// unversioned invalidation for the cover. Where T0 attempts A at version
/// three as well ahead of the capture, the cover leaves that attempt
/// alone, it may be the one that landed, and the pass is due.
///
/// In the fourth history T0 attempts B at version eight and A at version
/// one, the cut captures both, and T0 attempts B at version nine behind the
/// capture of B. T1 names neither label. The capture of B shows that its
/// label had landed, so the later attempt superseded nothing and A is
/// lost. As the rows stand the history passes: the attempt is read as one
/// that may have superseded A. A's attempt stands between the two at B,
/// and the reading at it refuses B's first one and loses B, so the key is
/// undecided. With one attempt at B the omission of A is a loss.
///
/// In the fifth history T0 makes both attempts at B ahead of the captures,
/// and T1 restores and hits B and names A nowhere. `check` passes rightly.
/// The account is withheld: the exclusion of A
/// rests on which attempt at B landed.
///
/// In the sixth history T0 attempts A at versions one and three without
/// the witness, the cut captures A, T0 acknowledges a cover of version one
/// and T1 omits A. An order in which the cut captured version one bears the
/// omission out. The check reports a loss, since version three may have
/// landed, and so it does behind a cover of version three alone. With
/// version one alone the omission passes.
///
/// In the last history no publication carries the witness. T0 acknowledges
/// B at version four and the cut captures B; T0 then attempts A at version
/// three and the cut captures A. T1 acknowledges A at version five,
/// restores A and omits B. The capture of A shows that version three
/// landed, behind B, and superseded it, so the omission of B may be due a
/// pass. The reading of B refuses version three beside the acknowledged
/// version five, nothing has then removed B, and the omission is a loss.
///
/// Two histories of two activations are undecided where a loss is due.
/// With no witness, T1 times out an
/// attempt of A and a cover of versions two and three and restores A, and
/// T2 from the same cut ends B: the restore needs the cover refused and
/// the end needs it landed. So do T1's end of B and T2's restore of A, in
/// that order. T1's attempt of A is a second one behind B's attempt, and
/// the reading at B's attempt parts from the rows as they stand; A was
/// captured ahead of T1's start, so that start gives no reading where
/// the rows as they stand pass. Two more pass where a loss is due: the
/// earlier tenure restores,
/// uses and ends nothing of the key. The account of the first is withheld,
/// and that of the second names an unknown exclusion. T1 from the first cut times out an
/// attempt of A, a cover of versions three and four and an attempt of B
/// with the witness, a second cut captures both labels, and T2 from it
/// ends B. And T1 from the first cut attempts B with the witness and
/// without it and times out a cover of versions three and four, a second
/// cut captures B alone, and T2 from it restores and hits B: nothing joins
/// T1's omission of A with T2's restore. Without the witnessed attempt of
/// B that omission is a loss.
///
/// In the last of all the cut captures A alone, behind T0's acknowledged
/// publication of B with the witness. T1 restores A and hits both labels.
/// No load holds B, and the check asks nothing of a label that the cut did
/// not capture, so the history passes.
///
/// An eviction behind a later tenure's own first restore: T0 acknowledges
/// B, the cut captures both labels, and T0 acknowledges a cover of A's
/// version and attempts A with the witness. T1 and T2 activate from the
/// cut and restore B, and T2 then evicts A. T2's eviction counts as a use,
/// and T1's omission fails as a loss. With the eviction in T1 and no T2
/// the key is undecided. The history of A's key alone reads the same, with
/// the mark of each tenure's first restore in the place of its restore of
/// B.
///
/// A use beside a timed-out cover of the captured version: T0 attempts A,
/// the cut captures it, and T0 times out a cover of that version and
/// attempts A with the witness. T1 attempts A, with the witness or without
/// it, and hits
/// it; or a second cut captures A behind T1's attempt, and T2 restores A
/// from it. In one legal order the cover landed and the row is the
/// attempt's, so a pass may be due. The check reports a loss: a use shows
/// that a timed-out cover took no hold. So it does where the attempt
/// behind the cover is T0's own, without the witness, beside a timed-out
/// cover of that attempt's version, and T1 hits A. And where an
/// acknowledged invalidation with no version overlaps the captured
/// version's attempt and an
/// attempt from a fill ahead of the capture times out behind its landing,
/// T1's hit of that attempt is a loss.
///
/// A hit of the capture's own tenure behind an acknowledged cover of the
/// captured version: T0 attempts A, the cut captures it, and T0
/// acknowledges a cover of that version, attempts A with the witness and
/// hits A. T1 names A nowhere, or evicts it. The attempt landed and T0
/// served it, no load holds it, and the cut's version is out, so a pass is
/// due. The check reads the hit as the entry's and keeps the entry
/// required: the omission is a loss, and the eviction the stale refusal.
///
/// More pass where a loss is due. A fill of the key that stays
/// current across the end of T0's eviction of A holds that eviction ahead
/// of the fill, and so ahead of the capture that stands behind the fill:
/// the eviction counts by its response, behind the capture. The visibility
/// end of an eviction closes behind the capture and reads as a new end.
/// An expiry stands that no
/// restore undoes, though the deadline that passed was a later attempt's.
/// And an attempt
/// whose tenure was open read its clock behind a
/// timed-out cover and ahead of a hit: its refused copy leaves that
/// sample off, and the cover lands behind the hit.
///
/// One is undecided where a loss is due: the visibility end of an eviction
/// that a restore undid, where a restore of its tenure overlaps the end.
#[test]
fn what_the_check_of_two_labels_leaves_passes_where_a_failure_is_due() {
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1, T2};
    // The first history with T1's attempt of B where `retry`, and behind it
    // a timed-out cover of version three to `cover`. T0 attempts A ahead of
    // B without the cover, and behind it with one.
    let omitted = |retry: bool, cover: Option<u64>| {
        let mut s = Script::new();
        if cover.is_none() {
            attempt(&mut s, 3, None);
        }
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        if cover.is_some() {
            attempt(&mut s, 3, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if retry {
            attempt_of_b(&mut s, 4, None);
        }
        if let Some(hi) = cover {
            let mut invalidation = s.begin_invalidate(K);
            invalidation.set_covers(Cover::Range { lo: 3, hi });
            s.close_custody(invalidation, TIMED_OUT);
        }
        let lookup = s.begin_lookup(K, ClockSample::Seconds(1));
        s.end_lookup(lookup, HIT, Some(B));
        s.finish()
    };
    // The second history with the miss behind the capture sampled at `miss`.
    let across_the_capture = |miss: u64| {
        let mut s = Script::new();
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        witnessed_attempt(&mut s, None);
        let mut open = s.begin_publish(K, A, BODY, None);
        open.set_version(3);
        open.set_clock(ClockSample::Seconds(5));
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let lookup = s.begin_lookup(K, ClockSample::Seconds(miss));
        s.end_lookup(lookup, MISSING, None);
        s.close_custody(open, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, B, CUT);
        s.restore(K, A, CUT);
        hit(&mut s, K, B);
        hit(&mut s, K, A);
        s.finish()
    };
    let shown = |history: &History| {
        let told = |verdict| match verdict {
            Verdict::Pass(_) => None,
            Verdict::Violation(failed) => Some((failed.rule.text(), failed.op)),
            verdict @ Verdict::Inconclusive(_) => panic!("{verdict:?}"),
        };
        let account = preserved(history).map(|_| None).unwrap_or_else(told);
        assert_eq!(account, told(check(history)), "the account");
        account
    };
    // The third history, with T1's attempt of A where `retry` and T0's
    // attempt at version three ahead of the capture where `uncovered`.
    let covered_by_the_tenure = |retry: bool, uncovered: bool| {
        let mut s = Script::new();
        attempt(&mut s, 1, None);
        if uncovered {
            attempt(&mut s, 3, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        invalidate_version(&mut s, 1, ACK);
        if retry {
            attempt(&mut s, 2, None);
        }
        s.restore(K, A, CUT);
        hit(&mut s, K, A);
        s.finish()
    };
    // The fourth and fifth histories: T0 attempts B at version eight and A
    // at version one, and B again at version nine behind the captures
    // (`Some(true)`), ahead of them (`Some(false)`) or not at all. T1
    // restores and hits B where `restored`.
    let other_label = |second: Option<bool>, restored: bool| {
        let mut s = Script::new();
        attempt_of_b(&mut s, 8, None);
        attempt(&mut s, 1, None);
        if second == Some(false) {
            attempt_of_b(&mut s, 9, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        if second == Some(true) {
            attempt_of_b(&mut s, 9, None);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if restored {
            s.restore(K, B, CUT);
            hit(&mut s, K, B);
        }
        s.finish()
    };
    // The sixth history, with T0's attempt at version three where `second`
    // and its cover of version `covered`.
    let one_covered = |second: bool, covered: u64| {
        let mut s = Script::new();
        attempt(&mut s, 1, None);
        if second {
            attempt(&mut s, 3, None);
        }
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        invalidate_version(&mut s, covered, ACK);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.finish()
    };
    let passes = [
        ("an omission beside a use", omitted(true, None)),
        (
            "an attempt open across the capture, a miss ahead of its sample",
            across_the_capture(3),
        ),
        // Due: the attempt may have landed ahead of the capture.
        (
            "an attempt open across the capture, a miss at its sample",
            across_the_capture(5),
        ),
        // Due: the attempt at version three may be the one that landed.
        (
            "a cover and an attempt of the activated tenure, a second attempt that stays uncovered",
            covered_by_the_tenure(true, true),
        ),
        ("one attempt, covered, A omitted", one_covered(false, 1)),
    ];
    for (case, history) in &passes {
        assert_eq!(shown(history), None, "{case}");
    }
    // Two attempts at B ahead of the captures, A omitted: `check` passes,
    // and the account is withheld, since A's attempt stands between the
    // two at B and the exclusion of A rests on which of them landed.
    let twice = other_label(Some(false), true);
    let passed = check(&twice);
    assert!(matches!(passed, Verdict::Pass(_)), "{passed:?}");
    let account = preserved(&twice).map(|_| ());
    assert!(
        matches!(
            account,
            Err(Verdict::Inconclusive(Inconclusive::Republished { .. }))
        ),
        "two attempts at B ahead of the captures, the account: {account:?}"
    );
    // An attempt at B behind its capture, A omitted: A's attempt stands
    // between the two at B, and the reading at it refuses B's first one.
    let behind = check(&other_label(Some(true), false));
    assert!(
        matches!(
            behind,
            Verdict::Inconclusive(Inconclusive::Republished { .. })
        ),
        "an attempt at B behind its capture, A omitted: {behind:?}"
    );
    // The third history: T1's restore stands behind its own acknowledged
    // cover of the one version that the cut can hold.
    let third = check(&covered_by_the_tenure(true, false));
    assert!(
        matches!(
            third,
            Verdict::Inconclusive(Inconclusive::Republished { .. })
        ),
        "a cover and an attempt of the activated tenure ahead of its restore: {third:?}"
    );
    let lost = "a retained entry outside every damage set was lost on host loss";
    for (case, history) in [
        ("one attempt at B, A omitted", other_label(None, false)),
        (
            "one attempt at B, B restored, A omitted",
            other_label(None, true),
        ),
        (
            "two attempts, the first covered, A omitted",
            one_covered(true, 1),
        ),
        (
            "two attempts, the second covered, A omitted",
            one_covered(true, 3),
        ),
    ] {
        let capture = (history.rows().iter())
            .rfind(|row| row.kind == ActionKind::Captured && row.label == Some(A));
        let due = (lost, capture.expect("the capture of A").op);
        assert_eq!(shown(&history), Some(due), "{case}");
    }
    let bare = covered_by_the_tenure(false, false);
    let restore = (bare.rows().iter()).rfind(|row| row.kind == ActionKind::Restore);
    let due = (
        "a recorded restore of a covered version",
        restore.expect("the restore").op,
    );
    assert_eq!(shown(&bare), Some(due), "a cover of the tenure, no attempt");
    let covered = omitted(true, Some(4));
    let passed = check(&covered);
    assert!(matches!(passed, Verdict::Pass(_)), "{passed:?}");
    let account = preserved(&covered).map(|_| ());
    assert!(
        matches!(
            account,
            Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { .. }))
        ),
        "{account:?}"
    );
    let fails = [(
        "a use beside an omission with no attempt of the tenure",
        omitted(false, None),
        (ActionKind::Lookup, B),
    )];
    for (case, history, (kind, label)) in &fails {
        let row =
            (history.rows().iter()).rfind(|row| row.kind == *kind && row.label == Some(*label));
        let due = (
            "a recovery restored a live-only entry",
            row.expect("the row").op,
        );
        assert_eq!(shown(history), Some(due), "{case}");
    }
    // The last history.
    let mut s = Script::new();
    let mut publication = s.begin_publish(K, B, BODY, None);
    publication.set_version(4);
    s.close(publication, Some(ACK));
    let superseded = s.captured(RECOVERED, (K, B), CUT, (0, 2));
    attempt(&mut s, 3, None);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    let mut publication = s.begin_publish(K, A, BODY, None);
    publication.set_version(5);
    s.close(publication, Some(ACK));
    s.restore(K, A, CUT);
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(shown(&s.finish()), Some((lost, superseded)));

    // Two activations, and a label that the cut did not capture. In the
    // first two T1 attempts A again behind B's attempt, a point between
    // A's two attempts; A was captured ahead of T1's start, which gives
    // no reading on a pass. `check` is
    // undecided, where a loss is due. `check` passes the next two, where
    // a loss is due: the account of the first is withheld, and that of
    // the second is an unknown exclusion.
    let second = CutId(CUT.0 + 1);
    let unknown = |history: &History| {
        let passed = check(history);
        assert!(matches!(passed, Verdict::Pass(_)), "{passed:?}");
        let account = preserved(history).map(|_| ());
        matches!(
            account,
            Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { .. }))
        )
    };
    // T1 times out an attempt of A and a cover of versions two and three
    // and restores A, and T2 from the same cut ends B.
    let mut s = Script::new();
    attempt(&mut s, 3, None);
    attempt_of_b(&mut s, 2, None);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, B), CUT, (0, 2));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    attempt(&mut s, 5, None);
    let mut cover = s.begin_invalidate(K);
    cover.set_covers(Cover::Range { lo: 2, hi: 3 });
    s.close_custody(cover, TIMED_OUT);
    s.restore(K, A, CUT);
    s.activate(RECOVERED, Some(T2), Some(CUT));
    s.ended(K, B, super::outcome::VisibilityCause::Expiry);
    let parted = check(&s.finish());
    assert!(
        matches!(
            parted,
            Verdict::Inconclusive(Inconclusive::Republished { .. })
        ),
        "one cut, T1 restores A and T2 ends B: {parted:?}"
    );
    // The same with the end ahead of the restore: T1 ends B, and T2 from
    // the same cut restores A.
    let mut s = Script::new();
    attempt(&mut s, 3, None);
    attempt_of_b(&mut s, 2, None);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, B), CUT, (0, 2));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    attempt(&mut s, 5, None);
    let mut cover = s.begin_invalidate(K);
    cover.set_covers(Cover::Range { lo: 2, hi: 3 });
    s.close_custody(cover, TIMED_OUT);
    s.ended(K, B, super::outcome::VisibilityCause::Expiry);
    s.activate(RECOVERED, Some(T2), Some(CUT));
    s.restore(K, A, CUT);
    let parted = check(&s.finish());
    assert!(
        matches!(
            parted,
            Verdict::Inconclusive(Inconclusive::Republished { .. })
        ),
        "one cut, T1 ends B and T2 restores A: {parted:?}"
    );
    // T1 from the first cut times out an attempt of A, a cover of versions
    // three and four and an attempt of B with the witness, a second cut
    // captures both labels, and T2 from it ends B.
    let mut s = Script::new();
    attempt(&mut s, 3, None);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    attempt(&mut s, 5, None);
    let mut cover = s.begin_invalidate(K);
    cover.set_covers(Cover::Range { lo: 3, hi: 4 });
    s.close_custody(cover, TIMED_OUT);
    s.untrusted_next(K);
    attempt_of_b(&mut s, 4, None);
    s.captured(RECOVERED, (K, A), second, (0, 1));
    s.captured(RECOVERED, (K, B), second, (0, 2));
    s.activate(RECOVERED, Some(T2), Some(second));
    s.ended(K, B, super::outcome::VisibilityCause::Expiry);
    // T2 records no row of A, whose second attempt stands behind the
    // first cut's capture, so a point is asked for the omission. `check`
    // passes in every reading, where a loss is due, and the account is
    // withheld.
    let twice = s.finish();
    let passed = check(&twice);
    assert!(
        matches!(passed, Verdict::Pass(_)),
        "two cuts, T2 ends B: {passed:?}"
    );
    let account = preserved(&twice).map(|_| ());
    assert!(
        matches!(
            account,
            Err(Verdict::Inconclusive(Inconclusive::Republished { .. }))
        ),
        "two cuts, T2 ends B, the account: {account:?}"
    );
    // O: T1 from the first cut names A nowhere, attempts B with the witness
    // where `witnessed` and without it, and times out a cover of versions
    // three and four; a second cut captures B alone, and T2 from it
    // restores and hits B.
    let omitted_below = |witnessed: bool| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if witnessed {
            s.untrusted_next(K);
            attempt_of_b(&mut s, 2, None);
        }
        attempt_of_b(&mut s, 4, None);
        let mut cover = s.begin_invalidate(K);
        cover.set_covers(Cover::Range { lo: 3, hi: 4 });
        s.close_custody(cover, TIMED_OUT);
        s.captured(RECOVERED, (K, B), second, (0, 2));
        s.activate(RECOVERED, Some(T2), Some(second));
        s.restore(K, B, second);
        hit(&mut s, K, B);
        s.finish()
    };
    assert!(unknown(&omitted_below(true)), "T1 names A nowhere");
    let control = omitted_below(false);
    let capture = (control.rows().iter())
        .find(|row| row.kind == ActionKind::Captured && row.label == Some(A));
    let due = (lost, capture.expect("the capture of A").op);
    assert_eq!(shown(&control), Some(due), "no attempt with the witness");
    // A label that the cut did not capture: T0 acknowledges B with the
    // witness, the cut captures A alone, and T1 restores A and hits both.
    let mut s = Script::new();
    s.untrusted_next(K);
    let mut publication = s.begin_publish(K, B, BODY, None);
    publication.set_version(2);
    s.close(publication, Some(ACK));
    let mut publication = s.begin_publish(K, A, BODY, None);
    publication.set_version(3);
    s.close(publication, Some(ACK));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    hit(&mut s, K, A);
    hit(&mut s, K, B);
    assert_eq!(shown(&s.finish()), None, "a hit of a label outside the cut");
    // An eviction behind a later tenure's own first restore. T0
    // acknowledges B, the cut captures A and B, and T0 acknowledges a cover
    // of A's version and attempts A with the witness. T1 restores B, and
    // where `later` T2 activates from the same cut and restores B; the
    // last tenure then evicts A. T2's eviction counts as a use, and T1's
    // omission fails as a loss, where the same rows in T1 read undecided.
    // Where `marked` the history is of A's key alone, and the mark of each
    // tenure's first restore stands in the place of its restore of B.
    let evicted_behind = |later: bool, marked: bool| {
        let first_restore = |s: &mut Script, tenure: Tenure| {
            if marked {
                s.in_tenure(Some(tenure));
                s.cut_recorded(RECOVERED, CUT);
                s.in_tenure(None);
            } else {
                s.restore(K, B, CUT);
            }
        };
        let mut s = Script::new();
        if !marked {
            let mut publication = s.begin_publish(K, B, BODY, None);
            publication.set_version(2);
            s.close(publication, Some(ACK));
        }
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if !marked {
            s.captured(RECOVERED, (K, B), CUT, (0, 2));
        }
        let mut cover = s.begin_invalidate(K);
        cover.set_covers(Cover::Range { lo: 3, hi: 3 });
        s.close(cover, Some(ACK));
        s.untrusted_next(K);
        attempt(&mut s, 5, None);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        first_restore(&mut s, T1);
        if later {
            s.activate(RECOVERED, Some(T2), Some(CUT));
            first_restore(&mut s, T2);
        }
        s.evict(K, A);
        s.finish()
    };
    let lost_at_the_capture = |history: &History| {
        let capture = (history.rows().iter())
            .find(|row| row.kind == ActionKind::Captured && row.label == Some(A));
        Some((lost, capture.expect("the capture of A").op))
    };
    for marked in [false, true] {
        let history = evicted_behind(true, marked);
        let case = format!("T2 evicts A behind its restore, marked {marked}");
        assert_eq!(shown(&history), lost_at_the_capture(&history), "{case}");
        let undecided = check(&evicted_behind(false, marked));
        assert!(
            matches!(
                undecided,
                Verdict::Inconclusive(Inconclusive::Republished { .. })
            ),
            "T1 evicts A behind its restore, marked {marked}: {undecided:?}"
        );
    }
    // A use beside a timed-out cover of the captured version. T0 attempts A
    // at version three, the cut captures A, and T0 times out a cover of
    // version three and attempts A at version five with the witness. T1
    // attempts A at version seven, with the witness where `witnessed`. T1
    // hits A; or,
    // where `restored`, a second cut captures A behind the attempt and T2
    // restores A from it. In one legal order the cover landed and the row
    // is the attempt's. The check reports a loss: a use shows that a
    // timed-out cover took no hold.
    for (restored, witnessed) in [(false, false), (false, true), (true, false)] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        invalidate_version(&mut s, 3, TIMED_OUT);
        s.untrusted_next(K);
        attempt(&mut s, 5, None);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if witnessed {
            s.untrusted_next(K);
        }
        attempt(&mut s, 7, None);
        if restored {
            s.captured(RECOVERED, (K, A), second, (0, 1));
            s.activate(RECOVERED, Some(T2), Some(second));
            s.restore(K, A, second);
        } else {
            hit(&mut s, K, A);
        }
        let history = s.finish();
        let case = format!(
            "a timed-out cover of the captured version, restored {restored}, witnessed {witnessed}"
        );
        assert_eq!(shown(&history), lost_at_the_capture(&history), "{case}");
    }
    // The attempt behind the timed-out cover is T0's own, at version seven
    // without the witness, beside a timed-out cover of version seven, and
    // T1 hits A. In one legal order the first cover landed, the attempt
    // landed behind it and the second cover was refused.
    let mut s = Script::new();
    attempt(&mut s, 3, None);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    invalidate_version(&mut s, 3, TIMED_OUT);
    attempt(&mut s, 7, None);
    invalidate_version(&mut s, 7, TIMED_OUT);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    hit(&mut s, K, A);
    let history = s.finish();
    assert_eq!(
        shown(&history),
        lost_at_the_capture(&history),
        "T0's attempt behind a timed-out cover of the captured version"
    );
    // A hit of the capture's own tenure behind an acknowledged cover of
    // the captured version, which only T0's witnessed attempt behind that
    // cover explains. T1 names A nowhere, or evicts it where `evicted`.
    let stale = "a recovery-time stale refusal stood in for a recorded eviction";
    for evicted in [false, true] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        invalidate_version(&mut s, 3, ACK);
        s.untrusted_next(K);
        attempt(&mut s, 5, None);
        hit(&mut s, K, A);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if evicted {
            s.evict(K, A);
        }
        let history = s.finish();
        let failed = lost_at_the_capture(&history).map(|(_, op)| {
            let rule = if evicted { stale } else { lost };
            (rule, op)
        });
        let case = format!("T0's hit behind its acknowledged cover, evicted {evicted}");
        assert_eq!(shown(&history), failed, "{case}");
    }
    // An acknowledged invalidation with no version that overlaps version
    // three, and an attempt from a fill ahead of the capture that times
    // out behind it, with the witness where `witnessed`; T1 hits A. In one
    // legal order the invalidation landed between version three and the
    // fill, and the attempt landed. The check lands the invalidation ahead
    // of version three and gives that version the hit: a loss.
    for witnessed in [false, true] {
        let mut s = Script::new();
        let invalidation = s.begin_invalidate(K);
        attempt(&mut s, 3, None);
        let filled = s.fill(K, A, BODY);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if witnessed {
            s.untrusted_next(K);
        }
        let mut publication = s.open(filled, ActionKind::Publish, K, Some(A));
        publication.set_version(7);
        s.close_custody(publication, TIMED_OUT);
        s.close(invalidation, Some(ACK));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        hit(&mut s, K, A);
        let history = s.finish();
        let case = format!("a timed-out attempt behind an acknowledged invalidation, {witnessed}");
        assert_eq!(shown(&history), lost_at_the_capture(&history), "{case}");
    }
    // An eviction that a fill holds ahead of the capture. T0 acknowledges
    // A and opens an eviction of A, a fill of B completes and stays
    // current, the cut captures A, and the eviction ends while B's fill is
    // current: B's publication from that fill is refused behind it. The
    // eviction took effect ahead of the fill, and so ahead of the capture,
    // and T1's omission is a loss. The eviction counts by its response,
    // behind the capture, and the omission passes. Where the fill is used
    // up ahead of the eviction's end (`released`) the eviction can stand
    // behind the capture, and the pass is due.
    for released in [false, true] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        let mut eviction = Some(s.begin_evict(K, A));
        let filled = s.fill(K, B, BODY);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if !released {
            s.close(eviction.take().expect("the eviction"), None);
        }
        let publication = s.open(filled, ActionKind::Publish, K, Some(B));
        s.close(publication, Some(REFUSED));
        if let Some(eviction) = eviction {
            s.close(eviction, None);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let passed = check(&s.finish());
        assert!(
            matches!(passed, Verdict::Pass(_)),
            "an eviction that a fill holds, released {released}: {passed:?}"
        );
    }
    // The notice of an eviction that closes behind the restore. T1
    // restores A, evicts it, opens the visibility end of that eviction,
    // restores A again, and the visibility end closes; T2 from the same
    // cut names A nowhere. The notice reports the eviction that the second
    // restore undid, and a loss is due. Its response stands behind the
    // second restore, so it reads as a new end as the rows stand, and the
    // restore overlaps it: undecided.
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    s.evict(K, A);
    let notice = s.begin_ended(K, A, super::outcome::VisibilityCause::Eviction);
    s.restore(K, A, CUT);
    s.close(notice, None);
    s.activate(RECOVERED, Some(T2), Some(CUT));
    let parted = check(&s.finish());
    assert!(
        matches!(
            parted,
            Verdict::Inconclusive(Inconclusive::Republished { .. })
        ),
        "a notice that closes behind the restore: {parted:?}"
    );
    // The same notice ahead of a capture. T0 attempts A, evicts it and
    // opens the visibility end of that eviction, the cut captures A, and
    // the visibility end closes. It reports the eviction ahead of the
    // capture, and T1's omission is a loss. Its response stands behind
    // the capture, and the omission passes.
    let mut s = Script::new();
    attempt(&mut s, 3, None);
    s.evict(K, A);
    let notice = s.begin_ended(K, A, super::outcome::VisibilityCause::Eviction);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.close(notice, None);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    let passed = check(&s.finish());
    assert!(
        matches!(passed, Verdict::Pass(_)),
        "a notice that closes behind the capture: {passed:?}"
    );
    // An expiry whose deadline was a later attempt's. T0 attempts A at
    // version three with no deadline, the cut captures A, and T0 attempts
    // A at version seven, due at second five. T0 records A's expiry at
    // second ten, T1 restores A from the cut, and T2 names A nowhere. The
    // deadline that passed is version seven's, version three has none,
    // and a loss is due. No restore undoes an expiry, and the omission
    // passes.
    let mut s = Script::new();
    s.publish(J, C, BODY);
    attempt(&mut s, 3, None);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    attempt(&mut s, 7, Some(5));
    let lookup = s.begin_lookup(J, ClockSample::Seconds(10));
    s.end_lookup(lookup, HIT, Some(C));
    s.expire(K, A, 10);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    s.activate(RECOVERED, Some(T2), Some(CUT));
    let passed = check(&s.finish());
    assert!(
        matches!(passed, Verdict::Pass(_)),
        "an expiry of a later attempt's deadline: {passed:?}"
    );
    // A refused copy that lost its clock sample. T0 opens a lookup at
    // second nine, times out a cover of versions three to five, and opens
    // an attempt at version five that reads its clock at second five, with
    // its tenure open; the lookup hits A. T1 activates, the attempt times
    // out, and T1 misses at second three, which keeps the attempt's sample
    // out of T1. So the attempt read its clock in T0, behind the cover and
    // ahead of the hit, the cover took no hold, and the omission is a
    // loss. The refused copy of the attempt leaves that sample off, the
    // reading lands the cover behind the hit, and the history passes.
    let mut s = Script::new();
    attempt(&mut s, 3, None);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    let lookup = s.begin_lookup(K, ClockSample::Seconds(9));
    let mut cover = s.begin_invalidate(K);
    cover.set_covers(Cover::Range { lo: 3, hi: 5 });
    s.close_custody(cover, TIMED_OUT);
    let mut retry = s.begin_publish(K, A, BODY, None);
    retry.set_version(5);
    retry.set_clock(ClockSample::Seconds(5));
    retry.set_target(Place::AtLeast(Tenure::INITIAL));
    let read = s.end_lookup(lookup, HIT, Some(A));
    s.deliver(read, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.close_custody(retry, TIMED_OUT);
    let miss = s.begin_lookup(K, ClockSample::Seconds(3));
    s.end_lookup(miss, MISSING, None);
    assert!(unknown(&s.finish()), "a refused copy without its sample");
}

/// A recorded end of a captured label takes the entry out for a later
/// tenure only where it stands behind the capture and no restore put the
/// label back.
///
/// An end of an earlier tenure than the capture's stands ahead of the
/// capture, whenever its notice closes. T0 opens an end of A, T1 starts
/// cold and captures A, the end closes, and T2 from T1's cut names A
/// nowhere: the cut holds A, nothing behind the capture took it out, and
/// the omission is a loss, as it is where the end closes ahead of T1's
/// start. An end by T1 behind its own capture takes the entry out, and the
/// omission passes.
///
/// What a restore behind an end puts back turns on the end. T1 restores A,
/// ends it and restores it again, and T2 from the same cut names A
/// nowhere. Behind an eviction, the visibility end of one, or a notice,
/// the loss is T2's. Behind an expiry, or the visibility end of
/// one, the deadline stays passed, and the omission passes. Without the
/// second restore the end stands in each kind.
///
/// T0 ends A behind the capture, by an eviction or by a notice, and T1
/// restores it from the entry's cut or from a second cut: T2's omission
/// from the first cut is a loss. Where the restore may have brought
/// another publication of the label, a later attempt of T0 without the
/// witness that the entry's cut cannot hold, the end counts, and a second
/// look reads it as undone: the key is undecided. An attempt by the
/// restoring tenure or a later one, one with the witness, and one that was
/// refused are none that the restore brought, and the loss stays.
#[test]
fn an_end_takes_an_entry_out_behind_its_capture_until_a_restore_puts_it_back() {
    use super::tenure_golden::{CUT, T1, T2};
    let causes = [
        "the end of a grace",
        "collision collateral",
        "an expiry",
        "a visibility end by expiry",
        "an eviction",
    ];
    let ends = |s: &mut Script, how: usize| match how {
        0 => s.begin_ended(K, A, super::outcome::VisibilityCause::GraceEnd),
        1 => s.begin_ended(K, A, super::outcome::VisibilityCause::CollisionCollateral),
        2 => s.begin_expire(K, A, 10),
        3 => s.begin_ended(K, A, super::outcome::VisibilityCause::Expiry),
        _ => s.begin_evict(K, A),
    };
    // An acknowledged publication of A. Where the end is an expiry it is
    // due at second five, and a lookup of another key reads second ten.
    let published = |s: &mut Script, how: usize| {
        let due = matches!(how, 2 | 3).then_some(5);
        if due.is_some() {
            s.publish(J, C, BODY);
        }
        let publication = s.begin_publish(K, A, BODY, due);
        s.close(publication, Some(ACK));
        if due.is_some() {
            let lookup = s.begin_lookup(J, ClockSample::Seconds(10));
            s.end_lookup(lookup, HIT, Some(C));
        }
    };
    for (how, cause) in causes.iter().enumerate() {
        // T0's end is open across T1's cold start and capture, or closes
        // ahead of them; or T1 ends A behind its own capture.
        for (place, due) in [
            ("open across T1's capture", Due::Lost),
            ("closed ahead of T1's start", Due::Lost),
            ("by T1 behind its capture", Due::Passes),
        ] {
            let mut s = Script::new();
            published(&mut s, how);
            let mut open = matches!(due, Due::Lost).then(|| ends(&mut s, how));
            if place.starts_with("closed") {
                s.close(open.take().expect("T0's end"), None);
            }
            s.activate(RECOVERED, Some(T1), None);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            if matches!(due, Due::Passes) {
                open = Some(ends(&mut s, how));
            }
            if let Some(open) = open {
                s.close(open, None);
            }
            s.activate(RECOVERED, Some(T2), Some(CUT));
            judges(&format!("{cause} of T0's label, {place}"), &s.finish(), due);
        }
        // T1 restores A and ends it; it restores A again where `again`. No
        // restore undoes an expiry or the visibility end of one.
        for again in [true, false] {
            let due = if again && !matches!(how, 2 | 3) {
                Due::Lost
            } else {
                Due::Passes
            };
            let mut s = Script::new();
            published(&mut s, how);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            s.activate(RECOVERED, Some(T1), Some(CUT));
            s.restore(K, A, CUT);
            let end = ends(&mut s, how);
            s.close(end, None);
            if again {
                s.restore(K, A, CUT);
            }
            s.activate(RECOVERED, Some(T2), Some(CUT));
            let case = format!("{cause} behind T1's restore, restored again {again}");
            judges(&case, &s.finish(), due);
        }
    }
    // T0 attempts A, and ends it behind the capture, by an eviction or by
    // the end of a grace (`notice`). T1 names A nowhere; or it restores A
    // from the cut, or from a second cut that captured A behind the end,
    // and T2 from the first cut names A nowhere. A second attempt at A
    // stands at `again`: by T0 ahead of the second cut or behind it, plain,
    // which the restore may have brought, so that the key is undecided,
    // also where an acknowledged cover took that attempt out ahead of the
    // second cut, which the first reading does not ask;
    // or by T0 behind the second cut
    // with the witness, by T0 and refused outright, by T1 ahead of its
    // restore or behind it, or by T2, none of which the restore brought.
    let second = CutId(CUT.0 + 1);
    let lost = "a retained entry outside every damage set was lost on host loss";
    let ended = |notice: bool, restored: Option<CutId>, again: &str| {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if notice {
            s.ended(K, A, super::outcome::VisibilityCause::GraceEnd);
        } else {
            s.evict(K, A);
        }
        match again {
            "T0, ahead of the second cut" => attempt(&mut s, 7, None),
            "T0, covered ahead of the second cut" => {
                attempt(&mut s, 7, None);
                invalidate_version(&mut s, 7, ACK);
            }
            "T0, refused" => {
                let mut refused = s.begin_publish(K, A, BODY, None);
                refused.set_version(7);
                s.close(refused, Some(REFUSED));
            }
            _ => {}
        }
        if restored == Some(second) {
            s.captured(RECOVERED, (K, A), second, (0, 1));
        }
        match again {
            "T0, behind the second cut" => attempt(&mut s, 7, None),
            "T0, with the witness" => {
                s.untrusted_next(K);
                attempt(&mut s, 7, None);
            }
            _ => {}
        }
        s.activate(RECOVERED, Some(T1), Some(restored.unwrap_or(CUT)));
        if let Some(cut) = restored {
            if again == "T1, ahead of its restore" {
                attempt(&mut s, 7, None);
            }
            s.restore(K, A, cut);
            if again == "T1, behind its restore" {
                attempt(&mut s, 7, None);
            }
            s.activate(RECOVERED, Some(T2), Some(CUT));
            if again == "T2" {
                attempt(&mut s, 7, None);
            }
        }
        let failed = match check(&s.finish()) {
            Verdict::Pass(_) => Some(None),
            Verdict::Violation(failed) => Some(Some((failed.rule.text(), failed.op))),
            Verdict::Inconclusive(Inconclusive::Republished { .. }) => None,
            verdict @ Verdict::Inconclusive(_) => {
                panic!("{notice}, {restored:?}, {again}: {verdict:?}")
            }
        };
        (failed, (lost, captured))
    };
    // What is due: a pass (`Some(true)`), the loss, or an undecided key.
    for (notice, restored, again, due) in [
        (false, None, "", Some(true)),
        (false, Some(CUT), "", Some(false)),
        (false, Some(second), "", Some(false)),
        (false, Some(second), "T0, ahead of the second cut", None),
        (false, Some(second), "T0, behind the second cut", None),
        (
            false,
            Some(second),
            "T0, covered ahead of the second cut",
            None,
        ),
        (
            false,
            Some(CUT),
            "T0, covered ahead of the second cut",
            None,
        ),
        (false, Some(second), "T0, with the witness", Some(false)),
        (false, Some(second), "T0, refused", Some(false)),
        (false, Some(second), "T1, ahead of its restore", Some(false)),
        (false, Some(second), "T1, behind its restore", Some(false)),
        (false, Some(second), "T2", Some(false)),
        (true, Some(second), "", Some(false)),
        (true, Some(second), "T0, ahead of the second cut", None),
    ] {
        let (failed, loss) = ended(notice, restored, again);
        let expected = due.map(|passes| (!passes).then_some(loss));
        assert_eq!(
            failed, expected,
            "T0's end, a notice {notice}, restored from {restored:?}, again {again}"
        );
    }
    // The restore from the entry's own cut may have brought T0's plain
    // attempt at version seven, acknowledged or timed out, which stands
    // inside the end's interval or behind it, and T1's acknowledged cover
    // of version seven then took it out. The end is an eviction or, where
    // `notice`, the end of a grace. The first reading counts the end, the
    // second reads it as undone, and the key is undecided.
    for (acknowledged, ahead, notice) in [
        (true, false, false),
        (false, false, false),
        (false, true, false),
        (false, true, true),
    ] {
        let mut s = Script::new();
        attempt(&mut s, 3, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let mut eviction = Some(if notice {
            s.begin_ended(K, A, super::outcome::VisibilityCause::GraceEnd)
        } else {
            s.begin_evict(K, A)
        });
        if ahead {
            s.close(eviction.take().expect("the eviction"), None);
        }
        let mut later = s.begin_publish(K, A, BODY, None);
        later.set_version(7);
        if acknowledged {
            s.close(later, Some(ACK));
        } else {
            s.close_custody(later, TIMED_OUT);
        }
        if let Some(eviction) = eviction {
            s.close(eviction, None);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        invalidate_version(&mut s, 7, ACK);
        s.activate(RECOVERED, Some(T2), Some(CUT));
        let case = format!(
            "a restore that may have brought version seven, {acknowledged}, {ahead}, {notice}"
        );
        judges(&case, &s.finish(), Due::Undecided);
    }
    // A restore of the end's own tenure that overlaps the end: T1
    // restores A, records the end of a grace, restores A again inside the
    // end's interval, and T2 omits A. The end counts as the rows stand,
    // and the restore may stand behind it: undecided, also where T1 hits
    // A behind both, which shows that the restore stood behind the end.
    for hits in [true, false] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        let end = s.begin_ended(K, A, super::outcome::VisibilityCause::GraceEnd);
        s.restore(K, A, CUT);
        s.close(end, None);
        if hits {
            hit(&mut s, K, A);
        }
        s.activate(RECOVERED, Some(T2), Some(CUT));
        let case = format!("a restore inside the end's interval, a hit {hits}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // An end of an earlier tenure that was invoked ahead of the
    // activation and answers behind it. As the rows stand it ends no
    // residence below the activation; in one reading more its answer
    // stands just ahead of the activation and it does. T1 restores A,
    // evicts it and restores it again, and T2 omits A: the restore undid
    // the eviction, and the loss stands. A second eviction of T1 that
    // closes ahead of T2's activation takes A out again. One that is
    // open across the activation leaves the key undecided, where a pass
    // is due; so does T1's one eviction that is open across it.
    for (form, due) in [
        ("no second eviction", Due::Lost),
        ("a second eviction, closed ahead of T2", Due::Passes),
        (
            "a second eviction, open across T2's activation",
            Due::Undecided,
        ),
        ("one eviction, open across T2's activation", Due::Undecided),
    ] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        let mut open = None;
        if form.starts_with("one") {
            open = Some(s.begin_evict(K, A));
        } else {
            s.evict(K, A);
            s.restore(K, A, CUT);
            if form.ends_with("closed ahead of T2") {
                s.evict(K, A);
            }
            if form.ends_with("open across T2's activation") {
                open = Some(s.begin_evict(K, A));
            }
        }
        s.activate(RECOVERED, Some(T2), Some(CUT));
        if let Some(open) = open {
            s.close(open, None);
        }
        judges(form, &s.finish(), due);
    }
    // T0's eviction is open across the capture and T1's activation, and
    // the capture is the row just ahead of the activation: the moved
    // response stands at the capture's ordinal, not behind it, so the
    // end stays uncounted in that reading as well. The loss stands, as
    // on the base branch, where a pass may be due.
    let mut s = Script::new();
    s.publish(K, A, BODY);
    let eviction = s.begin_evict(K, A);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.close(eviction, None);
    judges(
        "an eviction open across the capture and T1's activation",
        &s.finish(),
        Due::Lost,
    );
    // The second eviction with a fill of B behind its start, which stays
    // current across T2's activation: the eviction took effect ahead of
    // the fill, so a pass is due. Undecided, as without the fill.
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    s.evict(K, A);
    s.restore(K, A, CUT);
    let eviction = s.begin_evict(K, A);
    let other = s.begin_publish(K, B, BODY, None);
    s.activate(RECOVERED, Some(T2), Some(CUT));
    s.close(eviction, None);
    s.close(other, Some(Outcome::NoInformation(NoInformation::Refused)));
    judges(
        "a second eviction ahead of a fill of B",
        &s.finish(),
        Due::Undecided,
    );
    // T0's eviction is open across T1's activation, and T0 hits A behind
    // that activation and ahead of the eviction's answer: the eviction
    // took effect behind the activation, and the loss is due. The
    // reading in which it answers ahead of the activation parts from the
    // rows as they stand: undecided.
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    let eviction = s.begin_evict(K, A);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.in_tenure(Some(Tenure::INITIAL));
    hit(&mut s, K, A);
    s.in_tenure(None);
    s.close(eviction, None);
    judges(
        "an eviction of T0 behind its hit behind T1's activation",
        &s.finish(),
        Due::Undecided,
    );
}

/// An end of the label ahead of the capture leaves open which attempt the
/// cut holds, where a later attempt may have landed behind it.
///
/// T0 publishes A at version three and ends it: by an eviction, an expiry,
/// the visibility end of either, the end of a grace or collision
/// collateral. It attempts A again at version five, and the cut captures
/// A. Nothing restored version three, so the cut may hold version five,
/// which T1 would owe. Where the rows as they stand pass the omission,
/// behind an acknowledged cover of version three or beside a witness on
/// it, the reading at the end has the entry owed, and the key is
/// undecided, with version three acknowledged or timed out. Where both
/// readings fail,
/// the loss stands. With a hit in the end's place version three stands at
/// the capture and version five is refused: the omission passes behind
/// the cover, and where version three carries the witness. Where no later
/// attempt stands, the end changes nothing.
///
/// The reading at the end has every row of the label up to the end as
/// recording nothing, a restore and a hit that is open across the end
/// among them, and asks whether the later attempt has a segment to land
/// in. So an acknowledged cover of both versions passes the omission; a
/// restore between the end and the capture, in a later tenure than the
/// end's, leaves the first reading alone; and so does a later attempt from a
/// fill that a cover revoked.
#[test]
fn an_end_ahead_of_the_capture_leaves_open_which_attempt_the_cut_holds() {
    use super::tenure_golden::{CUT, T1, T2};
    let uses = [
        "an eviction",
        "a visibility end by eviction",
        "the end of a grace",
        "collision collateral",
        "an expiry",
        "a visibility end by expiry",
        "a hit",
    ];
    let used = |s: &mut Script, how: usize| match how {
        0 => s.evict(K, A),
        1 => s.ended(K, A, super::outcome::VisibilityCause::Eviction),
        2 => s.ended(K, A, super::outcome::VisibilityCause::GraceEnd),
        3 => s.ended(K, A, super::outcome::VisibilityCause::CollisionCollateral),
        4 => s.expire(K, A, 10),
        5 => s.ended(K, A, super::outcome::VisibilityCause::Expiry),
        _ => {
            hit(s, K, A);
        }
    };
    for acknowledged in [false, true] {
        for witnessed in [false, true] {
            for (how, name) in uses.iter().enumerate() {
                for (later, cover) in [(true, true), (true, false), (false, true), (false, false)] {
                    let mut s = Script::new();
                    // An expiry needs a deadline and a later reading.
                    let due = matches!(how, 4 | 5).then_some(5);
                    if due.is_some() {
                        s.publish(J, C, BODY);
                    }
                    if witnessed {
                        s.untrusted_next(K);
                    }
                    let mut first = s.begin_publish(K, A, BODY, due);
                    first.set_version(3);
                    if acknowledged {
                        s.close(first, Some(ACK));
                    } else {
                        s.close_custody(first, TIMED_OUT);
                    }
                    if due.is_some() {
                        let lookup = s.begin_lookup(J, ClockSample::Seconds(10));
                        s.end_lookup(lookup, HIT, Some(C));
                    }
                    used(&mut s, how);
                    if later {
                        attempt(&mut s, 5, None);
                    }
                    s.captured(RECOVERED, (K, A), CUT, (0, 1));
                    if cover {
                        invalidate_version(&mut s, 3, ACK);
                    }
                    s.activate(RECOVERED, Some(T1), Some(CUT));
                    let passes = witnessed || cover;
                    let due = match (how < 6 && later, passes) {
                        (true, true) => Due::Undecided,
                        (false, true) => Due::Passes,
                        (_, false) => Due::Lost,
                    };
                    let case = format!(
                        "{name}, acknowledged {acknowledged}, witnessed {witnessed}, \
                         a later attempt {later}, a cover {cover}"
                    );
                    judges(&case, &s.finish(), due);
                }
            }
        }
    }
    let covers = |s: &mut Script, lo: u64, hi: u64| {
        let mut cover = s.begin_invalidate(K);
        cover.set_covers(Cover::Range { lo, hi });
        s.close(cover, Some(ACK));
    };
    let acknowledged_at_three = |s: &mut Script| {
        let mut first = s.begin_publish(K, A, BODY, None);
        first.set_version(3);
        s.close(first, Some(ACK));
    };
    let second = CutId(CUT.0 + 1);
    // A cover of both versions behind the capture passes the omission
    // whichever version the cut holds. T0's lookup is open across its
    // eviction of A and hits A behind it: the hit opened ahead of the
    // end's response and is version three's.
    for acknowledged in [true, false] {
        let mut s = Script::new();
        let mut first = s.begin_publish(K, A, BODY, None);
        first.set_version(3);
        if acknowledged {
            s.close(first, Some(ACK));
        } else {
            s.close_custody(first, TIMED_OUT);
        }
        let lookup = s.begin_lookup(K, ClockSample::Seconds(1));
        s.evict(K, A);
        let read = s.end_lookup(lookup, HIT, Some(A));
        s.deliver(read, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
        attempt(&mut s, 5, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        covers(&mut s, 3, 5);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let case = format!("a hit open across the eviction, acknowledged {acknowledged}");
        judges(&case, &s.finish(), Due::Passes);
    }
    // The same where T1 restores A from the first cut and evicts it ahead
    // of its attempt and of the second cut's capture: the restore stands
    // ahead of the end and is version three's.
    let mut s = Script::new();
    acknowledged_at_three(&mut s);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    s.evict(K, A);
    attempt(&mut s, 5, None);
    s.captured(RECOVERED, (K, A), second, (0, 1));
    covers(&mut s, 3, 5);
    s.activate(RECOVERED, Some(T2), Some(second));
    judges(
        "T1's restore ahead of its eviction",
        &s.finish(),
        Due::Passes,
    );
    // A restore between the end and the capture: T0's eviction is open
    // across T1's activation and restore. By tenure the restore stands
    // behind the end, so version three is back, T1's attempt is refused,
    // and the cover of version three passes the omission.
    let mut s = Script::new();
    acknowledged_at_three(&mut s);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    let eviction = s.begin_evict(K, A);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    s.close(eviction, None);
    attempt(&mut s, 5, None);
    s.captured(RECOVERED, (K, A), second, (0, 1));
    covers(&mut s, 3, 3);
    s.activate(RECOVERED, Some(T2), Some(second));
    judges("a restore between by tenure", &s.finish(), Due::Passes);
    // The later attempt comes from a fill that an acknowledged cover
    // revoked: it has no segment to land in, and the first reading stands.
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, None);
    first.set_version(3);
    s.close(first, Some(ACK));
    s.evict(K, A);
    let filled = s.fill(K, A, BODY);
    covers(&mut s, 5, 5);
    let mut later = s.open(filled, ActionKind::Publish, K, Some(A));
    later.set_version(5);
    s.close_custody(later, TIMED_OUT);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    covers(&mut s, 3, 3);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    judges("an attempt from a revoked fill", &s.finish(), Due::Passes);
    // A notice behind the capture may have selected the later attempt:
    // the reading at the end passes the omission as the first does behind the
    // cover of version three.
    for acknowledged in [true, false] {
        let mut s = Script::new();
        let mut first = s.begin_publish(K, A, BODY, None);
        first.set_version(3);
        if acknowledged {
            s.close(first, Some(ACK));
        } else {
            s.close_custody(first, TIMED_OUT);
        }
        s.evict(K, A);
        attempt(&mut s, 5, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.ended(K, A, super::outcome::VisibilityCause::GraceEnd);
        covers(&mut s, 3, 3);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let case = format!("a notice behind the capture, acknowledged {acknowledged}");
        judges(&case, &s.finish(), Due::Passes);
    }
    // An end by the capturing tenure that may be its refusal of the first
    // cut's entry: T1 attempts A at version five, evicts A and attempts it
    // at version seven, the second cut captures A, and T1 covers versions
    // three to five. The reading at the eviction would refuse version
    // three, which is acknowledged, so behind the first cut's capture the
    // eviction is not asked, and the omission passes behind the cover.
    // The second cut may hold version
    // seven, which the cover does not reach.
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, None);
    first.set_version(3);
    s.close(first, Some(ACK));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    attempt(&mut s, 5, None);
    s.evict(K, A);
    attempt(&mut s, 7, None);
    s.captured(RECOVERED, (K, A), second, (0, 1));
    covers(&mut s, 3, 5);
    s.activate(RECOVERED, Some(T2), Some(second));
    judges(
        "T1's eviction between its attempts",
        &s.finish(),
        Due::Passes,
    );
    // The failure of a use of a live-only member turns undecided as well.
    // Version three carries the witness, T0 evicts A and attempts it
    // plainly at version five, the cut captures A, A's unit is damaged,
    // and T1 hits A: the hit may be version five's.
    let mut s = Script::new();
    s.untrusted_next(K);
    attempt(&mut s, 3, None);
    s.evict(K, A);
    attempt(&mut s, 5, None);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.damaged(RECOVERED, Some(0));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    hit(&mut s, K, A);
    judges("a hit of T1 behind damage", &s.finish(), Due::Undecided);
    // Where the rows as they stand fail and the reading at the end fails,
    // the failure stands: T1's eviction with
    // no restore beside a timed-out cover of version five is the stale
    // refusal, and the loss of A beside a witnessed label B of the same
    // cut is a loss.
    let stale = "a recovery-time stale refusal stood in for a recorded eviction";
    let mut s = Script::new();
    attempt(&mut s, 3, None);
    s.evict(K, A);
    attempt(&mut s, 5, None);
    let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
    let mut cover = s.begin_invalidate(K);
    cover.set_covers(Cover::Range { lo: 5, hi: 5 });
    s.close_custody(cover, TIMED_OUT);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.evict(K, A);
    let failed = match check(&s.finish()) {
        Verdict::Violation(failed) => Some((failed.rule.text(), failed.op)),
        _ => None,
    };
    assert_eq!(failed, Some((stale, captured)), "T1's eviction");
    let mut s = Script::new();
    s.untrusted_next(K);
    attempt_of_b(&mut s, 2, None);
    s.captured(RECOVERED, (K, B), CUT, (0, 1));
    acknowledged_at_three(&mut s);
    s.evict(K, A);
    attempt(&mut s, 5, None);
    s.captured(RECOVERED, (K, A), CUT, (1, 2));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    judges(
        "beside a witnessed label of the cut",
        &s.finish(),
        Due::Lost,
    );
}

/// A verdict on a label that was attempted again stands where every
/// reading of the rows gives it ([`super::retention`]).
///
/// T0 publishes A at version three, ends it, and attempts A at version
/// five; the cut captures A. The rows as they stand refuse version five,
/// and the reading at the end refuses version three. Where the two give
/// one failure it stands: the loss of the key's other captured label B,
/// and T1's hit of B where B is live-only. Where they part the key is
/// undecided: a notice between the later attempt and the capture, a cover
/// of version three in the end's place, a witness on either version, and
/// a second end behind the later attempt. A label that no capture names
/// is read both ways as well, and the key is undecided at the later
/// attempt.
///
/// An acknowledged publication of B and the start of a tenure from a cut
/// are points where version three is timed out, whether the rows as they
/// stand pass or fail; behind a capture of the label into a named cut
/// they are points on a failure, or on a pass for an omission that
/// qualifies: the omission behind B's
/// publication is undecided, where the loss is due if version five landed, and a
/// restore that fails as a live-only member's is undecided. A timed-out
/// cover of version three is a point as an acknowledged one is. A
/// capture of A ahead of the end keeps the reading away only where some
/// activation names its cut, and where the end is open across version
/// three, the reading refuses it all the same.
#[test]
fn a_label_attempted_again_is_judged_in_every_reading_of_its_rows() {
    use super::tenure_golden::{CUT, T1, T2};
    let lost = "a retained entry outside every damage set was lost on host loss";
    let live_only = "a recovery restored a live-only entry";
    let publish = |s: &mut Script, label: Label, version: u64, witnessed: bool, acked: bool| {
        if witnessed {
            s.untrusted_next(K);
        }
        let mut publication = s.begin_publish(K, label, BODY, None);
        publication.set_version(version);
        if acked {
            s.close(publication, Some(ACK));
        } else {
            s.close_custody(publication, TIMED_OUT);
        }
    };
    let failed = |history: &History| match check(history) {
        Verdict::Violation(failed) => Some((failed.rule.text(), failed.op)),
        _ => None,
    };
    // Both labels are captured: B's loss stands in both readings.
    for late in [false, true] {
        let mut s = Script::new();
        publish(&mut s, A, 3, false, true);
        s.evict(K, A);
        publish(&mut s, B, 4, false, true);
        let mut other = (!late).then(|| s.captured(RECOVERED, (K, B), CUT, (0, 1)));
        publish(&mut s, A, 5, false, false);
        if late {
            other = Some(s.captured(RECOVERED, (K, B), CUT, (0, 1)));
        }
        s.captured(RECOVERED, (K, A), CUT, (1, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let other = other.expect("the capture of B");
        assert_eq!(failed(&s.finish()), Some((lost, other)), "late {late}");
    }
    // B carries the witness and T1 hits it: the live-only failure stands.
    let mut s = Script::new();
    publish(&mut s, B, 2, true, false);
    s.captured(RECOVERED, (K, B), CUT, (0, 1));
    publish(&mut s, A, 3, false, true);
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (1, 2));
    invalidate_version(&mut s, 3, ACK);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    let used = hit(&mut s, K, B);
    assert_eq!(
        failed(&s.finish()),
        Some((live_only, used)),
        "T1's hit of B"
    );
    // A notice between the later attempt and the capture hides no end.
    for (witnessed, cover) in [(false, true), (true, false)] {
        for cause in [
            super::outcome::VisibilityCause::Eviction,
            super::outcome::VisibilityCause::GraceEnd,
        ] {
            let mut s = Script::new();
            publish(&mut s, A, 3, witnessed, false);
            s.evict(K, A);
            publish(&mut s, A, 5, false, false);
            s.ended(K, A, cause);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            if cover {
                invalidate_version(&mut s, 3, ACK);
            }
            s.activate(RECOVERED, Some(T1), Some(CUT));
            let case = format!("a notice ahead of the capture, {witnessed}, {cause:?}");
            judges(&case, &s.finish(), Due::Undecided);
        }
    }
    // What took version three out is a cover of it, an acknowledged
    // publication of B, or the cold start of T1, which attempts version
    // five and whose cut T2 activates. Each is undecided: version three
    // timed out, so the reading at each point may refuse it.
    for (between, due) in [
        (0, Due::Undecided),
        (1, Due::Undecided),
        (2, Due::Undecided),
    ] {
        let mut s = Script::new();
        publish(&mut s, A, 3, false, false);
        hit(&mut s, K, A);
        match between {
            0 => invalidate_version(&mut s, 3, ACK),
            1 => publish(&mut s, B, 4, false, true),
            _ => {
                s.activate(RECOVERED, Some(T1), None);
            }
        }
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if between == 2 {
            invalidate_version(&mut s, 3, ACK);
            s.activate(RECOVERED, Some(T2), Some(CUT));
        } else {
            s.activate(RECOVERED, Some(T1), Some(CUT));
        }
        judges(
            &format!("between the attempts, {between}"),
            &s.finish(),
            due,
        );
    }
    // Version three carries the witness and T1 restores A: the restore is
    // a live-only member's as the rows stand, and version five's in the
    // reading at the end.
    for notice in [false, true] {
        let mut s = Script::new();
        publish(&mut s, A, 3, true, false);
        s.evict(K, A);
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if notice {
            s.ended(K, A, super::outcome::VisibilityCause::GraceEnd);
        } else {
            publish(&mut s, B, 9, false, false);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        let case = format!("T1's restore beside a witness on version three, {notice}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // Version five carries the witness, or a notice stands behind the
    // capture: the loss as the rows stand, and none in the reading at the
    // end.
    for form in 0..3 {
        let mut s = Script::new();
        publish(&mut s, A, 3, false, false);
        s.evict(K, A);
        publish(&mut s, A, 5, form != 2, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if form == 2 {
            s.ended(K, A, super::outcome::VisibilityCause::GraceEnd);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if form == 1 {
            s.restore(K, A, CUT);
        }
        let case = format!("a witness on version five or a notice, {form}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // A second end between the later attempt and the capture.
    for evicted in [false, true] {
        let mut s = Script::new();
        publish(&mut s, A, 3, true, false);
        if evicted {
            s.evict(K, A);
        } else {
            s.ended(K, A, super::outcome::VisibilityCause::CollisionCollateral);
        }
        publish(&mut s, A, 5, false, false);
        s.ended(K, A, super::outcome::VisibilityCause::CollisionCollateral);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let case = format!("a second end behind the later attempt, {evicted}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // A cut that no activation names captures A ahead of the eviction:
    // it keeps no reading away.
    let mut s = Script::new();
    publish(&mut s, A, 3, true, false);
    s.captured(RECOVERED, (K, A), CutId(CUT.0 + 1), (0, 1));
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    judges(
        "a capture into a cut that nothing activates",
        &s.finish(),
        Due::Undecided,
    );
    // Version three is open across the eviction, timed out with the
    // witness or acknowledged behind a cover of it: the eviction selected
    // A, so version three had landed, and the reading refuses it.
    for acked in [false, true] {
        let mut s = Script::new();
        if !acked {
            s.untrusted_next(K);
        }
        let mut first = s.begin_publish(K, A, BODY, None);
        first.set_version(3);
        let eviction = s.begin_evict(K, A);
        if acked {
            s.close(first, Some(ACK));
            s.close(eviction, None);
        } else {
            s.close(eviction, None);
            s.close_custody(first, TIMED_OUT);
        }
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if acked {
            invalidate_version(&mut s, 3, ACK);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let case = format!("version three open across the eviction, {acked}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // The custody of version three is open to the history's end: with a
    // cover of it T1 omits A, with the witness on it T1 restores A.
    for witnessed in [false, true] {
        let mut s = Script::new();
        if witnessed {
            s.untrusted_next(K);
        }
        let mut first = s.begin_publish(K, A, BODY, None);
        first.set_version(3);
        s.evict(K, A);
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if !witnessed {
            invalidate_version(&mut s, 3, ACK);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if witnessed {
            s.restore(K, A, CUT);
        }
        s.close_custody(first, TIMED_OUT);
        let case = format!("the custody of version three open to the end, {witnessed}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // A timed-out cover of version three between the attempts may have
    // landed: T1 omits A, or version three carries the witness and T1
    // restores A.
    for witnessed in [false, true] {
        let mut s = Script::new();
        publish(&mut s, A, 3, witnessed, false);
        hit(&mut s, K, A);
        invalidate_version(&mut s, 3, TIMED_OUT);
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if witnessed {
            s.restore(K, A, CUT);
        }
        let case = format!("a timed-out cover between the attempts, {witnessed}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // Version three carries the witness and T1 restores A, which fails as
    // the rows stand. An acknowledged publication of B, or a cold start,
    // took version three out, and the cut may hold version five.
    for cold in [false, true] {
        let mut s = Script::new();
        publish(&mut s, A, 3, true, false);
        hit(&mut s, K, A);
        if cold {
            s.activate(RECOVERED, Some(T1), None);
        } else {
            publish(&mut s, B, 4, false, true);
        }
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(if cold { T2 } else { T1 }), Some(CUT));
        s.restore(K, A, CUT);
        let case = format!("a restore behind what took version three out, {cold}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // The same restore where a cut that nothing activates captured A
    // ahead of the eviction.
    let mut s = Script::new();
    publish(&mut s, A, 3, true, false);
    s.captured(RECOVERED, (K, A), CutId(CUT.0 + 1), (0, 1));
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    judges(
        "a restore beside an unnamed cut",
        &s.finish(),
        Due::Undecided,
    );
    // No capture names A, and the cut holds B alone: whether version five
    // landed behind the eviction decides whether T1 owes B.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    s.captured(RECOVERED, (K, B), CUT, (0, 1));
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    let history = s.finish();
    let later = (history.rows().iter())
        .rfind(|row| row.kind == ActionKind::Publish)
        .map(|row| row.op)
        .expect("the later attempt");
    let undecided = Verdict::Inconclusive(Inconclusive::Republished { op: later });
    assert_eq!(check(&history), undecided);
    assert_eq!(super::preservation::preserved(&history), Err(undecided));
    // The same behind an acknowledged publication of B in the eviction's
    // place and a hit of A ahead of it: B's loss as the rows stand, which
    // B's publication as a point leaves open.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    hit(&mut s, K, A);
    publish(&mut s, B, 4, false, true);
    s.captured(RECOVERED, (K, B), CUT, (0, 1));
    publish(&mut s, A, 5, false, false);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    let history = s.finish();
    let later = (history.rows().iter())
        .rfind(|row| row.kind == ActionKind::Publish)
        .map(|row| row.op)
        .expect("the later attempt");
    let undecided = Verdict::Inconclusive(Inconclusive::Republished { op: later });
    assert_eq!(check(&history), undecided);
    // The cut captured A ahead of the eviction, and B as well. B's
    // omission fails as the rows stand, which is a failure of another
    // label than the eviction's: the eviction is a point for it, version
    // five may have landed behind it and superseded B, and the key is
    // undecided.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    publish(&mut s, B, 4, false, true);
    s.captured(RECOVERED, (K, B), CUT, (1, 2));
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    judges("both captured", &s.finish(), Due::Undecided);
    // The same where the cut captures B behind version five: B's capture
    // shows that version five did not supersede it, and the readings part
    // all the same.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    publish(&mut s, B, 4, false, true);
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, B), CUT, (1, 2));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    judges(
        "B captured behind version five",
        &s.finish(),
        Due::Undecided,
    );
    // A timed-out cover between an acknowledged version three and version
    // five is no point: B's loss stands.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, true);
    invalidate_version(&mut s, 3, TIMED_OUT);
    publish(&mut s, B, 4, false, true);
    let other = s.captured(RECOVERED, (K, B), CUT, (0, 1));
    publish(&mut s, A, 5, false, false);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    assert_eq!(
        failed(&s.finish()),
        Some((lost, other)),
        "a timed-out cover"
    );
    // Version three opens inside the point: an eviction, or a timed-out
    // cover of it with a hit. The eviction shows that version three had
    // landed, and it is refused. Inside a cover that names versions it
    // is refused as well: with the witness on it T1's restore is
    // undecided, and without it T1's omission is, where the loss is
    // due whether or not the cover landed.
    for evicts in [false, true] {
        for witnessed in [false, true] {
            let mut s = Script::new();
            let mut cover = (!evicts).then(|| {
                let mut cover = s.begin_invalidate(K);
                cover.set_covers(Cover::Range { lo: 3, hi: 3 });
                cover
            });
            let eviction = evicts.then(|| s.begin_evict(K, A));
            publish(&mut s, A, 3, witnessed, false);
            if !evicts {
                hit(&mut s, K, A);
            }
            if let Some(cover) = cover.take() {
                s.close_custody(cover, TIMED_OUT);
            }
            if let Some(eviction) = eviction {
                s.close(eviction, None);
            }
            publish(&mut s, A, 5, false, false);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            s.activate(RECOVERED, Some(T1), Some(CUT));
            if witnessed {
                s.restore(K, A, CUT);
            }
            let due = match (evicts, witnessed) {
                (true, false) => Due::Lost,
                _ => Due::Undecided,
            };
            let case = format!("version three inside the point, {evicts}, {witnessed}");
            judges(&case, &s.finish(), due);
        }
    }
    // The eviction opens ahead of a witnessed version three, and T1 omits
    // A: the omission passes as the rows stand, and version five is owed
    // in the reading at the eviction.
    let mut s = Script::new();
    let eviction = s.begin_evict(K, A);
    publish(&mut s, A, 3, true, false);
    s.close(eviction, None);
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    judges(
        "a witnessed version three inside the eviction",
        &s.finish(),
        Due::Undecided,
    );
    // Version five is open across the point as well, and it alone is
    // left as the later attempt.
    for witnessed in [false, true] {
        let mut s = Script::new();
        if witnessed {
            s.untrusted_next(K);
        }
        let mut first = s.begin_publish(K, A, BODY, None);
        first.set_version(3);
        hit(&mut s, K, A);
        let mut later = s.begin_publish(K, A, BODY, None);
        later.set_version(5);
        if witnessed {
            s.ended(K, A, super::outcome::VisibilityCause::CollisionCollateral);
        } else {
            invalidate_version(&mut s, 3, ACK);
        }
        s.close_custody(later, TIMED_OUT);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if witnessed {
            s.restore(K, A, CUT);
        }
        s.close_custody(first, TIMED_OUT);
        let case = format!("version five open across the point, {witnessed}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // Behind a capture of A into a cut that T1 activates. T1 restores A,
    // evicts it and attempts version five, the second cut captures A, and
    // T1 covers version three: T2's omission passes as the rows stand,
    // where the second cut holds version five and the loss is due. T2
    // records no row of A, no tenure dropped its cut, and no invalidation
    // behind version five reaches it: the eviction is asked for the
    // omission, and the key is undecided.
    let second = CutId(CUT.0 + 1);
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    s.captured(RECOVERED, (K, A), second, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(second));
    s.restore(K, A, second);
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    invalidate_version(&mut s, 3, ACK);
    s.activate(RECOVERED, Some(T2), Some(CUT));
    judges(
        "an eviction by the tenure that recovered",
        &s.finish(),
        Due::Undecided,
    );
    // The controls keep their pass: a cover of both versions stands
    // behind version five, or T2 restores A.
    for restores in [false, true] {
        let mut s = Script::new();
        publish(&mut s, A, 3, false, false);
        s.captured(RECOVERED, (K, A), second, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(second));
        s.restore(K, A, second);
        s.evict(K, A);
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if !restores {
            let mut cover = s.begin_invalidate(K);
            cover.set_covers(Cover::Range { lo: 3, hi: 5 });
            s.close(cover, Some(ACK));
        }
        s.activate(RECOVERED, Some(T2), Some(CUT));
        if restores {
            s.restore(K, A, CUT);
        }
        let case = format!("an eviction by the tenure that recovered, T2 restores {restores}");
        judges(&case, &s.finish(), Due::Passes);
    }
    // A reading that is asked for one omission is judged on every
    // activation and can fail at an earlier one, so the key is undecided
    // where a pass is due. T1 from the second cut restores A and evicts
    // it, version five times out, the first cut captures A, B's
    // acknowledged publication takes out whichever attempt that cut
    // holds, and T2 from the first cut names A nowhere. In the reading at
    // the eviction the second cut's capture of A records nothing. Where
    // a third cut that nothing activates captured C of the other key
    // ahead of it, T1 then reads as activating a cut that no capture
    // recorded. Where a third tenure activates the second cut again, the
    // capture stays recorded, T1's restore records nothing, and the
    // reading reports a loss at T1. With neither, the pass stands.
    for (earlier, again, due) in [
        (true, false, Due::Undecided),
        (false, true, Due::Undecided),
        (false, false, Due::Passes),
    ] {
        let mut s = Script::new();
        if earlier {
            s.publish(J, C, BODY);
            s.captured(RECOVERED, (J, C), CutId(CUT.0 + 2), (2, 3));
        }
        publish(&mut s, A, 3, false, false);
        s.captured(RECOVERED, (K, A), second, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(second));
        s.restore(K, A, second);
        s.evict(K, A);
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        publish(&mut s, B, 6, false, true);
        s.activate(RECOVERED, Some(T2), Some(CUT));
        if again {
            s.activate(RECOVERED, Some(Tenure { g: 3, a: 0 }), Some(second));
        }
        let case = format!("an omission's reading at an earlier activation, {earlier}, {again}");
        judges(&case, &s.finish(), due);
    }
    // A covered retry hides none that qualifies. T1 times out version
    // five and then version seven, the second cut captures A, and T1
    // covers versions three to five: the cut may hold version seven,
    // which the cover misses, so the reading at the eviction reports a
    // loss. Undecided.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    s.captured(RECOVERED, (K, A), second, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(second));
    s.restore(K, A, second);
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    publish(&mut s, A, 7, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    let mut cover = s.begin_invalidate(K);
    cover.set_covers(Cover::Range { lo: 3, hi: 5 });
    s.close(cover, Some(ACK));
    s.activate(RECOVERED, Some(T2), Some(CUT));
    judges(
        "a covered retry ahead of one that nothing reaches",
        &s.finish(),
        Due::Undecided,
    );
    // The start of a tenure from a cut is a point where the rows as they
    // stand pass as well. T0 times out version three and hits A; the
    // second cut captures an entry of the other key, and T1 activates
    // from it and restores that entry; T1 times out version five, the
    // cut captures A, and T1 covers version three; T2 omits A. The
    // omission passes behind the cover as the rows stand; in the reading
    // at T1's start the cut holds version five: undecided.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    hit(&mut s, K, A);
    s.publish(J, C, BODY);
    s.captured(RECOVERED, (J, C), second, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(second));
    s.restore(J, C, second);
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    invalidate_version(&mut s, 3, ACK);
    s.activate(RECOVERED, Some(T2), Some(CUT));
    judges(
        "a tenure from a cut between the attempts, an omission",
        &s.finish(),
        Due::Undecided,
    );
    // Version three carries the witness, T1 from the first cut omits A
    // and attempts version five, and T2 from the second cut restores A.
    // The restore fails as the rows stand, on the second cut, which did
    // not capture A ahead of T1's start. So the start of T1 is asked, its
    // reading has the first cut's capture record nothing, and the second
    // cut holds version five there: undecided.
    let mut s = Script::new();
    publish(&mut s, A, 3, true, false);
    hit(&mut s, K, A);
    s.captured(RECOVERED, (K, A), second, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(second));
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T2), Some(CUT));
    s.restore(K, A, CUT);
    judges(
        "a tenure from a cut between the attempts",
        &s.finish(),
        Due::Undecided,
    );
    // An attempt that was refused outright landed nowhere: no point
    // refuses it, so it is not the one that opened first, and it keeps
    // no point for a failure away.
    for restores in [true, false] {
        let mut s = Script::new();
        let mut outright = s.begin_publish(K, A, BODY, None);
        outright.set_version(1);
        s.close(
            outright,
            Some(Outcome::NoInformation(NoInformation::Refused)),
        );
        publish(&mut s, A, 3, restores, false);
        hit(&mut s, K, A);
        if restores {
            publish(&mut s, B, 4, false, true);
        } else {
            let cover = s.begin_invalidate(K);
            s.close_custody(cover, TIMED_OUT);
        }
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if restores {
            s.restore(K, A, CUT);
        }
        let case = format!("behind an attempt that was refused outright, {restores}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // The custody of version five is open to the end: the capture stands
    // behind the attempt's start.
    let mut s = Script::new();
    let mut cover = s.begin_invalidate(K);
    cover.set_covers(Cover::Range { lo: 3, hi: 3 });
    publish(&mut s, A, 3, true, false);
    hit(&mut s, K, A);
    s.close_custody(cover, TIMED_OUT);
    let mut later = s.begin_publish(K, A, BODY, None);
    later.set_version(5);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    s.close_custody(later, TIMED_OUT);
    judges(
        "the custody of version five open to the end",
        &s.finish(),
        Due::Undecided,
    );
    // Two keys that each have a point and each fail as the rows stand:
    // every reading still fails at the other key, so the failure stands,
    // where each restore may be version five's.
    let mut s = Script::new();
    publish(&mut s, A, 3, true, false);
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.untrusted_next(J);
    let mut first = s.begin_publish(J, C, BODY, None);
    first.set_version(3);
    s.close_custody(first, TIMED_OUT);
    s.evict(J, C);
    let mut later = s.begin_publish(J, C, BODY, None);
    later.set_version(5);
    s.close_custody(later, TIMED_OUT);
    s.captured(RECOVERED, (J, C), CUT, (1, 2));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    s.restore(J, C, CUT);
    let rule = failed(&s.finish()).map(|(rule, _)| rule);
    assert_eq!(rule, Some(live_only), "two keys");
    // T2 activates a cut that no row captured or recorded, between the
    // first cut's tenure and the third's. That failure names no key, so
    // no point is asked for it, and it stands.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    s.captured(RECOVERED, (K, A), second, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(second));
    s.restore(K, A, second);
    s.activate(RECOVERED, Some(T2), Some(CutId(CUT.0 + 9)));
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(super::tenure_golden::T9), Some(CUT));
    s.restore(K, A, CUT);
    let rule = failed(&s.finish()).map(|(rule, _)| rule);
    let unrecorded = "host loss activated a cut no capture recorded";
    assert_eq!(rule, Some(unrecorded), "an activation of an unrecorded cut");
    // A timed-out publication of B between the attempts is a point:
    // version three carries the witness, T0 hits A, B at
    // version four times out, and T1 restores A. The restore fails as
    // the rows stand, and B may have superseded version three, so that
    // the cut holds version five: undecided.
    let mut s = Script::new();
    publish(&mut s, A, 3, true, false);
    hit(&mut s, K, A);
    publish(&mut s, B, 4, false, false);
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    judges(
        "a timed-out publication of B between the attempts",
        &s.finish(),
        Due::Undecided,
    );
    // The cut that fails is activated once ahead of its capture, empty,
    // and once behind it: T1 from the cut; version three; the second cut
    // captures A; T2 from it restores A; B acknowledged; the cut captures
    // B; version five; the last tenure from the cut omits B. The failure
    // is judged on the activation behind B's capture, the second cut's
    // activation stands ahead of it, and its capture records nothing in
    // the reading at B's publication: undecided.
    let mut s = Script::new();
    s.activate(RECOVERED, Some(T1), Some(CUT));
    publish(&mut s, A, 3, false, false);
    s.captured(RECOVERED, (K, A), second, (0, 1));
    s.activate(RECOVERED, Some(T2), Some(second));
    s.restore(K, A, second);
    publish(&mut s, B, 4, false, true);
    s.captured(RECOVERED, (K, B), CUT, (0, 1));
    publish(&mut s, A, 5, false, false);
    s.activate(RECOVERED, Some(super::tenure_golden::T9), Some(CUT));
    judges(
        "a cut activated ahead of its capture",
        &s.finish(),
        Due::Undecided,
    );
    // Rows under the recovery hypothesis are no attempts. Version three
    // carries the witness, T0 evicts A and attempts version five, the cut
    // captures A, and T1 restores A. With a publication of T1 at version
    // seven in evidence alone, version five is the later attempt and the
    // key is undecided; with version five itself in evidence alone, no
    // later attempt is left and the restore fails.
    for later in [true, false] {
        let mut s = Script::new();
        publish(&mut s, A, 3, true, false);
        s.evict(K, A);
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        if later {
            publish(&mut s, A, 7, false, true);
        }
        let version = if later { 7 } else { 5 };
        let history = edited(&s.finish(), |rows| {
            let op = (rows.iter())
                .find(|row| row.kind == ActionKind::Publish && row.version == Some(version))
                .map(|row| row.op);
            for row in rows.iter_mut().filter(|row| Some(row.op) == op) {
                row.evidence = Evidence::Abstract(RECOVERED);
            }
        });
        let due = if later {
            Due::Undecided
        } else {
            Due::LiveOnly(ActionKind::Restore)
        };
        judges(
            &format!("a publication in evidence alone, {later}"),
            &history,
            due,
        );
    }
    // A failure is asked about its own key alone. The cut captures C of
    // the other key on a unit that is damaged behind T1's first answer,
    // and neither tenure restores it: its loss stands, though the
    // reading at K's eviction would set T1's hit of A aside.
    let mut s = Script::new();
    let other = s.captured(RECOVERED, (J, C), CUT, (9, 10));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    publish(&mut s, A, 3, false, true);
    hit(&mut s, K, A);
    s.damaged(RECOVERED, Some(9));
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.activate(RECOVERED, Some(T2), Some(CUT));
    assert_eq!(
        failed(&s.finish()),
        Some((lost, other)),
        "the other key's loss"
    );
    // A restore ahead of the point from a cut that captured nothing of
    // the label is set aside with the label's other rows: T1 from the
    // empty cut restores A and evicts it, and version five follows. The
    // restore fails as the rows stand, and the reading at the eviction
    // passes, where the failure is certain.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, true);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.activate(RECOVERED, Some(T2), Some(CUT));
    let verdict = check(&s.finish());
    assert!(
        matches!(
            verdict,
            Verdict::Inconclusive(Inconclusive::Republished { .. })
        ),
        "a restore from a cut that did not capture the label: {verdict:?}"
    );
    // A lookup of the other key that acquired A as its colliding
    // candidate fails as a use of the witnessed version three, behind
    // damage that excuses the restore. The failure is K's, the key that
    // the lookup acquired, so K's eviction is asked: version five can
    // supply the hit, and the key is undecided.
    let mut s = Script::new();
    publish(&mut s, A, 3, true, false);
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.damaged(RECOVERED, Some(0));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.candidate_lookup(J, K, HIT, Some(A));
    judges(
        "a colliding lookup of the other key",
        &s.finish(),
        Due::Undecided,
    );
    // The failing row is the one of its operation that names a key. T1
    // ends A by the release of its slot, whose own row names a resource,
    // or by a notice: the end shows a live-only version three as the
    // rows stand, and in the reading at the eviction the cut holds
    // version five, which the cover removes. Undecided both ways.
    for released in [true, false] {
        let mut s = Script::new();
        publish(&mut s, A, 3, true, true);
        s.evict(K, A);
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        invalidate_version(&mut s, 5, ACK);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if released {
            s.hold_slot(0, (K, A));
            s.end_slot_visibility(0, (K, A), super::outcome::VisibilityCause::GraceEnd);
        } else {
            s.ended(K, A, super::outcome::VisibilityCause::GraceEnd);
        }
        let case = format!("an end of the activated tenure, by a slot's release {released}");
        judges(&case, &s.finish(), Due::Undecided);
    }
    // A cover that a live row shows to have taken no hold gives each
    // point a second reading, in which it records nothing. T0 times out
    // a cover of versions three to seven and
    // version three with the witness, evicts A and times out version
    // five, and the cut captures A. The eviction selected version three,
    // which the cover reaches, so the cover did not land, the cut holds
    // version five, and a loss is due. In the reading at the eviction
    // that row records nothing; in its second copy the cover is set aside
    // as well, and that copy reports the loss. As the rows stand version five is
    // refused and the omission passes, so the key is undecided. So it is
    // where version three is plain and an acknowledged cover of it stands
    // behind the capture, and where T0's hit shows the first cover out
    // and an acknowledged cover of version three stands ahead of version
    // five. A cover that is open across the eviction, or one of version
    // five alone, is forced out by no row, and the omission passes.
    for (form, due) in [
        (0, Due::Undecided),
        (1, Due::Undecided),
        (2, Due::Passes),
        (3, Due::Passes),
        (4, Due::Undecided),
        (5, Due::Undecided),
    ] {
        let mut s = Script::new();
        let covers = |s: &mut Script, lo: u64, hi: u64| {
            let mut cover = s.begin_invalidate(K);
            cover.set_covers(Cover::Range { lo, hi });
            cover
        };
        let case = match form {
            0 => {
                let cover = covers(&mut s, 3, 7);
                s.close_custody(cover, TIMED_OUT);
                publish(&mut s, A, 3, true, false);
                s.evict(K, A);
                "a cover of three to seven ahead of version three"
            }
            1 => {
                publish(&mut s, A, 3, true, false);
                let cover = covers(&mut s, 3, 7);
                s.close_custody(cover, TIMED_OUT);
                s.evict(K, A);
                "a cover of three to seven behind version three"
            }
            2 => {
                publish(&mut s, A, 3, true, false);
                let cover = covers(&mut s, 3, 7);
                s.evict(K, A);
                s.close_custody(cover, TIMED_OUT);
                "a cover of three to seven open across the eviction"
            }
            3 => {
                let cover = covers(&mut s, 5, 5);
                s.close_custody(cover, TIMED_OUT);
                publish(&mut s, A, 3, true, false);
                s.evict(K, A);
                "a cover of version five alone"
            }
            4 => {
                let cover = covers(&mut s, 3, 7);
                s.close_custody(cover, TIMED_OUT);
                publish(&mut s, A, 3, false, false);
                s.evict(K, A);
                "version three plain, covered behind the capture"
            }
            _ => {
                let cover = covers(&mut s, 3, 7);
                s.close_custody(cover, TIMED_OUT);
                publish(&mut s, A, 3, true, false);
                hit(&mut s, K, A);
                invalidate_version(&mut s, 3, ACK);
                "a hit and a cover of version three ahead of version five"
            }
        };
        publish(&mut s, A, 5, false, false);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if form == 4 {
            invalidate_version(&mut s, 3, ACK);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        judges(case, &s.finish(), due);
    }
    // Version three is open across T0's eviction, across version five
    // and across B's acknowledged publication, and version five stays
    // open until behind B's acknowledgment: neither attempt at A ended
    // ahead of B's publication, the earliest is the acknowledged version
    // three, and that point is not asked. A cover of versions
    // three to four times out behind both captures; T1 restores A and
    // names B nowhere. The key is undecided, as it is with no second
    // copy of a point's reading.
    let mut s = Script::new();
    let mut early = s.begin_publish(K, A, BODY, None);
    early.set_version(3);
    s.evict(K, A);
    let mut late = s.begin_publish(K, A, BODY, None);
    late.set_version(5);
    late.set_clock(ClockSample::Seconds(4));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    let mut other = s.begin_publish(K, B, BODY, None);
    other.set_version(4);
    other.set_clock(ClockSample::Seconds(5));
    s.close(other, Some(ACK));
    s.close_custody(late, TIMED_OUT);
    s.close(early, Some(ACK));
    s.captured(RECOVERED, (K, B), CUT, (1, 2));
    let mut cover = s.begin_invalidate(K);
    cover.set_covers(Cover::Range { lo: 3, hi: 4 });
    s.close_custody(cover, TIMED_OUT);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    judges(
        "version three open across the eviction and both attempts",
        &s.finish(),
        Due::Undecided,
    );
    // The account is withheld where `check` passes and a point gives a
    // reading. T0 times out version three, evicts A and times out
    // version five; the cut captures A; T0 acknowledges a cover of
    // version three and times out one of version five; T1 names A
    // nowhere. `check` passes in every reading. Whether A is excluded
    // rests on which attempt the cut holds, and the account of the rows
    // as they stand alone names no unknown exclusion.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
    invalidate_version(&mut s, 3, ACK);
    invalidate_version(&mut s, 5, TIMED_OUT);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    let history = s.finish();
    let passed = check(&history);
    assert!(matches!(passed, Verdict::Pass(_)), "{passed:?}");
    let withheld = Verdict::Inconclusive(Inconclusive::Republished { op: captured });
    let account = super::preservation::preserved(&history).map(|_| ());
    assert_eq!(account, Err(withheld), "the account withheld");
    // The account is withheld by key. The same rows, and the cut captures
    // C of the other key, which T1 restores: where no GET serves C, it is
    // a member that was never served, and the failure stands at its
    // capture; where T1 serves C, the account of K is withheld. The
    // entries of K are passed over, a member among them: with no cover,
    // T1 restores A as well and serves C alone, so A is a member that no
    // GET served as the rows stand, and the account of K is withheld.
    for (restores, served) in [(false, false), (false, true), (true, true)] {
        let mut s = Script::new();
        publish(&mut s, A, 3, false, false);
        s.evict(K, A);
        publish(&mut s, A, 5, false, false);
        let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if !restores {
            invalidate_version(&mut s, 3, ACK);
            invalidate_version(&mut s, 5, TIMED_OUT);
        }
        s.publish(J, C, BODY);
        let other = s.captured(RECOVERED, (J, C), CUT, (1, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if restores {
            s.restore(K, A, CUT);
        }
        s.restore(J, C, CUT);
        if served {
            hit(&mut s, J, C);
        }
        let history = s.finish();
        let passed = check(&history);
        assert!(matches!(passed, Verdict::Pass(_)), "{passed:?}");
        let account = match super::preservation::preserved(&history) {
            Err(Verdict::Violation(failed)) => Some((failed.rule.text(), failed.op)),
            Err(Verdict::Inconclusive(Inconclusive::Republished { op })) => Some(("", op)),
            _ => None,
        };
        let never_served =
            "a retained entry outside every damage set was never served after host loss";
        let due = if served {
            ("", captured)
        } else {
            (never_served, other)
        };
        assert_eq!(
            account,
            Some(due),
            "the other key's member, {restores}, {served}"
        );
    }
    // The key of a reading is that of the publication that it refuses,
    // whatever other row carries the id of the row that it names. T0's
    // lookup of the other key misses; A at version three times out, A is
    // evicted, B is acknowledged at version four and A at version five
    // times out; a cut that nothing activates captures A under the
    // lookup's id; the cut captures B, and T1 restores B and serves it
    // nowhere. Version five may have superseded B, so the account of K
    // is withheld, and B is no member that was never served.
    let mut s = Script::new();
    let shared = s.lookup(J, MISSING, None);
    publish(&mut s, A, 3, false, false);
    s.evict(K, A);
    publish(&mut s, B, 4, false, true);
    publish(&mut s, A, 5, false, false);
    let captured = s.captured(RECOVERED, (K, A), second, (2, 3));
    s.captured(RECOVERED, (K, B), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, B, CUT);
    let history = edited(&s.finish(), |rows| {
        for row in rows.iter_mut().filter(|row| row.op == captured) {
            row.op = shared;
        }
    });
    let passed = check(&history);
    assert!(matches!(passed, Verdict::Pass(_)), "{passed:?}");
    let withheld = Verdict::Inconclusive(Inconclusive::Republished { op: shared });
    let account = super::preservation::preserved(&history).map(|_| ());
    assert_eq!(account, Err(withheld), "one id on rows of two keys");
    // A restore of an entry of the withheld key that a recorded exclusion
    // rules out is passed over as well. T0 times out version three,
    // evicts A and times out version five; the cut captures A; a cover of
    // version five times out; a fact row records the exclusion of A; and
    // T1 restores A. The revived exclusion is due at the restore in
    // every reading, as on the base branch, and the account is undecided.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
    invalidate_version(&mut s, 5, TIMED_OUT);
    s.fact(RECOVERED, K, A, DurableFact::RecoveryExclusion);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.restore(K, A, CUT);
    let history = s.finish();
    let passed = check(&history);
    assert!(matches!(passed, Verdict::Pass(_)), "{passed:?}");
    let withheld = Verdict::Inconclusive(Inconclusive::Republished { op: captured });
    let account = super::preservation::preserved(&history).map(|_| ());
    assert_eq!(
        account,
        Err(withheld),
        "a revived exclusion of the withheld key"
    );
    // A capture of A that recorded nothing stands ahead of the eviction:
    // it names no entry, and the verdict names the later attempt.
    let mut s = Script::new();
    publish(&mut s, A, 3, false, false);
    s.captured(RECOVERED, (K, B), CUT, (0, 1));
    s.without_information_next();
    s.captured(RECOVERED, (K, A), CUT, (1, 2));
    s.evict(K, A);
    publish(&mut s, A, 5, false, false);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    let history = s.finish();
    let later = (history.rows().iter())
        .rfind(|row| row.kind == ActionKind::Publish)
        .map(|row| row.op)
        .expect("the later attempt");
    let undecided = Verdict::Inconclusive(Inconclusive::Republished { op: later });
    assert_eq!(
        check(&history),
        undecided,
        "a capture that recorded nothing"
    );
}

/// A publication of a captured label that was invoked behind the capture's
/// response is none that the cut holds: the cut had its bytes when it
/// answered. Where that publication is acknowledged, the cut's entry
/// landed and the label was published again, an order of events that the
/// key search cannot write down, since it lands a label once. The verdict
/// on the cut's member is the one that the history gives without the later
/// publication.
///
/// The capture names no publication of the history. Behind an acknowledged
/// invalidation with no version the omission passes. Behind an
/// acknowledged cover of version three, which reaches nothing that the cut
/// holds, it is a loss. T1's acknowledged publication of the label at
/// version three changes neither.
#[test]
fn a_publication_behind_the_capture_is_none_that_the_cut_holds() {
    use super::tenure_golden::{CUT, T1};
    for (cover, due) in [(None, Due::Passes), (Some((3, 3)), Due::Lost)] {
        for again in [false, true] {
            let mut s = Script::new();
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            let mut invalidation = s.begin_invalidate(K);
            if let Some((lo, hi)) = cover {
                invalidation.set_covers(Cover::Range { lo, hi });
            }
            s.close(invalidation, Some(ACK));
            s.activate(RECOVERED, Some(T1), Some(CUT));
            if again {
                let mut publication = s.begin_publish(K, A, BODY, None);
                publication.set_version(3);
                s.close(publication, Some(ACK));
            }
            let case = format!("an unnamed capture behind {cover:?}, published again {again}");
            judges(&case, &s.finish(), due);
        }
    }
}

/// A removal of a live-only entry's label in T1, which restores nothing of
/// its key, selects a member that T1 held.
///
/// An eviction ahead of T1's first restore from the cut, or in a tenure that
/// restores nothing, is the recovery's refusal of the entry and passes. An
/// eviction behind that restore, ahead of a later one too, and an expiry
/// anywhere in T1, show a member
/// that only the live-only entry explains, whether the row is the removal or
/// the visibility end it leaves. A publication of A in T1 that may be the
/// member explains each.
///
/// A visibility end that may report an earlier removal shows no member: one
/// behind an eviction that was a refusal, or behind a cover of the witnessed
/// publication. An eviction invoked ahead of the first restore may have
/// taken effect ahead of it, as it must where it waits for B's fill, which
/// stays current behind it. Where B's fill was current ahead of it and ended
/// behind the restore, in a refusal or in B's publication, the eviction
/// waited for it and shows the member. A visibility end held behind the
/// restore in the same way does so too, unless it may report an eviction
/// that was a refusal. Behind a retry of A that T0 made behind the capture,
/// covered or not, such an end names a label that is read twice, and A is
/// undecided.
#[test]
fn a_removal_in_the_activated_tenure_shows_a_held_live_only_entry() {
    use super::outcome::VisibilityCause::{Eviction, Expiry};
    fn behind(s: &mut Script, deadline: Option<u64>) {
        restore_c(s);
        attempt(s, 3, deadline);
    }
    let removals: [(&str, Rows, Due); 26] = [
        (
            "evicted between two restores",
            |s| {
                restore_c(s);
                s.evict(K, A);
                restore_c(s);
            },
            Due::LiveOnly(ActionKind::Evict),
        ),
        (
            "evicted across the restore under a fill",
            |s| under_a_fill(s, |s| s.begin_evict(K, A)),
            Due::LiveOnly(ActionKind::Evict),
        ),
        (
            "evicted across the restore under a fill that publishes B",
            |s| {
                let filled = s.fill(K, B, BODY);
                let eviction = s.begin_evict(K, A);
                restore_c(s);
                let publication = s.open(filled, ActionKind::Publish, K, Some(B));
                s.close(publication, Some(ACK));
                s.close(eviction, None);
            },
            Due::LiveOnly(ActionKind::Evict),
        ),
        (
            "ended by eviction across the restore under a fill",
            |s| under_a_fill(s, |s| s.begin_ended(K, A, Eviction)),
            Due::LiveOnly(ActionKind::VisibilityEnded),
        ),
        (
            "the same end behind an early eviction",
            |s| {
                s.evict(K, A);
                under_a_fill(s, |s| s.begin_ended(K, A, Eviction));
            },
            Due::Passes,
        ),
        (
            "ended by expiry behind a timed-out cover",
            |s| {
                restore_c(s);
                invalidate_version(s, 1, TIMED_OUT);
                s.ended(K, A, Expiry);
            },
            Due::Passes,
        ),
        (
            "ended by expiry across a cover",
            |s| {
                restore_c(s);
                let end = s.begin_ended(K, A, Expiry);
                invalidate_version(s, 1, ACK);
                s.close(end, None);
            },
            Due::Passes,
        ),
        (
            "ended by expiry ahead of a timed-out cover",
            |s| {
                restore_c(s);
                s.ended(K, A, Expiry);
                invalidate_version(s, 1, TIMED_OUT);
            },
            Due::LiveOnly(ActionKind::VisibilityEnded),
        ),
        (
            "ended by expiry ahead of a cover that may land in T0",
            |s| {
                restore_c(s);
                s.ended(K, A, Expiry);
                let mut invalidation = s.begin_invalidate(K);
                invalidation.set_covers(Cover::Range { lo: 1, hi: 1 });
                invalidation.set_target(Place::AtLeast(Tenure::INITIAL));
                s.close_custody(invalidation, TIMED_OUT);
            },
            Due::Passes,
        ),
        (
            "ended by expiry behind a cover of a later witnessed attempt",
            |s| {
                restore_c(s);
                invalidate_version(s, 3, ACK);
                s.ended(K, A, Expiry);
                s.untrusted_next(K);
                attempt(s, 3, None);
            },
            Due::LiveOnly(ActionKind::VisibilityEnded),
        ),
        (
            "ended by eviction behind an early eviction",
            |s| {
                s.evict(K, A);
                restore_c(s);
                s.ended(K, A, Eviction);
            },
            Due::Passes,
        ),
        (
            "ended by expiry behind an early eviction",
            |s| {
                s.evict(K, A);
                restore_c(s);
                s.ended(K, A, Expiry);
            },
            Due::Passes,
        ),
        (
            "ended by eviction behind a cover",
            |s| {
                restore_c(s);
                invalidate_version(s, 1, ACK);
                s.ended(K, A, Eviction);
            },
            Due::Passes,
        ),
        (
            "ended by expiry behind a cover",
            |s| {
                restore_c(s);
                invalidate_version(s, 1, ACK);
                s.ended(K, A, Expiry);
            },
            Due::Passes,
        ),
        (
            "ended by expiry ahead of a cover",
            |s| {
                restore_c(s);
                s.ended(K, A, Expiry);
                invalidate_version(s, 1, ACK);
            },
            Due::LiveOnly(ActionKind::VisibilityEnded),
        ),
        (
            "evicted across the first restore",
            |s| {
                let eviction = s.begin_evict(K, A);
                s.fill(K, B, BODY);
                restore_c(s);
                s.close(eviction, None);
            },
            Due::Passes,
        ),
        (
            "an eviction invoked behind the first restore",
            |s| {
                restore_c(s);
                let eviction = s.begin_evict(K, A);
                s.close(eviction, None);
            },
            Due::LiveOnly(ActionKind::Evict),
        ),
        (
            "evicted ahead of the first restore",
            |s| {
                s.evict(K, A);
                restore_c(s);
            },
            Due::Passes,
        ),
        (
            "evicted behind the first restore",
            |s| {
                restore_c(s);
                s.evict(K, A);
            },
            Due::LiveOnly(ActionKind::Evict),
        ),
        (
            "ended by eviction behind the first restore",
            |s| {
                restore_c(s);
                s.ended(K, A, Eviction);
            },
            Due::LiveOnly(ActionKind::VisibilityEnded),
        ),
        (
            "expired ahead of the first restore",
            |s| {
                s.expire(K, A, 5);
                restore_c(s);
            },
            Due::LiveOnly(ActionKind::Expire),
        ),
        (
            "expired behind the first restore",
            |s| {
                restore_c(s);
                s.expire(K, A, 5);
            },
            Due::LiveOnly(ActionKind::Expire),
        ),
        (
            "ended by expiry behind the first restore",
            |s| {
                restore_c(s);
                s.ended(K, A, Expiry);
            },
            Due::LiveOnly(ActionKind::VisibilityEnded),
        ),
        (
            "evicted behind a publication of T1",
            |s| {
                behind(s, None);
                s.evict(K, A);
            },
            Due::Passes,
        ),
        (
            "expired behind a publication of T1",
            |s| {
                behind(s, Some(5));
                s.expire(K, A, 5);
            },
            Due::Passes,
        ),
        (
            "expired ahead of the deadline of a publication of T1",
            |s| {
                behind(s, Some(9));
                s.expire(K, A, 5);
            },
            Due::LiveOnly(ActionKind::Expire),
        ),
    ];
    for (case, successor, due) in removals {
        judges(case, &live_only_beside_c(OMITS, successor), due);
    }
    let evicted = witnessed_beside(&[], OMITS, |s| s.evict(K, A));
    judges("evicted with no restore", &evicted, Due::Passes);
    let expired = witnessed_beside(&[], OMITS, |s| s.expire(K, A, 5));
    let due = Due::LiveOnly(ActionKind::Expire);
    judges("expired with no restore", &expired, due);
    let covered = |s: &mut Script| invalidate_version(s, 1, ACK);
    let ended = witnessed_beside(&[], covered, |s| s.ended(K, A, Expiry));
    judges("ended behind a cover of T0", &ended, Due::Passes);
    let twice = live_only_beside_c(OMITS, |s| {
        restore_c(s);
        let ends = [Eviction, Expiry].map(|cause| s.begin_ended(K, A, cause));
        for end in ends {
            s.close(end, None);
        }
    });
    let live_only = "a recovery restored a live-only entry";
    let first = |history: &History, kind: ActionKind| {
        let row = history.rows().iter().find(|row| row.kind == kind);
        Some((Obligation::Restart, live_only, row.expect("the use").op))
    };
    let failed = |history: &History| match check(history) {
        Verdict::Violation(failed) => Some((failed.obligation, failed.rule.text(), failed.op)),
        _ => None,
    };
    assert_eq!(failed(&twice), first(&twice, ActionKind::VisibilityEnded));

    const CLOSES: Rows = |s| {
        s.close_cache(ACK);
    };
    let shown = Due::LiveOnly(ActionKind::VisibilityEnded);
    for (case, t0, due) in [
        ("a late cover tagged T0", OMITS, Due::Passes),
        ("a late cover tagged T0, closed", CLOSES, shown),
    ] {
        let history = live_only_beside_c(t0, |s| {
            restore_c(s);
            s.ended(K, A, Expiry);
            s.in_tenure(Some(Tenure::INITIAL));
            let mut cover = s.begin_invalidate(K);
            cover.set_covers(Cover::Range { lo: 1, hi: 1 });
            cover.set_target(Place::AtLeast(Tenure::INITIAL));
            s.close_custody(cover, TIMED_OUT);
            s.in_tenure(None);
        });
        judges(case, &history, due);
    }

    const RETRIES_AND_COVERS: Rows = |s| {
        attempt(s, 2, None);
        invalidate_version(s, 2, ACK);
    };
    for (filled, covered) in [(true, true), (true, false), (false, true)] {
        const RETRIES: Rows = |s| attempt(s, 2, None);
        let t0 = if covered { RETRIES_AND_COVERS } else { RETRIES };
        let history = live_only_beside_c(t0, |s| {
            let fill = filled.then(|| s.fill(K, B, BODY));
            let end = s.begin_ended(K, A, Eviction);
            restore_c(s);
            if let Some(fill) = fill {
                let mut publication = s.open(fill, ActionKind::Publish, K, Some(B));
                publication.set_version(8);
                s.close(publication, Some(REFUSED));
            }
            s.close(end, None);
        });
        let case =
            format!("ended across the restore, B filled {filled}, a retry covered {covered}");
        judges(&case, &history, Due::Undecided);
    }

    use super::tenure_golden::{CUT, T1};
    let mut s = Script::new();
    witnessed_attempt(&mut s, None);
    s.untrusted_next(J);
    s.publish(J, C, BODY);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (J, C), CUT, (0, 2));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.expire(J, C, 1);
    s.expire(K, A, 1);
    let both = s.finish();
    assert_eq!(failed(&both), first(&both, ActionKind::Expire));
}

/// A required entry that T1 omits beside an eviction of it. The eviction
/// reads as the recovery's stale refusal where it may have taken effect
/// ahead of T1's first restore from the cut, as it does for a live-only
/// entry, and the loss is the plain one where it was invoked behind that
/// restore.
///
/// The first eviction waits for no fill, so it took effect ahead of B's
/// fill, which stays current behind it and ended ahead of the restore of C.
/// The second overlaps the restore with nothing to place it. The third waits
/// for a fill of B that ends behind the restore, so it is late like one that
/// was invoked there. All of them close behind the restore.
#[test]
fn an_eviction_across_the_first_restore_is_the_recoverys_refusal() {
    use super::outcome::VisibilityCause;
    use super::tenure_golden::{CUT, T1};
    let stale = "a recovery-time stale refusal stood in for a recorded eviction";
    let lost = "a retained entry outside every damage set was lost on host loss";
    for ended in [false, true] {
        let begin = |s: &mut Script| {
            if ended {
                s.begin_ended(K, A, VisibilityCause::Eviction)
            } else {
                s.begin_evict(K, A)
            }
        };
        let across = |filled: bool| {
            move |s: &mut Script| {
                let eviction = begin(s);
                if filled {
                    s.fill(K, B, BODY);
                }
                restore_c(s);
                s.close(eviction, None);
            }
        };
        let behind = |s: &mut Script| {
            restore_c(s);
            let eviction = begin(s);
            s.close(eviction, None);
        };
        let cases: [(&str, RowsOf<'_>, &str); 4] = [
            ("forced ahead of the restore", &across(true), stale),
            ("across the restore", &across(false), stale),
            ("held behind the restore", &|s| under_a_fill(s, begin), lost),
            ("behind the restore", &behind, lost),
        ];
        for (case, successor, text) in cases {
            let mut s = Script::new();
            attempt(&mut s, 1, None);
            s.publish(J, C, BODY);
            let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
            s.captured(RECOVERED, (J, C), CUT, (0, 2));
            s.activate(RECOVERED, Some(T1), Some(CUT));
            successor(&mut s);
            let failed = match check(&s.finish()) {
                Verdict::Violation(failed) => Some((failed.rule.text(), failed.op)),
                _ => None,
            };
            assert_eq!(failed, Some((text, captured)), "{case}, ended {ended}");
        }
    }
}

/// The history of A's key alone, in which a cut record that carries T1
/// behind its activation from the cut marks the place of T1's first restore,
/// of a key that the history leaves out. The mark times an eviction of the
/// live-only A as the restore itself would. A record that carries no tenure
/// and one of another cut mark nothing. The mark restores no entry: A,
/// where it is owed, is still lost.
#[test]
fn a_marked_first_restore_times_an_eviction_and_restores_nothing() {
    use super::tenure_golden::{CUT, T1};
    let mark = |s: &mut Script, tenure: Option<Tenure>, cut: CutId| {
        s.in_tenure(tenure);
        s.cut_recorded(RECOVERED, cut);
        s.in_tenure(None);
    };
    let other = CutId(CUT.0 + 1);
    let late = Due::LiveOnly(ActionKind::Evict);
    for (case, tenure, cut, due) in [
        ("a mark", Some(T1), CUT, late),
        ("no tenure", None, CUT, Due::Passes),
        ("another cut", Some(T1), other, Due::Passes),
    ] {
        let behind = witnessed_beside(&[], OMITS, |s| {
            mark(s, tenure, cut);
            s.evict(K, A);
        });
        judges(&format!("evicted behind {case}"), &behind, due);
    }
    let ahead = witnessed_beside(&[], OMITS, |s| {
        s.evict(K, A);
        mark(s, Some(T1), CUT);
    });
    judges("evicted ahead of the mark", &ahead, Due::Passes);
    let plain = |s: &mut Script| attempt(s, 1, None);
    let owed = around_the_capture(plain, OMITS, |s| mark(s, Some(T1), CUT));
    judges("owed beside a mark", &owed, Due::Lost);
    // Behind an acknowledged cover of the cut's version, B's acknowledged
    // publication and T0's witnessed
    // attempt, the mark times T1's eviction as the restore of another
    // key's entry does in the whole history: the eviction is no refusal,
    // it alone names the label, and the key is undecided. With no mark the
    // eviction can be the recovery's refusal: B superseded the entry in
    // both readings of it, and the history passes.
    for (case, marked, due) in [
        ("a mark", true, Due::Undecided),
        ("no mark", false, Due::Passes),
    ] {
        let covered = |s: &mut Script| {
            invalidate_version(s, 3, ACK);
            let mut other = s.begin_publish(K, B, BODY, None);
            other.set_version(4);
            s.close(other, Some(ACK));
            s.untrusted_next(K);
            attempt(s, 5, None);
        };
        let history = around_the_capture(
            |s| attempt(s, 3, None),
            covered,
            |s| {
                if marked {
                    mark(s, Some(T1), CUT);
                }
                s.evict(K, A);
            },
        );
        let case = format!("a covered version and a witnessed attempt, evicted behind {case}");
        judges(&case, &history, due);
    }
}

/// One tenure that activates from a cut, drops it and restores C from it,
/// ahead of the drop or behind it, and a cold start behind both. The tenure
/// used the cut, so its drop frees no cold start, and the whole history
/// fails at the cold start. The history of A's key alone holds the mark in
/// the restore's place. The mark is that use, so this history fails as the
/// whole one does. With nothing in that place the tenure made no use of the
/// cut, and its drop admits the cold start.
#[test]
fn a_marked_first_restore_is_its_tenures_use_of_the_cut() {
    use super::outcome::LoadCause;
    use super::tenure_golden::{CUT, T1};
    const T3: Tenure = Tenure { g: 3, a: 0 };
    let replaced = "host loss replaced a retained cut with a cold start";
    let marked: RowsOf<'_> = &|s| {
        s.in_tenure(Some(T1));
        s.cut_recorded(RECOVERED, CUT);
        s.in_tenure(None);
    };
    let restored: RowsOf<'_> = &restore_c;
    let nothing: RowsOf<'_> = &|_| {};
    // The cold start's failure where T1 drops the cut between `ahead` and
    // `behind`.
    let judged = |whole: bool, ahead: RowsOf<'_>, behind: RowsOf<'_>| {
        let mut s = Script::new();
        s.untrusted_next(K);
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if whole {
            s.publish(J, C, BODY);
            s.captured(RECOVERED, (J, C), CUT, (0, 2));
        }
        s.cut_recorded(RECOVERED, CUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        ahead(&mut s);
        s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        behind(&mut s);
        let cold = s.activate(RECOVERED, Some(T3), None);
        let failed = match check(&s.finish()) {
            Verdict::Pass(_) => None,
            Verdict::Violation(failed) => Some((failed.rule.text(), failed.op)),
            verdict @ Verdict::Inconclusive(_) => panic!("{verdict:?}"),
        };
        (failed, cold)
    };
    for (view, whole, uses) in [
        ("the whole history", true, restored),
        ("the mark", false, marked),
    ] {
        for (order, ahead, behind) in [
            ("behind its drop", nothing, uses),
            ("ahead of its drop", uses, nothing),
        ] {
            let (failed, cold) = judged(whole, ahead, behind);
            assert_eq!(failed, Some((replaced, cold)), "{view} {order}");
        }
    }
    let unused = judged(false, nothing, nothing).0;
    assert_eq!(unused, None, "nothing in the restore's place");
}

/// A visibility end by collision collateral or by the end of a grace, read
/// for each cause alike.
///
/// In T1 it selects A, which only the live-only member explains, unless it
/// may report what took A out before it: an early eviction, which is the
/// recovery's refusal, or a cover of the witnessed publication. A
/// publication of A in T1 explains it as it explains any use. No recovery
/// refuses an entry by such an end, so it shows the member ahead of T1's
/// first restore and in a tenure that restores nothing as well.
///
/// A row whose outcome carries no information records nothing. An end by
/// eviction of that kind ahead of the restore is no refusal and bounds no
/// cover, so an end behind it and behind a cover reports the cover and
/// passes, as it does where that row is absent. With no cover the end
/// behind it has nothing to report and shows the member.
///
/// It may report only what one legal order holds ahead of it, beside the
/// witnessed publication. An end by eviction that overlaps it is the refusal
/// where it takes A out. Under a fill of B that stays current no eviction
/// does, so both ends can only follow a removal, and the first one selected
/// the member. A cover that overlaps the end took hold behind it where T1
/// reads a B that the cover would otherwise have taken out, whether T1
/// opened the cover or T0 did. A timed-out cover that ended in T0 took hold
/// nowhere where T1 reads B: ahead of B's publication it would have revoked
/// B's fill, and behind it it would have taken B out. Without the fill, and
/// without the reading of B, the end may report the refusal or the cover.
/// An unversioned cover of T0 that spares a B filled ahead of A's attempt took
/// hold ahead of that fill, so it took no A out. An end by expiry reads the
/// same in each of these.
///
/// In T0, behind the capture, it ends A's residence as an eviction does, and
/// T1 owes A nothing. An end recorded ahead of the capture removes nothing
/// that the capture holds, and one behind it that may report an eviction
/// ahead of the capture removes nothing either: A stays owed. Where a restore
/// stands between that eviction and the capture, the end selected the
/// restored A.
#[test]
fn an_end_that_nothing_else_explains_selects_a_resident_member() {
    use super::outcome::VisibilityCause;
    let shown = Due::LiveOnly(ActionKind::VisibilityEnded);
    for cause in [
        VisibilityCause::CollisionCollateral,
        VisibilityCause::GraceEnd,
    ] {
        let ends = |s: &mut Script| s.ended(K, A, cause);
        let t1: [(&str, RowsOf<'_>, Due); 8] = [
            (
                "behind the first restore",
                &|s| {
                    restore_c(s);
                    ends(s);
                },
                shown,
            ),
            (
                "ahead of the first restore",
                &|s| {
                    ends(s);
                    restore_c(s);
                },
                shown,
            ),
            (
                "behind an early eviction",
                &|s| {
                    s.evict(K, A);
                    restore_c(s);
                    ends(s);
                },
                Due::Passes,
            ),
            (
                "behind a cover",
                &|s| {
                    restore_c(s);
                    invalidate_version(s, 1, ACK);
                    ends(s);
                },
                Due::Passes,
            ),
            (
                "behind a cover and an end by eviction that records nothing",
                &|s| {
                    s.without_information_next();
                    s.ended(K, A, VisibilityCause::Eviction);
                    restore_c(s);
                    invalidate_version(s, 1, ACK);
                    ends(s);
                },
                Due::Passes,
            ),
            (
                "behind an end by eviction that records nothing",
                &|s| {
                    s.without_information_next();
                    s.ended(K, A, VisibilityCause::Eviction);
                    restore_c(s);
                    ends(s);
                },
                shown,
            ),
            (
                "behind a publication of T1",
                &|s| {
                    restore_c(s);
                    attempt(s, 3, None);
                    ends(s);
                },
                Due::Passes,
            ),
            (
                "behind a late eviction",
                &|s| {
                    restore_c(s);
                    s.evict(K, A);
                    ends(s);
                },
                Due::LiveOnly(ActionKind::Evict),
            ),
        ];
        for (case, successor, due) in t1 {
            let history = live_only_beside_c(OMITS, successor);
            judges(&format!("{cause:?} {case}"), &history, due);
        }
        let unrestored = witnessed_beside(&[], OMITS, ends);
        judges(
            &format!("{cause:?} in a tenure that restores nothing"),
            &unrestored,
            shown,
        );

        let t0: [(&str, RowsOf<'_>, RowsOf<'_>, Due); 3] = [
            ("behind the capture", &|_| {}, &ends, Due::Passes),
            ("ahead of the capture", &ends, &|_| {}, Due::Lost),
            (
                "behind an eviction ahead of the capture",
                &|s| s.evict(K, A),
                &ends,
                Due::Lost,
            ),
        ];
        for (case, ahead, behind, due) in t0 {
            let ahead = |s: &mut Script| {
                attempt(s, 1, None);
                ahead(s);
            };
            let history = around_the_capture(ahead, behind, OMITS);
            judges(&format!("{cause:?} in T0 {case}"), &history, due);
        }
        for (restored, due) in [(true, Due::Passes), (false, Due::Lost)] {
            use super::tenure_golden::{CUT, T1, T2};
            let next = CutId(CUT.0 + 1);
            let mut s = Script::new();
            attempt(&mut s, 1, None);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            s.activate(RECOVERED, Some(T1), Some(CUT));
            RESTORES(&mut s);
            s.evict(K, A);
            if restored {
                RESTORES(&mut s);
            }
            s.captured(RECOVERED, (K, A), next, (0, 1));
            ends(&mut s);
            s.activate(RECOVERED, Some(T2), Some(next));
            let case = format!("{cause:?} in T1, restored behind the eviction {restored}");
            judges(&case, &s.finish(), due);
        }
    }

    // Each form scripts one history, with the row that opposes the excuse or
    // without it, and names the end that shows the member with it.
    type Form = fn(&mut Script, VisibilityCause, bool) -> OpId;
    fn recovers(s: &mut Script) {
        use super::tenure_golden::{CUT, T1};
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
    }
    fn ends_and_reads(s: &mut Script, cause: VisibilityCause, read: bool) -> OpId {
        let end = s.begin_ended(K, A, cause);
        let shown = s.close(end, None);
        if read {
            let mut other = s.begin_publish(K, B, BODY, None);
            other.set_version(2);
            s.close(other, Some(ACK));
            hit(s, K, B);
        }
        shown
    }
    let forms: [(&str, Form); 7] = [
        (
            "behind a cover that spares a later B",
            |s, cause, published| {
                let cover = s.begin_invalidate(K);
                let filled = s.fill(K, B, BODY);
                witnessed_attempt(s, None);
                s.close(cover, Some(ACK));
                if published {
                    let mut other = s.open(filled, ActionKind::Publish, K, Some(B));
                    other.set_version(2);
                    s.close(other, Some(ACK));
                }
                recovers(s);
                let end = s.begin_ended(K, A, cause);
                s.close(end, None)
            },
        ),
        ("inside an end by eviction, B filled", |s, cause, filled| {
            witnessed_attempt(s, None);
            recovers(s);
            if filled {
                s.fill(K, B, BODY);
            }
            let eviction = s.begin_ended(K, A, VisibilityCause::Eviction);
            let end = s.begin_ended(K, A, cause);
            let shown = s.close(end, None);
            s.close(eviction, None);
            shown
        }),
        ("across an end by eviction, B filled", |s, cause, filled| {
            witnessed_attempt(s, None);
            recovers(s);
            let end = s.begin_ended(K, A, cause);
            if filled {
                s.fill(K, B, BODY);
            }
            let eviction = s.begin_ended(K, A, VisibilityCause::Eviction);
            let shown = s.close(end, None);
            s.close(eviction, None);
            shown
        }),
        ("across a cover, B read", |s, cause, read| {
            s.publish(K, B, BODY);
            witnessed_attempt(s, None);
            recovers(s);
            let end = s.begin_ended(K, A, cause);
            let cover = s.begin_invalidate(K);
            let shown = s.close(end, None);
            if read {
                hit(s, K, B);
            }
            s.close(cover, Some(ACK));
            shown
        }),
        ("inside a cover, B published and read", |s, cause, read| {
            witnessed_attempt(s, None);
            s.publish(J, C, BODY);
            s.captured(RECOVERED, (J, C), super::tenure_golden::CUT, (0, 2));
            recovers(s);
            restore_c(s);
            let mut cover = s.begin_invalidate(K);
            cover.set_covers(Cover::Range { lo: 1, hi: 2 });
            let shown = ends_and_reads(s, cause, read);
            s.close(cover, Some(ACK));
            shown
        }),
        (
            "inside a cover of T0, B published and read",
            |s, cause, read| {
                witnessed_attempt(s, None);
                let mut cover = s.begin_invalidate(K);
                cover.set_covers(Cover::Range { lo: 1, hi: 2 });
                cover.set_target(Place::AtLeast(Tenure::INITIAL));
                recovers(s);
                let shown = ends_and_reads(s, cause, read);
                s.close_custody(cover, TIMED_OUT);
                shown
            },
        ),
        ("behind a timed-out cover, B read", |s, cause, read| {
            let other = s.begin_publish(K, B, BODY, None);
            witnessed_attempt(s, None);
            let cover = s.begin_invalidate(K);
            s.close(other, Some(ACK));
            s.close_custody(cover, TIMED_OUT);
            recovers(s);
            let lookup = read.then(|| s.begin_lookup(K, ClockSample::Seconds(1)));
            let end = s.begin_ended(K, A, cause);
            let shown = s.close(end, None);
            if let Some(lookup) = lookup {
                s.end_lookup(lookup, HIT, Some(B));
            }
            shown
        }),
    ];
    let live_only = "a recovery restored a live-only entry";
    for cause in [
        VisibilityCause::CollisionCollateral,
        VisibilityCause::GraceEnd,
        VisibilityCause::Expiry,
    ] {
        for (form, script) in forms {
            for opposed in [true, false] {
                let mut s = Script::new();
                let end = script(&mut s, cause, opposed);
                let failed = match check(&s.finish()) {
                    Verdict::Pass(_) => None,
                    Verdict::Violation(failed) => Some((failed.rule.text(), failed.op)),
                    verdict @ Verdict::Inconclusive(_) => panic!("{form}: {verdict:?}"),
                };
                let due = opposed.then_some((live_only, end));
                assert_eq!(failed, due, "{cause:?} {form}: {opposed}");
            }
        }
    }
}

/// Several ends of the live-only A in T1. What excuses them is one legal
/// order that holds a cover of A ahead of them all.
///
/// In the first table two ends by the end of a grace overlap a timed-out
/// cover that T1 opens behind the restore of C, so one order lets both of
/// them report it, or the first one alone. An end by eviction that closes
/// ahead of the restore, under a fill of B that nothing publishes, takes
/// nothing out and closes too early to report the cover. It can only report
/// that another end selected A. Each of the two can still report the cover
/// where the other one did, and no order lets both.
///
/// In the second table the end by eviction overlaps the restore, and B's
/// fill ends behind it. Ahead of the restore it can only report the end by a
/// grace, and behind the restore it may take A out itself, ahead of a cover
/// that the other end then reports. So each of the two is excused where the
/// other one is not, unless the cover opens before the end by eviction
/// closes. With no fill that end takes A out ahead of the restore, as the
/// recovery's refusal.
#[test]
fn one_legal_order_excuses_every_end_of_a_live_only_entry() {
    use super::outcome::VisibilityCause::{Eviction, GraceEnd};
    use super::tenure_golden::{CUT, T1};
    let judged = |case: &str, history: &History, shown: Option<OpId>| {
        let failed = match check(history) {
            Verdict::Pass(_) => None,
            Verdict::Violation(failed) => Some((failed.rule.text(), failed.op)),
            verdict @ Verdict::Inconclusive(_) => panic!("{case}: {verdict:?}"),
        };
        let due = shown.map(|end| ("a recovery restored a live-only entry", end));
        assert_eq!(failed, due, "{case}");
    };
    let covers = |s: &mut Script, lo: u64, hi: u64| {
        let mut cover = s.begin_invalidate(K);
        cover.set_covers(Cover::Range { lo, hi });
        cover
    };
    for (evicted, both) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut s = Script::new();
        s.publish(J, C, BODY);
        let mut other = s.begin_publish(K, B, BODY, None);
        other.set_version(1);
        s.untrusted_next(K);
        attempt(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (J, C), CUT, (0, 2));
        s.close(other, Some(ACK));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let first = s.begin_ended(K, A, GraceEnd);
        s.fill(K, B, BODY);
        let eviction = evicted.then(|| s.begin_ended(K, A, Eviction));
        let second = both.then(|| s.begin_ended(K, A, GraceEnd));
        if let Some(eviction) = eviction {
            s.close(eviction, None);
        }
        restore_c(&mut s);
        let cover = covers(&mut s, 2, 3);
        let first = s.close(first, None);
        s.close_custody(cover, TIMED_OUT);
        if let Some(second) = second {
            s.close(second, None);
        }
        let case = format!("ended by eviction {evicted}, both ends {both}");
        judged(&case, &s.finish(), evicted.then_some(first));
    }
    for (filled, late) in [(true, true), (true, false), (false, true)] {
        let mut first = None;
        let history = live_only_beside_c(OMITS, |s| {
            let end = s.begin_ended(K, A, GraceEnd);
            let fill = filled.then(|| s.fill(K, B, BODY));
            let eviction = s.begin_ended(K, A, Eviction);
            restore_c(s);
            let publication = fill.map(|fill| {
                let mut publication = s.open(fill, ActionKind::Publish, K, Some(B));
                publication.set_version(8);
                publication
            });
            let early = (!late).then(|| covers(s, 1, 1));
            s.close(eviction, None);
            let cover = early.unwrap_or_else(|| covers(s, 1, 1));
            first = Some(s.close(end, None));
            if let Some(publication) = publication {
                s.close(publication, Some(REFUSED));
            }
            s.close(cover, Some(ACK));
        });
        let case = format!("ended across the restore, B filled {filled}, a late cover {late}");
        judged(&case, &history, first.filter(|_| filled && late));
    }
}

/// A publication of A in the tenure that activated from the cut is not what
/// the cut captured, here with no witness on any row. T0's one publication
/// of A, at version one, timed out ahead of the capture. T1 omits A and
/// publishes A again at version two.
///
/// What removes version one below T1 excuses the omission, whether T1's
/// publication timed out or was acknowledged. A cover of version two alone
/// removes nothing that the cut captured. A timed-out cover of version one
/// may have taken hold where nothing reads A behind it. A hit of A in T1
/// is read as showing that it did not, and T1's timed-out publication as
/// no other reading of that hit, so the check reports the omission as a
/// loss; in one legal order the cover took hold and the hit is that
/// publication's, so a pass may be due. Beside an acknowledged cover the
/// hit reads T1's publication, and beside a timed-out one it may read T1's
/// acknowledged publication.
///
/// An unversioned cover counts between T0's publication and the capture as
/// it does behind the capture. It counts the same where T0's publication
/// times out in T1: T1 revoked its fill, so it can only have landed in T0,
/// and the cover may have followed it there.
///
/// A restore names the cut, so T1's own publication does not explain it.
/// Version one is covered below T1, so the restore stands on nothing that
/// the cut can hold, and the key is undecided.
#[test]
fn a_publication_of_the_activated_tenure_keeps_no_captured_entry_required() {
    use super::tenure_golden::{CUT, T1};
    fn retry(s: &mut Script) {
        attempt(s, 2, None);
    }
    fn retry_and_hit(s: &mut Script) {
        retry(s);
        hit_at(s, 1);
    }
    fn retry_and_miss(s: &mut Script) {
        retry(s);
        s.lookup(K, MISSING, None);
    }
    fn republish(s: &mut Script) {
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(2);
        s.close(publication, Some(ACK));
    }
    const COVERS: Rows = |s| invalidate_version(s, 1, ACK);
    const MAY_COVER: Rows = |s| invalidate_version(s, 1, TIMED_OUT);
    let omitted: [(&str, Rows, Rows, Due); 12] = [
        ("covered, a retry", COVERS, retry_and_miss, Due::Passes),
        ("not covered, a retry", OMITS, retry_and_miss, Due::Lost),
        ("covered, republished", COVERS, republish, Due::Passes),
        ("not covered, republished", OMITS, republish, Due::Lost),
        (
            "both versions covered",
            |s| {
                let mut invalidation = s.begin_invalidate(K);
                invalidation.set_covers(Cover::Range { lo: 1, hi: 2 });
                s.close(invalidation, Some(ACK));
            },
            republish,
            Due::Passes,
        ),
        (
            "version two covered in T1",
            OMITS,
            |s| {
                republish(s);
                invalidate_version(s, 2, ACK);
            },
            Due::Lost,
        ),
        (
            "an unversioned cover",
            |s| {
                s.invalidate(K, ACK);
            },
            republish,
            Due::Passes,
        ),
        ("may be covered", MAY_COVER, retry, Due::Passes),
        ("may be covered, a hit", MAY_COVER, retry_and_hit, Due::Lost),
        (
            "may be covered, a hit and no retry",
            MAY_COVER,
            |s| hit_at(s, 1),
            Due::Lost,
        ),
        ("covered, a hit", COVERS, retry_and_hit, Due::Passes),
        (
            "may be covered, republished, a hit",
            MAY_COVER,
            |s| {
                republish(s);
                hit_at(s, 1);
            },
            Due::Passes,
        ),
    ];
    for (case, t0, t1, due) in omitted {
        let mut s = Script::new();
        attempt(&mut s, 1, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        t0(&mut s);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        t1(&mut s);
        judges(case, &s.finish(), due);
    }

    let mut s = Script::new();
    attempt(&mut s, 1, None);
    s.invalidate(K, ACK);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    republish(&mut s);
    let covered = s.finish();
    judges("covered ahead of the capture", &covered, Due::Passes);

    for (covers, due) in [(true, Due::Passes), (false, Due::Lost)] {
        let mut s = Script::new();
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_target(Place::AtLeast(Tenure::INITIAL));
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if covers {
            s.invalidate(K, ACK);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.in_tenure(Some(T1));
        s.close_custody(publication, TIMED_OUT);
        s.in_tenure(None);
        republish(&mut s);
        judges(
            &format!("timed out in T1, covered {covers}"),
            &s.finish(),
            due,
        );
    }

    let restored = around_the_capture(
        |s| attempt(s, 1, None),
        COVERS,
        |s| {
            republish(s);
            RESTORES(s);
        },
    );
    judges("covered, republished, restored", &restored, Due::Undecided);
}

/// A cut that two tenures activate from in turn. T1 dies ahead of a cut of
/// its own, and T2 loads the cut that T0 captured. What T1 published takes
/// hold above the tenure of the capture, so that cut holds none of it.
///
/// With no witness, T0's cover of version one excuses the omission of A at
/// both activations, though T1's attempt at version two may have landed.
/// Without the cover T2 owes A, which T1 restored. Beside a witnessed
/// publication in T0, T1's attempt makes the omission at T2 no loss and
/// explains no restore of A there. Where T1 captured A into the cut again,
/// that capture can hold the attempt: T2 owes A beside an attempt without
/// the witness. An end of A at T2 behind a cover of T1's attempt with the
/// witness names a label that is read twice, since the first capture
/// cannot hold that attempt, and A is undecided, with the second capture
/// or without it.
///
/// A cover of version one that timed out in T0 may have removed A at both
/// activations as well. T2 then acknowledges a cover of version one, retries
/// A and reads it: the hit reads the retry and says nothing of T0's cover.
/// Without T2's cover the hit reads version one, so T0's cover did not take
/// hold, and without T0's cover nothing removed A below T1.
///
/// The same holds where no row publishes A ahead of the capture and both
/// covers are unversioned, whether T2's retry opens behind its cover or
/// ahead of the cover's response. A cover of version one in T2 is none of an
/// entry whose version no row names, so there the hit reads the captured A.
///
/// Each activation reads its own tenure's uses and restores. A hit in T2 that
/// T2's retry explains shows no member at T1, and T1's restore of C does not
/// put an eviction in T2 behind T2's first restore. The bound is the tenure
/// of the capture and not its place in the history: a capture of T0 that
/// stands behind T1's retry holds none of it.
#[test]
fn a_publication_above_the_tenure_of_the_capture_is_not_the_cuts_member() {
    use super::tenure_golden::{CUT, T1, T2};
    let twice = |published: Rows, t0: Rows, t1: Rows, t2: Rows| {
        let mut s = Script::new();
        published(&mut s);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        t0(&mut s);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        t1(&mut s);
        s.activate(RECOVERED, Some(T2), Some(CUT));
        t2(&mut s);
        s.finish()
    };
    const PLAIN: Rows = |s| attempt(s, 1, None);
    const WITNESSED: Rows = |s| witnessed_attempt(s, None);
    const RETRIES: Rows = |s| attempt(s, 2, None);
    const RESTORES_AND_RETRIES: Rows = |s| {
        RESTORES(s);
        RETRIES(s);
    };
    const RECAPTURES: Rows = |s| {
        RETRIES(s);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
    };
    const COVERS: Rows = |s| invalidate_version(s, 1, ACK);
    const MAY_COVER: Rows = |s| invalidate_version(s, 1, TIMED_OUT);
    const RETRIES_AND_READS: Rows = |s| {
        RETRIES(s);
        hit(s, K, A);
    };
    const COVERS_RETRIES_AND_READS: Rows = |s| {
        COVERS(s);
        RETRIES_AND_READS(s);
    };
    const MAY_COVER_ALL: Rows = |s| {
        let cover = s.begin_invalidate(K);
        s.close_custody(cover, TIMED_OUT);
    };
    const COVERS_ALL_RETRIES_AND_READS: Rows = |s| {
        s.invalidate(K, ACK);
        RETRIES_AND_READS(s);
    };
    const COVERS_ALL_ACROSS_A_RETRY_AND_READS: Rows = |s| {
        let cover = s.begin_invalidate(K);
        let mut retry = s.begin_publish(K, A, BODY, None);
        retry.set_version(2);
        s.close(cover, Some(ACK));
        hit(s, K, A);
        s.close_custody(retry, TIMED_OUT);
    };
    const DATED: Rows = |s| witnessed_attempt(s, Some(5));
    const WITNESSES_AGAIN: Rows = |s| {
        s.untrusted_next(K);
        attempt(s, 3, Some(5));
    };
    const WITNESSES_AND_RECAPTURES: Rows = |s| {
        WITNESSES_AGAIN(s);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
    };
    const ENDS_BEHIND_A_COVER: Rows = |s| {
        invalidate_version(s, 3, ACK);
        s.ended(K, A, super::outcome::VisibilityCause::Expiry);
    };
    let live_only = Due::LiveOnly(ActionKind::Restore);
    for (case, published, t0, t1, t2, due) in [
        ("covered", PLAIN, COVERS, RETRIES, OMITS, Due::Passes),
        (
            "may be covered, covered in T2 ahead of a retry and a hit",
            PLAIN,
            MAY_COVER,
            OMITS,
            COVERS_RETRIES_AND_READS,
            Due::Passes,
        ),
        (
            "covered in T2 alone ahead of a retry and a hit",
            PLAIN,
            OMITS,
            OMITS,
            COVERS_RETRIES_AND_READS,
            Due::Lost,
        ),
        (
            "may be covered, a retry and a hit in T2",
            PLAIN,
            MAY_COVER,
            OMITS,
            RETRIES_AND_READS,
            Due::Lost,
        ),
        (
            "no publication, may be covered, all covered in T2 ahead of a retry and a hit",
            OMITS,
            MAY_COVER_ALL,
            OMITS,
            COVERS_ALL_RETRIES_AND_READS,
            Due::Passes,
        ),
        (
            "no publication, may be covered, all covered in T2 across a retry ahead of a hit",
            OMITS,
            MAY_COVER_ALL,
            OMITS,
            COVERS_ALL_ACROSS_A_RETRY_AND_READS,
            Due::Passes,
        ),
        (
            "no publication, may be covered, version one covered in T2 ahead of them",
            OMITS,
            MAY_COVER_ALL,
            OMITS,
            COVERS_RETRIES_AND_READS,
            Due::Lost,
        ),
        (
            "no publication, all covered in T2 alone ahead of them",
            OMITS,
            OMITS,
            OMITS,
            COVERS_ALL_RETRIES_AND_READS,
            Due::Lost,
        ),
        (
            "no publication, may be covered, a retry and a hit in T2",
            OMITS,
            MAY_COVER_ALL,
            OMITS,
            RETRIES_AND_READS,
            Due::Lost,
        ),
        (
            "live-only, ended behind a cover of T1's attempt",
            DATED,
            OMITS,
            WITNESSES_AGAIN,
            ENDS_BEHIND_A_COVER,
            Due::Undecided,
        ),
        (
            "recaptured, ended behind a cover of T1's attempt",
            DATED,
            OMITS,
            WITNESSES_AND_RECAPTURES,
            ENDS_BEHIND_A_COVER,
            Due::Undecided,
        ),
        (
            "restored once",
            PLAIN,
            OMITS,
            RESTORES_AND_RETRIES,
            OMITS,
            Due::Lost,
        ),
        (
            "restored twice",
            PLAIN,
            OMITS,
            RESTORES_AND_RETRIES,
            RESTORES,
            Due::Passes,
        ),
        (
            "live-only, omitted",
            WITNESSED,
            OMITS,
            RETRIES,
            OMITS,
            Due::Passes,
        ),
        (
            "live-only, restored",
            WITNESSED,
            OMITS,
            RETRIES,
            RESTORES,
            live_only,
        ),
        (
            "live-only, a retry and a hit in T2",
            WITNESSED,
            OMITS,
            OMITS,
            RETRIES_AND_READS,
            Due::Passes,
        ),
        (
            "recaptured, omitted",
            WITNESSED,
            OMITS,
            RECAPTURES,
            OMITS,
            Due::Lost,
        ),
        (
            "recaptured, restored",
            WITNESSED,
            OMITS,
            RECAPTURES,
            RESTORES,
            Due::Passes,
        ),
    ] {
        judges(case, &twice(published, t0, t1, t2), due);
    }

    for (restores_first, due) in [
        (false, Due::Passes),
        (true, Due::LiveOnly(ActionKind::Evict)),
    ] {
        let mut s = Script::new();
        WITNESSED(&mut s);
        s.publish(J, C, BODY);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (J, C), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        restore_c(&mut s);
        s.activate(RECOVERED, Some(T2), Some(CUT));
        if restores_first {
            restore_c(&mut s);
        }
        s.evict(K, A);
        restore_c(&mut s);
        let case = format!("evicted in T2, C restored ahead of it {restores_first}");
        judges(&case, &s.finish(), due);
    }

    for (successor, due) in [(OMITS, Due::Passes), (RESTORES, live_only)] {
        let mut s = Script::new();
        WITNESSED(&mut s);
        s.activate(RECOVERED, Some(T1), Some(CutId(CUT.0 + 1)));
        RETRIES(&mut s);
        s.in_tenure(Some(Tenure::INITIAL));
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.in_tenure(None);
        s.activate(RECOVERED, Some(T2), Some(CUT));
        successor(&mut s);
        judges("T0's capture behind T1's retry", &s.finish(), due);
    }
}

/// A publication of A that T0 invokes behind the capture of A is not what
/// that capture row holds, here with no witness ahead of the capture or with
/// one.
///
/// Behind a cover of the captured version the attempt keeps nothing owed,
/// and beside a witnessed publication it makes no live-only entry owed and
/// explains no restore of it. An attempt whose interval holds the capture
/// may have landed ahead of it, and a second capture row of the cut behind
/// the attempt can hold it: both keep A owed.
///
/// An acknowledged publication or replacement behind the capture did land.
/// Beside a witnessed publication that the cut can hold, the label is then
/// read twice and A is undecided, omitted or restored. With no witness it
/// explains a hit that would
/// otherwise show that a timed-out cover of the captured version removed
/// nothing.
#[test]
fn a_publication_invoked_behind_the_capture_is_not_the_cuts_member() {
    use super::tenure_golden::{CUT, T1};
    const PLAIN: Rows = |s| attempt(s, 1, None);
    const WITNESSED: Rows = |s| witnessed_attempt(s, None);
    const RETRIES: Rows = |s| attempt(s, 2, None);
    const COVERS_AND_RETRIES: Rows = |s| {
        invalidate_version(s, 1, ACK);
        attempt(s, 2, None);
    };
    const RECAPTURES: Rows = |s| {
        attempt(s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
    };
    const REPUBLISHES: Rows = |s| {
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(2);
        s.close(publication, Some(ACK));
    };
    const REPLACES: Rows = |s| {
        let mut replacement = s.begin_replace(K, A, BODY);
        replacement.set_version(2);
        s.close(replacement, Some(ACK));
    };
    const MAY_COVER_AND_HIT: Rows = |s| {
        invalidate_version(s, 1, TIMED_OUT);
        hit(s, K, A);
    };
    const MAY_COVER_REPUBLISHES_AND_HIT: Rows = |s| {
        invalidate_version(s, 1, TIMED_OUT);
        REPUBLISHES(s);
        hit(s, K, A);
    };
    let restored_live_only = Due::LiveOnly(ActionKind::Restore);
    for (case, ahead, behind, t1, due) in [
        ("covered", PLAIN, COVERS_AND_RETRIES, OMITS, Due::Passes),
        ("not covered", PLAIN, RETRIES, OMITS, Due::Lost),
        (
            "may be covered, a hit",
            PLAIN,
            MAY_COVER_AND_HIT,
            OMITS,
            Due::Lost,
        ),
        (
            "may be covered, republished, a hit",
            PLAIN,
            MAY_COVER_REPUBLISHES_AND_HIT,
            OMITS,
            Due::Passes,
        ),
        (
            "witnessed, republished, omitted",
            WITNESSED,
            REPUBLISHES,
            OMITS,
            Due::Undecided,
        ),
        (
            "witnessed, republished by a replacement, omitted",
            WITNESSED,
            REPLACES,
            OMITS,
            Due::Undecided,
        ),
        (
            "witnessed, republished, restored",
            WITNESSED,
            REPUBLISHES,
            RESTORES,
            Due::Undecided,
        ),
        ("live-only, omitted", WITNESSED, RETRIES, OMITS, Due::Passes),
        (
            "live-only, restored",
            WITNESSED,
            RETRIES,
            RESTORES,
            restored_live_only,
        ),
        (
            "captured again, omitted",
            WITNESSED,
            RECAPTURES,
            OMITS,
            Due::Lost,
        ),
        (
            "captured again, restored",
            WITNESSED,
            RECAPTURES,
            RESTORES,
            Due::Passes,
        ),
    ] {
        judges(case, &around_the_capture(ahead, behind, t1), due);
    }
    for (successor, due) in [(OMITS, Due::Lost), (RESTORES, Due::Passes)] {
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        let mut across = s.begin_publish(K, A, BODY, None);
        across.set_version(2);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.close_custody(across, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        successor(&mut s);
        judges("an attempt across the capture", &s.finish(), due);
    }
}

/// A key search that stops at its bound decides no origin. The entry is
/// then neither lost nor live-only, no use of it fails, and the search's
/// reason is what the retention judgment leaves. A restore of an entry whose
/// one publication carries the witness asks no search, since a restore shows
/// that the publication landed, and fails. An omission of it asks whether the
/// publication lands. An omission of an entry whose one attempt carries no
/// witness is a loss whatever the search would have answered. Beside a
/// timed-out cover that a hit overlaps, the search says whether the cover
/// removed the entry, and a stop leaves that open. So does one that asks
/// whether an effect on an entry of no publication lands, one that asks
/// whether an eviction of a live-only entry may stand ahead of the restore
/// that it overlaps, one that asks whether a visibility end may report a
/// cover, one that asks what explains a use of a live-only entry, and one
/// that asks for one order of two labels.
///
/// A search that answers settles what a stopped one leaves open: a
/// publication that lands and keeps the entry makes its omission a loss, and
/// a witnessed one that lands makes the entry live-only beside another whose
/// search stopped. One
/// that lands and may be removed settles nothing for another that would keep
/// the entry, and settles the class beside another that may be removed too.
#[test]
fn a_search_that_stops_at_its_bound_leaves_the_entry_undecided() {
    use super::bounds::SearchBudget;
    use super::candidates::ConstraintsOf;
    use super::retention::judge_retention;
    use super::row::Row;
    use super::search::linearize;
    use super::tenure::ActivationLog;
    use super::verdict::Activations;
    let reason = Inconclusive::SearchBound { limit: 0 };
    let judged_by = |history: &History, answers: &dyn Fn(Option<u64>, Option<u64>) -> bool| {
        let rows: Vec<_> = history.rows().iter().collect();
        let log = ActivationLog::of(&rows).expect("the activations");
        let mut search = |_, ops: &[&Row], constrain: ConstraintsOf<'_>, _| {
            let landed = |label: Label| {
                let landed = ops.iter().find(|op| {
                    op.kind == ActionKind::Publish
                        && op.label == Some(label)
                        && op.outcome == Some(ACK)
                });
                landed.and_then(|publication| publication.version)
            };
            if answers(landed(A), landed(B)) {
                linearize(ops, &constrain(ops), &mut SearchBudget::per_key())
            } else {
                Err(reason)
            }
        };
        judge_retention(&rows, &log, &mut Activations::default(), &mut search)
            .map_err(|failed| failed.rule.text())
    };
    let judged = |history: &History, answered: &[u64]| {
        judged_by(history, &|version, _| {
            version.is_some_and(|version| answered.contains(&version))
        })
    };
    let omitted = &witnessed_beside(&[2], OMITS, OMITS);
    let restored = &witnessed_beside(&[2], OMITS, RESTORES);
    let read = live_only_beside_c(OMITS, |s| {
        restore_c(s);
        attempt(s, 3, None);
        hit_at(s, 1);
    });
    for (case, history) in [
        ("omitted", omitted),
        ("restored", restored),
        ("read", &read),
    ] {
        assert_eq!(judged(history, &[]), Ok(Some(reason)), "{case}");
    }
    assert_eq!(judged(&read, &[1]), Ok(Some(reason)));
    assert_eq!(judged(&read, &[1, 3]), Ok(None));
    let both_read = {
        use super::tenure_golden::{CUT, T1};
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        attempt(&mut s, 3, None);
        attempt_of_b(&mut s, 4, None);
        hit_at(&mut s, 1);
        hit(&mut s, K, B);
        s.finish()
    };
    let alone = |a: Option<u64>, b: Option<u64>| a.is_none() || b.is_none();
    assert_eq!(judged_by(&both_read, &alone), Ok(Some(reason)));
    assert_eq!(judged_by(&both_read, &|_, _| true), Ok(None));
    let either_witnessed = around_the_capture(
        |s| {
            witnessed_attempt(s, None);
            s.untrusted_next(K);
            attempt(s, 2, None);
        },
        OMITS,
        OMITS,
    );
    assert_eq!(judged(&either_witnessed, &[2]), Ok(None));
    let unsearched = witnessed_beside(&[], OMITS, RESTORES);
    let live_only = "a recovery restored a live-only entry";
    assert_eq!(judged(&unsearched, &[]), Err(live_only));
    let witnessed_alone = witnessed_beside(&[], OMITS, OMITS);
    assert_eq!(judged(&witnessed_alone, &[]), Ok(Some(reason)));
    assert_eq!(judged(&witnessed_alone, &[1]), Ok(None));
    let plain_alone = around_the_capture(|s| attempt(s, 1, None), OMITS, OMITS);
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(judged(&plain_alone, &[]), Err(lost));
    let may_remove = around_the_capture(
        |s| attempt(s, 1, None),
        |s| {
            let read = s.begin_lookup(K, ClockSample::Seconds(1));
            invalidate_version(s, 1, TIMED_OUT);
            s.end_lookup(read, HIT, Some(A));
        },
        OMITS,
    );
    assert_eq!(judged(&may_remove, &[]), Ok(Some(reason)));
    assert_eq!(judged(&may_remove, &[1]), Ok(None));
    let superseded = around_the_capture(OMITS, |s| attempt_of_b(s, 8, None), OMITS);
    assert_eq!(judged(&superseded, &[]), Ok(Some(reason)));
    let overlapped = live_only_beside_c(OMITS, |s| under_a_fill(s, |s| s.begin_evict(K, A)));
    assert_eq!(judged(&overlapped, &[]), Ok(Some(reason)));
    let ended = live_only_beside_c(OMITS, |s| {
        restore_c(s);
        invalidate_version(s, 1, ACK);
        s.ended(K, A, super::outcome::VisibilityCause::GraceEnd);
    });
    assert_eq!(judged(&ended, &[]), Ok(Some(reason)));
    assert_eq!(judged(&ended, &[1]), Ok(None));

    let kept = witnessed_beside(&[2, 3], OMITS, OMITS);
    assert_eq!(judged(&kept, &[2]), Err(lost));
    assert_eq!(judged(&kept, &[3]), Err(lost));
    let first_removable = |s: &mut Script| invalidate_version(s, 2, TIMED_OUT);
    let one_kept = witnessed_beside(&[2, 3], first_removable, OMITS);
    assert_eq!(judged(&one_kept, &[2]), Ok(Some(reason)));
    let both_removable = |s: &mut Script| {
        first_removable(s);
        invalidate_version(s, 3, TIMED_OUT);
    };
    let none_kept = witnessed_beside(&[2, 3], both_removable, OMITS);
    assert_eq!(judged(&none_kept, &[2]), Ok(None));
    assert_eq!(judged(&none_kept, &[]), Ok(Some(reason)));
    // The scan of a captured label that owes nothing: a cover of version one
    // and an end by a grace, which a search that lands version one would
    // judge. Nothing reads its answer for a restored label, or for the one
    // captured label of its key, so no stop is kept.
    let ended = |s: &mut Script| {
        invalidate_version(s, 1, TIMED_OUT);
        s.ended(K, A, super::outcome::VisibilityCause::GraceEnd);
    };
    let restored = witnessed_beside(&[2], OMITS, |s| {
        RESTORES(s);
        ended(s);
    });
    assert_eq!(judged(&restored, &[2]), Ok(None));
    let unpaired = witnessed_beside(&[2, 3], both_removable, ended);
    assert_eq!(judged(&unpaired, &[2]), Ok(None));
    // Beside a restore of B the same scan is the joint order's to read, and
    // so is the scan of an eviction open across that restore. A stop there
    // is no reason: the order that lands version two holds both labels.
    let paired = |t1: RowsOf<'_>| {
        use super::tenure_golden::{CUT, T1};
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        attempt(&mut s, 2, None);
        attempt(&mut s, 3, None);
        attempt_of_b(&mut s, 8, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        both_removable(&mut s);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        t1(&mut s);
        s.finish()
    };
    let restores_b = |s: &mut Script| {
        s.restore(K, B, super::tenure_golden::CUT);
    };
    let ended_ahead = |s: &mut Script| {
        ended(s);
        restores_b(s);
    };
    let evicted_across = |s: &mut Script| {
        let eviction = s.begin_evict(K, A);
        restores_b(s);
        s.close(eviction, None);
    };
    for (case, t1) in [
        ("ended", &ended_ahead as RowsOf<'_>),
        ("evicted", &evicted_across),
    ] {
        let judged = judged_by(&paired(t1), &|a, _| a != Some(1));
        assert_eq!(judged, Ok(None), "{case}");
    }
    // An eviction of A that a fill of B holds behind the restore of C, with
    // a later cover of version one. Read as a refusal the eviction stands
    // ahead of that restore in every order of A, so the order with the
    // cover holds nothing, whether the scan's search stops or answers no.
    // An instant eviction ahead of the restore is the refusal, and passes.
    let held = |across: bool| {
        use super::tenure_golden::{CUT, T1};
        let mut s = Script::new();
        witnessed_attempt(&mut s, None);
        attempt(&mut s, 3, None);
        s.untrusted_next(K);
        attempt_of_b(&mut s, 2, None);
        s.publish(J, C, BODY);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, B), CUT, (0, 2));
        s.captured(RECOVERED, (J, C), CUT, (0, 3));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        let mut invalidation = s.begin_invalidate(K);
        invalidation.set_covers(Cover::Range { lo: 2, hi: 3 });
        s.close_custody(invalidation, TIMED_OUT);
        s.ended(K, B, super::outcome::VisibilityCause::Expiry);
        if across {
            under_a_fill(&mut s, |s| s.begin_evict(K, A));
        } else {
            s.evict(K, A);
            restore_c(&mut s);
        }
        invalidate_version(&mut s, 1, TIMED_OUT);
        s.finish()
    };
    let stops = |a: Option<u64>, b: Option<u64>| a != Some(1) || b.is_some();
    assert_eq!(judged_by(&held(true), &stops), Err(live_only));
    assert_eq!(judged_by(&held(true), &|_, _| true), Err(live_only));
    assert_eq!(judged_by(&held(false), &|_, _| true), Ok(None));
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
fn hit(s: &mut Script, key: KeyId, label: Label) -> OpId {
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
    /// Damage in T2, which activates from the cut after T1's lookups,
    /// restores C and serves it.
    DamageInLaterTenure,
    /// Damage in T2, which activates from the cut after T1's restores and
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
        s.activate(RECOVERED, Some(t2), Some(cut));
        s.in_tenure(Some(t2));
        damage(&mut s, Shape::LaterTenureDamageBeforeLookups);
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
        s.activate(RECOVERED, Some(t2), Some(cut));
        s.in_tenure(Some(t2));
        damage(&mut s, Shape::DamageInLaterTenure);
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
/// row on the member's payload unit, shows that unit read whole, so the row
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
/// whole, since a delivery reads the payload alone.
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
        s.captured(RECOVERED, (J, C), cut, (0, 2));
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

    let (second, lost) = (
        CutId(2),
        "a retained entry outside every damage set was lost on host loss",
    );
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
        let history = s.finish();
        if shared {
            let verdict = preserved(&history).unwrap_err();
            assert_eq!(verdict.violated(), Some((Obligation::Restart, lost)));
        } else {
            let accounts = preserved(&history).unwrap();
            assert_eq!(&accounts[1].excused[..], &[(K, A)][..]);
        }
    }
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
    for invalidation in [true, false] {
        for known in [false, true] {
            let mut s = Script::new();
            s.publish(K, A, BODY);
            s.captured(RECOVERED, (K, A), cut, (0, 1));
            let outcome = if known { ACK } else { TIMED_OUT };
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
        s.close(publication, Some(TIMED_OUT));
        s.captured(RECOVERED, (K, A), cut, (0, 1));
        let mut invalidation = s.begin_invalidate(K);
        invalidation.set_covers(Cover::Range { lo: 7, hi: 7 });
        s.close(invalidation, Some(if known { ACK } else { TIMED_OUT }));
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
    s.close(open, Some(TIMED_OUT));
    s.activate(RECOVERED, Some(t1), Some(cut));
    s.in_tenure(Some(t1));
    s.restore(J, C, cut);
    s.lookup(K, MISSING, None);
    s.lookup(J, MISSING, None);
    let unserved = "a retained entry outside every damage set was never served after host loss";
    let verdict = preserved(&s.finish()).unwrap_err();
    assert_eq!(verdict.violated(), Some((Obligation::Restart, unserved)));
}

/// The clock sample of a timed-out publication of C lapses A's one
/// publication, which carries the witness, ahead of its landing. The cut's
/// member then has no origin that the history names, and only the timed-out
/// invalidation behind the capture excuses A. A view without the timed-out
/// rows holds no such sample and reads A as live-only, so the exclusion of A
/// is unknown. With no sample on C's publication the witnessed one may land:
/// A is live-only in both views, and the account holds no member.
#[test]
fn an_exclusion_read_without_a_dropped_clock_sample_is_unknown() {
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1};
    let judged = |sampled: bool| {
        let mut s = Script::new();
        let mut other = s.begin_publish(J, C, BODY, None);
        if sampled {
            other.set_clock(ClockSample::Seconds(5));
        }
        s.close_custody(other, TIMED_OUT);
        witnessed_attempt(&mut s, Some(5));
        let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let invalidation = s.begin_invalidate(K);
        s.close_custody(invalidation, TIMED_OUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.lookup(K, MISSING, None);
        let history = s.finish();
        judges("the omission", &history, Due::Passes);
        let members = preserved(&history).map(|accounts| accounts[0].members);
        (members, captured)
    };
    let (exclusion, captured) = judged(true);
    let unknown = Inconclusive::UnknownExclusion { op: captured };
    assert_eq!(exclusion, Err(Verdict::Inconclusive(unknown)));
    assert_eq!(judged(false).0, Ok(0));
}

/// A witnessed attempt whose own clock sample fits no clock of its tenure
/// landed nowhere, so it makes no entry live-only. A timed-out publication
/// of C read second five ahead of it, and its landing window ends in T1,
/// which revoked its fill. At second five the attempt may have landed in T0
/// and A is live-only. At second one A is held to the rules of every other
/// entry: its omission is a loss, or an unknown exclusion where a timed-out
/// invalidation behind the capture may have removed A. It explains no hit
/// of A either, with the witness or without it, so beside a plain
/// publication the hit keeps A owed. Where T1 acknowledges a publication of
/// A, A is undecided beside an attempt with the witness that fits, and is
/// held to the rules of every other entry beside one that fits no clock.
///
/// An attempt that answered with its custody open may have landed behind its
/// answer. So one that read second five fits behind a miss at second three
/// that followed the answer, and A is live-only.
#[test]
fn a_witnessed_attempt_that_fits_no_clock_makes_no_entry_live_only() {
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1};
    let omitted = |seconds: u64, removable: bool| {
        let mut s = Script::new();
        let mut other = s.begin_publish(J, C, BODY, None);
        other.set_clock(ClockSample::Seconds(5));
        s.close_custody(other, TIMED_OUT);
        s.untrusted_next(K);
        let mut witnessed = s.begin_publish(K, A, BODY, None);
        witnessed.set_clock(ClockSample::Seconds(seconds));
        witnessed.set_target(Place::AtLeast(Tenure::INITIAL));
        let captured = s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if removable {
            let invalidation = s.begin_invalidate(K);
            s.close_custody(invalidation, TIMED_OUT);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.close_custody(witnessed, TIMED_OUT);
        (s.finish(), captured)
    };
    judges("a sample that fits", &omitted(5, false).0, Due::Passes);
    judges(
        "a sample that fits no clock",
        &omitted(1, false).0,
        Due::Lost,
    );
    let account = |seconds: u64| {
        let (history, captured) = omitted(seconds, true);
        judges("may be removed", &history, Due::Passes);
        let members = preserved(&history).map(|accounts| accounts[0].members);
        (members, captured)
    };
    assert_eq!(account(5).0, Ok(0));
    let (exclusion, captured) = account(1);
    let unknown = Inconclusive::UnknownExclusion { op: captured };
    assert_eq!(exclusion, Err(Verdict::Inconclusive(unknown)));

    let beside = |own: Option<(bool, u64)>, ahead: Rows, behind: Rows, t1: Rows| {
        let mut s = Script::new();
        ahead(&mut s);
        let mut other = s.begin_publish(J, C, BODY, None);
        other.set_clock(ClockSample::Seconds(8));
        s.close_custody(other, TIMED_OUT);
        let own = own.map(|(witnessed, seconds)| {
            if witnessed {
                s.untrusted_next(K);
            }
            let mut own = s.begin_publish(K, A, BODY, None);
            own.set_version(3);
            own.set_clock(ClockSample::Seconds(seconds));
            own.set_target(Place::AtLeast(Tenure::INITIAL));
            own
        });
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        behind(&mut s);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        t1(&mut s);
        if let Some(own) = own {
            s.close_custody(own, TIMED_OUT);
        }
        s.finish()
    };
    const PLAIN: Rows = |s| attempt(s, 1, None);
    const COVERS: Rows = |s| invalidate_version(s, 1, ACK);
    const COVERS_ALL: Rows = |s| {
        COVERS(s);
        invalidate_version(s, 3, ACK);
    };
    const MAY_COVER_AND_HIT: Rows = |s| {
        invalidate_version(s, 1, TIMED_OUT);
        invalidate_version(s, 3, TIMED_OUT);
        hit_at(s, 8);
    };
    const OVERLAPPED: Rows = |s| {
        let invalidation = s.begin_invalidate(K);
        let publication = s.begin_publish(K, A, BODY, None);
        s.close(invalidation, Some(ACK));
        s.close_custody(publication, TIMED_OUT);
    };
    const HIT: Rows = |s| hit_at(s, 8);
    const REPUBLISHES: Rows = |s| {
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(4);
        s.close(publication, Some(ACK));
    };
    const SAMPLED_AND_COVERED: Rows = |s| {
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_clock(ClockSample::Seconds(7));
        s.close_custody(publication, TIMED_OUT);
        s.invalidate(K, ACK);
    };
    for own in [None, Some((true, 1)), Some((false, 1))] {
        for (case, ahead, behind, t1, due) in [
            (
                "covers and a hit",
                PLAIN,
                MAY_COVER_AND_HIT,
                OMITS,
                Due::Lost,
            ),
            ("an overlapping cover", OVERLAPPED, HIT, OMITS, Due::Lost),
            ("covered", PLAIN, COVERS, OMITS, Due::Passes),
            ("republished", PLAIN, COVERS, REPUBLISHES, Due::Passes),
            (
                "a later sample",
                SAMPLED_AND_COVERED,
                OMITS,
                OMITS,
                Due::Passes,
            ),
        ] {
            let history = beside(own, ahead, behind, t1);
            judges(&format!("{case}, beside {own:?}"), &history, due);
        }
    }
    for (seconds, due) in [(1, Due::Lost), (8, Due::Undecided)] {
        let history = beside(Some((true, seconds)), OMITS, COVERS_ALL, REPUBLISHES);
        judges(&format!("alone, sampled at {seconds}"), &history, due);
    }
    let fits = Some((true, 8));
    let kept = beside(fits, PLAIN, COVERS, REPUBLISHES);
    judges(
        "republished, beside a sample that fits",
        &kept,
        Due::Undecided,
    );
    let live_only = beside(fits, SAMPLED_AND_COVERED, OMITS, OMITS);
    judges(
        "a later sample, beside one that fits",
        &live_only,
        Due::Passes,
    );
    // The account's reduced view leaves out C's sample, which is what rules
    // the witnessed attempt out. A key is undecided on the whole history
    // alone, so that view reads A as it does with no such attempt: only a
    // timed-out cover may have removed version one, and the exclusion is
    // unknown.
    const MAY_COVER: Rows = |s| invalidate_version(s, 1, TIMED_OUT);
    for own in [Some((true, 1)), None] {
        let history = beside(own, PLAIN, MAY_COVER, REPUBLISHES);
        judges(
            &format!("may be covered, republished, beside {own:?}"),
            &history,
            Due::Passes,
        );
        let account = preserved(&history).map(|_| ());
        assert!(
            matches!(
                account,
                Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { .. }))
            ),
            "beside {own:?}: {account:?}"
        );
    }
    let answered = |s: &mut Script| {
        s.untrusted_next(K);
        let mut open = s.begin_publish(K, A, BODY, None);
        open.set_version(1);
        open.set_clock(ClockSample::Seconds(5));
        s.close(open, Some(TIMED_OUT));
        let miss = s.begin_lookup(K, ClockSample::Seconds(3));
        s.end_lookup(miss, MISSING, None);
    };
    let answered = around_the_capture(answered, OMITS, OMITS);
    judges("a miss behind its answer", &answered, Due::Passes);
}

/// An attempt at B at version nine whose own sample fits no clock of its
/// tenure landed nowhere, so it supersedes no A and explains no hit of B.
/// The tenure missed a lookup at second five ahead of it. The miss is of
/// either key, since one tenure's keys share its clock: the key search reads
/// a miss of K itself, and none of J. At second five
/// the attempt may have landed, and each history has its other verdict.
///
/// In T0 it stands behind the attempt at A that the cut captured. At second
/// one T1 owes A, also where a witnessed attempt at A stands ahead of that
/// one. A timed-out cover of A's version and of B's at version three, with a
/// hit of B behind it, changes nothing: B's attempt at version three
/// supplied the hit, so the cover took no hold.
///
/// In T1 the same cover and hit stand ahead of an end of the live-only A by
/// expiry. The cover took no hold there either, so the end reports nothing
/// and shows that T1 held A.
#[test]
fn an_attempt_at_another_label_that_fits_no_clock_removes_and_explains_nothing() {
    use super::tenure_golden::{CUT, T1};
    let open = |s: &mut Script, missed: KeyId, seconds: u64| {
        let miss = s.begin_lookup(missed, ClockSample::Seconds(5));
        s.end_lookup(miss, MISSING, None);
        let mut attempt = s.begin_publish(K, B, BODY, None);
        attempt.set_version(9);
        attempt.set_clock(ClockSample::Seconds(seconds));
        attempt.set_target(Place::AtLeast(Tenure::INITIAL));
        attempt
    };
    let covers_and_reads_b = |s: &mut Script| {
        let mut cover = s.begin_invalidate(K);
        cover.set_covers(Cover::Range { lo: 1, hi: 3 });
        s.close_custody(cover, TIMED_OUT);
        let read = s.begin_lookup(K, ClockSample::Seconds(5));
        s.end_lookup(read, HIT, Some(B));
    };
    let shown = Due::LiveOnly(ActionKind::VisibilityEnded);
    for (missed, seconds, omitted, ended) in [
        (K, 1, Due::Lost, shown),
        (J, 1, Due::Lost, shown),
        (K, 5, Due::Passes, Due::Passes),
        (J, 5, Due::Passes, Due::Passes),
    ] {
        let beside = format!("at {seconds}, a miss of {missed:?}");
        for covered in [false, true] {
            let mut s = Script::new();
            attempt_of_b(&mut s, 3, None);
            attempt(&mut s, 1, None);
            let ninth = open(&mut s, missed, seconds);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            if covered {
                covers_and_reads_b(&mut s);
            }
            s.activate(RECOVERED, Some(T1), Some(CUT));
            s.close_custody(ninth, TIMED_OUT);
            let case = format!("in T0 {beside}, covered {covered}");
            judges(&case, &s.finish(), omitted);
        }
        for witnessed in [false, true] {
            let mut s = Script::new();
            if witnessed {
                witnessed_attempt(&mut s, None);
            }
            attempt(&mut s, 2, None);
            let ninth = open(&mut s, missed, seconds);
            s.captured(RECOVERED, (K, A), CUT, (0, 1));
            s.activate(RECOVERED, Some(T1), Some(CUT));
            s.close_custody(ninth, TIMED_OUT);
            let case = format!("B's one attempt {beside}, witnessed {witnessed}");
            judges(&case, &s.finish(), omitted);
        }
        let in_t1 = live_only_beside_c(OMITS, |s| {
            restore_c(s);
            attempt_of_b(s, 3, None);
            let ninth = open(s, missed, seconds);
            s.close_custody(ninth, TIMED_OUT);
            covers_and_reads_b(s);
            s.ended(K, A, super::outcome::VisibilityCause::Expiry);
        });
        judges(&format!("in T1 {beside}"), &in_t1, ended);
    }
}

/// A cut that captured A from no publication the history names. An effect
/// excuses the omission only where some legal order lands it.
///
/// B's second attempt stands behind the capture. A hit of B ahead of it
/// shows that the first one landed, and a miss at second five ahead of it
/// shows that one sampled at second one fits no clock of T0: each was
/// refused and A is lost. Without the hit, and at second five, it may have
/// superseded A.
///
/// A hit of A in T1 reads T1's own retry where an acknowledged cover took the
/// captured A out. Without the cover nothing removed A.
///
/// Beside a retry of A behind the capture, which may be what the recovery
/// restored from the replayed suffix, an unversioned invalidation that T1
/// acknowledges across its restore of A can only follow the restore. So A
/// is a member of the account, and it was never served.
#[test]
fn an_effect_excuses_an_entry_of_no_publication_only_where_it_can_land() {
    use super::preservation::{NEVER_SERVED, preserved};
    use super::tenure_golden::{CUT, T1};
    for (read, due) in [(true, Due::Lost), (false, Due::Passes)] {
        let ahead = |s: &mut Script| {
            attempt_of_b(s, 8, None);
            if read {
                hit(s, K, B);
            }
        };
        let retried = around_the_capture(ahead, |s| attempt_of_b(s, 9, None), OMITS);
        judges(&format!("a retry of B, read {read}"), &retried, due);
    }
    for (seconds, due) in [(1, Due::Lost), (5, Due::Passes)] {
        let mut s = Script::new();
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        let miss = s.begin_lookup(K, ClockSample::Seconds(5));
        s.end_lookup(miss, MISSING, None);
        let mut attempt = s.begin_publish(K, B, BODY, None);
        attempt.set_version(9);
        attempt.set_clock(ClockSample::Seconds(seconds));
        attempt.set_target(Place::AtLeast(Tenure::INITIAL));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.close_custody(attempt, TIMED_OUT);
        judges(&format!("B sampled at {seconds}"), &s.finish(), due);
    }
    for (covered, due) in [(true, Due::Passes), (false, Due::Lost)] {
        let covers = |s: &mut Script| {
            if covered {
                s.invalidate(K, ACK);
            }
        };
        let read = around_the_capture(OMITS, covers, |s| {
            attempt(s, 2, None);
            hit(s, K, A);
        });
        let case = format!("covered {covered}, a retry and a hit in T1");
        judges(&case, &read, due);
    }
    let restored = around_the_capture(
        OMITS,
        |s| attempt(s, 2, None),
        |s| {
            let cover = s.begin_invalidate(K);
            RESTORES(s);
            s.close(cover, Some(ACK));
        },
    );
    judges("a cover across the restore", &restored, Due::Passes);
    let Err(Verdict::Violation(failed)) = preserved(&restored) else {
        panic!("a member that T1 never served passed");
    };
    assert_eq!(failed.rule.text(), NEVER_SERVED);
}

/// A timed-out retry of A filled in T1 with no recorded segment samples no
/// known clock, and the cut of T0 holds none of it. Its second nine says
/// nothing of B, which T1 may still publish by second five and a hit of B at
/// second four then read. So the timed-out cover of both, ended ahead of
/// that hit, removed nothing and T1 lost A.
#[test]
fn a_retry_the_cut_cannot_hold_dates_no_other_publication() {
    use super::tenure_golden::{CUT, T1};
    for retried in [false, true] {
        let mut s = Script::new();
        attempt(&mut s, 1, None);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if retried {
            let mut retry = s.begin_publish(K, A, BODY, None);
            retry.set_version(2);
            retry.set_clock(ClockSample::Seconds(9));
            retry.set_target(Place::AtLeast(Tenure::INITIAL));
            s.close_custody(retry, TIMED_OUT);
        }
        let mut other = s.begin_publish(K, B, BODY, Some(5));
        other.set_version(3);
        s.close_custody(other, TIMED_OUT);
        let mut cover = s.begin_invalidate(K);
        cover.set_covers(Cover::Range { lo: 1, hi: 3 });
        s.close_custody(cover, TIMED_OUT);
        let read = s.begin_lookup(K, ClockSample::Seconds(4));
        s.end_lookup(read, HIT, Some(B));
        judges(&format!("retried {retried}"), &s.finish(), Due::Lost);
    }
}

/// The reduced view of the preservation account takes out timed-out rows
/// that other rows rest on, and each history here is judged as the whole
/// history has it.
///
/// C's sample is all that rules out the plain publication of A, so A is
/// live-only for certain. The hit of B, and the eviction that waits for B's
/// fill to end, need B's timed-out publication, and a recorded effect
/// removes A. In the fourth history the same hit stands behind 13 misses that
/// overlap, and A is a member that T1 restores and serves.
///
/// In the last, an acknowledged unversioned cover opens ahead of B's
/// publication and closes behind the invocation of A's plain one. The hit of
/// B shows that it took hold ahead of B's publication, and so ahead of the
/// fill of that A, which it left alone. Without B's row it could be what
/// removed A. A cover of A's version behind the capture is then all that
/// excludes A: known where it was acknowledged, and unknown where it timed
/// out. A clock sample orders the two as the hit does: a timed-out
/// publication of another key reads second five behind the cover's
/// acknowledgement, and A's publication reads second seven, so the cover
/// took hold ahead of A's fill. Without that publication the cover may be
/// what removed A, and the exclusion is known.
#[test]
fn a_row_that_the_reduced_view_drops_still_explains_what_rests_on_it() {
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1};
    fn attempts(s: &mut Script) {
        witnessed_attempt(s, None);
        attempt(s, 2, None);
    }
    fn attempt_b(s: &mut Script) {
        let mut other = s.begin_publish(K, B, BODY, None);
        other.set_version(9);
        s.close_custody(other, TIMED_OUT);
    }
    let account = |ahead: Rows, behind: Rows, t1: Rows| {
        let mut s = Script::new();
        ahead(&mut s);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        behind(&mut s);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        t1(&mut s);
        preserved(&s.finish()).map(|accounts| (accounts[0].members, accounts[0].served))
    };
    let lapsed = account(
        |s| {
            let mut other = s.begin_publish(J, C, BODY, None);
            other.set_clock(ClockSample::Seconds(5));
            s.close_custody(other, TIMED_OUT);
            attempt(s, 2, Some(5));
            witnessed_attempt(s, None);
        },
        OMITS,
        OMITS,
    );
    assert_eq!(lapsed, Ok((0, 0)), "a plain publication past its deadline");
    let read = account(
        |s| {
            attempts(s);
            attempt_b(s);
            hit(s, K, B);
        },
        |s| invalidate_version(s, 2, ACK),
        OMITS,
    );
    assert_eq!(read, Ok((0, 0)), "a hit of B");
    let evicted = account(
        |s| {
            attempts(s);
            attempt_b(s);
        },
        |s| s.evict(K, A),
        OMITS,
    );
    assert_eq!(evicted, Ok((0, 0)), "an eviction behind B's fill");
    let served = account(
        |s| {
            let misses: Vec<_> = (0..13)
                .map(|_| s.begin_lookup(K, ClockSample::Seconds(1)))
                .collect();
            for miss in misses {
                s.end_lookup(miss, MISSING, None);
            }
            attempt_b(s);
            hit(s, K, B);
            attempts(s);
        },
        OMITS,
        |s| {
            RESTORES(s);
            hit(s, K, A);
        },
    );
    assert_eq!(served, Ok((1, 1)), "a member restored and served");

    const SWEPT: Rows = |s| {
        let sweep = s.begin_invalidate(K);
        attempt_b(s);
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(2);
        s.close(sweep, Some(ACK));
        hit(s, K, B);
        s.close_custody(publication, TIMED_OUT);
    };
    const WITNESSED_AND_SWEPT: Rows = |s| {
        witnessed_attempt(s, None);
        SWEPT(s);
    };
    for (case, ahead) in [("alone", SWEPT), ("witnessed", WITNESSED_AND_SWEPT)] {
        let covered = account(ahead, |s| invalidate_version(s, 2, ACK), OMITS);
        let unknown = account(ahead, |s| invalidate_version(s, 2, TIMED_OUT), OMITS);
        if case == "witnessed" {
            // A is attempted twice, with the sweep between: a point
            // gives a reading, and the account is
            // withheld.
            for account in [covered, unknown] {
                let Err(Verdict::Inconclusive(Inconclusive::Republished { .. })) = account else {
                    panic!("{case}: {account:?}");
                };
            }
            continue;
        }
        assert_eq!(covered, Ok((0, 0)), "{case}, covered");
        let Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { .. })) = unknown else {
            panic!("{case}, may be covered: {unknown:?}");
        };
    }
    // The cover open across the invocation of A's publication, which reads
    // second seven, with another key's timed-out publication that reads
    // second five behind the cover's acknowledgement where `sampled`.
    fn swept(s: &mut Script, sampled: bool) {
        let sweep = s.begin_invalidate(K);
        let mut publication = s.begin_publish(K, A, BODY, None);
        publication.set_version(2);
        publication.set_clock(ClockSample::Seconds(7));
        s.close(sweep, Some(ACK));
        if sampled {
            let mut other = s.begin_publish(J, C, BODY, None);
            other.set_clock(ClockSample::Seconds(5));
            s.close_custody(other, TIMED_OUT);
        }
        s.close_custody(publication, TIMED_OUT);
    }
    const SAMPLED: Rows = |s| swept(s, true);
    let covered = account(SAMPLED, |s| invalidate_version(s, 2, ACK), OMITS);
    assert_eq!(covered, Ok((0, 0)), "sampled, covered");
    let unknown = account(SAMPLED, |s| invalidate_version(s, 2, TIMED_OUT), OMITS);
    let Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { .. })) = unknown else {
        panic!("sampled, may be covered: {unknown:?}");
    };
    let unordered = account(
        |s| swept(s, false),
        |s| invalidate_version(s, 2, TIMED_OUT),
        OMITS,
    );
    assert_eq!(unordered, Ok((0, 0)), "no sample orders the cover");
}

/// The reduced view of the preservation account can ask a search that the
/// whole history does not, and a stop of that search is the judgment's. C's
/// sample keeps the witnessed attempt out of the whole history alone. There
/// a cover removes the first plain attempt and a timed-out one may have
/// removed the second. Without those two rows the second keeps A, and to
/// refuse it as the origin of the hit ahead of it the search walks every
/// order of 13 misses that overlap.
///
/// A recorded exclusion of A ahead of the activation settles the entry
/// under the timed-out invalidation. The account then asks no reduced view
/// of it, and is given with no member.
#[test]
fn a_search_that_stops_in_the_reduced_view_is_the_accounts_reason() {
    use super::bounds::SEARCH_BOUND;
    use super::preservation::preserved;
    use super::tenure_golden::{CUT, T1};
    let stopping = |excluded: bool| {
        let mut s = Script::new();
        let misses: Vec<_> = (0..13)
            .map(|_| s.begin_lookup(K, ClockSample::Seconds(1)))
            .collect();
        for miss in misses {
            s.end_lookup(miss, MISSING, None);
        }
        attempt(&mut s, 1, None);
        hit(&mut s, K, A);
        attempt(&mut s, 2, None);
        let mut other = s.begin_publish(J, C, BODY, None);
        other.set_clock(ClockSample::Seconds(8));
        s.close_custody(other, TIMED_OUT);
        s.untrusted_next(K);
        let mut witnessed = s.begin_publish(K, A, BODY, None);
        witnessed.set_version(3);
        witnessed.set_clock(ClockSample::Seconds(2));
        witnessed.set_target(Place::AtLeast(Tenure::INITIAL));
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        invalidate_version(&mut s, 1, ACK);
        invalidate_version(&mut s, 2, TIMED_OUT);
        if excluded {
            s.fact(RECOVERED, K, A, DurableFact::RecoveryExclusion);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.close_custody(witnessed, TIMED_OUT);
        s.finish()
    };
    let history = stopping(false);
    judges("the omission", &history, Due::Passes);
    let stopped = Inconclusive::SearchBound {
        limit: SEARCH_BOUND,
    };
    assert_eq!(preserved(&history), Err(Verdict::Inconclusive(stopped)));
    let settled = stopping(true);
    judges(
        "the omission behind a recorded exclusion",
        &settled,
        Due::Passes,
    );
    let members = preserved(&settled).map(|accounts| accounts[0].members);
    assert_eq!(members, Ok(0), "a recorded exclusion settles the entry");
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
    /// A timed-out publication of a label of the key.
    Published(Label),
    /// The same, with a deadline that had passed ahead of it.
    PublishedLapsed(Label),
    /// The same, behind a miss of the other key at second five, reading the
    /// clock at this second itself, with its custody open to the activation.
    PublishedAt(Label, u64),
    /// A timed-out publication of a label of the key, as recovery evidence
    /// and no live request.
    PublishedInEvidence(Label),
    Excluded(Label),
    ExcludedFrozen,
    Bound,
    Damaged,
    VolumeLost,
    /// The judged activation, one of a later tenure from the same cut, and
    /// one of the judged tenure from another cut, which captured no entry.
    Activated,
    ActivatedAbove,
    ActivatedElsewhere,
    Restored,
    Hit,
    Missed,
}

/// A fact row of a captured entry decides it under an unanswered invalidation
/// of its key, where the row and the invalidation's invocation stand ahead of
/// the activation. An exclusion on
/// either side of the invalidation takes the entry out of the members, and a
/// restore of it fails, as does a hit of it, unless a live publication or
/// replacement of its key and label may take hold in that very tenure and was
/// invoked ahead of the hit's answer. With no exclusion, a binding behind the
/// invalidation makes it a member where retention holds it once the
/// invalidations that the binding settles are left out. The judgment of an
/// entry that unknown outcomes alone remove stays inconclusive with the fact
/// behind the activation or on another label, with both facts and neither
/// that restore nor that hit, and with a binding beside another unanswered
/// effect that may have removed the entry or may still remove it. A further
/// invalidation that cannot cover the entry, a replacement whose deadline had
/// passed, one whose own clock sample fits no clock of its tenure and one
/// that stands as recovery evidence with no live request leave the binding
/// to decide. With no fact row, a restore and a hit of the entry beside the
/// publication that fits no clock show that the invalidation took no hold,
/// and the entry is a member that is served. Under an invalidation that
/// cannot cover the entry, both facts leave nothing unknown: the retained
/// set holds the entry, and the exclusion takes it out of the members.
///
/// Another entry is captured ahead in every case, under a cancelled
/// invalidation. An exclusion takes it out beside a timed-out publication of
/// another label, so a judgment of the first such entry alone fails the bound
/// case. In the revived case it is bound and unserved, so the restore fails
/// ahead of it. The bound case less its fact row and the rows of its other
/// entry is the timed-out arm of
/// [`an_exclusion_by_an_unknown_outcome_is_inconclusive`].
#[test]
fn an_unanswered_invalidation_is_decided_by_the_stores_record_of_its_page() {
    use super::preservation::preserved;
    use super::recovery_tests::Step::*;
    let revived = "a recovery-safe exclusion was revived after restart";
    let unserved = "a retained entry outside every damage set was never served after host loss";
    let (cut, t1, t2) = (CutId(1), Tenure { g: 1, a: 0 }, Tenure { g: 1, a: 1 });
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let cancelled = Outcome::NoInformation(NoInformation::Cancelled);
    let (excluded, bound) = (DurableFact::RecoveryExclusion, DurableFact::Binding);
    // The members, the served and the excused, or the violated rule, or `None` for an unknown exclusion.
    type Expected = Result<(u32, u32, usize), Option<&'static str>>;
    let cases: [(&[Step], Expected); 34] = [
        (
            &[Invalidated, Excluded(A), Activated, Missed],
            Ok((0, 0, 0)),
        ),
        (
            &[Invalidated, ExcludedFrozen, Activated, Missed],
            Ok((0, 0, 0)),
        ),
        (
            &[Excluded(A), Invalidated, Activated, Missed],
            Ok((0, 0, 0)),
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
            Ok((0, 0, 0)),
        ),
        (
            &[InvalidatedInEvidence, Excluded(A), Activated, Restored, Hit],
            Ok((1, 1, 0)),
        ),
        (
            &[Invalidated, Bound, Activated, Missed],
            Err(Some(unserved)),
        ),
        (
            &[Invalidated, Bound, Activated, Restored, Hit],
            Ok((1, 1, 0)),
        ),
        (
            &[Invalidated, Bound, Damaged, Activated, Missed],
            Ok((1, 0, 1)),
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
            Ok((0, 0, 0)),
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
            Ok((0, 0, 0)),
        ),
        (
            &[InvalidatedKnown, Invalidated, Bound, Activated, Missed],
            Ok((0, 0, 0)),
        ),
        (
            &[Invalidated, PublishedLapsed(B), Bound, Activated, Missed],
            Err(Some(unserved)),
        ),
        (
            &[Invalidated, PublishedAt(B, 1), Bound, Activated, Missed],
            Err(Some(unserved)),
        ),
        (
            &[Invalidated, PublishedAt(B, 5), Bound, Activated, Missed],
            Err(None),
        ),
        (
            &[Invalidated, PublishedAt(B, 1), Activated, Restored, Hit],
            Ok((1, 1, 0)),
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
        let mut sampled = None;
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
                PublishedInEvidence(label) => {
                    let open = s.begin_publish(K, label, BODY, None);
                    evidence = Some(s.close(open, Some(timed_out)));
                }
                PublishedAt(label, seconds) => {
                    let miss = s.begin_lookup(J, ClockSample::Seconds(5));
                    s.end_lookup(miss, MISSING, None);
                    let mut open = s.begin_publish(K, label, BODY, None);
                    open.set_clock(ClockSample::Seconds(seconds));
                    open.set_target(Place::AtLeast(Tenure::INITIAL));
                    sampled = Some(open);
                }
                Excluded(label) => s.fact(RECOVERED, K, label, excluded),
                ExcludedFrozen => s.exclusion(RECOVERED, K, A, 1),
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
                    if let Some(open) = sampled.take() {
                        s.close_custody(open, timed_out);
                    }
                    s.in_tenure(Some(tenure));
                }
                Restored => shown = Some(s.restore(K, A, cut)),
                Hit => {
                    s.in_tenure(Some(t1));
                    let op = hit(&mut s, K, A);
                    shown.get_or_insert(op);
                }
                Missed => {
                    s.lookup(K, MISSING, None);
                }
            }
        }
        // Every row of a publication in evidence, its fill among them, stands under the recovery hypothesis.
        let history = edited(&s.finish(), |rows| {
            for row in rows.iter_mut().filter(|row| Some(row.op) == evidence) {
                row.evidence = Evidence::Abstract(RECOVERED);
            }
        });
        let verdict = check(&history);
        assert!(
            matches!(verdict, Verdict::Pass(_)),
            "{steps:?}: {verdict:?}"
        );
        let judged = preserved(&history)
            .map(|accounts| {
                let account = &accounts[0];
                assert!(account.excused.iter().all(|of| *of == (K, A)), "{steps:?}");
                (account.members, account.served, account.excused.len())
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
        assert_eq!(
            judged,
            expected.map_err(|rule| (named(rule), rule)),
            "{steps:?}"
        );
    }
}

/// The activated tenure's effect on a member after the member's restore
/// removes nothing from the retained set. An acknowledged invalidation, a
/// recorded eviction or a publication of another label that ends the member
/// before a lookup of its key leaves it unserved, and the judgment fails it,
/// though `check` passes the miss and the hit of the new label. The same
/// invalidation after a hit of the member leaves it served. In a tenure that
/// never restores the entry, an acknowledged invalidation after a miss of
/// its key removes it, and the account holds no member.
#[test]
fn an_effect_after_the_restore_leaves_an_unserved_member_failing() {
    use super::preservation::preserved;
    let (cut, t1) = (CutId(1), Tenure { g: 1, a: 0 });
    let unserved = "a retained entry outside every damage set was never served after host loss";
    let judged = |restored: bool, after: fn(&mut Script)| {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), cut, (0, 1));
        s.activate(RECOVERED, Some(t1), Some(cut));
        s.in_tenure(Some(t1));
        if restored {
            s.restore(K, A, cut);
        }
        after(&mut s);
        let history = s.finish();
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

    let served = judged(true, |s| {
        hit(s, K, A);
        s.invalidate(K, ACK);
        s.lookup(K, MISSING, None);
    });
    let served = served.unwrap();
    assert_eq!((served[0].members, served[0].served), (1, 1));

    let unrestored = judged(false, |s| {
        s.lookup(K, MISSING, None);
        s.invalidate(K, ACK);
    });
    assert_eq!(unrestored.unwrap()[0].members, 0);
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
