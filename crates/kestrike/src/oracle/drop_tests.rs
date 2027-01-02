//! Retention and preservation read a `Dropped` row by its tenure tag and
//! its cut, and the ownership monitor reads a `Dropped` step by the same
//! pair.

use super::action::ActionKind;
use super::bounds::SearchBudget;
use super::checker::{check, check_within};
use super::content::Geometry;
use super::coverage::Cover;
use super::golden::*;
use super::history::History;
use super::ids::{ClockSample, CutId, OpId, Tenure};
use super::obligation::Obligation;
use super::outcome::{LoadCause, NoInformation, Outcome, VisibilityCause};
use super::ownership::{O3, Step, judge};
use super::preservation::preserved;
use super::script::{Open, Script};
use super::tenure::Place;
use super::tenure_golden::{CUT, Retained, T1, retained};
use super::verdict::{Activations, Inconclusive, Verdict};

const OTHER_CUT: CutId = CutId(2);
const T1_SECOND: Tenure = Tenure { g: 1, a: 2 };
const T1_THIRD: Tenure = Tenure { g: 1, a: 4 };
const T1_FOURTH: Tenure = Tenure { g: 1, a: 6 };
const THIRD_CUT: CutId = CutId(3);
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
    PublishedOne,
    FilledOne,
    PendingInvalidation,
    ExpiredOne,
    EvictedOne,
    ExpiryOfOne,
    EndedOne(VisibilityCause),
    UninformedRemoval(ActionKind),
    ReleasedSlot(VisibilityCause),
    RecoveredMiss,
    UninformedLookup,
    RecordedThenDropped,
    LateDrop,
    DroppedFor(LoadCause),
}

/// `After` selects what the history records once `T1_SECOND` has activated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    Served,
    ColdAgain,
    CapturedThenCold,
    RecordedThenCold,
    PublishedThenWarm,
    /// `PublishedThenWarm`, then a complete hit of `(J, C)`, which `CUT` captured.
    PublishedThenWarmServed,
    /// `PublishedThenWarm` with `T1_THIRD` dropping `OTHER_CUT` in place of its restore and hit; a cold start
    /// and a miss of each key follow.
    PublishedThenDropped,
    RestoredAndServed,
}

/// Separate keys let the history distinguish restoring one retained entry
/// from restoring both.
fn history(refused: Refused, second: Option<CutId>, after: After) -> History {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.publish(J, C, BODY);
    if let Refused::ReleasedSlot(_) = refused {
        s.hold_slot(3, (K, A));
    }
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (J, C), CUT, (0, 2));
    if refused == Refused::BeforeActivation {
        s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    }
    s.activate(RECOVERED, Some(T1), Some(CUT));
    match refused {
        Refused::Dropped => s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved),
        Refused::DroppedFor(cause) => s.dropped(RECOVERED, (T1, CUT), cause),
        Refused::NoDrop | Refused::BeforeActivation | Refused::LateDrop => {}
        Refused::MissedOne => {
            s.lookup(K, MISSING, None);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::InvalidatedOne => {
            s.invalidate(K, Outcome::Acknowledged);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::PublishedOne => {
            s.publish(J, B, BODY);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::FilledOne => {
            s.fill(J, B, BODY);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::PendingInvalidation => {
            let pending = s.begin_invalidate(K);
            s.close_custody(pending, Outcome::NoInformation(NoInformation::TimedOut));
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::ExpiredOne => {
            s.lookup(K, Outcome::Expired, Some(A));
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::EvictedOne => {
            s.evict(K, A);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::ExpiryOfOne => {
            s.expire(K, A, 1);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::EndedOne(cause) => {
            s.ended(K, A, cause);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::UninformedRemoval(kind) => {
            s.without_information_next();
            match kind {
                ActionKind::Evict => s.evict(K, A),
                ActionKind::Expire => s.expire(K, A, 1),
                _ => s.ended(K, A, VisibilityCause::Eviction),
            }
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::ReleasedSlot(cause) => {
            s.end_slot_visibility(3, (K, A), cause);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::RecoveredMiss => {
            s.recovered_lookup(RECOVERED, K, MISSING, None);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::UninformedLookup => {
            s.without_information_next();
            s.lookup(K, MISSING, None);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Refused::RecordedThenDropped => {
            s.cut_recorded(RECOVERED, OTHER_CUT);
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
        After::PublishedThenWarm | After::PublishedThenWarmServed | After::PublishedThenDropped => {
            s.publish(K, B, BODY);
            s.captured(RECOVERED, (K, B), OTHER_CUT, (0, 3));
            s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
            if after == After::PublishedThenDropped {
                s.dropped(RECOVERED, (T1_THIRD, OTHER_CUT), LoadCause::Saved);
                s.activate(RECOVERED, Some(T1_FOURTH), None);
            } else {
                s.restore(K, B, OTHER_CUT);
                let op = s.lookup(K, HIT, Some(B));
                let payload = bytes(K, B, BODY);
                s.deliver(op, K, B, BODY, Outcome::Complete, payload);
                if after == After::PublishedThenWarmServed {
                    let op = s.lookup(J, HIT, Some(C));
                    let payload = bytes(J, C, BODY);
                    s.deliver(op, J, C, BODY, Outcome::Complete, payload);
                }
                return s.finish();
            }
        }
    }
    s.lookup(K, MISSING, None);
    s.lookup(J, MISSING, None);
    s.finish()
}

fn violated(history: &History) -> &'static str {
    assert_violates(history, Obligation::Restart)
}

fn restart(history: &History, nth: usize) -> OpId {
    let mut restarts = (history.rows().iter()).filter(|row| row.kind == ActionKind::Restart);
    restarts.nth(nth).expect("a restart row").op
}

fn passes_with_no_member(history: &History) -> bool {
    let empty = |accounts: Vec<_>| {
        accounts
            .first()
            .is_some_and(|account: &super::preservation::Preserved| {
                (account.tenure, account.members, account.served) == (T1, 0, 0)
            })
    };
    matches!(check(history), Verdict::Pass(_)) && preserved(history).is_ok_and(empty)
}

#[test]
fn a_cold_start_behind_the_activating_tenures_drop_passes_with_an_empty_retained_set() {
    let dropped = history(Refused::Dropped, None, After::Served);
    let verdict = check(&dropped);
    assert!(matches!(verdict, Verdict::Pass(_)), "{verdict:?}");
    let account = the_account(&dropped);
    assert_eq!(
        (account.tenure, account.members, account.served),
        (T1, 0, 0)
    );
}

/// What stands around `T1`'s activation of `CUT` in [`captured_by_the_cut`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// `T1` drops the cut for the cause, which is one the rule counts a drop for; a cold start follows and every
    /// lookup misses.
    Dropped(LoadCause),
    /// [`Then::Dropped`] behind an eviction of `(K, A)` by the earlier tenure, which stands between the entry's
    /// capture and the activation.
    EvictedAheadThenDropped,
    /// [`Then::Dropped`] behind the cut's capture of `(J, C)`, which stands between the activation and the drop.
    CapturedBehindThenDropped,
    /// The eviction of [`Then::EvictedAheadThenDropped`] with no drop: `T1` keeps the cut, whose one captured
    /// entry it does not have to restore.
    EvictedAheadThenKept,
    /// [`Then::EvictedAheadThenKept`] with a miss of `K` by `T1` and, behind that use, a drop row of its cut: the
    /// retained set is empty and the drop does not count.
    EvictedAheadThenMissedThenDropped,
    /// `T1` restores and serves each captured entry.
    Served,
    /// `T1` restores and serves each captured entry, and a drop row of its cut follows those uses.
    ServedThenDropped,
}

/// A history in which `CUT` captures the first `captured` of the entries `(K, A)` and `(J, C)` behind its cut
/// record, and `T1` activates the cut, with what `then` says around the activation.
///
/// # Panics
///
/// When `captured` is more than 2, the number of entries the builder scripts. When `then` cannot script
/// `captured` entries: a history of an eviction ahead of the activation holds one captured entry, the history of
/// a capture behind the activation holds one entry captured ahead of the activation and a second captured
/// behind it, and a drop row behind the tenure's uses needs a use. When [`Then::Dropped`] names a cause the rule
/// counts no drop for (`LoadCause::counts`): the rule reads such a row as no drop, and with no captured entry
/// the account would read like that of a counted drop.
fn captured_by_the_cut(captured: usize, then: Then) -> History {
    match then {
        Then::Dropped(cause) => assert!(
            cause.counts(),
            "{then:?} names a cause the rule counts no drop for"
        ),
        Then::Served => {}
        Then::ServedThenDropped => {
            assert!(captured > 0, "{then:?} needs a use ahead of its drop row")
        }
        Then::EvictedAheadThenDropped
        | Then::CapturedBehindThenDropped
        | Then::EvictedAheadThenKept
        | Then::EvictedAheadThenMissedThenDropped => {
            assert_eq!(captured, 1, "{then:?} scripts one captured entry");
        }
    }
    let entries = &[(K, A), (J, C)][..captured];
    let mut s = Script::new();
    for &(key, label) in entries {
        s.publish(key, label, BODY);
    }
    if then == Then::CapturedBehindThenDropped {
        s.publish(J, C, BODY);
    }
    s.cut_recorded(RECOVERED, CUT);
    for (unit, &entry) in (1..).zip(entries) {
        s.captured(RECOVERED, entry, CUT, (0, unit));
    }
    if matches!(
        then,
        Then::EvictedAheadThenDropped
            | Then::EvictedAheadThenKept
            | Then::EvictedAheadThenMissedThenDropped
    ) {
        s.evict(K, A);
    }
    s.activate(RECOVERED, Some(T1), Some(CUT));
    match then {
        Then::EvictedAheadThenKept => {}
        Then::EvictedAheadThenMissedThenDropped => {
            s.lookup(K, MISSING, None);
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }
        Then::Served | Then::ServedThenDropped => {
            for &(key, label) in entries {
                s.restore(key, label, CUT);
                let op = s.lookup(key, HIT, Some(label));
                let payload = bytes(key, label, BODY);
                s.deliver(op, key, label, BODY, Outcome::Complete, payload);
            }
            if then == Then::ServedThenDropped {
                s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
            }
        }
        Then::Dropped(_) | Then::EvictedAheadThenDropped | Then::CapturedBehindThenDropped => {
            if then == Then::CapturedBehindThenDropped {
                s.captured(RECOVERED, (J, C), CUT, (0, 2));
            }
            let cause = match then {
                Then::Dropped(cause) => cause,
                _ => LoadCause::Saved,
            };
            s.dropped(RECOVERED, (T1, CUT), cause);
            s.activate(RECOVERED, Some(T1_SECOND), None);
            s.lookup(K, MISSING, None);
            s.lookup(J, MISSING, None);
        }
    }
    s.finish()
}

/// The one account the preservation judgment gives `history`.
///
/// # Panics
///
/// When the history fails the checker or the preservation judgment, when it holds another number of accounts
/// than one, or when the account excuses a member.
fn the_account(history: &History) -> super::preservation::Preserved {
    let accounts = preserved(history).unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let [account]: [_; 1] = accounts
        .try_into()
        .unwrap_or_else(|accounts: Vec<_>| panic!("{accounts:?}"));
    assert!(account.excused.is_empty(), "{account:?}");
    account
}

/// The account of an activation whose own tenure dropped its cut counts the entries the cut captured ahead of
/// the activation: a dropped cut of n captured entries reads 0 members and n dropped, for either cause the
/// oracle counts a drop for.
#[test]
fn a_dropped_cut_counts_the_entries_it_captured() {
    for cause in [LoadCause::Saved, LoadCause::Limit] {
        for captured in [1, 2] {
            let account = the_account(&captured_by_the_cut(captured, Then::Dropped(cause)));
            assert_eq!(
                (
                    account.tenure,
                    account.members,
                    account.served,
                    account.dropped
                ),
                (T1, 0, 0, captured as u32),
                "{cause:?}, {captured} captured"
            );
        }
    }
}

/// The count is of the entries the cut captured ahead of the activation and of no other. An entry that the
/// earlier tenure evicted behind its capture counts, though the tenure would not have had to restore it. An entry
/// that the cut captures behind the activation, ahead of the drop, does not count. Each history captures one
/// entry ahead of the activation and reads 1 dropped.
#[test]
fn a_dropped_cut_counts_each_entry_captured_ahead_of_the_activation_and_no_other() {
    for then in [
        Then::EvictedAheadThenDropped,
        Then::CapturedBehindThenDropped,
    ] {
        let account = the_account(&captured_by_the_cut(1, then));
        assert_eq!(
            (account.tenure, account.members, account.dropped),
            (T1, 0, 1),
            "{then:?}"
        );
    }
}

/// The count is of the cut's entries, each key and label once. A cut that captured `(K, A)` and, behind the
/// publication of `(K, B)`, that label too holds two entries of one key and reads 2 dropped: a count of the
/// cut's keys reads 1 there. A cut whose two capture rows both name `(K, A)` holds one entry and reads 1
/// dropped: a count of its capture rows reads 2 there. A cut that captured `(K, A)`, then `(J, C)`, then
/// `(K, A)` again on another row unit and another payload unit, three units apart where the first capture's
/// are one apart, holds two entries and reads 2: a count that drops only a repeat of the row before it, or that
/// tells entries apart by either unit or by the distance between the two, reads 3 there. A cut that captured
/// `(K, A)`, then `(K, B)`, then `(K, A)` again holds the two entries of the first history and reads 2: a
/// count that tells a repeat by the label its key was last captured under alone takes all three rows for new
/// entries, the first as the first row of `K` and each later one as a change of that label, and reads 3 there.
/// A cut that captured `(K, A)`, `(K, B)` and `(J, C)` holds three entries and reads 3: a count capped at two
/// entries, or one over the first two capture rows alone, reads 2 there. A cut that captured `(K, A)` twice and
/// then `(J, C)` holds two entries and reads 2: a count that ends at the first repeated entry reads 1 there. A
/// cut that captured `(K, A)` and then `(K, B)` twice holds two entries and reads 2: a count that tells a
/// repeat by the first label its key was captured under alone reads 3 there.
#[test]
fn a_dropped_cut_counts_each_label_of_a_key_and_a_twice_captured_entry_once() {
    // Each history captures `(K, A)` on row unit 0 and payload unit 1 behind the cut record, then the captures
    // listed here, each with its row unit and its payload unit.
    let cases = [
        ("two labels of one key", &[((K, B), (0, 2))][..], 2),
        ("one entry captured twice", &[((K, A), (0, 1))][..], 1),
        (
            "one entry captured twice around another",
            &[((J, C), (0, 2)), ((K, A), (3, 6))][..],
            2,
        ),
        (
            "one entry captured again behind another label of its key",
            &[((K, B), (0, 2)), ((K, A), (0, 1))][..],
            2,
        ),
        (
            "three entries",
            &[((K, B), (0, 2)), ((J, C), (0, 3))][..],
            3,
        ),
        (
            "a new entry behind a repeat",
            &[((K, A), (0, 1)), ((J, C), (0, 2))][..],
            2,
        ),
        (
            "a repeat of the second label of a key",
            &[((K, B), (0, 2)), ((K, B), (0, 2))][..],
            2,
        ),
    ];
    for (what, later, entries) in cases {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.cut_recorded(RECOVERED, CUT);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        // Each entry is published once, ahead of its first capture.
        let mut published = vec![(K, A)];
        for &(entry, units) in later {
            if !published.contains(&entry) {
                s.publish(entry.0, entry.1, BODY);
                published.push(entry);
            }
            s.captured(RECOVERED, entry, CUT, units);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        s.activate(RECOVERED, Some(T1_SECOND), None);
        s.lookup(K, MISSING, None);
        let account = the_account(&s.finish());
        assert_eq!(
            (account.tenure, account.members, account.dropped),
            (T1, 0, entries),
            "{what}"
        );
    }
}

/// The account of a kept cut counts each entry once, however many capture rows of the cut name it. `CUT` captures
/// `(K, A)` on row unit 0 and payload unit 1, then what the history lists, and `T1` restores and serves each entry.
/// Two capture rows of the one entry on the same units read 1 member, 1 served and the entry's 48 bytes, 8 of
/// metadata and 40 of body; a count of the capture rows reads 2 members and 96 bytes there. The entry again on
/// another row unit and another payload unit, behind the capture of `(J, C)`, reads 2 members and 96 bytes: a count
/// that drops only a repeat of the row before it, or that tells entries apart by their units, reads 3 members there.
#[test]
fn a_kept_cut_counts_a_twice_captured_entry_once() {
    let cases = [
        ("one entry captured twice", &[((K, A), (0, 1))][..], 1),
        (
            "one entry captured twice around another",
            &[((J, C), (0, 2)), ((K, A), (3, 6))][..],
            2,
        ),
    ];
    for (what, later, entries) in cases {
        let mut s = Script::new();
        let published = [(K, A), (J, C)];
        let published = &published[..entries as usize];
        for &(key, label) in published {
            s.publish(key, label, BODY);
        }
        s.cut_recorded(RECOVERED, CUT);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        for &(entry, units) in later {
            s.captured(RECOVERED, entry, CUT, units);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        for &(key, label) in published {
            s.restore(key, label, CUT);
            let op = s.lookup(key, HIT, Some(label));
            let payload = bytes(key, label, BODY);
            s.deliver(op, key, label, BODY, Outcome::Complete, payload);
        }
        let account = the_account(&s.finish());
        assert_eq!(
            (
                account.tenure,
                account.members,
                account.served,
                account.served_bytes,
                account.dropped
            ),
            (T1, entries, entries, u64::from(entries) * 48, 0),
            "{what}"
        );
    }
}

/// An unserved entry that a kept cut captured in two rows is excused only where damage excuses each of its rows.
/// `CUT` captures `(K, A)` on row units 0 and 2, `T1` restores the entry, damage lands on one of the two units behind
/// the restore, which so retires nothing, and `T1` misses the key. No damage row names the other row's units, so the
/// entry reads as never served, whichever row is the whole one. A judgment that excuses an entry by any one of its
/// rows excuses it in both histories, one that asks its first row alone excuses it with damage on unit 0, and one that
/// asks its last row alone with damage on unit 2.
#[test]
fn an_unserved_entry_with_one_capture_row_on_whole_units_is_not_excused() {
    for damaged in [0, 2] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.captured(RECOVERED, (K, A), CUT, (2, 1));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.restore(K, A, CUT);
        s.damaged(RECOVERED, Some(damaged));
        s.lookup(K, MISSING, None);
        let verdict = preserved(&s.finish()).expect_err("an unserved entry on a whole unit");
        assert_eq!(
            verdict.violated(),
            Some((
                Obligation::Restart,
                "a retained entry outside every damage set was never served after host loss"
            )),
            "damage on unit {damaged}"
        );
    }
}

/// The count stands on the account of the activation whose own tenure dropped its cut, and is of that cut's
/// entries alone. Where `T1` drops `CUT` with both entries and `T1_THIRD` restores and serves the one entry of
/// `OTHER_CUT`, the first account reads 2 dropped and the second 0 beside its member. Where `T1_THIRD` drops
/// `OTHER_CUT` in place of that, its account reads 1, its own cut's one entry, though `CUT`'s two captures also
/// stand ahead of its activation. Where `OTHER_CUT` captured `(K, A)`, which `CUT` holds too, ahead of both
/// activations and `T1_SECOND` drops it behind `T1`'s drop of `CUT`, the accounts read 2 and 1: an entry that an
/// earlier dropped cut also held counts for the later cut. Where `T1` keeps `CUT`, serving both its entries, and
/// `T1_SECOND` drops `OTHER_CUT`, the first account reads 0 dropped beside its 2 members: a count that takes any
/// later drop for the first activation's own reads 1 or 2 there. Where `CUT` holds one entry that the earlier
/// tenure evicted, `T1` activates the cut and uses nothing, and `T1_SECOND` activates the same cut and drops it,
/// the accounts read 0 and 1 dropped: a count that takes any activation's drop of the cut, or a later drop behind
/// an activation that used nothing, reads 1 on the first.
#[test]
fn a_dropped_count_stands_on_the_dropping_activations_account_and_is_of_its_own_cut() {
    let counts = |history: &History| -> Vec<(Tenure, u32, u32)> {
        let accounts = preserved(history).unwrap_or_else(|verdict| panic!("{verdict:?}"));
        (accounts.iter())
            .map(|account| (account.tenure, account.members, account.dropped))
            .collect()
    };
    let renewed = history(Refused::Dropped, None, After::PublishedThenWarm);
    assert_eq!(counts(&renewed), [(T1, 0, 2), (T1_THIRD, 1, 0)]);
    let twice = history(Refused::Dropped, None, After::PublishedThenDropped);
    assert_eq!(counts(&twice), [(T1, 0, 2), (T1_THIRD, 0, 1)]);
    let mut shared = Script::new();
    shared.publish(K, A, BODY);
    shared.publish(J, C, BODY);
    shared.captured(RECOVERED, (K, A), CUT, (0, 1));
    shared.captured(RECOVERED, (J, C), CUT, (0, 2));
    shared.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    shared.activate(RECOVERED, Some(T1), Some(CUT));
    shared.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    shared.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    shared.dropped(RECOVERED, (T1_SECOND, OTHER_CUT), LoadCause::Saved);
    shared.activate(RECOVERED, Some(T1_THIRD), None);
    shared.lookup(K, MISSING, None);
    shared.lookup(J, MISSING, None);
    assert_eq!(counts(&shared.finish()), [(T1, 0, 2), (T1_SECOND, 0, 1)]);
    let mut kept = Script::new();
    kept.publish(K, A, BODY);
    kept.publish(J, C, BODY);
    kept.captured(RECOVERED, (K, A), CUT, (0, 1));
    kept.captured(RECOVERED, (J, C), CUT, (0, 2));
    kept.activate(RECOVERED, Some(T1), Some(CUT));
    for (key, label) in [(K, A), (J, C)] {
        kept.restore(key, label, CUT);
        let op = kept.lookup(key, HIT, Some(label));
        let payload = bytes(key, label, BODY);
        kept.deliver(op, key, label, BODY, Outcome::Complete, payload);
    }
    kept.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    kept.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    kept.dropped(RECOVERED, (T1_SECOND, OTHER_CUT), LoadCause::Saved);
    kept.activate(RECOVERED, Some(T1_THIRD), None);
    kept.lookup(K, MISSING, None);
    kept.lookup(J, MISSING, None);
    assert_eq!(counts(&kept.finish()), [(T1, 2, 0), (T1_SECOND, 0, 1)]);
    let mut unused = Script::new();
    unused.publish(K, A, BODY);
    unused.captured(RECOVERED, (K, A), CUT, (0, 1));
    unused.evict(K, A);
    unused.activate(RECOVERED, Some(T1), Some(CUT));
    unused.activate(RECOVERED, Some(T1_SECOND), Some(CUT));
    unused.dropped(RECOVERED, (T1_SECOND, CUT), LoadCause::Saved);
    unused.activate(RECOVERED, Some(T1_THIRD), None);
    unused.lookup(K, MISSING, None);
    assert_eq!(counts(&unused.finish()), [(T1, 0, 0), (T1_SECOND, 0, 1)]);
}

/// A cut that captured no entry reads 0 members and 0 dropped, dropped or not: the dropped count tells the
/// dropped cut of the cases above from an empty one.
#[test]
fn an_empty_cut_counts_no_dropped_entry() {
    for then in [Then::Dropped(LoadCause::Saved), Then::Served] {
        let account = the_account(&captured_by_the_cut(0, then));
        assert_eq!(
            (account.tenure, account.members, account.dropped),
            (T1, 0, 0),
            "{then:?}"
        );
    }
}

/// The builder of the count's histories scripts [`Then::Dropped`] for a cause the rule counts alone. The rule
/// reads a drop row for `LoadCause::Clock` as no drop, and with no captured entry such a history would read 0
/// members and 0 dropped like the counted drop of an empty cut.
#[test]
#[should_panic(expected = "names a cause the rule counts no drop for")]
fn captured_by_the_cut_refuses_a_drop_for_a_cause_the_rule_does_not_count() {
    captured_by_the_cut(0, Then::Dropped(LoadCause::Clock));
}

/// A drop row for a cause the rule does not count is no drop to the count. `CUT` captures `(K, A)`, the earlier
/// tenure evicts the entry ahead of the activation, and `T1` activates the cut and uses nothing; `T1`'s drop row
/// of the cut is the history's last row. The retained set is empty with a counted drop and without one, so the
/// account reads 0 members under either cause and the dropped count alone tells the two apart: 0 for
/// `LoadCause::Clock`, a cut the tenure keeps, and 1 for `LoadCause::Saved`. A count taken wherever a drop row
/// of the tenure names the cut, whatever its cause, reads 1 under both.
#[test]
fn a_drop_row_for_a_cause_the_rule_does_not_count_counts_no_dropped_entry() {
    for (cause, dropped) in [(LoadCause::Clock, 0), (LoadCause::Saved, 1)] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.cut_recorded(RECOVERED, CUT);
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        s.evict(K, A);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.dropped(RECOVERED, (T1, CUT), cause);
        let account = the_account(&s.finish());
        assert_eq!(
            (account.tenure, account.members, account.dropped),
            (T1, 0, dropped),
            "{cause:?}"
        );
    }
}

/// The control of the dropped count: a cut without a counted drop reads 0 dropped. In the histories that restore
/// and serve each of the n captured entries, with or without a drop row behind those uses, which the oracle does
/// not count as a drop, the account also reads n members, each served. A count taken for every activation reads
/// n there and fails the case's assertion on the count. A kept cut whose one entry the earlier tenure evicted
/// ahead of the activation reads 0 members and 0 dropped, with no drop row and with a drop row behind the
/// tenure's miss: a count taken wherever the retained set is empty, or as the captures less the members, reads 1
/// in both, and one taken where the set is empty and a drop row of the tenure names the cut reads 1 in the
/// second.
#[test]
fn control_a_cut_that_was_not_dropped_counts_no_dropped_entry() {
    for (then, captured, members) in [
        (Then::Served, 1, 1),
        (Then::Served, 2, 2),
        (Then::ServedThenDropped, 1, 1),
        (Then::ServedThenDropped, 2, 2),
        (Then::EvictedAheadThenKept, 1, 0),
        (Then::EvictedAheadThenMissedThenDropped, 1, 0),
    ] {
        let account = the_account(&captured_by_the_cut(captured, then));
        assert_eq!(
            (account.tenure, account.members, account.served),
            (T1, members, members),
            "{then:?}, {captured} captured"
        );
        assert_eq!(
            account.dropped, 0,
            "a cut that was not dropped counts a dropped entry: {then:?}, {captured} captured"
        );
    }
}

#[test]
fn a_drop_row_of_another_tenure_cut_or_span_keeps_the_retained_set() {
    for refused in [
        Refused::OtherTenure,
        Refused::OtherCut,
        Refused::Uninformed,
        Refused::LateDrop,
    ] {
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

/// A `Dropped` row counts when `load_cause` is `Saved` or `Limit`. Under `Clock`, `T1` keeps its retained set and the
/// history fails at the first captured entry `T1` never restored.
#[test]
fn control_a_drop_behind_a_load_refused_for_the_clock_keeps_the_retained_set() {
    let counted = history(Refused::Dropped, None, After::Served);
    for cause in [LoadCause::Saved, LoadCause::Limit] {
        let dropped = history(Refused::DroppedFor(cause), None, After::Served);
        assert!(
            passes_with_no_member(&dropped),
            "{cause:?}: {:?}",
            check(&dropped)
        );
    }
    let planted = history(Refused::DroppedFor(LoadCause::Clock), None, After::Served);
    assert_eq!(planted.rows().len(), counted.rows().len());
    let differing: Vec<_> = (planted.rows().iter().zip(counted.rows()))
        .filter(|(planted, counted)| planted != counted)
        .collect();
    let [(clock, saved)] = differing.as_slice() else {
        panic!("{differing:?}");
    };
    assert_eq!(clock.kind, ActionKind::Dropped);
    assert_eq!((clock.tenure, clock.cut), (Some(T1), Some(CUT)));
    assert_eq!(
        (clock.load_cause, saved.load_cause),
        (Some(LoadCause::Clock), Some(LoadCause::Saved))
    );
    let mut unchanged = (*clock).clone();
    unchanged.load_cause = saved.load_cause;
    assert_eq!(&unchanged, *saved, "the rows differ in the cause alone");
    let captured = (planted.rows().iter()).find(|row| row.kind == ActionKind::Captured);
    let entry = captured.expect("a captured entry").op;
    let Verdict::Violation(failed) = check(&planted) else {
        panic!("{:?}", check(&planted));
    };
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(
        (failed.obligation, failed.rule.text(), failed.op),
        (Obligation::Restart, lost, entry)
    );
    assert!(matches!(preserved(&planted), Err(Verdict::Violation(failed)) if failed.rule == lost));
    let again = history(
        Refused::DroppedFor(LoadCause::Clock),
        None,
        After::ColdAgain,
    );
    assert_eq!(violated(&again), lost);
    let restored = history(
        Refused::DroppedFor(LoadCause::Clock),
        Some(CUT),
        After::RestoredAndServed,
    );
    let verdict = check(&restored);
    assert!(
        matches!(verdict, Verdict::Violation(failed) if failed.rule == lost),
        "{verdict:?}"
    );
    for cause in [LoadCause::Saved, LoadCause::Limit] {
        let admitted = check(&cold_behind_an_empty_cut(cause));
        assert!(
            matches!(admitted, Verdict::Pass(_)),
            "{cause:?}: {admitted:?}"
        );
    }
    let unadmitted = cold_behind_an_empty_cut(LoadCause::Clock);
    assert!(cold_at(&unadmitted, 1), "{:?}", check(&unadmitted));
}

/// `CUT` is recorded and captures nothing, so `T1` owes no restore and drops `CUT` for `cause`. `OTHER_CUT`'s earlier
/// capture of `(K, A)` is the capture behind which the cold start of `T1_SECOND` is judged.
fn cold_behind_an_empty_cut(cause: LoadCause) -> History {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.cut_recorded(RECOVERED, CUT);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), cause);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    s.lookup(K, MISSING, None);
    s.finish()
}

#[test]
fn a_tenure_that_restored_answered_a_lookup_or_wrote_keeps_its_retained_set() {
    for refused in [
        Refused::RestoredOne,
        Refused::ServedOne,
        Refused::MissedOne,
        Refused::ExpiredOne,
        Refused::InvalidatedOne,
        Refused::PublishedOne,
        Refused::FilledOne,
    ] {
        let used = history(refused, None, After::Served);
        assert_eq!(violated(&used), LOST, "{refused:?}");
    }
    // With both entries restored `T1`'s own activation passes, so the verdict is the cold start's.
    let restored = history(Refused::RestoredBoth, None, After::Served);
    assert_eq!(violated(&restored), COLD);
}

/// A live eviction, expiry or visibility end of `(K, A)` counts as a use of `T1`, so `T1`'s subsequent drop leaves
/// the retained set whole. The outstanding restore of `(K, A)` fails `Obligation::Restart` at the pair's capture.
#[test]
fn a_tenure_that_removed_an_entry_keeps_its_retained_set() {
    let stale = "a recovery-time stale refusal stood in for a recorded eviction";
    for (refused, rule) in [
        (Refused::EvictedOne, stale),
        (Refused::ExpiryOfOne, LOST),
        (Refused::EndedOne(VisibilityCause::Eviction), stale),
        (Refused::EndedOne(VisibilityCause::Expiry), LOST),
        (
            Refused::EndedOne(VisibilityCause::CollisionCollateral),
            LOST,
        ),
        (Refused::EndedOne(VisibilityCause::GraceEnd), LOST),
    ] {
        let used = history(refused, None, After::Served);
        let removal = (used.rows().iter())
            .find(|row| {
                matches!(
                    row.kind,
                    ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded
                )
            })
            .expect("the removal row");
        assert!(!removal.evidence.is_recovery(), "{refused:?}");
        let captured = (used.rows().iter()).find(|row| row.kind == ActionKind::Captured);
        let entry = captured.expect("the capture of (K, A)").op;
        let Verdict::Violation(failed) = check(&used) else {
            panic!("{refused:?}: {:?}", check(&used));
        };
        assert_eq!(
            (failed.obligation, failed.rule.text(), failed.op),
            (Obligation::Restart, rule, entry),
            "{refused:?}"
        );
    }
}

/// A slot release in `T1` that ends visibility of `(K, A)` counts as a use of `T1`.
#[test]
fn a_slot_release_that_ends_visibility_in_the_dropping_tenure_keeps_its_retained_set() {
    let stale = "a recovery-time stale refusal stood in for a recorded eviction";
    for (cause, rule) in [
        (VisibilityCause::Eviction, stale),
        (VisibilityCause::Expiry, LOST),
    ] {
        let released = history(Refused::ReleasedSlot(cause), None, After::Served);
        let removals = (released.rows().iter()).filter(|row| {
            matches!(
                row.kind,
                ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded
            )
        });
        assert_eq!(removals.count(), 0, "the history records the release alone");
        let release = (released.rows().iter()).find(|row| row.kind == ActionKind::Release);
        let release = release.expect("the slot release");
        assert_eq!(release.cause, Some(cause));
        let captured = (released.rows().iter()).find(|row| row.kind == ActionKind::Captured);
        let entry = captured.expect("the capture of (K, A)").op;
        let Verdict::Violation(failed) = check(&released) else {
            panic!("{cause:?}: {:?}", check(&released));
        };
        assert_eq!(
            (failed.obligation, failed.rule.text(), failed.op),
            (Obligation::Restart, rule, entry),
            "{cause:?}"
        );
    }
}

#[test]
fn a_row_that_records_no_use_of_the_tenure_leaves_its_drop_counted() {
    for refused in [
        Refused::PendingInvalidation,
        Refused::RecoveredMiss,
        Refused::UninformedLookup,
        Refused::RecordedThenDropped,
        Refused::UninformedRemoval(ActionKind::Evict),
        Refused::UninformedRemoval(ActionKind::Expire),
        Refused::UninformedRemoval(ActionKind::VisibilityEnded),
    ] {
        let dropped = history(refused, None, After::Served);
        if let Refused::UninformedRemoval(kind) = refused {
            let removal = (dropped.rows().iter()).find(|row| row.kind == kind);
            let removal = removal.expect("the removal row");
            assert!(!removal.evidence.is_recovery() && !removal.records_event());
        }
        assert!(
            passes_with_no_member(&dropped),
            "{refused:?}: {:?}",
            check(&dropped)
        );
    }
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
    let renewed = check(&history(Refused::Dropped, None, After::PublishedThenWarm));
    assert!(matches!(renewed, Verdict::Pass(_)), "{renewed:?}");
}

fn cold_at(history: &History, nth: usize) -> bool {
    let Verdict::Violation(failed) = check(history) else {
        return false;
    };
    (failed.obligation, failed.rule.text(), failed.op)
        == (Obligation::Restart, COLD, restart(history, nth))
}

#[test]
fn the_admission_ends_at_the_first_capture_or_cut_record_behind_the_drop() {
    let again = check(&history(Refused::Dropped, None, After::ColdAgain));
    assert!(matches!(again, Verdict::Pass(_)), "{again:?}");
    for after in [After::CapturedThenCold, After::RecordedThenCold] {
        let ended = history(Refused::Dropped, None, after);
        assert!(cold_at(&ended, 2), "{after:?}: {:?}", check(&ended));
    }
}

#[test]
fn a_cold_start_is_judged_against_the_latest_activation_that_names_a_cut() {
    let undropped = history(
        Refused::RecordedThenDropped,
        Some(OTHER_CUT),
        After::ColdAgain,
    );
    assert!(cold_at(&undropped, 2), "{:?}", check(&undropped));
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
    OtherLabel,
    OtherKey,
}

/// `DamageThenDrop` records whole-volume damage before `T1` activates `CUT`; `DropThenDamage` records it after
/// `T1_SECOND` activates and before its first lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    NoDrop,
    Drop,
    DamageThenDrop,
    DropThenDamage,
}

/// Dropping `CUT` makes a cold hit on `(K, A)` a restart violation unless `A` is published again.
fn cold_tenure(behind: Behind, cold: Cold) -> (History, OpId) {
    let mut s = Script::new();
    if cold == Cold::Refilled {
        let pending = s.begin_publish(K, A, BODY, None);
        s.close_custody(pending, Outcome::NoInformation(NoInformation::TimedOut));
    } else {
        s.publish(K, A, BODY);
    }
    if behind != Behind::NoDrop {
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
        if behind == Behind::DamageThenDrop {
            s.damaged(RECOVERED, None);
        }
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    }
    s.activate(RECOVERED, Some(T1_SECOND), None);
    if behind == Behind::DropThenDamage {
        s.damaged(RECOVERED, None);
    }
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
        Cold::OtherLabel => {
            s.publish_replacing(K, B, BODY);
            Some(A)
        }
        Cold::OtherKey => {
            s.publish(J, C, BODY);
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
    // Whole-volume damage permits a cold start. A hit on a member captured by the dropped cut violates the restart
    // obligation.
    for behind in [Behind::Drop, Behind::DamageThenDrop, Behind::DropThenDamage] {
        let (served, hit) = cold_tenure(behind, Cold::Old);
        let Verdict::Violation(failed) = check(&served) else {
            panic!("{behind:?}: {:?}", check(&served));
        };
        assert_eq!(
            (failed.obligation, failed.rule.text(), failed.op),
            (
                Obligation::Restart,
                "a recovery-safe exclusion was revived after restart",
                hit
            ),
            "{behind:?}"
        );
        for cold in [Cold::Missed, Cold::Fresh, Cold::Refilled] {
            let legal = check(&cold_tenure(behind, cold).0);
            assert!(
                matches!(legal, Verdict::Pass(_)),
                "{behind:?} {cold:?}: {legal:?}"
            );
        }
    }
}

#[test]
fn a_publication_of_another_label_or_another_key_in_the_cold_tenure_explains_no_hit() {
    for cold in [Cold::OtherLabel, Cold::OtherKey] {
        let (served, hit) = cold_tenure(Behind::Drop, cold);
        let publication = (served.rows().iter())
            .rfind(|row| matches!(row.kind, ActionKind::Publish | ActionKind::Replace))
            .expect("the cold tenure's publication");
        let lookup = (served.rows().iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the cold hit");
        assert_eq!(publication.outcome, Some(Outcome::Acknowledged));
        assert!(publication.responded < lookup.invoked, "{cold:?}");
        assert_eq!((lookup.key(), lookup.label), (Some(K), Some(A)), "{cold:?}");
        let other = match cold {
            Cold::OtherLabel => (Some(K), Some(B)),
            _ => (Some(J), Some(C)),
        };
        assert_eq!((publication.key(), publication.label), other, "{cold:?}");
        assert!(revived_at(&served, hit), "{cold:?}: {:?}", check(&served));
        let undropped = check(&cold_tenure(Behind::NoDrop, cold).0);
        assert!(
            matches!(undropped, Verdict::Pass(_)),
            "{cold:?}: {undropped:?}"
        );
    }
}

#[test]
fn a_cold_tenure_with_no_drop_that_reads_an_older_uncovered_label_passes() {
    let undropped = check(&cold_tenure(Behind::NoDrop, Cold::Old).0);
    assert!(matches!(undropped, Verdict::Pass(_)), "{undropped:?}");
}

/// `Retry` places the cold tenure's timed-out publication of `A` against that tenure's hit on `(K, A)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Retry {
    /// The publication's custody ends before the lookup begins.
    Before,
    /// The publication begins after the hit responds.
    After,
    /// The publication overlaps the hit and samples second 5, later than the hit's clock sample.
    SampledLater,
    /// `Before`, in a history whose first tenure served `(K, A)` before the capture.
    BehindAnEarlierHit,
    Dated(u64, u64),
    SampledEarlier,
    BehindAnAbstractInvalidation,
    BehindALiveInvalidation,
    BehindAnInvalidationOfTheFirstTenure,
}

fn retried(retry: Retry) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, None);
    s.close_custody(first, timed_out);
    if retry == Retry::BehindAnEarlierHit {
        let early = s.lookup(K, HIT, Some(A));
        let payload = bytes(K, A, BODY);
        s.deliver(early, K, A, BODY, Outcome::Complete, payload);
    }
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    if retry == Retry::BehindAnInvalidationOfTheFirstTenure {
        s.invalidate(K, Outcome::Acknowledged);
    }
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let payload = bytes(K, A, BODY);
    let hit = match retry {
        Retry::Before | Retry::BehindAnEarlierHit | Retry::BehindAnInvalidationOfTheFirstTenure => {
            let second = s.begin_publish(K, A, BODY, None);
            s.close_custody(second, timed_out);
            let hit = s.lookup(K, HIT, Some(A));
            s.deliver(hit, K, A, BODY, Outcome::Complete, payload);
            hit
        }
        Retry::SampledEarlier => {
            let mut second = s.begin_publish(K, A, BODY, None);
            second.set_clock(ClockSample::Seconds(0));
            let hit = s.lookup(K, HIT, Some(A));
            s.deliver(hit, K, A, BODY, Outcome::Complete, payload);
            s.close_custody(second, timed_out);
            hit
        }
        Retry::BehindAnAbstractInvalidation | Retry::BehindALiveInvalidation => {
            let filled = s.fill(K, A, BODY);
            let mut covering = s.begin_invalidate(K);
            if retry == Retry::BehindAnAbstractInvalidation {
                covering.set_evidence(RECOVERED);
            }
            s.close(covering, Some(Outcome::Acknowledged));
            let second = s.open(filled, ActionKind::Publish, K, Some(A));
            s.close_custody(second, timed_out);
            let hit = s.lookup(K, HIT, Some(A));
            s.deliver(hit, K, A, BODY, Outcome::Complete, payload);
            hit
        }
        Retry::Dated(deadline, sample) => {
            let second = s.begin_publish(K, A, BODY, Some(deadline));
            s.close_custody(second, timed_out);
            let open = s.begin_lookup(K, ClockSample::Seconds(sample));
            let hit = s.end_lookup(open, HIT, Some(A));
            s.deliver(hit, K, A, BODY, Outcome::Complete, payload);
            hit
        }
        Retry::After => {
            let hit = s.lookup(K, HIT, Some(A));
            s.deliver(hit, K, A, BODY, Outcome::Complete, payload);
            let second = s.begin_publish(K, A, BODY, None);
            s.close_custody(second, timed_out);
            hit
        }
        Retry::SampledLater => {
            let mut second = s.begin_publish(K, A, BODY, None);
            second.set_clock(ClockSample::Seconds(5));
            let hit = s.lookup(K, HIT, Some(A));
            s.deliver(hit, K, A, BODY, Outcome::Complete, payload);
            s.close_custody(second, timed_out);
            hit
        }
    };
    (s.finish(), hit)
}

#[test]
fn a_publication_of_the_hits_tenure_explains_the_hit_only_in_a_legal_order_before_it() {
    let explained = check(&retried(Retry::Before).0);
    assert!(matches!(explained, Verdict::Pass(_)), "{explained:?}");
    for retry in [Retry::After, Retry::SampledLater, Retry::BehindAnEarlierHit] {
        let (served, hit) = retried(retry);
        let second = (served.rows().iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's publication");
        let lookup = (served.rows().iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the cold hit");
        match retry {
            Retry::After => assert!(second.invoked > lookup.responded),
            Retry::SampledLater => {
                assert!(second.invoked < lookup.invoked);
                assert!(second.sample() > lookup.sample() && lookup.sample().is_some());
            }
            _ => assert!(second.custody_end < lookup.invoked),
        }
        let Verdict::Violation(failed) = check(&served) else {
            panic!("{retry:?}: {:?}", check(&served));
        };
        assert_eq!(
            (failed.obligation, failed.rule.text(), failed.op),
            (
                Obligation::Restart,
                "a recovery-safe exclusion was revived after restart",
                hit
            ),
            "{retry:?}"
        );
    }
}

#[test]
fn a_retry_that_overlaps_the_hit_and_samples_an_earlier_second_explains_it() {
    let (served, hit) = retried(Retry::SampledEarlier);
    let second = (served.rows().iter())
        .rfind(|row| row.kind == ActionKind::Publish)
        .expect("the cold tenure's publication");
    let lookup = (served.rows().iter())
        .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
        .expect("the cold hit");
    assert!(second.invoked < lookup.invoked && lookup.responded < second.responded);
    assert!(second.sample() < lookup.sample() && second.sample().is_some());
    let explained = check(&served);
    assert!(matches!(explained, Verdict::Pass(_)), "{explained:?}");
}

#[test]
fn an_abstract_invalidation_between_the_retrys_fill_and_its_publication_leaves_the_hit_explained() {
    let (served, _) = retried(Retry::BehindAnAbstractInvalidation);
    let fill = (served.rows().iter())
        .rfind(|row| row.kind == ActionKind::Fill)
        .expect("the cold tenure's fill");
    let second = (served.rows().iter())
        .rfind(|row| row.kind == ActionKind::Publish)
        .expect("the cold tenure's publication");
    let covering = (served.rows().iter())
        .find(|row| row.kind == ActionKind::Invalidate)
        .expect("the invalidation");
    assert!(covering.evidence.is_recovery());
    assert_eq!(covering.outcome, Some(Outcome::Acknowledged));
    assert!(fill.responded < covering.invoked && covering.responded < second.invoked);
    assert_eq!(fill.op, second.op);
    let explained = check(&served);
    assert!(matches!(explained, Verdict::Pass(_)), "{explained:?}");
    let (live, _) = retried(Retry::BehindALiveInvalidation);
    let covered = check(&live);
    assert!(matches!(covered, Verdict::Violation(_)), "{covered:?}");
}

/// An unversioned invalidation covers the labels its key holds when it takes effect. The first publication's
/// outcome is unknown, so a legal order refuses it and the invalidation acknowledged below the dropping tenure
/// finds the label absent. The cold tenure's retry then lands uncovered and accounts for the hit.
#[test]
fn an_unversioned_invalidation_below_the_dropping_tenure_leaves_the_cold_retry_explaining_the_hit()
{
    let (served, _) = retried(Retry::BehindAnInvalidationOfTheFirstTenure);
    let rows = served.rows();
    let capture = (rows.iter())
        .find(|row| row.kind == ActionKind::Captured)
        .expect("the dropped cut's capture");
    let invalidation = (rows.iter())
        .find(|row| row.kind == ActionKind::Invalidate)
        .expect("the invalidation");
    let dropped = (rows.iter())
        .find(|row| row.kind == ActionKind::Dropped)
        .expect("the drop");
    assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
    assert_eq!(invalidation.covers, None);
    assert!(!invalidation.evidence.is_recovery());
    assert!(capture.responded < invalidation.invoked && invalidation.responded < dropped.responded);
    let explained = check(&served);
    assert!(matches!(explained, Verdict::Pass(_)), "{explained:?}");
}

#[test]
fn a_retry_whose_deadline_has_passed_at_the_hits_sample_explains_no_hit() {
    let mut unexpected = Vec::new();
    for (deadline, sample) in [(1, 1), (3, 5)] {
        let (served, hit) = retried(Retry::Dated(deadline, sample));
        let retry = (served.rows().iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's publication");
        let lookup = (served.rows().iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the cold hit");
        assert_eq!(retry.deadline, Some(deadline));
        assert_eq!(lookup.sample(), Some(sample));
        assert!(retry.custody_end < lookup.invoked);
        if !revived_at(&served, hit) {
            unexpected.push(format!("{deadline} {sample}: {:?}", check(&served)));
        }
    }
    for (deadline, sample) in [(2, 1), (6, 5)] {
        let live = check(&retried(Retry::Dated(deadline, sample)).0);
        if !matches!(live, Verdict::Pass(_)) {
            unexpected.push(format!("{deadline} {sample}: {live:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Earlier {
    Expired,
    Evicted,
    Expiry,
    Ended,
    UninformedEviction,
    Restored,
    OverlappingHit,
}

fn retried_behind(earlier: Earlier) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let dated = matches!(earlier, Earlier::Expired | Earlier::Expiry);
    let (dropper, cold) = match earlier {
        Earlier::Restored => (T1_SECOND, T1_THIRD),
        _ => (T1, T1_SECOND),
    };
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, dated.then_some(1));
    s.close_custody(first, timed_out);
    let mut early = None;
    match earlier {
        Earlier::Expired => {
            s.lookup(K, Outcome::Expired, Some(A));
        }
        Earlier::Evicted => s.evict(K, A),
        Earlier::Expiry => s.expire(K, A, 1),
        Earlier::Ended => s.ended(K, A, VisibilityCause::Eviction),
        Earlier::UninformedEviction => {
            s.without_information_next();
            s.evict(K, A);
        }
        Earlier::Restored => {
            s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
            s.activate(RECOVERED, Some(T1), Some(OTHER_CUT));
            s.restore(K, A, OTHER_CUT);
        }
        Earlier::OverlappingHit => early = Some(s.begin_lookup(K, ClockSample::Seconds(1))),
    }
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(dropper), Some(CUT));
    s.dropped(RECOVERED, (dropper, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(cold), None);
    let second = s.begin_publish(K, A, BODY, None);
    if let Some(early) = early {
        let early = s.end_lookup(early, HIT, Some(A));
        s.deliver(early, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    }
    s.close_custody(second, timed_out);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn a_use_of_the_member_ahead_of_the_retry_leaves_the_cold_hit_unexplained() {
    let mut explained = Vec::new();
    for earlier in [
        Earlier::Expired,
        Earlier::Evicted,
        Earlier::Expiry,
        Earlier::Ended,
        Earlier::Restored,
        Earlier::OverlappingHit,
    ] {
        let (served, hit) = retried_behind(earlier);
        let retry = (served.rows().iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's publication");
        let used = (served.rows().iter())
            .find(|row| match earlier {
                Earlier::Expired => row.outcome == Some(Outcome::Expired),
                Earlier::Evicted => row.kind == ActionKind::Evict,
                Earlier::Expiry => row.kind == ActionKind::Expire,
                Earlier::Ended => row.kind == ActionKind::VisibilityEnded,
                Earlier::Restored => row.kind == ActionKind::Restore,
                _ => row.kind == ActionKind::Lookup && row.op != hit,
            })
            .expect("the earlier use");
        assert!(
            !used.evidence.is_recovery() && used.records_event(),
            "{earlier:?}"
        );
        match earlier {
            Earlier::OverlappingHit => {
                assert!(used.invoked < retry.invoked && used.responded > retry.invoked);
                assert_eq!(used.outcome, Some(Outcome::Hit));
            }
            _ => assert!(used.responded < retry.invoked, "{earlier:?}"),
        }
        if !revived_at(&served, hit) {
            explained.push(format!("{earlier:?}: {:?}", check(&served)));
        }
    }
    assert!(explained.is_empty(), "{explained:#?}");
    let uninformed = check(&retried_behind(Earlier::UninformedEviction).0);
    assert!(matches!(uninformed, Verdict::Pass(_)), "{uninformed:?}");
}

/// A live publication of `A` in the cold tenure explains the cold hit on `(K, A)`. The same fill and publication
/// recorded under one abstract hypothesis is recovery evidence, and the hit fails as a revived exclusion.
#[test]
fn a_publication_recorded_as_recovery_evidence_explains_no_live_hit_behind_a_drop() {
    let (refilled, hit) = cold_tenure(Behind::Drop, Cold::Refilled);
    let live = check(&refilled);
    assert!(matches!(live, Verdict::Pass(_)), "{live:?}");
    let publication = (refilled.rows().iter())
        .rfind(|row| row.kind == ActionKind::Publish)
        .expect("the cold tenure's publication");
    assert_eq!(publication.outcome, Some(Outcome::Acknowledged));
    let flow = publication.op;
    let abstracted = edited(&refilled, |rows| {
        for row in rows.iter_mut().filter(|row| row.op == flow) {
            row.evidence = RECOVERED.into();
        }
    });
    let kinds: Vec<ActionKind> = (abstracted.rows().iter())
        .filter(|row| row.op == flow)
        .map(|row| {
            assert!(row.evidence.is_recovery());
            row.kind
        })
        .collect();
    assert!(kinds.contains(&ActionKind::Fill) && kinds.contains(&ActionKind::Publish));
    let Verdict::Violation(failed) = check(&abstracted) else {
        panic!("{:?}", check(&abstracted));
    };
    assert_eq!(
        (failed.obligation, failed.rule.text(), failed.op),
        (
            Obligation::Restart,
            "a recovery-safe exclusion was revived after restart",
            hit
        )
    );
}

/// `T1_SECOND` and `T1_THIRD` both start cold after `T1` drops `CUT`. The `T1_THIRD` hit serves `(K, A)`, the pair
/// `CUT` captured. When `late` is true, `T1_SECOND` invokes the publication of `A` after the hit responds.
fn later_cold_tenure(late: bool) -> (History, OpId) {
    let mut s = Script::new();
    let pending = s.begin_publish(K, A, BODY, None);
    s.close_custody(pending, Outcome::NoInformation(NoInformation::TimedOut));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    if !late {
        s.publish(K, A, BODY);
    }
    s.activate(RECOVERED, Some(T1_THIRD), None);
    let hit = s.lookup(K, HIT, Some(A));
    let payload = bytes(K, A, BODY);
    s.deliver(hit, K, A, BODY, Outcome::Complete, payload);
    if late {
        s.in_tenure(Some(T1_SECOND));
        s.publish(K, A, BODY);
    }
    (s.finish(), hit)
}

/// A cold tenure holds no entry of the tenures before it. A publication of `A` in `T1_SECOND` explains no hit in
/// `T1_THIRD`, whether `T1_SECOND` invokes the publication before the hit or after the hit responds.
#[test]
fn a_publication_of_an_earlier_cold_tenure_explains_no_hit_of_a_later_cold_tenure() {
    for late in [false, true] {
        let (unexplained, hit) = later_cold_tenure(late);
        let publication = (unexplained.rows().iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the second publication");
        let served = (unexplained.rows().iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        assert_eq!(publication.outcome, Some(Outcome::Acknowledged));
        match late {
            true => {
                assert_eq!(publication.tenure, Some(T1_SECOND));
                assert!(publication.invoked > served.responded);
            }
            false => assert!(publication.responded < served.invoked),
        }
        let Verdict::Violation(failed) = check(&unexplained) else {
            panic!("{late}: {:?}", check(&unexplained));
        };
        assert_eq!(
            (failed.obligation, failed.rule.text(), failed.op),
            (
                Obligation::Restart,
                "a recovery-safe exclusion was revived after restart",
                hit
            ),
            "{late}"
        );
    }
}

/// `Shape` selects the tenures behind `T1`'s drop of `CUT`, the cut that captured `(K, A)`, up to the tenure
/// that serves the pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// `T1_SECOND` starts cold and looks nothing up. A cut record names `OTHER_CUT`, which captured nothing, and
    /// `T1_THIRD` activates `OTHER_CUT`.
    AnotherCut,
    /// The first publication of the pair times out. `T1_SECOND` starts cold and publishes the pair, and `OTHER_CUT`
    /// captures it there. `T1_THIRD` activates `OTHER_CUT` and restores the pair before the hit.
    HeldCapture,
    /// `HeldCapture` with no publication behind the drop.
    UnheldCapture,
    /// `OTHER_CUT` captures the pair before the drop. `T1_SECOND` activates `OTHER_CUT` and restores the pair before
    /// the hit.
    EarlierCapture,
    /// `EarlierCapture` with the restore behind the hit's response.
    RestoredBehindTheHit,
    RestoredInsideTheHit,
    BehindAWarmTenure,
    /// `EarlierCapture` up to the restore in `T1_SECOND`, where `THIRD_CUT` then captures the pair. `T1_THIRD`
    /// activates `THIRD_CUT` and restores the pair before the hit.
    Chained(Between),
    Removed(Removal),
    RetriedCapture,
    RetriedCaptureBehindAHit,
    /// A cut record follows the drop, and whole-volume damage admits the cold start of `T1_SECOND`.
    ColdBehindACutRecord,
    /// `CUT` captures the pair between `T1`'s activation and the drop. `T1_SECOND` starts cold.
    CapturedInTheDroppingTenure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Between {
    Nothing,
    Evicted,
    EvictedThenRestored,
    EvictedInTheFirstTenure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removal {
    Evicted,
    Expiry,
    Ended,
    Uninformed,
    Overlapping,
}

fn served_behind_the_drop(shape: Shape) -> (History, OpId) {
    let earlier = matches!(
        shape,
        Shape::EarlierCapture
            | Shape::RestoredBehindTheHit
            | Shape::RestoredInsideTheHit
            | Shape::BehindAWarmTenure
            | Shape::Chained(_)
    );
    let mut s = Script::new();
    if matches!(
        shape,
        Shape::HeldCapture
            | Shape::UnheldCapture
            | Shape::Removed(_)
            | Shape::RetriedCapture
            | Shape::RetriedCaptureBehindAHit
    ) {
        let pending = s.begin_publish(K, A, BODY, None);
        s.close_custody(pending, Outcome::NoInformation(NoInformation::TimedOut));
        if shape == Shape::RetriedCaptureBehindAHit {
            let early = s.lookup(K, HIT, Some(A));
            s.deliver(early, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
        }
    } else {
        s.publish(K, A, BODY);
    }
    let late = shape == Shape::CapturedInTheDroppingTenure;
    if !late {
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
    }
    if earlier {
        s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    }
    s.activate(RECOVERED, Some(T1), Some(CUT));
    if late {
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
    }
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    match shape {
        Shape::AnotherCut => {
            s.activate(RECOVERED, Some(T1_SECOND), None);
            s.cut_recorded(RECOVERED, OTHER_CUT);
            s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
        }
        Shape::HeldCapture | Shape::UnheldCapture | Shape::Removed(_) => {
            s.activate(RECOVERED, Some(T1_SECOND), None);
            match shape {
                Shape::UnheldCapture => {}
                Shape::Removed(Removal::Expiry) => {
                    let dated = s.begin_publish(K, A, BODY, Some(1));
                    s.close(dated, Some(Outcome::Acknowledged));
                }
                _ => {
                    s.publish(K, A, BODY);
                }
            }
            let mut overlapping = None;
            match shape {
                Shape::Removed(Removal::Evicted) => s.evict(K, A),
                Shape::Removed(Removal::Expiry) => s.expire(K, A, 1),
                Shape::Removed(Removal::Ended) => s.ended(K, A, VisibilityCause::Eviction),
                Shape::Removed(Removal::Uninformed) => {
                    s.without_information_next();
                    s.evict(K, A);
                }
                Shape::Removed(Removal::Overlapping) => overlapping = Some(s.begin_evict(K, A)),
                _ => {}
            }
            s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
            if let Some(open) = overlapping {
                s.close(open, None);
            }
            s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
            s.restore(K, A, OTHER_CUT);
        }
        Shape::EarlierCapture
        | Shape::RestoredBehindTheHit
        | Shape::RestoredInsideTheHit
        | Shape::Chained(_) => {
            s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
            if matches!(shape, Shape::EarlierCapture | Shape::Chained(_)) {
                s.restore(K, A, OTHER_CUT);
            }
            if let Shape::Chained(between) = shape {
                match between {
                    Between::Nothing => {}
                    Between::Evicted => s.evict(K, A),
                    Between::EvictedThenRestored => {
                        s.evict(K, A);
                        s.restore(K, A, OTHER_CUT);
                    }
                    Between::EvictedInTheFirstTenure => {
                        s.in_tenure(Some(Tenure::INITIAL));
                        s.evict(K, A);
                        s.in_tenure(None);
                    }
                }
                s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
                s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
                s.restore(K, A, THIRD_CUT);
            }
        }
        Shape::RetriedCapture | Shape::RetriedCaptureBehindAHit => {
            s.activate(RECOVERED, Some(T1_SECOND), None);
            let retry = s.begin_publish(K, A, BODY, None);
            s.close_custody(retry, Outcome::NoInformation(NoInformation::TimedOut));
            s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
            s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
            s.restore(K, A, OTHER_CUT);
        }
        Shape::BehindAWarmTenure => {
            s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
            s.restore(K, A, OTHER_CUT);
            s.cut_recorded(RECOVERED, THIRD_CUT);
            s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
        }
        Shape::ColdBehindACutRecord => {
            s.cut_recorded(RECOVERED, OTHER_CUT);
            s.activate(RECOVERED, Some(T1_SECOND), None);
            s.damaged(RECOVERED, None);
        }
        Shape::CapturedInTheDroppingTenure => {
            s.activate(RECOVERED, Some(T1_SECOND), None);
        }
    }
    let hit = if shape == Shape::RestoredInsideTheHit {
        let open = s.begin_lookup(K, ClockSample::Seconds(1));
        s.restore(K, A, OTHER_CUT);
        s.end_lookup(open, HIT, Some(A))
    } else {
        s.lookup(K, HIT, Some(A))
    };
    let payload = bytes(K, A, BODY);
    s.deliver(hit, K, A, BODY, Outcome::Complete, payload);
    if shape == Shape::RestoredBehindTheHit {
        s.restore(K, A, OTHER_CUT);
    }
    (s.finish(), hit)
}

/// A hit on a member of a dropped cut fails at the hit in each tenure activated behind the drop, unless that
/// tenure holds the member before the hit. A restore from the activated cut holds the member when that cut
/// captured it before the drop, or in a tenure that held it behind the drop before the capture.
#[test]
fn a_hit_on_a_member_of_a_dropped_cut_is_judged_in_every_activation_behind_the_drop() {
    let revived = |served: &History, hit: OpId, shape: &str| {
        let Verdict::Violation(failed) = check(served) else {
            panic!("{shape}: {:?}", check(served));
        };
        assert_eq!(
            (failed.obligation, failed.rule.text(), failed.op),
            (
                Obligation::Restart,
                "a recovery-safe exclusion was revived after restart",
                hit
            ),
            "{shape}"
        );
    };
    for shape in [
        Shape::AnotherCut,
        Shape::UnheldCapture,
        Shape::RestoredBehindTheHit,
        Shape::ColdBehindACutRecord,
        Shape::CapturedInTheDroppingTenure,
        Shape::BehindAWarmTenure,
    ] {
        let (served, hit) = served_behind_the_drop(shape);
        if shape == Shape::BehindAWarmTenure {
            let named: Vec<Option<CutId>> = (served.rows().iter())
                .filter(|row| row.kind == ActionKind::Restart)
                .map(|row| row.cut)
                .collect();
            assert_eq!(named, [Some(CUT), Some(OTHER_CUT), Some(THIRD_CUT)]);
            let lookup = (served.rows().iter())
                .find(|row| row.op == hit && row.kind == ActionKind::Lookup)
                .expect("the hit");
            assert_eq!(lookup.tenure.or(Some(T1_THIRD)), Some(T1_THIRD));
        }
        revived(&served, hit, &format!("{shape:?}"));
    }
    let other = history(Refused::Dropped, None, After::PublishedThenWarmServed);
    let hit = (other.rows().iter())
        .rfind(|row| row.kind == ActionKind::Lookup)
        .expect("the hit of the dropped cut's other member");
    assert_eq!((hit.outcome, hit.label), (Some(Outcome::Hit), Some(C)));
    revived(&other, hit.op, "PublishedThenWarmServed");
    for shape in [
        Shape::HeldCapture,
        Shape::EarlierCapture,
        Shape::Chained(Between::Nothing),
    ] {
        let held = check(&served_behind_the_drop(shape).0);
        assert!(matches!(held, Verdict::Pass(_)), "{shape:?}: {held:?}");
    }
    let again = history(Refused::Dropped, Some(CUT), After::RestoredAndServed);
    let Verdict::Violation(failed) = check(&again) else {
        panic!("{:?}", check(&again));
    };
    assert_eq!(
        (failed.obligation, failed.rule.text(), failed.op),
        (
            Obligation::Restart,
            "host loss activated a cut no capture recorded",
            restart(&again, 1)
        )
    );
}

#[test]
fn a_hit_behind_a_second_drop_on_a_member_of_the_first_dropped_cut_fails_at_the_hit() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.publish(J, C, BODY);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    s.captured(RECOVERED, (J, C), OTHER_CUT, (0, 2));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.dropped(RECOVERED, (T1_THIRD, OTHER_CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_FOURTH), None);
    let first = s.clone();
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let served = s.finish();
    let drops: Vec<Option<CutId>> = (served.rows().iter())
        .filter(|row| row.kind == ActionKind::Dropped)
        .map(|row| row.cut)
        .collect();
    assert_eq!(drops, [Some(CUT), Some(OTHER_CUT)]);
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let mut missed = first;
    missed.lookup(K, MISSING, None);
    missed.lookup(J, MISSING, None);
    let cold = check(&missed.finish());
    assert!(matches!(cold, Verdict::Pass(_)), "{cold:?}");
}

fn retention_alone(
    rows: &[&super::row::Row],
    log: &super::tenure::ActivationLog,
) -> Result<Option<Inconclusive>, super::verdict::Violation> {
    let joined = super::retention::Joined::of(rows, log, &mut SearchBudget::per_key(), false);
    super::retention::judge_retention(rows, log, &joined, &mut Activations::default())
}

fn revived_at(served: &History, hit: OpId) -> bool {
    let Verdict::Violation(failed) = check(served) else {
        return false;
    };
    let revived = "a recovery-safe exclusion was revived after restart";
    (failed.obligation, failed.rule.text(), failed.op) == (Obligation::Restart, revived, hit)
}

/// Whether the check refuses the first restore in `served` as one of an entry that its cut never
/// captured. Where a tenure above a drop attempts the label again and the rows of that tenure need that
/// attempt, as a hit or an end can, the label landed there and not below, so the older cut captured no
/// entry of it.
fn restored_what_landed_above(served: &History) -> bool {
    let Verdict::Violation(failed) = check(served) else {
        return false;
    };
    let uncaptured = "a recovery restored an entry its cut never captured";
    let restores = served
        .rows()
        .iter()
        .find(|row| row.kind == ActionKind::Restore);
    let restore = restores.expect("a restore").op;
    (failed.obligation, failed.rule.text(), failed.op) == (Obligation::Restart, uncaptured, restore)
}

#[test]
fn a_restore_that_completes_inside_the_lookup_holds_the_member_before_the_hit() {
    let (served, hit) = served_behind_the_drop(Shape::RestoredInsideTheHit);
    let lookup = (served.rows().iter())
        .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
        .expect("the hit");
    let restore = (served.rows().iter())
        .rfind(|row| row.kind == ActionKind::Restore)
        .expect("the restore");
    assert!(lookup.invoked < restore.responded && restore.responded < lookup.responded);
    let inside = check(&served);
    assert!(matches!(inside, Verdict::Pass(_)), "{inside:?}");
    let (behind, hit) = served_behind_the_drop(Shape::RestoredBehindTheHit);
    assert!(revived_at(&behind, hit), "{:?}", check(&behind));
}

#[test]
fn a_capture_behind_the_drop_carries_the_member_only_while_the_capturing_tenure_holds_it() {
    let mut unexpected = Vec::new();
    let (retried, hit) = served_behind_the_drop(Shape::RetriedCaptureBehindAHit);
    if !revived_at(&retried, hit) {
        unexpected.push(format!("RetriedCaptureBehindAHit: {:?}", check(&retried)));
    }
    let retried = check(&served_behind_the_drop(Shape::RetriedCapture).0);
    if !matches!(retried, Verdict::Pass(_)) {
        unexpected.push(format!("RetriedCapture: {retried:?}"));
    }
    for shape in [
        Shape::Removed(Removal::Evicted),
        Shape::Removed(Removal::Expiry),
        Shape::Removed(Removal::Ended),
        Shape::Chained(Between::Evicted),
    ] {
        let (served, hit) = served_behind_the_drop(shape);
        let capture = (served.rows().iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let removal = (served.rows().iter())
            .find(|row| {
                matches!(
                    row.kind,
                    ActionKind::Evict | ActionKind::Expire | ActionKind::VisibilityEnded
                )
            })
            .expect("the removal");
        assert!(
            !removal.evidence.is_recovery() && removal.records_event(),
            "{shape:?}"
        );
        assert!(removal.responded < capture.responded, "{shape:?}");
        if !revived_at(&served, hit) {
            unexpected.push(format!("{shape:?}: {:?}", check(&served)));
        }
    }
    for shape in [
        Shape::HeldCapture,
        Shape::Chained(Between::Nothing),
        Shape::Chained(Between::EvictedThenRestored),
        Shape::Chained(Between::EvictedInTheFirstTenure),
        Shape::Removed(Removal::Uninformed),
        Shape::Removed(Removal::Overlapping),
    ] {
        let (served, _) = served_behind_the_drop(shape);
        if shape == Shape::Removed(Removal::Overlapping) {
            let capture = (served.rows().iter())
                .rfind(|row| row.kind == ActionKind::Captured)
                .expect("the capture behind the drop");
            let eviction = (served.rows().iter())
                .find(|row| row.kind == ActionKind::Evict)
                .expect("the eviction");
            assert!(eviction.invoked < capture.responded && capture.responded < eviction.responded);
        }
        let held = check(&served);
        if !matches!(held, Verdict::Pass(_)) {
            unexpected.push(format!("{shape:?}: {held:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Miss {
    BehindTheCapture,
    AheadOfTheCapture,
    Absent,
    AtThePublicationsSecond,
    InTheFirstTenure,
}

fn published_around_the_capture(miss: Miss) -> (History, OpId) {
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, None);
    s.close_custody(first, Outcome::NoInformation(NoInformation::TimedOut));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let mut second = s.begin_publish(K, A, BODY, None);
    second.set_clock(ClockSample::Seconds(5));
    let missed = |s: &mut Script, second: u64| {
        let open = s.begin_lookup(K, ClockSample::Seconds(second));
        s.end_lookup(open, MISSING, None);
    };
    if miss == Miss::AheadOfTheCapture {
        missed(&mut s, 1);
    }
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    match miss {
        Miss::BehindTheCapture => missed(&mut s, 1),
        Miss::AtThePublicationsSecond => missed(&mut s, 5),
        Miss::InTheFirstTenure => {
            s.in_tenure(Some(Tenure::INITIAL));
            missed(&mut s, 1);
            s.in_tenure(None);
        }
        Miss::AheadOfTheCapture | Miss::Absent => {}
    }
    s.close(second, Some(Outcome::Acknowledged));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn a_publication_that_every_legal_order_places_behind_the_capture_does_not_vouch_for_it() {
    let (served, hit) = published_around_the_capture(Miss::BehindTheCapture);
    let publication = (served.rows().iter())
        .rfind(|row| row.kind == ActionKind::Publish)
        .expect("the cold tenure's publication");
    let capture = (served.rows().iter())
        .rfind(|row| row.kind == ActionKind::Captured)
        .expect("the capture behind the drop");
    let miss = (served.rows().iter())
        .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING))
        .expect("the miss");
    assert!(publication.invoked < capture.responded && capture.responded < miss.invoked);
    assert!(miss.responded < publication.responded);
    assert_eq!((miss.sample(), publication.sample()), (Some(1), Some(5)));
    assert_eq!(publication.outcome, Some(Outcome::Acknowledged));
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let mut unexpected = Vec::new();
    for miss in [
        Miss::AheadOfTheCapture,
        Miss::Absent,
        Miss::AtThePublicationsSecond,
        Miss::InTheFirstTenure,
    ] {
        let vouched = check(&published_around_the_capture(miss).0);
        if !matches!(vouched, Verdict::Pass(_)) {
            unexpected.push(format!("{miss:?}: {vouched:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

fn restored_through(tenures: u64) -> (History, OpId) {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(Tenure { g: 2, a: 0 }), None);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    for warm in 1..=tenures {
        s.activate(
            RECOVERED,
            Some(Tenure { g: 2, a: 2 * warm }),
            Some(OTHER_CUT),
        );
        s.restore(K, A, OTHER_CUT);
        if warm < tenures {
            s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
        }
    }
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn a_restore_chain_judges_each_capture_behind_the_drop_once() {
    let tenures = 35;
    let (served, hit) = restored_through(tenures);
    assert!(served.rows().len() <= super::bounds::HISTORY_BOUND);
    let captures = (served.rows().iter())
        .filter(|row| row.kind == ActionKind::Captured && row.cut == Some(OTHER_CUT))
        .count() as u64;
    assert_eq!(captures, tenures);
    assert!(revived_at(&served, hit), "{:?}", check(&served));
}

fn warm_again(tenures: u64, dropped: Option<LoadCause>) -> History {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    if dropped.is_none() {
        s.captured(RECOVERED, (K, A), CUT, (0, 1));
    }
    s.cut_recorded(RECOVERED, CUT);
    for warm in 1..=tenures {
        let tenure = Tenure { g: 2, a: 2 * warm };
        s.activate(RECOVERED, Some(tenure), Some(CUT));
        match dropped {
            Some(cause) if warm == 1 => s.dropped(RECOVERED, (tenure, CUT), cause),
            Some(_) => {}
            None => {
                s.restore(K, A, CUT);
            }
        }
    }
    s.finish()
}

#[test]
fn a_judgment_qualifies_the_drop_of_each_activation_once() {
    let tenures = 35;
    let qualified = |history: &History| {
        assert!(history.rows().len() <= super::bounds::HISTORY_BOUND);
        let rows: Vec<_> = history.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let activations = log.activations().len() as u64;
        super::retention::DROP_QUALIFICATIONS.with(|count| count.set(0));
        let verdict = check(history);
        let qualifications = super::retention::DROP_QUALIFICATIONS.with(std::cell::Cell::get);
        (verdict, qualifications, activations)
    };
    for dropped in [None, Some(LoadCause::Clock)] {
        let history = warm_again(tenures, dropped);
        let drops = (history.rows().iter())
            .filter(|row| row.kind == ActionKind::Dropped)
            .count();
        assert_eq!(drops, usize::from(dropped.is_some()));
        let (verdict, qualifications, activations) = qualified(&history);
        assert!(activations > tenures);
        assert!(
            matches!(verdict, Verdict::Pass(_)),
            "{dropped:?}: {verdict:?}"
        );
        assert!(
            qualifications <= activations,
            "{dropped:?}: {qualifications} qualifications of {activations} activations"
        );
    }
    let (served, hit) = restored_through(tenures);
    let (verdict, qualifications, activations) = qualified(&served);
    assert!(activations > tenures);
    assert!(revived_at(&served, hit), "{verdict:?}");
    assert!(
        qualifications <= activations,
        "{qualifications} qualifications of {activations} activations"
    );
}

fn captured_around_a_restore(later: bool) -> (History, OpId) {
    let mut s = Script::new();
    let pending = s.begin_publish(K, A, BODY, None);
    s.close_custody(pending, Outcome::NoInformation(NoInformation::TimedOut));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    s.publish(K, A, BODY);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.restore(K, A, OTHER_CUT);
    if later {
        s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    }
    s.activate(RECOVERED, Some(T1_FOURTH), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn of_two_captures_in_one_tenure_around_a_restore_the_later_one_carries_the_member() {
    let (served, hit) = captured_around_a_restore(true);
    let rows = served.rows();
    let captures: Vec<_> = (rows.iter())
        .filter(|row| row.kind == ActionKind::Captured && row.cut == Some(THIRD_CUT))
        .collect();
    let restore = (rows.iter())
        .find(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
        .expect("the restore between the captures");
    let [earlier, later] = captures[..] else {
        panic!("two captures of the third cut: {captures:?}");
    };
    let (first, between, second) = (earlier.interval(), restore.interval(), later.interval());
    assert!(first.1 < between.0 && between.1 < second.0);
    assert_eq!((earlier.key(), earlier.label), (later.key(), later.label));
    let passed = check(&served);
    assert!(matches!(passed, Verdict::Pass(_)), "{passed:?}");
    let (alone, hit_alone) = captured_around_a_restore(false);
    assert!(revived_at(&alone, hit_alone), "{:?}", check(&alone));
    assert!(!revived_at(&served, hit));
}

/// The first lookup and the retry overlap in real time, so their clock samples alone can order them.
fn retried_across_a_lookup(outcome: Outcome, lookup: u64, retry: u64) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, Some(1));
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let early = s.begin_lookup(K, ClockSample::Seconds(lookup));
    let mut second = s.begin_publish(K, A, BODY, None);
    second.set_clock(ClockSample::Seconds(retry));
    let early = s.end_lookup(early, outcome, Some(A));
    if outcome == HIT {
        s.deliver(early, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    }
    s.close_custody(second, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(3));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

/// An expired lookup of the member shows the cold tenure holding the member's label at the lookup. When the
/// tenure's clock places that lookup before the retry, the label stood before the retry could land, so the retry
/// cannot account for the subsequent hit on `(K, A)`.
#[test]
fn a_use_the_tenures_clock_orders_ahead_of_an_overlapping_retry_leaves_the_hit_unexplained() {
    let (served, hit) = retried_across_a_lookup(Outcome::Expired, 1, 2);
    let retry = (served.rows().iter())
        .rfind(|row| row.kind == ActionKind::Publish)
        .expect("the cold tenure's publication");
    let used = (served.rows().iter())
        .find(|row| row.outcome == Some(Outcome::Expired))
        .expect("the expired lookup");
    assert!(used.invoked < retry.invoked && retry.invoked < used.responded);
    assert_eq!((used.sample(), retry.sample()), (Some(1), Some(2)));
    assert_eq!((used.tenure, retry.tenure), (None, None));
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let (tied, tied_hit) = retried_across_a_lookup(Outcome::Expired, 2, 2);
    assert!(revived_at(&tied, tied_hit), "{:?}", check(&tied));
    let explained = check(&retried_across_a_lookup(HIT, 2, 2).0);
    assert!(matches!(explained, Verdict::Pass(_)), "{explained:?}");
}

fn restored_inside_a_retry(ended: bool) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, None);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    let mut retry = s.begin_publish(K, A, BODY, None);
    retry.set_clock(ClockSample::Seconds(2));
    s.restore(K, A, OTHER_CUT);
    if ended {
        s.ended(K, A, VisibilityCause::GraceEnd);
    }
    let miss = s.begin_lookup(K, ClockSample::Seconds(1));
    s.end_lookup(miss, MISSING, None);
    s.close_custody(retry, timed_out);
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn a_restore_that_only_the_tenures_clock_orders_ahead_of_the_retry_rules_the_retry_out() {
    let (served, hit) = restored_inside_a_retry(true);
    let rows = served.rows();
    let retry = (rows.iter())
        .rfind(|row| row.kind == ActionKind::Publish)
        .expect("the warm tenure's retry");
    let restore = (rows.iter())
        .find(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
        .expect("the restore inside the retry");
    let ended = (rows.iter())
        .find(|row| row.kind == ActionKind::VisibilityEnded)
        .expect("the visibility end");
    let miss = (rows.iter())
        .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING))
        .expect("the miss");
    let capture = (rows.iter())
        .rfind(|row| row.kind == ActionKind::Captured)
        .expect("the capture behind the drop");
    assert!(retry.pending_effect() && retry.deadline.is_none());
    assert!(retry.invoked < restore.responded && restore.responded < ended.responded);
    assert!(ended.responded < miss.invoked && miss.responded < retry.custody_end);
    assert!(retry.custody_end < capture.responded);
    assert_eq!((miss.sample(), retry.sample()), (Some(1), Some(2)));
    assert_eq!((restore.sample(), ended.sample()), (None, None));
    assert_eq!(ended.cause, Some(VisibilityCause::GraceEnd));
    assert_eq!(
        (restore.tenure, ended.tenure, retry.tenure),
        (None, None, None)
    );
    assert!(
        !rows
            .iter()
            .any(|row| row.kind == ActionKind::Invalidate || row.kind == ActionKind::Expire)
    );
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let held = check(&restored_inside_a_retry(false).0);
    assert!(matches!(held, Verdict::Pass(_)), "{held:?}");
}

fn retried_ahead_of_two_lookups(later: Outcome, sample: u64) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, Some(1));
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let second = s.begin_publish(K, A, BODY, Some(3));
    s.close_custody(second, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let open = s.begin_lookup(K, ClockSample::Seconds(sample));
    let used = s.end_lookup(open, later, Some(A));
    if later == HIT {
        s.deliver(used, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    }
    (s.finish(), hit)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    Alone,
    BehindAMiss(u64),
    AheadOfAMiss(u64),
    BehindAnEviction,
    BehindAnInvalidation,
    InsideAPublication(Place),
    Overlapping(Option<u64>),
    InSequence,
    BesideAnInvalidation(Invalidation),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Invalidation {
    Refused,
    TimedOut,
    TimedOutAheadOfTheRetry,
    AheadOfTheFirstFill,
}

fn retried_ahead_of_an_expiry_end(ended: Ended) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let miss = |s: &mut Script, second: u64| {
        let open = s.begin_lookup(K, ClockSample::Seconds(second));
        s.end_lookup(open, MISSING, None);
    };
    let mut s = Script::new();
    if ended == Ended::BesideAnInvalidation(Invalidation::AheadOfTheFirstFill) {
        s.invalidate(K, Outcome::Acknowledged);
    }
    let first = s.begin_publish(K, A, BODY, Some(1));
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    if ended == Ended::BesideAnInvalidation(Invalidation::TimedOutAheadOfTheRetry) {
        let pending = s.begin_invalidate(K);
        s.close_custody(pending, timed_out);
    }
    let second = s.begin_publish(K, A, BODY, Some(3));
    s.close_custody(second, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    match ended {
        Ended::BehindAMiss(second) | Ended::Overlapping(Some(second)) => miss(&mut s, second),
        Ended::BehindAnEviction => s.evict(K, A),
        Ended::BehindAnInvalidation => {
            s.invalidate(K, Outcome::Acknowledged);
        }
        Ended::BesideAnInvalidation(Invalidation::Refused) => {
            s.invalidate(K, Outcome::NoInformation(NoInformation::Refused));
        }
        Ended::BesideAnInvalidation(Invalidation::TimedOut) => {
            let pending = s.begin_invalidate(K);
            s.close_custody(pending, timed_out);
        }
        Ended::Alone
        | Ended::AheadOfAMiss(_)
        | Ended::InsideAPublication(_)
        | Ended::Overlapping(None)
        | Ended::InSequence
        | Ended::BesideAnInvalidation(_) => {}
    }
    let spanning = match ended {
        Ended::InsideAPublication(target) => {
            let mut other = s.begin_publish(K, B, BODY, None);
            other.set_clock(ClockSample::Seconds(3));
            other.set_target(target);
            Some(other)
        }
        _ => None,
    };
    match ended {
        Ended::Overlapping(_) => {
            let first = s.begin_ended(K, A, VisibilityCause::Expiry);
            let second = s.begin_ended(K, A, VisibilityCause::Expiry);
            s.close(first, None);
            s.close(second, None);
        }
        Ended::InSequence => {
            s.ended(K, A, VisibilityCause::Expiry);
            s.ended(K, A, VisibilityCause::Expiry);
        }
        _ => s.ended(K, A, VisibilityCause::Expiry),
    }
    if let Some(other) = spanning {
        s.close_custody(other, timed_out);
    }
    if let Ended::AheadOfAMiss(second) = ended {
        miss(&mut s, second);
    }
    (s.finish(), hit)
}

#[test]
fn a_sample_at_the_deadline_that_may_land_in_the_ends_tenure_excuses_the_expiry_end() {
    let sampled = |target: Place| {
        let (served, hit) = retried_ahead_of_an_expiry_end(Ended::InsideAPublication(target));
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish)
            .nth(1)
            .expect("the cold tenure's retry");
        let other = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the publication of the other label");
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        assert_eq!((retry.key(), retry.label), (Some(K), Some(A)));
        assert_eq!((other.key(), other.label), (Some(K), Some(B)));
        assert_eq!((retry.deadline, other.sample()), (Some(3), Some(3)));
        assert!(other.pending_effect() && other.target == Some(target));
        assert!(other.invoked < ended.responded && ended.responded < other.custody_end);
        assert_eq!(ended.cause, Some(VisibilityCause::Expiry));
        assert_eq!(log.tag(ended), T1_SECOND);
        let domain = (log.clock_domain(other), log.latest(other));
        (served, hit, domain)
    };
    let (unbound, _, domain) = sampled(Place::AtLeast(Tenure::INITIAL));
    assert_eq!(domain, (None, T1_SECOND));
    let legal = check(&unbound);
    assert!(matches!(legal, Verdict::Pass(_)), "{legal:?}");
    let (elsewhere, hit, domain) = sampled(Place::In(Tenure::INITIAL));
    assert_eq!(domain, (Some(Tenure::INITIAL), T1_SECOND));
    assert!(revived_at(&elsewhere, hit), "{:?}", check(&elsewhere));
}

fn ended_across_an_unbound_sample(target: Place, later: Option<u64>) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, Some(1));
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let retry = s.begin_publish(K, A, BODY, Some(3));
    s.close_custody(retry, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let mut other = s.begin_publish(K, B, BODY, None);
    other.set_clock(ClockSample::Seconds(3));
    other.set_target(target);
    let ended = s.begin_ended(K, A, VisibilityCause::Expiry);
    s.close_custody(other, timed_out);
    if let Some(second) = later {
        let miss = s.begin_lookup(K, ClockSample::Seconds(second));
        s.end_lookup(miss, MISSING, None);
    }
    s.close(ended, None);
    (s.finish(), hit)
}

#[test]
fn an_unbound_sample_that_the_tenures_later_sample_refuses_excuses_no_expiry_end() {
    let across = |target: Place, later: Option<u64>| {
        let (served, hit) = ended_across_an_unbound_sample(target, later);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish)
            .nth(1)
            .expect("the cold tenure's retry");
        let other = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the publication of the other label");
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        let miss = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING));
        assert_eq!((retry.label, other.label), (Some(A), Some(B)));
        assert_eq!((retry.deadline, other.sample()), (Some(3), Some(3)));
        assert!(other.pending_effect() && other.target == Some(target));
        assert!(other.invoked < ended.invoked && ended.invoked < other.custody_end);
        assert!(other.custody_end < ended.responded);
        assert_eq!(ended.cause, Some(VisibilityCause::Expiry));
        assert_eq!((log.tag(ended), log.latest(other)), (T1_SECOND, T1_SECOND));
        assert_eq!(miss.map(|miss| miss.sample()), later.map(Some));
        if let Some(miss) = miss {
            assert_eq!(log.tag(miss), T1_SECOND);
            assert!(other.custody_end < miss.invoked && miss.responded < ended.responded);
        }
        (served, hit)
    };
    let unbound = Place::AtLeast(Tenure::INITIAL);
    let mut unexpected = Vec::new();
    for (target, later) in [(unbound, Some(2)), (Place::In(Tenure::INITIAL), Some(2))] {
        let (served, hit) = across(target, later);
        if !revived_at(&served, hit) {
            unexpected.push(format!("{target:?} {later:?}: {:?}", check(&served)));
        }
    }
    for later in [None, Some(3)] {
        let admitted = check(&across(unbound, later).0);
        if !matches!(admitted, Verdict::Pass(_)) {
            unexpected.push(format!("{later:?}: {admitted:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[test]
fn of_two_visibility_ends_by_expiry_ahead_of_the_deadline_neither_excuses_the_other() {
    let ends = |ended: Ended| {
        let (served, hit) = retried_ahead_of_an_expiry_end(ended);
        let ends: Vec<_> = (served.rows().iter())
            .filter(|row| row.kind == ActionKind::VisibilityEnded)
            .cloned()
            .collect();
        let [first, second] = <[_; 2]>::try_from(ends).expect("two visibility ends");
        for end in [&first, &second] {
            assert_eq!(end.cause, Some(VisibilityCause::Expiry), "{ended:?}");
            assert_eq!((end.key(), end.label), (Some(K), Some(A)), "{ended:?}");
            assert!(end.records_event() && !end.evidence.is_recovery());
            assert_eq!(end.sample(), None, "{ended:?}");
        }
        (served, hit, first, second)
    };
    let mut unexpected = Vec::new();
    for ended in [Ended::Overlapping(None), Ended::Overlapping(Some(2))] {
        let (served, hit, first, second) = ends(ended);
        assert!(first.invoked < second.invoked && second.invoked < first.responded);
        assert!(first.responded < second.responded);
        if !revived_at(&served, hit) {
            unexpected.push(format!("{ended:?}: {:?}", check(&served)));
        }
    }
    let (sequential, hit, first, second) = ends(Ended::InSequence);
    assert!(first.interval().1 < second.interval().0);
    if !revived_at(&sequential, hit) {
        unexpected.push(format!("in sequence: {:?}", check(&sequential)));
    }
    let (sampled, _, first, second) = ends(Ended::Overlapping(Some(3)));
    let miss = (sampled.rows().iter())
        .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING))
        .expect("the miss");
    assert_eq!(miss.sample(), Some(3));
    assert!(miss.responded < first.invoked && miss.responded < second.invoked);
    let reached = check(&sampled);
    if !matches!(reached, Verdict::Pass(_)) {
        unexpected.push(format!("behind a sample at the deadline: {reached:?}"));
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[test]
fn an_invalidation_that_cannot_cover_the_retry_ahead_of_the_expiry_end_excuses_no_end() {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let refused = Outcome::NoInformation(NoInformation::Refused);
    let beside = |invalidation: Invalidation| {
        let (served, hit) =
            retried_ahead_of_an_expiry_end(Ended::BesideAnInvalidation(invalidation));
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let invalidated = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the invalidation");
        let fills: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Fill)
            .collect();
        let [first, refill] = fills[..] else {
            panic!("the first fill and the retry's: {fills:?}");
        };
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's retry");
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        assert_eq!((retry.op, retry.deadline), (refill.op, Some(3)));
        assert_eq!(invalidated.covers, None, "{invalidation:?}");
        assert!(!invalidated.evidence.is_recovery(), "{invalidation:?}");
        assert!(invalidated.interval().1 < ended.interval().0);
        assert_eq!(ended.cause, Some(VisibilityCause::Expiry));
        let outcome = match invalidation {
            Invalidation::Refused => {
                assert!(retry.custody_end < invalidated.invoked);
                refused
            }
            Invalidation::TimedOut => {
                assert!(retry.custody_end < invalidated.invoked);
                timed_out
            }
            Invalidation::TimedOutAheadOfTheRetry => {
                assert_eq!(log.tag(invalidated), T1_SECOND);
                assert!(invalidated.custody_end < refill.invoked);
                timed_out
            }
            Invalidation::AheadOfTheFirstFill => {
                assert_eq!(log.tag(invalidated), Tenure::INITIAL);
                assert!(invalidated.responded < first.invoked);
                Outcome::Acknowledged
            }
        };
        assert_eq!(invalidated.outcome, Some(outcome), "{invalidation:?}");
        (served, hit)
    };
    let mut unexpected = Vec::new();
    for invalidation in [
        Invalidation::Refused,
        Invalidation::TimedOutAheadOfTheRetry,
        Invalidation::AheadOfTheFirstFill,
    ] {
        let (served, hit) = beside(invalidation);
        if !revived_at(&served, hit) {
            unexpected.push(format!("{invalidation:?}: {:?}", check(&served)));
        }
    }
    let landing = check(&beside(Invalidation::TimedOut).0);
    if !matches!(landing, Verdict::Pass(_)) {
        unexpected.push(format!("an invalidation that may land: {landing:?}"));
    }
    let acknowledged = check(&retried_ahead_of_an_expiry_end(Ended::BehindAnInvalidation).0);
    if !matches!(acknowledged, Verdict::Pass(_)) {
        unexpected.push(format!("an acknowledged invalidation: {acknowledged:?}"));
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

fn retried_beside_a_pending_cover(covered: bool, evicted: bool) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, Some(1));
    first.set_version(1);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let mut retry = s.begin_publish(K, A, BODY, Some(3));
    retry.set_version(2);
    s.close_custody(retry, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    if covered {
        let mut pending = s.begin_invalidate(K);
        pending.set_covers(Cover::Range { lo: 2, hi: 2 });
        s.close_custody(pending, timed_out);
    }
    s.ended(K, A, VisibilityCause::Expiry);
    if evicted {
        s.activate(RECOVERED, Some(T1_THIRD), None);
        s.evict(K, A);
    }
    (s.finish(), hit)
}

/// The timed-out invalidation can explain early expiry only if it and the retry can both land in the same
/// history. The later eviction requires `A` to remain uncovered.
#[test]
fn a_pending_cover_that_lands_only_beside_another_publication_excuses_no_expiry_end() {
    let beside = |covered: bool, evicted: bool| {
        let (served, hit) = retried_beside_a_pending_cover(covered, evicted);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let publications: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish)
            .collect();
        let [first, retry] = publications[..] else {
            panic!("the first publication and the retry: {publications:?}");
        };
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        assert_eq!((first.version, retry.version), (Some(1), Some(2)));
        assert_eq!((retry.deadline, lookup.sample()), (Some(3), Some(1)));
        assert!(first.pending_effect() && retry.pending_effect());
        assert_eq!(
            (log.tag(first), log.tag(retry)),
            (Tenure::INITIAL, T1_SECOND)
        );
        assert_eq!(ended.cause, Some(VisibilityCause::Expiry));
        assert_eq!(log.tag(ended), T1_SECOND);
        assert!(lookup.responded < ended.responded);
        let cover = (rows.iter()).find(|row| row.kind == ActionKind::Invalidate);
        assert_eq!(cover.is_some(), covered);
        if let Some(cover) = cover {
            assert_eq!(cover.covers, Some(Cover::Range { lo: 2, hi: 2 }));
            assert!(cover.pending_effect() && !cover.evidence.is_recovery());
            assert!(lookup.responded < cover.invoked && cover.custody_end < ended.responded);
            assert_eq!(log.tag(cover), T1_SECOND);
        }
        let eviction = (rows.iter()).find(|row| row.kind == ActionKind::Evict);
        assert_eq!(eviction.is_some(), evicted);
        if let Some(eviction) = eviction {
            assert!(eviction.records_event() && !eviction.evidence.is_recovery());
            assert_eq!((eviction.key(), eviction.label), (Some(K), Some(A)));
            assert_eq!(log.tag(eviction), T1_THIRD);
        }
        (served, hit)
    };
    let mut unexpected = Vec::new();
    for (covered, evicted) in [(true, true), (false, true), (false, false)] {
        let (served, hit) = beside(covered, evicted);
        if !revived_at(&served, hit) {
            unexpected.push(format!("{covered} {evicted}: {:?}", check(&served)));
        }
    }
    let landing = check(&beside(true, false).0);
    if !matches!(landing, Verdict::Pass(_)) {
        unexpected.push(format!(
            "a cover that may land beside the retry: {landing:?}"
        ));
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Covered {
    PendingAcrossTheRestore,
    AcknowledgedAcrossTheRestore,
    PendingAheadOfTheRestore,
    Never,
    PendingAcrossARestoreAheadOfTheEnd,
}

fn retried_beside_a_cover_across_a_restore(covered: Covered) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let close = |s: &mut Script, cover: Option<Open>| match cover {
        Some(cover) if covered == Covered::AcknowledgedAcrossTheRestore => {
            s.close(cover, Some(Outcome::Acknowledged));
        }
        Some(cover) => {
            s.close_custody(cover, timed_out);
        }
        None => {}
    };
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, Some(1));
    first.set_version(1);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    let mut retry = s.begin_publish(K, A, BODY, Some(3));
    retry.set_version(2);
    s.close_custody(retry, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let mut cover = (covered != Covered::Never).then(|| {
        let mut cover = s.begin_invalidate(K);
        cover.set_covers(Cover::Range { lo: 2, hi: 2 });
        cover
    });
    let ahead = covered == Covered::PendingAcrossARestoreAheadOfTheEnd;
    if ahead {
        s.restore(K, A, OTHER_CUT);
    }
    s.ended(K, A, VisibilityCause::Expiry);
    if covered == Covered::PendingAheadOfTheRestore {
        close(&mut s, cover.take());
    }
    if !ahead {
        s.restore(K, A, OTHER_CUT);
    }
    close(&mut s, cover);
    (s.finish(), hit)
}

/// A cover excuses a visibility end by expiry ahead of the retry's deadline only by taking effect before the
/// end, and a restore selects its label uncovered.
#[test]
fn a_cover_open_around_a_restore_behind_the_expiry_end_excuses_no_end() {
    let beside = |covered: Covered| {
        let (served, hit) = retried_beside_a_cover_across_a_restore(covered);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let publications: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish)
            .collect();
        let [first, retry] = publications[..] else {
            panic!("the first publication and the retry: {publications:?}");
        };
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        let restore = (rows.iter())
            .find(|row| row.kind == ActionKind::Restore)
            .expect("the restore");
        assert_eq!((first.version, retry.version), (Some(1), Some(2)));
        assert_eq!((retry.deadline, lookup.sample()), (Some(3), Some(1)));
        assert!(first.pending_effect() && retry.pending_effect());
        assert_eq!(
            (log.tag(first), log.tag(retry)),
            (Tenure::INITIAL, T1_SECOND)
        );
        assert_eq!(ended.cause, Some(VisibilityCause::Expiry));
        assert_eq!((log.tag(ended), log.tag(restore)), (T1_SECOND, T1_SECOND));
        assert_eq!((restore.key(), restore.label), (Some(K), Some(A)));
        assert!(restore.records_event() && restore.cut == Some(OTHER_CUT));
        assert!(lookup.responded < ended.responded && lookup.responded < restore.responded);
        assert_eq!(
            restore.responded < ended.responded,
            covered == Covered::PendingAcrossARestoreAheadOfTheEnd,
            "{covered:?}"
        );
        let cover = (rows.iter()).find(|row| row.kind == ActionKind::Invalidate);
        assert_eq!(cover.is_some(), covered != Covered::Never);
        if let Some(cover) = cover {
            assert_eq!(cover.covers, Some(Cover::Range { lo: 2, hi: 2 }));
            assert!(!cover.evidence.is_recovery());
            assert_eq!(log.tag(cover), T1_SECOND);
            assert!(lookup.responded < cover.invoked && cover.invoked < ended.responded);
            let acknowledged = covered == Covered::AcknowledgedAcrossTheRestore;
            assert_eq!(cover.outcome == Some(Outcome::Acknowledged), acknowledged);
            assert_eq!(cover.pending_effect(), !acknowledged, "{covered:?}");
            let window = cover.interval().1;
            assert!(ended.interval().1 < window, "{covered:?}");
            assert_eq!(
                restore.interval().1 < window,
                covered != Covered::PendingAheadOfTheRestore,
                "{covered:?}"
            );
        }
        (served, hit)
    };
    let mut unexpected = Vec::new();
    for covered in [
        Covered::PendingAcrossTheRestore,
        Covered::AcknowledgedAcrossTheRestore,
        Covered::PendingAheadOfTheRestore,
        Covered::Never,
    ] {
        let (served, hit) = beside(covered);
        if !revived_at(&served, hit) {
            unexpected.push(format!("{covered:?}: {:?}", check(&served)));
        }
    }
    let (landing, _) = beside(Covered::PendingAcrossARestoreAheadOfTheEnd);
    if !restored_what_landed_above(&landing) {
        unexpected.push(format!(
            "a cover that may land behind the restore: {:?}",
            check(&landing)
        ));
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[test]
fn a_use_behind_the_hit_that_the_retrys_deadline_contradicts_leaves_the_hit_unexplained() {
    let mut unexpected = Vec::new();
    for (later, sample) in [(Outcome::Expired, 2), (HIT, 3)] {
        let (served, hit) = retried_ahead_of_two_lookups(later, sample);
        let rows = served.rows();
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's publication");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the cold hit");
        let used = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Lookup)
            .expect("the later lookup");
        assert_eq!((retry.deadline, lookup.sample()), (Some(3), Some(1)));
        assert!(retry.custody_end < lookup.invoked && lookup.responded < used.invoked);
        assert_eq!((used.outcome, used.sample()), (Some(later), Some(sample)));
        if !revived_at(&served, hit) {
            unexpected.push(format!("{later:?} {sample}: {:?}", check(&served)));
        }
    }
    for (later, sample) in [(Outcome::Expired, 3), (HIT, 2)] {
        let agreed = check(&retried_ahead_of_two_lookups(later, sample).0);
        if !matches!(agreed, Verdict::Pass(_)) {
            unexpected.push(format!("{later:?} {sample}: {agreed:?}"));
        }
    }
    for early in [Ended::Alone, Ended::BehindAMiss(2), Ended::AheadOfAMiss(3)] {
        let (served, hit) = retried_ahead_of_an_expiry_end(early);
        let rows = served.rows();
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's publication");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the cold hit");
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        assert_eq!((retry.deadline, lookup.sample()), (Some(3), Some(1)));
        assert_eq!(ended.cause, Some(VisibilityCause::Expiry));
        assert!(lookup.responded < ended.responded && ended.records_event());
        if !revived_at(&served, hit) {
            unexpected.push(format!("{early:?}: {:?}", check(&served)));
        }
    }
    for legal in [
        Ended::BehindAMiss(3),
        Ended::BehindAnEviction,
        Ended::BehindAnInvalidation,
    ] {
        let reached = check(&retried_ahead_of_an_expiry_end(legal).0);
        if !matches!(reached, Verdict::Pass(_)) {
            unexpected.push(format!("{legal:?}: {reached:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restored {
    BehindTheEviction,
    AheadOfTheEviction,
    InsideTheEviction,
    BehindTheEnd,
    AheadOfASecondEviction,
}

fn evicted_ahead_of_an_expiry_end(restored: Restored) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, Some(1));
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    let second = s.begin_publish(K, A, BODY, Some(3));
    s.close_custody(second, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    match restored {
        Restored::BehindTheEviction | Restored::AheadOfASecondEviction => {
            s.evict(K, A);
            s.restore(K, A, OTHER_CUT);
            if restored == Restored::AheadOfASecondEviction {
                s.evict(K, A);
            }
        }
        Restored::AheadOfTheEviction => {
            s.restore(K, A, OTHER_CUT);
            s.evict(K, A);
        }
        Restored::InsideTheEviction => {
            let eviction = s.begin_evict(K, A);
            s.restore(K, A, OTHER_CUT);
            s.close(eviction, None);
        }
        Restored::BehindTheEnd => s.evict(K, A),
    }
    s.ended(K, A, VisibilityCause::Expiry);
    if restored == Restored::BehindTheEnd {
        s.restore(K, A, OTHER_CUT);
    }
    (s.finish(), hit)
}

#[test]
fn a_restore_behind_the_removal_leaves_an_expiry_end_ahead_of_the_deadline_unexcused() {
    let restored = |restored: Restored| {
        let (served, hit) = evicted_ahead_of_an_expiry_end(restored);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the warm tenure's retry");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        let evictions: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Evict)
            .collect();
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore)
            .collect();
        let [restore] = restores[..] else {
            panic!("one restore in the retry's tenure: {restores:?}");
        };
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        let eviction = evictions[0];
        assert_eq!((retry.deadline, lookup.sample()), (Some(3), Some(1)));
        assert!(retry.pending_effect() && retry.custody_end < lookup.invoked);
        assert_eq!(ended.cause, Some(VisibilityCause::Expiry));
        assert_eq!((restore.cut, ended.sample()), (Some(OTHER_CUT), None));
        for row in [retry, lookup, eviction, restore, ended] {
            assert_eq!(log.tag(row), T1_SECOND, "{restored:?}");
            assert!(!row.evidence.is_recovery(), "{restored:?}");
        }
        assert!(lookup.responded < restore.responded && lookup.responded < eviction.responded);
        assert!(eviction.responded < ended.responded, "{restored:?}");
        assert_eq!(
            evictions.len(),
            1 + usize::from(restored == Restored::AheadOfASecondEviction),
            "{restored:?}"
        );
        assert_eq!(
            eviction.responded < restore.responded && restore.responded < ended.responded,
            matches!(
                restored,
                Restored::BehindTheEviction | Restored::AheadOfASecondEviction
            ),
            "{restored:?}"
        );
        if restored == Restored::InsideTheEviction {
            assert!(eviction.invoked.is_some() && eviction.invoked < restore.responded);
        }
        if let [_, again] = evictions[..] {
            assert!(restore.responded < again.responded && again.responded < ended.responded);
        }
        (served, hit)
    };
    let mut unexpected = Vec::new();
    let (served, hit) = restored(Restored::BehindTheEviction);
    if !revived_at(&served, hit) {
        unexpected.push(format!("BehindTheEviction: {:?}", check(&served)));
    }
    for explained in [
        Restored::AheadOfTheEviction,
        Restored::InsideTheEviction,
        Restored::BehindTheEnd,
        Restored::AheadOfASecondEviction,
    ] {
        let (served, _) = restored(explained);
        if !restored_what_landed_above(&served) {
            unexpected.push(format!("{explained:?}: {:?}", check(&served)));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Later {
    Uncovered,
    Covered(u64),
    CoveredBehindTheUse,
}

fn retried_ahead_of_a_later_use(later: Later, evicted: bool) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let invalidate = |s: &mut Script, version: u64| {
        let mut open = s.begin_invalidate(K);
        open.set_covers(Cover::Range {
            lo: version,
            hi: version,
        });
        s.close(open, Some(Outcome::Acknowledged));
    };
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, Some(1));
    first.set_version(1);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let mut second = s.begin_publish(K, A, BODY, Some(3));
    second.set_version(2);
    s.close_custody(second, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    if let Later::Covered(version) = later {
        invalidate(&mut s, version);
    }
    if evicted {
        s.evict(K, A);
    } else {
        let open = s.begin_lookup(K, ClockSample::Seconds(3));
        s.end_lookup(open, Outcome::Expired, Some(A));
    }
    if later == Later::CoveredBehindTheUse {
        invalidate(&mut s, 2);
    }
    (s.finish(), hit)
}

#[test]
fn a_cover_ahead_of_a_later_use_that_selects_the_label_leaves_the_hit_unexplained() {
    let mut unexpected = Vec::new();
    for evicted in [false, true] {
        let (served, hit) = retried_ahead_of_a_later_use(Later::Covered(2), evicted);
        let rows = served.rows();
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's publication");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the cold hit");
        let invalidation = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the invalidation");
        let used = (rows.iter())
            .rfind(|row| matches!(row.kind, ActionKind::Lookup | ActionKind::Evict))
            .expect("the later use");
        assert_eq!((retry.version, retry.deadline), (Some(2), Some(3)));
        assert_eq!(lookup.sample(), Some(1));
        assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
        assert_eq!(invalidation.covers, Some(Cover::Range { lo: 2, hi: 2 }));
        assert!(lookup.responded < invalidation.invoked);
        assert!(invalidation.responded < used.responded && used.records_event());
        if evicted {
            assert_eq!(used.kind, ActionKind::Evict);
        } else {
            assert!(invalidation.responded < used.invoked);
            assert_eq!(
                (used.outcome, used.sample()),
                (Some(Outcome::Expired), Some(3))
            );
        }
        if !revived_at(&served, hit) {
            unexpected.push(format!("{evicted}: {:?}", check(&served)));
        }
        for later in [
            Later::Uncovered,
            Later::Covered(1),
            Later::Covered(3),
            Later::CoveredBehindTheUse,
        ] {
            let (served, _) = retried_ahead_of_a_later_use(later, evicted);
            let covers: Vec<_> = (served.rows().iter())
                .filter(|row| row.kind == ActionKind::Invalidate)
                .collect();
            assert_eq!(covers.len(), usize::from(later != Later::Uncovered));
            if later == Later::CoveredBehindTheUse {
                let used = (served.rows().iter())
                    .rfind(|row| matches!(row.kind, ActionKind::Lookup | ActionKind::Evict))
                    .expect("the later use");
                assert_eq!(covers[0].covers, Some(Cover::Range { lo: 2, hi: 2 }));
                assert!(used.responded < covers[0].invoked);
            }
            let agreed = check(&served);
            if !matches!(agreed, Verdict::Pass(_)) {
                unexpected.push(format!("{evicted} {later:?}: {agreed:?}"));
            }
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

/// The retry publishes `A` at version 2. `AnotherVersion` leaves that version uncovered, `BehindTheHit` covers
/// it after the hit responds, and `TimedOut` is an invalidation whose landing is unknown. Each other variant is
/// an acknowledged invalidation that covers version 2 before the hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Covering {
    BehindTheRetry,
    AheadOfTheRetry,
    InTheFirstTenure,
    AnotherVersion,
    BehindTheHit,
    TimedOut,
}

fn retried_under_a_cover(covering: Covering) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let invalidate = |s: &mut Script| {
        let mut open = s.begin_invalidate(K);
        open.set_covers(match covering {
            Covering::AnotherVersion => Cover::Range { lo: 3, hi: 3 },
            _ => Cover::Range { lo: 2, hi: 2 },
        });
        if covering == Covering::TimedOut {
            s.close_custody(open, timed_out);
        } else {
            s.close(open, Some(Outcome::Acknowledged));
        }
    };
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, None);
    first.set_version(1);
    s.close_custody(first, timed_out);
    if covering == Covering::InTheFirstTenure {
        invalidate(&mut s);
    }
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    if covering == Covering::AheadOfTheRetry {
        invalidate(&mut s);
    }
    let mut second = s.begin_publish(K, A, BODY, None);
    second.set_version(2);
    s.close_custody(second, timed_out);
    let behind = !matches!(
        covering,
        Covering::AheadOfTheRetry | Covering::InTheFirstTenure | Covering::BehindTheHit
    );
    if behind {
        invalidate(&mut s);
    }
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    if covering == Covering::BehindTheHit {
        invalidate(&mut s);
    }
    (s.finish(), hit)
}

/// An acknowledged invalidation that covers version 2 before the hit makes that version ineligible at the hit,
/// whether the retry lands before the invalidation or after it, so the retry cannot account for the hit on
/// `(K, A)`.
#[test]
fn a_retry_whose_version_an_acknowledged_invalidation_covers_before_the_hit_leaves_it_unexplained()
{
    let mut unexpected = Vec::new();
    for covering in [
        Covering::BehindTheRetry,
        Covering::AheadOfTheRetry,
        Covering::InTheFirstTenure,
    ] {
        let (served, hit) = retried_under_a_cover(covering);
        let retry = (served.rows().iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's publication");
        let invalidation = (served.rows().iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the invalidation");
        let lookup = (served.rows().iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the cold hit");
        assert_eq!(retry.version, Some(2), "{covering:?}");
        assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
        assert!(
            invalidation
                .covers
                .is_some_and(|cover| cover.contains(retry.version))
        );
        assert!(invalidation.responded < lookup.invoked, "{covering:?}");
        assert!(!invalidation.evidence.is_recovery(), "{covering:?}");
        if !revived_at(&served, hit) {
            unexpected.push(format!("{covering:?}: {:?}", check(&served)));
        }
    }
    for covering in [
        Covering::AnotherVersion,
        Covering::BehindTheHit,
        Covering::TimedOut,
    ] {
        let explained = check(&retried_under_a_cover(covering).0);
        if !matches!(explained, Verdict::Pass(_)) {
            unexpected.push(format!("{covering:?}: {explained:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

fn retried_inside_the_hit(cover: Cover, across: bool) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, None);
    first.set_version(1);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let mut covering = s.begin_invalidate(K);
    covering.set_covers(cover);
    let mut covering = Some(covering);
    if !across {
        let ahead = covering.take().expect("the open invalidation");
        s.close(ahead, Some(Outcome::Acknowledged));
    }
    let mut second = s.begin_publish(K, A, BODY, None);
    second.set_version(2);
    s.close_custody(second, timed_out);
    if let Some(spanning) = covering {
        s.close(spanning, Some(Outcome::Acknowledged));
    }
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn a_cover_ahead_of_the_retry_in_every_legal_order_leaves_an_overlapping_hit_unexplained() {
    let mut unexpected = Vec::new();
    for cover in [Cover::Range { lo: 2, hi: 2 }, Cover::All] {
        let (served, hit) = retried_inside_the_hit(cover, false);
        let rows = served.rows();
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the cold hit");
        let invalidation = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the invalidation");
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's publication");
        let fill = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Fill)
            .expect("the cold tenure's fill");
        assert_eq!(fill.op, retry.op);
        assert!(lookup.invoked < invalidation.invoked && invalidation.responded < fill.invoked);
        assert!(retry.custody_end < lookup.responded);
        assert_eq!(invalidation.sample(), None);
        assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
        assert_eq!((retry.version, invalidation.covers), (Some(2), Some(cover)));
        if !revived_at(&served, hit) {
            unexpected.push(format!("{cover:?}: {:?}", check(&served)));
        }
    }
    let uncovered = check(&retried_inside_the_hit(Cover::Range { lo: 3, hi: 3 }, false).0);
    if !matches!(uncovered, Verdict::Pass(_)) {
        unexpected.push(format!("another version: {uncovered:?}"));
    }
    let (spanning, _) = retried_inside_the_hit(Cover::Range { lo: 2, hi: 2 }, true);
    let rows = spanning.rows();
    let invalidation = (rows.iter())
        .find(|row| row.kind == ActionKind::Invalidate)
        .expect("the invalidation");
    let retry = (rows.iter())
        .rfind(|row| row.kind == ActionKind::Publish)
        .expect("the cold tenure's publication");
    let fill = (rows.iter())
        .rfind(|row| row.kind == ActionKind::Fill)
        .expect("the cold tenure's fill");
    assert!(invalidation.invoked < fill.invoked && retry.custody_end < invalidation.responded);
    let unordered = check(&spanning);
    if !matches!(unordered, Verdict::Pass(_)) {
        unexpected.push(format!("across the retry: {unordered:?}"));
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spanning {
    Nothing,
    TheFillAndTheRetry,
    TheRetry,
}

fn captured_behind_an_unversioned_invalidation(spanning: Spanning) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, None);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let across = (spanning == Spanning::TheFillAndTheRetry).then(|| s.begin_invalidate(K));
    let filled = s.fill(K, A, BODY);
    let behind = (spanning == Spanning::TheRetry).then(|| s.begin_invalidate(K));
    let earlier = s.open(filled, ActionKind::Publish, K, Some(A));
    s.close_custody(earlier, timed_out);
    let covering = (across.or(behind)).unwrap_or_else(|| s.begin_invalidate(K));
    s.close(covering, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    let later = s.begin_publish(K, A, BODY, None);
    s.close_custody(later, timed_out);
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn an_unversioned_invalidation_between_a_retry_and_the_capture_leaves_the_capture_unvouched() {
    let (served, hit) = captured_behind_an_unversioned_invalidation(Spanning::Nothing);
    let rows = served.rows();
    let retries: Vec<_> = (rows.iter())
        .filter(|row| row.kind == ActionKind::Publish)
        .skip(1)
        .collect();
    let [earlier, later] = retries[..] else {
        panic!("two retries behind the drop: {retries:?}");
    };
    let invalidation = (rows.iter())
        .find(|row| row.kind == ActionKind::Invalidate)
        .expect("the invalidation");
    let capture = (rows.iter())
        .rfind(|row| row.kind == ActionKind::Captured)
        .expect("the capture behind the drop");
    let refill = (rows.iter())
        .rfind(|row| row.kind == ActionKind::Fill)
        .expect("the second retry's fill");
    assert_eq!(refill.op, later.op);
    assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
    assert_eq!(invalidation.covers, None);
    assert!(!invalidation.evidence.is_recovery());
    assert!(earlier.custody_end < invalidation.invoked);
    assert!(invalidation.responded < capture.responded && capture.responded < refill.invoked);
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let (spanning, _) = captured_behind_an_unversioned_invalidation(Spanning::TheFillAndTheRetry);
    let rows = spanning.rows();
    let invalidation = (rows.iter())
        .find(|row| row.kind == ActionKind::Invalidate)
        .expect("the invalidation");
    let earlier = (rows.iter())
        .filter(|row| row.kind == ActionKind::Publish)
        .nth(1)
        .expect("the first retry");
    let filled = (rows.iter())
        .find(|row| row.kind == ActionKind::Fill && row.op == earlier.op)
        .expect("the first retry's fill");
    assert!(invalidation.invoked < filled.invoked && earlier.custody_end < invalidation.responded);
    let unordered = check(&spanning);
    assert!(matches!(unordered, Verdict::Pass(_)), "{unordered:?}");
}

#[test]
fn an_unversioned_invalidation_behind_the_retrys_fill_leaves_the_capture_unvouched_in_either_order()
{
    let (served, hit) = captured_behind_an_unversioned_invalidation(Spanning::TheRetry);
    let rows = served.rows();
    let retries: Vec<_> = (rows.iter())
        .filter(|row| row.kind == ActionKind::Publish)
        .skip(1)
        .collect();
    let [earlier, later] = retries[..] else {
        panic!("two retries behind the drop: {retries:?}");
    };
    let fill_of = |retry: &super::row::Row| {
        (rows.iter())
            .find(|row| row.kind == ActionKind::Fill && row.op == retry.op)
            .expect("the retry's fill")
    };
    let (filled, refill) = (fill_of(earlier), fill_of(later));
    let invalidation = (rows.iter())
        .find(|row| row.kind == ActionKind::Invalidate)
        .expect("the invalidation");
    let capture = (rows.iter())
        .rfind(|row| row.kind == ActionKind::Captured)
        .expect("the capture behind the drop");
    assert_eq!(filled.outcome, Some(Outcome::Acknowledged));
    assert_eq!(filled.tenure, earlier.tenure);
    assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
    assert_eq!(invalidation.covers, None);
    assert!(filled.responded < invalidation.invoked);
    assert!(invalidation.invoked < earlier.invoked && earlier.custody_end < invalidation.responded);
    assert!(invalidation.responded < capture.responded && capture.responded < refill.invoked);
    assert!(revived_at(&served, hit), "{:?}", check(&served));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unversioned {
    AboveTheLanding,
    Absent,
    BehindTheHit,
    AheadOfTheServedCapture,
}

fn restored_above_an_unversioned_invalidation(unversioned: Unversioned) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, None);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let retry = s.begin_publish(K, A, BODY, None);
    s.close_custody(retry, timed_out);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    if matches!(
        unversioned,
        Unversioned::AboveTheLanding | Unversioned::AheadOfTheServedCapture
    ) {
        s.invalidate(K, Outcome::Acknowledged);
    }
    let later = s.begin_publish(K, A, BODY, None);
    s.close_custody(later, timed_out);
    s.restore(K, A, OTHER_CUT);
    let cut = if unversioned == Unversioned::AheadOfTheServedCapture {
        s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
        THIRD_CUT
    } else {
        OTHER_CUT
    };
    s.activate(RECOVERED, Some(T1_FOURTH), Some(cut));
    s.restore(K, A, cut);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    if unversioned == Unversioned::BehindTheHit {
        s.invalidate(K, Outcome::Acknowledged);
    }
    (s.finish(), hit)
}

#[test]
fn an_unversioned_invalidation_above_the_landing_tenure_leaves_the_capture_unvouched() {
    let above = |unversioned: Unversioned| {
        let (served, hit) = restored_above_an_unversioned_invalidation(unversioned);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let publications: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish)
            .collect();
        let [_, retry, later] = publications[..] else {
            panic!("three publications of the member: {publications:?}");
        };
        let capture = (rows.iter())
            .find(|row| row.kind == ActionKind::Captured && row.cut == Some(OTHER_CUT))
            .expect("the capture behind the drop");
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore)
            .collect();
        let [middle, last] = restores[..] else {
            panic!("a restore in each warm tenure: {restores:?}");
        };
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        let invalidation = (rows.iter()).find(|row| row.kind == ActionKind::Invalidate);
        for publication in &publications {
            assert!(publication.pending_effect() && publication.version.is_none());
            assert_eq!((publication.key(), publication.label), (Some(K), Some(A)));
        }
        assert_eq!((log.tag(retry), log.tag(capture)), (T1_SECOND, T1_SECOND));
        assert!(retry.custody_end < capture.responded, "{unversioned:?}");
        assert_eq!((log.tag(later), log.tag(middle)), (T1_THIRD, T1_THIRD));
        assert!(later.custody_end < middle.responded, "{unversioned:?}");
        assert_eq!((log.tag(last), log.tag(lookup)), (T1_FOURTH, T1_FOURTH));
        assert!(last.responded < lookup.invoked, "{unversioned:?}");
        assert_eq!(
            last.cut,
            Some(if unversioned == Unversioned::AheadOfTheServedCapture {
                THIRD_CUT
            } else {
                OTHER_CUT
            }),
            "{unversioned:?}"
        );
        assert_eq!(
            invalidation.is_some(),
            unversioned != Unversioned::Absent,
            "{unversioned:?}"
        );
        if let Some(invalidation) = invalidation {
            assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
            assert_eq!(invalidation.covers, None, "{unversioned:?}");
            assert!(!invalidation.evidence.is_recovery(), "{unversioned:?}");
            let behind = unversioned == Unversioned::BehindTheHit;
            let landed = if behind { T1_FOURTH } else { T1_THIRD };
            assert_eq!(log.domain(invalidation), landed, "{unversioned:?}");
            assert_eq!(lookup.responded < invalidation.invoked, behind);
            assert_eq!(invalidation.responded < later.invoked, !behind);
        }
        (served, hit)
    };
    let mut unexpected = Vec::new();
    for unvouched in [
        Unversioned::AboveTheLanding,
        Unversioned::AheadOfTheServedCapture,
    ] {
        let (served, _) = above(unvouched);
        if !restored_what_landed_above(&served) {
            unexpected.push(format!("{unvouched:?}: {:?}", check(&served)));
        }
    }
    for vouched in [Unversioned::Absent, Unversioned::BehindTheHit] {
        let held = check(&above(vouched).0);
        if !matches!(held, Verdict::Pass(_)) {
            unexpected.push(format!("{vouched:?}: {held:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Carried {
    AheadOfTheCapture,
    BehindTheCapture,
    AheadOfTheRestore,
    BehindTheRestore,
    BehindTheHit,
    AnotherVersion,
    InsideTheHit,
    InsideTheHitBehindTheRestore,
}

fn carried_under_a_cover(carried: Carried) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let invalidate = |s: &mut Script, at: Carried| {
        let another = carried == Carried::AnotherVersion && at == Carried::BehindTheCapture;
        if at == carried || another {
            let version = if another { 3 } else { 2 };
            let mut open = s.begin_invalidate(K);
            open.set_covers(Cover::Range {
                lo: version,
                hi: version,
            });
            s.close(open, Some(Outcome::Acknowledged));
        }
    };
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, None);
    first.set_version(1);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let mut second = s.begin_publish(K, A, BODY, None);
    second.set_version(2);
    s.close_custody(second, timed_out);
    invalidate(&mut s, Carried::AheadOfTheCapture);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    invalidate(&mut s, Carried::BehindTheCapture);
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    invalidate(&mut s, Carried::AheadOfTheRestore);
    let inside = matches!(
        carried,
        Carried::InsideTheHit | Carried::InsideTheHitBehindTheRestore
    );
    let open = inside.then(|| s.begin_lookup(K, ClockSample::Seconds(1)));
    invalidate(&mut s, Carried::InsideTheHit);
    s.restore(K, A, OTHER_CUT);
    invalidate(&mut s, Carried::BehindTheRestore);
    invalidate(&mut s, Carried::InsideTheHitBehindTheRestore);
    let hit = match open {
        Some(open) => s.end_lookup(open, HIT, Some(A)),
        None => s.lookup(K, HIT, Some(A)),
    };
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    invalidate(&mut s, Carried::BehindTheHit);
    (s.finish(), hit)
}

#[test]
fn a_cover_between_the_carrying_capture_and_the_hit_leaves_the_hit_unexplained() {
    let mut unexpected = Vec::new();
    for carried in [
        Carried::AheadOfTheCapture,
        Carried::BehindTheCapture,
        Carried::AheadOfTheRestore,
        Carried::BehindTheRestore,
    ] {
        let (served, hit) = carried_under_a_cover(carried);
        let rows = served.rows();
        let invalidation = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the invalidation");
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let restore = (rows.iter())
            .find(|row| row.kind == ActionKind::Restore)
            .expect("the restore");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
        assert_eq!(invalidation.covers, Some(Cover::Range { lo: 2, hi: 2 }));
        assert!(invalidation.responded < lookup.invoked, "{carried:?}");
        assert_eq!(
            invalidation.responded < capture.responded,
            carried == Carried::AheadOfTheCapture,
            "{carried:?}"
        );
        assert_eq!(
            restore.responded < invalidation.invoked,
            carried == Carried::BehindTheRestore,
            "{carried:?}"
        );
        if !revived_at(&served, hit) {
            unexpected.push(format!("{carried:?}: {:?}", check(&served)));
        }
    }
    for carried in [Carried::BehindTheHit, Carried::AnotherVersion] {
        let (served, hit) = carried_under_a_cover(carried);
        let rows = served.rows();
        let invalidation = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the invalidation");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        assert_eq!(
            lookup.responded < invalidation.invoked,
            carried == Carried::BehindTheHit,
            "{carried:?}"
        );
        let explained = check(&served);
        if !matches!(explained, Verdict::Pass(_)) {
            unexpected.push(format!("{carried:?}: {explained:?}"));
        }
    }
    for carried in [Carried::InsideTheHit, Carried::InsideTheHitBehindTheRestore] {
        let (served, hit) = carried_under_a_cover(carried);
        let rows = served.rows();
        let invalidation = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the invalidation");
        let restore = (rows.iter())
            .find(|row| row.kind == ActionKind::Restore)
            .expect("the restore");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        let ahead = carried == Carried::InsideTheHit;
        assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
        assert_eq!(invalidation.covers, Some(Cover::Range { lo: 2, hi: 2 }));
        assert!(
            lookup.invoked < invalidation.invoked && invalidation.responded < lookup.responded,
            "{carried:?}"
        );
        assert!(
            lookup.invoked < restore.responded && restore.responded < lookup.responded,
            "{carried:?}"
        );
        assert_eq!(
            invalidation.responded < restore.responded,
            ahead,
            "{carried:?}"
        );
        let explained = check(&served);
        let expected = if ahead {
            revived_at(&served, hit)
        } else {
            matches!(explained, Verdict::Pass(_))
        };
        if !expected {
            unexpected.push(format!("{carried:?}: {explained:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Twice {
    Covered,
    CoveredBehindTheSecondRestore,
    AnotherVersion,
    RemovedInsideTheHit,
}

fn restored_twice_under_a_cover(evicted: bool, twice: Twice) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let invalidate = |s: &mut Script, version: u64| {
        let mut open = s.begin_invalidate(K);
        open.set_covers(Cover::Range {
            lo: version,
            hi: version,
        });
        s.close(open, Some(Outcome::Acknowledged));
    };
    let remove = |s: &mut Script| {
        if evicted {
            s.evict(K, A);
        } else {
            s.expire(K, A, 1);
        }
    };
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, None);
    first.set_version(1);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let mut second = s.begin_publish(K, A, BODY, None);
    second.set_version(2);
    s.close_custody(second, timed_out);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let inside = twice == Twice::RemovedInsideTheHit;
    if !inside {
        remove(&mut s);
    }
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    if inside {
        remove(&mut s);
    }
    match twice {
        Twice::Covered | Twice::RemovedInsideTheHit => invalidate(&mut s, 2),
        Twice::AnotherVersion => invalidate(&mut s, 3),
        Twice::CoveredBehindTheSecondRestore => {}
    }
    if !inside {
        s.restore(K, A, OTHER_CUT);
    }
    if twice == Twice::CoveredBehindTheSecondRestore {
        invalidate(&mut s, 2);
    }
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn a_cover_ahead_of_the_only_restore_the_hit_can_follow_leaves_the_hit_unexplained() {
    let mut unexpected = Vec::new();
    for evicted in [false, true] {
        let (served, hit) = restored_twice_under_a_cover(evicted, Twice::Covered);
        let rows = served.rows();
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore)
            .collect();
        let [first, second] = restores[..] else {
            panic!("two restores in the hit's tenure: {restores:?}");
        };
        let removal = (rows.iter())
            .find(|row| matches!(row.kind, ActionKind::Evict | ActionKind::Expire))
            .expect("the removal");
        let invalidation = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the invalidation");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        assert!(!removal.evidence.is_recovery() && removal.records_event());
        assert!(first.responded < removal.responded && removal.responded < lookup.invoked);
        assert!(lookup.invoked < invalidation.invoked);
        assert!(invalidation.responded < second.responded && second.responded < lookup.responded);
        assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
        assert_eq!(invalidation.covers, Some(Cover::Range { lo: 2, hi: 2 }));
        if !revived_at(&served, hit) {
            unexpected.push(format!("{evicted}: {:?}", check(&served)));
        }
        for twice in [
            Twice::CoveredBehindTheSecondRestore,
            Twice::AnotherVersion,
            Twice::RemovedInsideTheHit,
        ] {
            let (served, hit) = restored_twice_under_a_cover(evicted, twice);
            let rows = served.rows();
            let removal = (rows.iter())
                .find(|row| matches!(row.kind, ActionKind::Evict | ActionKind::Expire))
                .expect("the removal");
            let lookup = (rows.iter())
                .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
                .expect("the hit");
            assert_eq!(
                lookup.invoked < removal.responded,
                twice == Twice::RemovedInsideTheHit,
                "{twice:?}"
            );
            let restores = (rows.iter())
                .filter(|row| row.kind == ActionKind::Restore)
                .count();
            let expected = if twice == Twice::RemovedInsideTheHit {
                1
            } else {
                2
            };
            assert_eq!(restores, expected, "{twice:?}");
            let explained = check(&served);
            if !matches!(explained, Verdict::Pass(_)) {
                unexpected.push(format!("{evicted} {twice:?}: {explained:?}"));
            }
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Above {
    RestoredBehindTheCover,
    RestoredAheadOfTheCover,
    EvictedBehindTheCover,
    EvictedAheadOfTheCover,
    EvictedBehindAnotherVersion,
}

fn used_above_the_landing(above: Above) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let cover = |s: &mut Script, version: u64| {
        let mut open = s.begin_invalidate(K);
        open.set_covers(Cover::Range {
            lo: version,
            hi: version,
        });
        s.close(open, Some(Outcome::Acknowledged));
    };
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, None);
    first.set_version(1);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let mut second = s.begin_publish(K, A, BODY, None);
    second.set_version(2);
    s.close_custody(second, timed_out);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let hit = match above {
        Above::RestoredBehindTheCover | Above::RestoredAheadOfTheCover => {
            let open = s.begin_lookup(K, ClockSample::Seconds(1));
            if above == Above::RestoredBehindTheCover {
                cover(&mut s, 2);
            }
            s.restore(K, A, OTHER_CUT);
            if above == Above::RestoredAheadOfTheCover {
                cover(&mut s, 2);
            }
            s.end_lookup(open, HIT, Some(A))
        }
        _ => s.lookup(K, HIT, Some(A)),
    };
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    match above {
        Above::EvictedBehindTheCover => {
            cover(&mut s, 2);
            s.evict(K, A);
        }
        Above::EvictedBehindAnotherVersion => {
            cover(&mut s, 3);
            s.evict(K, A);
        }
        Above::EvictedAheadOfTheCover => {
            s.evict(K, A);
            cover(&mut s, 2);
        }
        Above::RestoredBehindTheCover | Above::RestoredAheadOfTheCover => {}
    }
    (s.finish(), hit)
}

#[test]
fn a_cover_ahead_of_a_use_above_the_landing_tenure_leaves_the_hit_unexplained() {
    let mut unexpected = Vec::new();
    for above in [Above::RestoredBehindTheCover, Above::EvictedBehindTheCover] {
        let (served, hit) = used_above_the_landing(above);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's publication");
        let invalidation = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the invalidation");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        let used = (rows.iter())
            .rfind(|row| matches!(row.kind, ActionKind::Restore | ActionKind::Evict))
            .expect("the use behind the cover");
        assert_eq!(retry.version, Some(2), "{above:?}");
        assert_eq!((log.tag(retry), log.tag(used)), (T1_SECOND, T1_THIRD));
        assert_eq!(log.tag(invalidation), T1_THIRD, "{above:?}");
        assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
        assert_eq!(invalidation.covers, Some(Cover::Range { lo: 2, hi: 2 }));
        assert!(invalidation.responded < used.responded && used.records_event());
        let restores = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore)
            .count();
        let removals = (rows.iter())
            .filter(|row| matches!(row.kind, ActionKind::Evict | ActionKind::Expire))
            .count();
        if above == Above::RestoredBehindTheCover {
            assert_eq!((restores, removals), (2, 0));
            assert!(lookup.invoked < invalidation.invoked && used.responded < lookup.responded);
        } else {
            assert_eq!((restores, removals), (1, 1));
            assert!(lookup.responded < invalidation.invoked);
        }
        if !revived_at(&served, hit) {
            unexpected.push(format!("{above:?}: {:?}", check(&served)));
        }
    }
    for above in [
        Above::RestoredAheadOfTheCover,
        Above::EvictedAheadOfTheCover,
        Above::EvictedBehindAnotherVersion,
    ] {
        let (served, _) = used_above_the_landing(above);
        let rows = served.rows();
        let invalidation = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the invalidation");
        let used = (rows.iter())
            .rfind(|row| matches!(row.kind, ActionKind::Restore | ActionKind::Evict))
            .expect("the use beside the cover");
        assert_eq!(
            invalidation.responded < used.responded,
            above == Above::EvictedBehindAnotherVersion,
            "{above:?}"
        );
        let explained = check(&served);
        if !matches!(explained, Verdict::Pass(_)) {
            unexpected.push(format!("{above:?}: {explained:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

/// The expiry overlaps the capture behind the drop in real time. With `sampled`, a miss that samples a later
/// second than the expiry responds before the capture, so the tenure's clock orders the expiry before the capture.
fn captured_across_an_expiry(sampled: bool) -> (History, OpId) {
    let mut s = Script::new();
    let pending = s.begin_publish(K, A, BODY, None);
    s.close_custody(pending, Outcome::NoInformation(NoInformation::TimedOut));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    let expiry = s.begin_expire(K, A, 1);
    if sampled {
        let miss = s.begin_lookup(K, ClockSample::Seconds(2));
        s.end_lookup(miss, MISSING, None);
    }
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.close(expiry, None);
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

/// A removal ends the capturing tenure's hold when every legal order places it before the capture. An expiry
/// the tenure's clock orders before the capture ends the hold although its response follows the capture.
#[test]
fn a_removal_the_tenures_clock_orders_ahead_of_an_overlapping_capture_ends_the_hold() {
    let (served, hit) = captured_across_an_expiry(true);
    let capture = (served.rows().iter())
        .rfind(|row| row.kind == ActionKind::Captured)
        .expect("the capture behind the drop");
    let expiry = (served.rows().iter())
        .find(|row| row.kind == ActionKind::Expire)
        .expect("the expiry");
    let miss = (served.rows().iter())
        .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING))
        .expect("the miss");
    assert!(expiry.invoked < capture.responded && capture.responded < expiry.responded);
    assert!(expiry.invoked < miss.invoked && miss.responded < capture.responded);
    assert_eq!((expiry.sample(), miss.sample()), (Some(1), Some(2)));
    assert!(!expiry.evidence.is_recovery() && expiry.records_event());
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let unordered = check(&captured_across_an_expiry(false).0);
    assert!(matches!(unordered, Verdict::Pass(_)), "{unordered:?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Again {
    No,
    AheadOfTheMiss,
    BehindTheMiss,
}

/// The expiry overlaps the capture, and a miss that samples a later second responds before the capture, so the
/// tenure's clock orders the expiry before the capture. A second restore behind the miss follows the expiry in
/// every legal order. A second restore ahead of the miss overlaps the expiry; either can precede the other in a
/// legal order.
fn captured_across_an_expiry_of_a_restored_member(again: Again) -> (History, OpId) {
    restored_across_an_expiry(true, again)
}

fn restored_across_an_expiry(first: bool, again: Again) -> (History, OpId) {
    let mut s = Script::new();
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    if first {
        s.restore(K, A, OTHER_CUT);
    }
    let expiry = s.begin_expire(K, A, 1);
    if again == Again::AheadOfTheMiss {
        s.restore(K, A, OTHER_CUT);
    }
    let miss = s.begin_lookup(K, ClockSample::Seconds(2));
    s.end_lookup(miss, MISSING, None);
    if again == Again::BehindTheMiss {
        s.restore(K, A, OTHER_CUT);
    }
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.close(expiry, None);
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

/// A removal that every legal order places before a hold leaves that hold standing at the capture.
#[test]
fn a_hold_the_tenures_clock_orders_behind_the_removal_stands_at_the_capture() {
    let (served, hit) = captured_across_an_expiry_of_a_restored_member(Again::No);
    let expiry = (served.rows().iter())
        .find(|row| row.kind == ActionKind::Expire)
        .expect("the expiry");
    let capture = (served.rows().iter())
        .rfind(|row| row.kind == ActionKind::Captured)
        .expect("the capture behind the drop");
    assert!(expiry.invoked < capture.responded && capture.responded < expiry.responded);
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let (again, _) = captured_across_an_expiry_of_a_restored_member(Again::BehindTheMiss);
    let restore = (again.rows().iter())
        .filter(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
        .nth(1)
        .expect("the second restore");
    let expiry = (again.rows().iter())
        .find(|row| row.kind == ActionKind::Expire)
        .expect("the expiry");
    let miss = (again.rows().iter())
        .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING))
        .expect("the miss");
    assert!(expiry.invoked < restore.responded && restore.responded < expiry.responded);
    assert!(miss.responded < restore.responded);
    assert_eq!((expiry.sample(), miss.sample()), (Some(1), Some(2)));
    let held = check(&again);
    assert!(matches!(held, Verdict::Pass(_)), "{held:?}");
    let (unordered, _) = captured_across_an_expiry_of_a_restored_member(Again::AheadOfTheMiss);
    let restore = (unordered.rows().iter())
        .filter(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
        .nth(1)
        .expect("the second restore");
    let expiry = (unordered.rows().iter())
        .find(|row| row.kind == ActionKind::Expire)
        .expect("the expiry");
    let miss = (unordered.rows().iter())
        .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING))
        .expect("the miss");
    assert!(expiry.invoked < restore.responded && restore.responded < miss.invoked);
    assert_eq!((expiry.sample(), miss.sample()), (Some(1), Some(2)));
    let held = check(&unordered);
    assert!(matches!(held, Verdict::Pass(_)), "{held:?}");
}

fn restored_inside_an_expiry_behind_a_retry(deadline: Option<u64>, used: bool) -> (History, OpId) {
    restored_inside_an_expiry_behind_a_covered_retry(deadline, used, None)
}

fn restored_inside_an_expiry_behind_a_covered_retry(
    deadline: Option<u64>,
    used: bool,
    cover: Option<u64>,
) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, Some(1));
    if cover.is_some() {
        first.set_version(1);
    }
    s.close_custody(first, timed_out);
    if used {
        let open = s.begin_lookup(K, ClockSample::Seconds(0));
        let early = s.end_lookup(open, HIT, Some(A));
        s.deliver(early, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    }
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    if let Some(deadline) = deadline {
        let mut retry = s.begin_publish(K, A, BODY, Some(deadline));
        if cover.is_some() {
            retry.set_version(2);
        }
        s.close_custody(retry, timed_out);
    }
    let expiry = s.begin_expire(K, A, 1);
    s.restore(K, A, OTHER_CUT);
    s.close(expiry, None);
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    if let Some(version) = cover {
        let mut open = s.begin_invalidate(K);
        open.set_covers(Cover::Range {
            lo: version,
            hi: version,
        });
        s.close(open, Some(Outcome::Acknowledged));
    }
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn a_removal_ends_the_hold_of_the_only_restore_that_can_supply_it() {
    let (served, hit) = restored_across_an_expiry(false, Again::AheadOfTheMiss);
    let rows = served.rows();
    let restores: Vec<_> = (rows.iter())
        .filter(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
        .collect();
    let [restore] = restores[..] else {
        panic!("one restore in the capturing tenure: {restores:?}");
    };
    let expiry = (rows.iter())
        .find(|row| row.kind == ActionKind::Expire)
        .expect("the expiry");
    let miss = (rows.iter())
        .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING))
        .expect("the miss");
    let capture = (rows.iter())
        .rfind(|row| row.kind == ActionKind::Captured)
        .expect("the capture behind the drop");
    assert!(expiry.invoked < restore.responded && restore.responded < miss.invoked);
    assert!(miss.responded < capture.responded && capture.responded < expiry.responded);
    assert_eq!((expiry.sample(), miss.sample()), (Some(1), Some(2)));
    assert!(!expiry.evidence.is_recovery() && expiry.records_event());
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let (behind, _) = restored_across_an_expiry(false, Again::BehindTheMiss);
    let restore = (behind.rows().iter())
        .find(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
        .expect("the restore");
    let miss = (behind.rows().iter())
        .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING))
        .expect("the miss");
    assert!(miss.responded < restore.responded);
    let held = check(&behind);
    assert!(matches!(held, Verdict::Pass(_)), "{held:?}");
    let mut unexpected = Vec::new();
    for (deadline, used) in [
        (None, false),
        (Some(9), false),
        (Some(1), true),
        (Some(1), false),
        (Some(0), false),
    ] {
        let (served, hit) = restored_inside_an_expiry_behind_a_retry(deadline, used);
        let rows = served.rows();
        let expiry = (rows.iter())
            .find(|row| row.kind == ActionKind::Expire)
            .expect("the expiry");
        let restore = (rows.iter())
            .find(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
            .expect("the restore");
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let retry = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish)
            .nth(1);
        assert!(expiry.invoked < restore.responded && restore.responded < expiry.responded);
        assert!(expiry.responded < capture.responded);
        assert_eq!(expiry.sample(), Some(1));
        assert_eq!(retry.map(|retry| retry.deadline), deadline.map(Some));
        assert!(retry.is_none_or(|retry| retry.custody_end < expiry.invoked));
        if !revived_at(&served, hit) {
            unexpected.push(format!("{deadline:?} {used}: {:?}", check(&served)));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[test]
fn a_cover_at_the_hit_rules_out_the_retry_that_would_supply_the_removal() {
    let (served, hit) = restored_inside_an_expiry_behind_a_covered_retry(Some(1), false, Some(2));
    let rows = served.rows();
    let retry = (rows.iter())
        .filter(|row| row.kind == ActionKind::Publish)
        .nth(1)
        .expect("the warm tenure's retry");
    let expiry = (rows.iter())
        .find(|row| row.kind == ActionKind::Expire)
        .expect("the expiry");
    let restore = (rows.iter())
        .find(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
        .expect("the restore");
    let invalidation = (rows.iter())
        .find(|row| row.kind == ActionKind::Invalidate)
        .expect("the invalidation");
    let lookup = (rows.iter())
        .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
        .expect("the hit");
    assert_eq!((retry.version, retry.deadline), (Some(2), Some(1)));
    assert!(retry.custody_end < expiry.invoked);
    assert!(expiry.invoked < restore.responded && restore.responded < expiry.responded);
    assert_eq!(expiry.sample(), Some(1));
    assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
    let cover = Cover::Range { lo: 2, hi: 2 };
    assert_eq!(invalidation.covers, Some(cover));
    assert!(!invalidation.evidence.is_recovery());
    assert!(invalidation.responded < lookup.invoked);
    assert_eq!(invalidation.tenure.or(lookup.tenure), None);
    assert!(revived_at(&served, hit), "{:?}", check(&served));
}

fn restored_twice_across_two_expiries(third: bool) -> (History, OpId) {
    let mut s = Script::new();
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    s.expire(K, A, 1);
    let expiry = s.begin_expire(K, A, 2);
    s.restore(K, A, OTHER_CUT);
    s.close(expiry, None);
    if third {
        s.restore(K, A, OTHER_CUT);
    }
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn a_restore_that_an_earlier_removal_took_out_supplies_no_later_removal() {
    let (served, hit) = restored_twice_across_two_expiries(false);
    let rows = served.rows();
    let restores: Vec<_> = (rows.iter())
        .filter(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
        .collect();
    let [first, second] = restores[..] else {
        panic!("two restores in the capturing tenure: {restores:?}");
    };
    let expiries: Vec<_> = (rows.iter())
        .filter(|row| row.kind == ActionKind::Expire)
        .collect();
    let [earlier, later] = expiries[..] else {
        panic!("two expiries in the capturing tenure: {expiries:?}");
    };
    let capture = (rows.iter())
        .rfind(|row| row.kind == ActionKind::Captured)
        .expect("the capture behind the drop");
    assert!(first.responded < earlier.responded && earlier.responded < later.invoked);
    assert!(later.invoked < second.responded && second.responded < later.responded);
    assert!(later.responded < capture.responded);
    assert_eq!((earlier.sample(), later.sample()), (Some(1), Some(2)));
    for expiry in [earlier, later] {
        assert!(!expiry.evidence.is_recovery() && expiry.records_event());
    }
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let (again, _) = restored_twice_across_two_expiries(true);
    let third = (again.rows().iter())
        .filter(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
        .nth(2)
        .expect("the third restore");
    let later = (again.rows().iter())
        .rfind(|row| row.kind == ActionKind::Expire)
        .expect("the second expiry");
    assert!(later.responded < third.responded);
    let held = check(&again);
    assert!(matches!(held, Verdict::Pass(_)), "{held:?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Beside {
    AcrossOneRestore,
    AroundACompletedExpiry,
    BehindACompletedExpiry,
    BehindTwoSuppliers,
    AcrossTheRetry,
    AroundAVisibilityEnd,
    EachBehindARestore,
    AcrossARestoreEach,
    AheadOfALaterRestore,
    AtTheTenuresStart,
}

fn restored_beside_removals(beside: Beside) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let across = |s: &mut Script| {
        let expiry = s.begin_expire(K, A, 1);
        s.restore(K, A, OTHER_CUT);
        s.close(expiry, None);
    };
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, Some(1));
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    if matches!(
        beside,
        Beside::AcrossOneRestore
            | Beside::AroundACompletedExpiry
            | Beside::BehindTwoSuppliers
            | Beside::AroundAVisibilityEnd
            | Beside::AcrossARestoreEach
    ) {
        let retry = s.begin_publish(K, A, BODY, Some(1));
        s.close_custody(retry, timed_out);
    }
    match beside {
        Beside::AcrossOneRestore | Beside::BehindTwoSuppliers | Beside::AtTheTenuresStart => {
            if beside == Beside::BehindTwoSuppliers {
                s.restore(K, A, OTHER_CUT);
            }
            let one = s.begin_expire(K, A, 1);
            let two = s.begin_expire(K, A, 1);
            s.restore(K, A, OTHER_CUT);
            s.close(one, None);
            s.close(two, None);
            if beside == Beside::AtTheTenuresStart {
                s.restore(K, A, OTHER_CUT);
                across(&mut s);
            }
        }
        Beside::AroundACompletedExpiry | Beside::AroundAVisibilityEnd => {
            let one = s.begin_expire(K, A, 1);
            if beside == Beside::AroundACompletedExpiry {
                s.expire(K, A, 1);
            } else {
                s.ended(K, A, VisibilityCause::Expiry);
            }
            s.restore(K, A, OTHER_CUT);
            s.close(one, None);
        }
        Beside::BehindACompletedExpiry | Beside::EachBehindARestore => {
            s.restore(K, A, OTHER_CUT);
            s.expire(K, A, 1);
            if beside == Beside::EachBehindARestore {
                s.restore(K, A, OTHER_CUT);
            }
            across(&mut s);
        }
        Beside::AcrossARestoreEach => {
            across(&mut s);
            across(&mut s);
        }
        Beside::AcrossTheRetry => {
            let retry = s.begin_publish(K, A, BODY, Some(1));
            s.restore(K, A, OTHER_CUT);
            s.expire(K, A, 1);
            s.close_custody(retry, timed_out);
            across(&mut s);
        }
        Beside::AheadOfALaterRestore => {
            across(&mut s);
            s.expire(K, A, 1);
            s.restore(K, A, OTHER_CUT);
        }
    }
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn each_removal_ahead_of_a_restore_takes_a_supply_no_other_removal_took() {
    type Due = fn(&History, OpId) -> bool;
    let mut unexpected = Vec::new();
    let passes = |served: &History, _| matches!(check(served), Verdict::Pass(_));
    let above = |served: &History, _| restored_what_landed_above(served);
    let (passes, above): (Due, Due) = (passes, above);
    let shapes = [
        (Beside::AcrossOneRestore, 2, 1, 1, above as Due),
        (Beside::AroundACompletedExpiry, 2, 1, 1, above),
        (Beside::BehindACompletedExpiry, 2, 2, 0, revived_at),
        (Beside::BehindTwoSuppliers, 2, 2, 1, revived_at),
        (Beside::AcrossTheRetry, 2, 2, 1, revived_at),
        (Beside::AroundAVisibilityEnd, 1, 1, 1, above),
        (Beside::EachBehindARestore, 2, 3, 0, passes),
        (Beside::AcrossARestoreEach, 2, 2, 1, revived_at),
        (Beside::AheadOfALaterRestore, 2, 2, 0, passes),
        (Beside::AtTheTenuresStart, 3, 3, 0, passes),
    ];
    for (beside, expiries, restores, retries, due) in shapes {
        let (served, hit) = restored_beside_removals(beside);
        let rows = served.rows();
        let of = |kind: ActionKind| -> Vec<&_> {
            (rows.iter())
                .filter(|row| row.kind == kind && row.cut.is_none_or(|cut| cut == OTHER_CUT))
                .collect()
        };
        let expired = of(ActionKind::Expire);
        let restored = of(ActionKind::Restore);
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let last = restored.last().expect("a restore in the capturing tenure");
        let open = expired.last().expect("an expiry in the capturing tenure");
        assert_eq!(
            (expired.len(), restored.len(), of(ActionKind::Publish).len()),
            (expiries, restores, retries + 1),
            "{beside:?}"
        );
        assert_eq!(
            open.invoked < last.responded && last.responded < open.responded,
            beside != Beside::AheadOfALaterRestore,
            "{beside:?}"
        );
        assert!(expired.iter().all(|expiry| {
            expiry.records_event()
                && expiry.sample() == Some(1)
                && expiry.responded < capture.responded
        }));
        assert_eq!(capture.cut, Some(THIRD_CUT));
        let ended = of(ActionKind::VisibilityEnded);
        assert_eq!(
            ended.len(),
            usize::from(beside == Beside::AroundAVisibilityEnd)
        );
        assert!(
            (ended.iter())
                .all(|end| open.invoked < end.responded && end.responded < last.responded)
        );
        if beside == Beside::AcrossTheRetry {
            let retry = of(ActionKind::Publish)[1];
            let (inside, removed) = (restored[0], expired[0]);
            assert!(retry.invoked < inside.responded && inside.responded < removed.responded);
            assert!(removed.responded < retry.custody_end && retry.custody_end < open.invoked);
        }
        if beside == Beside::AtTheTenuresStart {
            let (one, two) = (expired[0], expired[1]);
            assert!(one.invoked < two.invoked && two.invoked < restored[0].responded);
            assert!(restored[0].responded < one.responded && one.responded < two.responded);
            assert!(two.responded < restored[1].responded && restored[1].responded < open.invoked);
        }
        if !due(&served, hit) {
            unexpected.push(format!("{beside:?}: {:?}", check(&served)));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[test]
fn a_spent_order_search_reads_the_search_bound_and_ends_no_hold() {
    let within = |history: &History, steps: u32| {
        check_within(history, Geometry::GOLDEN, &mut SearchBudget::new(steps))
    };
    let (served, hit) = restored_beside_removals(Beside::BehindACompletedExpiry);
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let bounded = within(&served, 1);
    let supplied = within(&restored_beside_removals(Beside::EachBehindARestore).0, 1);
    let behind = within(&restored_beside_removals(Beside::AheadOfALaterRestore).0, 1);
    let spent = Inconclusive::SearchBound { limit: 1 };
    for (name, verdict) in [
        ("a hold the search would end", bounded),
        ("a hold", supplied),
        ("a hold behind every removal", behind),
    ] {
        assert!(
            matches!(verdict, Verdict::Inconclusive(reason) if reason == spent),
            "{name}: {verdict:?}"
        );
    }
    let again = check(&restored_beside_removals(Beside::EachBehindARestore).0);
    assert!(matches!(again, Verdict::Pass(_)), "{again:?}");
    let (searched, _) = restored_across_an_expiry_ahead_of_a_cold_start(false);
    let (lost, cold) = restored_across_an_expiry_ahead_of_a_cold_start(true);
    let alone = within(&searched, 1);
    let violated = within(&lost, 1);
    assert!(
        matches!(alone, Verdict::Inconclusive(reason) if reason == spent),
        "{alone:?}"
    );
    let Verdict::Violation(failed) = violated else {
        panic!("a cold start behind the spent search: {violated:?}");
    };
    assert_eq!(
        (failed.obligation, failed.rule.text(), failed.op),
        (Obligation::Restart, COLD, cold)
    );
    let held = check(&searched);
    assert!(matches!(held, Verdict::Pass(_)), "{held:?}");
}

fn restored_across_an_expiry_ahead_of_a_cold_start(cold: bool) -> (History, OpId) {
    let mut s = Script::new();
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let expiry = s.begin_expire(K, A, 1);
    s.restore(K, A, OTHER_CUT);
    s.close(expiry, None);
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let last = if cold {
        s.activate(RECOVERED, Some(T1_FOURTH), None)
    } else {
        hit
    };
    (s.finish(), last)
}

fn restored_behind_overlapping_restores(overlapping: u32, again: bool) -> (History, OpId) {
    let first = 900;
    let mut s = Script::new();
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    let open: Vec<_> = (0..overlapping)
        .map(|nth| s.open(OpId(first + nth), ActionKind::Restore, K, Some(A)))
        .collect();
    for restore in open {
        s.close(restore, None);
    }
    s.expire(K, A, 1);
    let expiry = s.begin_expire(K, A, 1);
    s.restore(K, A, OTHER_CUT);
    s.close(expiry, None);
    if again {
        s.restore(K, A, OTHER_CUT);
    }
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let served = edited(&s.finish(), |rows| {
        for row in rows.iter_mut().filter(|row| row.op.0 >= first) {
            row.cut = Some(OTHER_CUT);
        }
    });
    (served, hit)
}

#[test]
fn a_restore_that_holds_with_no_search_stands_beside_a_restore_whose_search_is_spent() {
    let behind = |overlapping: u32, again: bool| {
        let (served, hit) = restored_behind_overlapping_restores(overlapping, again);
        let rows = served.rows();
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
            .collect();
        let (open, instant) = restores.split_at(overlapping as usize);
        assert_eq!(instant.len(), 1 + usize::from(again));
        let expiries: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Expire)
            .collect();
        let [earlier, around] = expiries[..] else {
            panic!("two expiries in the capturing tenure: {expiries:?}");
        };
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        for restore in open {
            assert!(open.iter().all(|other| other.invoked < restore.responded));
            assert!(restore.responded < earlier.responded);
        }
        assert!(earlier.responded < around.invoked);
        assert!(around.invoked < instant[0].responded && instant[0].responded < around.responded);
        if let Some(last) = instant.get(1) {
            assert!(around.responded < last.responded && last.responded < capture.responded);
        }
        assert_eq!(capture.cut, Some(THIRD_CUT));
        (served, hit)
    };
    let spent = Inconclusive::SearchBound {
        limit: super::bounds::SEARCH_BOUND,
    };
    let mut unexpected = Vec::new();
    for overlapping in [2, 13] {
        let held = check(&behind(overlapping, true).0);
        if !matches!(held, Verdict::Pass(_)) {
            unexpected.push(format!("{overlapping} and a later restore: {held:?}"));
        }
    }
    let (ended, hit) = behind(2, false);
    if !revived_at(&ended, hit) {
        unexpected.push(format!("2: {:?}", check(&ended)));
    }
    let unknown = check(&behind(13, false).0);
    if !matches!(unknown, Verdict::Inconclusive(reason) if reason == spent) {
        unexpected.push(format!("13: {unknown:?}"));
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leading {
    AheadOfAnEndAcrossARestore,
    AheadOfARestore,
    AnEndInsideARemoval,
    InsideARemoval,
}

fn restored_behind_a_leading_removal(leading: Leading) -> (History, OpId) {
    let across = |s: &mut Script| {
        let expiry = s.begin_expire(K, A, 1);
        s.restore(K, A, OTHER_CUT);
        s.close(expiry, None);
    };
    let mut s = Script::new();
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    match leading {
        Leading::AheadOfAnEndAcrossARestore => {
            s.expire(K, A, 1);
            let ended = s.begin_ended(K, A, VisibilityCause::GraceEnd);
            s.restore(K, A, OTHER_CUT);
            s.close(ended, None);
            across(&mut s);
        }
        Leading::AheadOfARestore => {
            s.expire(K, A, 1);
            s.restore(K, A, OTHER_CUT);
            across(&mut s);
        }
        Leading::AnEndInsideARemoval | Leading::InsideARemoval => {
            let around = s.begin_expire(K, A, 1);
            if leading == Leading::AnEndInsideARemoval {
                s.ended(K, A, VisibilityCause::GraceEnd);
            }
            s.restore(K, A, OTHER_CUT);
            s.expire(K, A, 1);
            s.restore(K, A, OTHER_CUT);
            s.close(around, None);
        }
    }
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn a_removal_ahead_of_every_restore_is_placed_in_the_order_search() {
    let behind = |leading: Leading| {
        let (served, hit) = restored_behind_a_leading_removal(leading);
        let rows = served.rows();
        let of = |kind: ActionKind| -> Vec<&_> {
            (rows.iter())
                .filter(|row| row.kind == kind && row.cut.is_none_or(|cut| cut == OTHER_CUT))
                .collect()
        };
        let restores = of(ActionKind::Restore);
        let expiries = of(ActionKind::Expire);
        let ends = of(ActionKind::VisibilityEnded);
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let ended = matches!(
            leading,
            Leading::AheadOfAnEndAcrossARestore | Leading::AnEndInsideARemoval
        );
        assert_eq!((restores.len(), expiries.len()), (2, 2), "{leading:?}");
        assert_eq!(ends.len(), usize::from(ended), "{leading:?}");
        assert!(restores[1].responded < capture.responded);
        let (first, second) = (expiries[0], expiries[1]);
        for removal in expiries.iter().chain(&ends) {
            assert!(removal.records_event() && !removal.evidence.is_recovery());
            assert!(removal.responded < capture.responded, "{leading:?}");
        }
        for end in &ends {
            assert_eq!(end.cause, Some(VisibilityCause::GraceEnd));
        }
        match leading {
            Leading::AheadOfAnEndAcrossARestore | Leading::AheadOfARestore => {
                assert!(first.responded < restores[0].responded);
                assert!(ends.iter().all(|end| {
                    first.responded < end.invoked
                        && end.invoked < restores[0].responded
                        && restores[0].responded < end.responded
                        && end.responded < second.invoked
                }));
                assert!(restores[0].responded < second.invoked);
                assert!(second.invoked < restores[1].responded);
                assert!(restores[1].responded < second.responded);
            }
            Leading::AnEndInsideARemoval | Leading::InsideARemoval => {
                let (inner, around) = (first, second);
                assert!(around.invoked < restores[0].responded);
                assert!(ends.iter().all(|end| {
                    around.invoked < end.responded && end.responded < restores[0].responded
                }));
                assert!(restores[0].responded < inner.responded);
                assert!(inner.responded < restores[1].responded);
                assert!(restores[1].responded < around.responded);
            }
        }
        (served, hit)
    };
    let mut unexpected = Vec::new();
    for leading in [
        Leading::AheadOfAnEndAcrossARestore,
        Leading::AheadOfARestore,
        Leading::AnEndInsideARemoval,
    ] {
        let held = check(&behind(leading).0);
        if !matches!(held, Verdict::Pass(_)) {
            unexpected.push(format!("{leading:?}: {held:?}"));
        }
    }
    let (supplied, hit) = behind(Leading::InsideARemoval);
    if !revived_at(&supplied, hit) {
        unexpected.push(format!("InsideARemoval: {:?}", check(&supplied)));
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

fn restored_behind_the_capture(supplied: u32, later: u32) -> (History, OpId) {
    let mut s = Script::new();
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    for _ in 0..supplied {
        s.restore(K, A, OTHER_CUT);
    }
    let expiry = s.begin_expire(K, A, 1);
    s.restore(K, A, OTHER_CUT);
    s.close(expiry, None);
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    for _ in 0..later {
        s.restore(K, A, OTHER_CUT);
    }
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

/// The operations and captures of `K` in `history`, each of which its order search places.
fn placed(history: &History) -> usize {
    let rows: Vec<_> = history.rows().iter().collect();
    let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
    let live: Vec<_> = (rows.iter().copied())
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    let derived = super::candidates::Derived::of(&live, &log);
    let captured = rows.iter().filter(|row| row.kind == ActionKind::Captured);
    super::candidates::key_ops(&live, &derived, K).len() + captured.count()
}

/// What an order search answers that is handed more operations than it has places for.
const TOO_WIDE: Result<Option<Inconclusive>, (super::verdict::RuleText, OpId)> =
    Ok(Some(Inconclusive::SearchBound {
        limit: super::bounds::SEARCH_BOUND,
    }));

/// A search takes as many operations as a history that admission takes can hold, on
/// either side of the capture. It has a place for 128 operations. One more, which only
/// a caller that asks no admission can hand over, reads the search's bound.
#[test]
fn the_widest_history_that_admission_takes_stays_within_the_order_search() {
    let judged = |supplied: u32, later: u32| {
        let (served, hit) = restored_behind_the_capture(supplied, later);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
            .collect();
        let behind = (restores.iter())
            .filter(|restore| capture.responded < restore.responded)
            .count();
        assert_eq!(behind, later as usize);
        assert_eq!(restores.len() - behind, 1 + supplied as usize);
        assert!(restores.iter().all(|restore| log.tag(restore) == T1_SECOND));
        let retained = retention_alone(&rows, &log);
        let judged = retained.map_err(|failed| (failed.rule, failed.op));
        (judged, hit, rows.len())
    };
    let revived = rule!("a recovery-safe exclusion was revived after restart");
    let admitted = super::bounds::HISTORY_BOUND;
    let (_, _, least) = judged(0, 0);
    let spare = (admitted - least) as u32;
    let mut unexpected = Vec::new();
    for (supplied, later) in [(1, 0), (1, spare - 1), (spare, 0)] {
        let (held, _, _) = judged(supplied, later);
        if held != Ok(None) {
            unexpected.push(format!("a supplied removal, {supplied} {later}: {held:?}"));
        }
    }
    for later in [0, spare] {
        let (ended, hit, _) = judged(0, later);
        if ended != Err((revived, hit)) {
            unexpected.push(format!("a removal of the only restore, {later}: {ended:?}"));
        }
    }
    let places = u128::BITS as usize;
    let least = placed(&restored_behind_the_capture(0, 0).0);
    for (operations, due) in [(places, Ok(None)), (places + 1, TOO_WIDE)] {
        let supplied = (operations - least) as u32;
        assert_eq!(
            placed(&restored_behind_the_capture(supplied, 0).0),
            operations
        );
        let (read, _, _) = judged(supplied, 0);
        if read != due {
            unexpected.push(format!("{operations} operations: {read:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

fn restored_around_lookups(outcome: Outcome, lookups: u32) -> (History, OpId) {
    let around = OpId(900);
    let mut s = Script::new();
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    s.expire(K, A, 1);
    let first = s.open(around, ActionKind::Restore, K, Some(A));
    for _ in 0..lookups {
        let lookup = s.begin_lookup(K, ClockSample::Seconds(1));
        s.end_lookup(lookup, outcome, (outcome == Outcome::Expired).then_some(A));
    }
    s.restore(K, A, OTHER_CUT);
    let expiry = s.begin_expire(K, A, 1);
    s.close(first, None);
    s.close(expiry, None);
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let served = edited(&s.finish(), |rows| {
        for row in rows.iter_mut().filter(|row| row.op == around) {
            row.cut = Some(OTHER_CUT);
        }
    });
    (served, hit)
}

#[test]
fn an_expired_lookup_orders_the_restore_it_needs_ahead_of_the_last_removal() {
    let around = |outcome: Outcome| {
        let (served, hit) = restored_around_lookups(outcome, 1);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
            .collect();
        let [inner, outer] = restores[..] else {
            panic!("two restores in the capturing tenure: {restores:?}");
        };
        let expiries: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Expire)
            .collect();
        let [leading, last] = expiries[..] else {
            panic!("two expiries in the capturing tenure: {expiries:?}");
        };
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op != hit)
            .expect("the lookup inside the restore");
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        assert_eq!(lookup.outcome, Some(outcome));
        assert_eq!(lookup.label, (outcome == Outcome::Expired).then_some(A));
        assert_eq!(log.tag(lookup), T1_SECOND);
        assert!(leading.responded < outer.invoked && outer.invoked < lookup.invoked);
        assert!(lookup.responded < inner.responded && inner.responded < last.invoked);
        assert!(last.invoked < outer.responded && outer.responded < last.responded);
        assert!(last.responded < capture.responded);
        assert_eq!(capture.cut, Some(THIRD_CUT));
        (served, hit)
    };
    let (served, hit) = around(Outcome::Expired);
    assert!(revived_at(&served, hit), "{:?}", check(&served));
    let held = check(&around(MISSING).0);
    assert!(matches!(held, Verdict::Pass(_)), "{held:?}");
}

fn restored_behind_hits(restores: u32, hits: u32) -> (History, OpId) {
    let mut s = Script::new();
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    for _ in 0..restores {
        s.restore(K, A, OTHER_CUT);
    }
    for _ in 0..hits {
        s.lookup(K, HIT, Some(A));
    }
    let expiry = s.begin_expire(K, A, 1);
    s.restore(K, A, OTHER_CUT);
    s.close(expiry, None);
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

fn evicted_behind_two_hits_beside_a_fill() -> (History, OpId) {
    let around = OpId(900);
    let mut s = Script::new();
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let fill = s.fill(K, B, BODY);
    let eviction = s.begin_evict(K, A);
    s.ended(K, A, VisibilityCause::GraceEnd);
    let outer = s.open(around, ActionKind::Restore, K, Some(A));
    let mut publication = s.open(fill, ActionKind::Publish, K, Some(B));
    publication.set_clock(ClockSample::Seconds(2));
    let unordered = s.begin_lookup(K, ClockSample::Seconds(2));
    let ahead = s.begin_lookup(K, ClockSample::Seconds(1));
    let unordered = s.end_lookup(unordered, HIT, Some(A));
    let ahead = s.end_lookup(ahead, HIT, Some(A));
    s.deliver(unordered, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    s.deliver(ahead, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    s.close(publication, Some(Outcome::Acknowledged));
    s.close(outer, None);
    s.close(eviction, None);
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let served = edited(&s.finish(), |rows| {
        for row in rows.iter_mut().filter(|row| row.op == around) {
            row.cut = Some(OTHER_CUT);
        }
    });
    (served, hit)
}

/// A history of as many lookups as admission takes stays within the order search, behind a restore and inside
/// one. Beside hits as beside restores, a search takes 128 operations and no more. A hit that an eviction waits for counts beside one that it does not wait for.
#[test]
fn lookups_that_fill_an_admitted_history_stay_within_the_order_search() {
    let revived = rule!("a recovery-safe exclusion was revived after restart");
    let judged = |(served, hit): (History, OpId)| {
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let lookups = (rows.iter())
            .filter(|row| row.kind == ActionKind::Lookup && log.tag(row) == T1_SECOND)
            .count();
        let retained = retention_alone(&rows, &log);
        let judged = retained.map_err(|failed| (failed.rule, failed.op));
        (judged, hit, lookups)
    };
    // The most lookups of a history that one lookup adds as many rows to as the next.
    let most = |with: &dyn Fn(u32) -> (History, OpId)| {
        let rows = |lookups: u32| with(lookups).0.rows().len();
        ((super::bounds::HISTORY_BOUND - rows(0)) / (rows(1) - rows(0))) as u32
    };
    let mut unexpected = Vec::new();
    for hits in [0, most(&|hits| restored_behind_hits(1, hits))] {
        let (held, _, lookups) = judged(restored_behind_hits(1, hits));
        assert_eq!(lookups, hits as usize);
        if held != Ok(None) {
            unexpected.push(format!("{hits} hits behind a restore: {held:?}"));
        }
    }
    let places = u128::BITS as usize;
    let least = placed(&restored_behind_hits(1, 0).0);
    for (operations, due) in [(places, Ok(None)), (places + 1, TOO_WIDE)] {
        let history = || restored_behind_hits(1, (operations - least) as u32);
        assert_eq!(placed(&history().0), operations);
        let (read, _, _) = judged(history());
        if read != due {
            unexpected.push(format!("hits among {operations} operations: {read:?}"));
        }
    }
    let around = |outcome: Outcome| most(&|lookups| restored_around_lookups(outcome, lookups));
    for expired in [1, around(Outcome::Expired)] {
        let (ended, hit, lookups) = judged(restored_around_lookups(Outcome::Expired, expired));
        assert_eq!(lookups, expired as usize);
        if ended != Err((revived, hit)) {
            unexpected.push(format!(
                "{expired} expired lookups inside a restore: {ended:?}"
            ));
        }
    }
    let misses = around(MISSING);
    let (held, _, lookups) = judged(restored_around_lookups(MISSING, misses));
    assert_eq!(lookups, misses as usize);
    if held != Ok(None) {
        unexpected.push(format!("{misses} misses inside a restore: {held:?}"));
    }
    let (served, hit) = evicted_behind_two_hits_beside_a_fill();
    {
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let hits: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Lookup && log.tag(row) == T1_SECOND)
            .collect();
        let [unordered, ahead] = hits[..] else {
            panic!("two hits in the capturing tenure: {hits:?}");
        };
        let publication = (rows.iter())
            .find(|row| row.kind == ActionKind::Publish && row.label == Some(B))
            .expect("the publication of the other label");
        let eviction = (rows.iter())
            .find(|row| row.kind == ActionKind::Evict)
            .expect("the eviction");
        let outer = (rows.iter())
            .find(|row| row.kind == ActionKind::Restore && row.invoked.is_some())
            .expect("the restore around the hits");
        let fill = (rows.iter())
            .find(|row| row.kind == ActionKind::Fill && row.op == publication.op)
            .expect("the fill of the other label");
        assert_eq!((unordered.sample(), ahead.sample()), (Some(2), Some(1)));
        assert_eq!(publication.sample(), Some(2));
        assert!(publication.invoked < unordered.invoked && unordered.invoked < ahead.invoked);
        assert!(unordered.responded < ahead.responded);
        assert!(ahead.responded < publication.responded);
        assert!(fill.responded < eviction.invoked && eviction.invoked < outer.invoked);
        assert!(outer.invoked < publication.invoked && publication.responded < outer.responded);
        assert!(outer.responded < eviction.responded);
    }
    if !revived_at(&served, hit) {
        unexpected.push(format!(
            "a hit the eviction waits for beside one it does not wait for: {:?}",
            check(&served)
        ));
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filled {
    AheadOfTheEviction,
    RefusedInsideTheEviction,
    PublishedAheadOfTheRestore,
    InsideTheEviction,
    AheadOfAnExpiry,
    Never,
}

fn restored_inside_a_removal_beside_a_fill(filled: Filled) -> (History, OpId) {
    let publish = |s: &mut Script, fill: Option<OpId>| {
        if let Some(fill) = fill {
            let open = s.open(fill, ActionKind::Publish, K, Some(B));
            let refused = filled == Filled::RefusedInsideTheEviction;
            s.close(open, Some(if refused { REFUSED } else { ACK }));
        }
    };
    let mut s = Script::new();
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let ahead = !matches!(filled, Filled::InsideTheEviction | Filled::Never);
    let mut fill = ahead.then(|| s.fill(K, B, BODY));
    let removal = if filled == Filled::AheadOfAnExpiry {
        s.begin_expire(K, A, 1)
    } else {
        s.begin_evict(K, A)
    };
    if filled == Filled::InsideTheEviction {
        fill = Some(s.fill(K, B, BODY));
    }
    if filled == Filled::PublishedAheadOfTheRestore {
        publish(&mut s, fill.take());
    }
    s.restore(K, A, OTHER_CUT);
    publish(&mut s, fill);
    s.close(removal, None);
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn an_eviction_that_waits_for_the_keys_current_fill_ends_the_hold_of_a_restore_ahead_of_it() {
    let beside = |filled: Filled| {
        let (served, hit) = restored_inside_a_removal_beside_a_fill(filled);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
            .collect();
        let [first, second] = restores[..] else {
            panic!("two restores in the capturing tenure: {restores:?}");
        };
        let removal = (rows.iter())
            .find(|row| matches!(row.kind, ActionKind::Evict | ActionKind::Expire))
            .expect("the removal");
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let fill = (rows.iter()).find(|row| row.kind == ActionKind::Fill && row.label == Some(B));
        let publication =
            (rows.iter()).find(|row| row.kind == ActionKind::Publish && row.label == Some(B));
        assert_eq!(
            removal.kind == ActionKind::Expire,
            filled == Filled::AheadOfAnExpiry,
            "{filled:?}"
        );
        assert!(removal.records_event() && !removal.evidence.is_recovery());
        assert!(first.responded < removal.invoked, "{filled:?}");
        assert!(removal.invoked < second.responded && second.responded < removal.responded);
        assert!(removal.responded < capture.responded, "{filled:?}");
        assert_eq!(capture.cut, Some(THIRD_CUT));
        assert_eq!(
            fill.is_some() && publication.is_some(),
            filled != Filled::Never,
            "{filled:?}"
        );
        if let (Some(fill), Some(publication)) = (fill, publication) {
            assert_eq!(fill.op, publication.op, "{filled:?}");
            assert_eq!((fill.key(), publication.key()), (Some(K), Some(K)));
            assert_eq!(fill.outcome, Some(Outcome::Acknowledged), "{filled:?}");
            let refused = filled == Filled::RefusedInsideTheEviction;
            assert_eq!(publication.outcome == Some(REFUSED), refused, "{filled:?}");
            assert_eq!(publication.outcome == Some(ACK), !refused, "{filled:?}");
            assert_eq!(
                (log.tag(fill), log.tag(publication)),
                (T1_SECOND, T1_SECOND)
            );
            assert!(first.responded < fill.invoked && fill.responded < publication.invoked);
            assert!(publication.responded < removal.responded, "{filled:?}");
            assert_eq!(
                fill.responded < removal.invoked,
                filled != Filled::InsideTheEviction,
                "{filled:?}"
            );
            assert_eq!(
                second.responded < publication.invoked,
                filled != Filled::PublishedAheadOfTheRestore,
                "{filled:?}"
            );
        }
        (served, hit)
    };
    let mut unexpected = Vec::new();
    for waited in [Filled::AheadOfTheEviction, Filled::RefusedInsideTheEviction] {
        let (served, hit) = beside(waited);
        if !revived_at(&served, hit) {
            unexpected.push(format!("{waited:?}: {:?}", check(&served)));
        }
    }
    for supplied in [
        Filled::PublishedAheadOfTheRestore,
        Filled::InsideTheEviction,
        Filled::AheadOfAnExpiry,
        Filled::Never,
    ] {
        let held = check(&beside(supplied).0);
        if !matches!(held, Verdict::Pass(_)) {
            unexpected.push(format!("{supplied:?}: {held:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cleared {
    Never,
    BehindTheRestore,
    AheadOfTheRestore,
}

fn restored_inside_a_removal_beside_an_invalidation(cleared: Cleared) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let invalidate = |s: &mut Script| {
        let pending = s.begin_invalidate(K);
        s.close_custody(pending, timed_out);
    };
    let legal = cleared == Cleared::AheadOfTheRestore;
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, None);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    if !legal {
        s.restore(K, A, OTHER_CUT);
    }
    let fill = s.fill(K, B, BODY);
    if legal {
        invalidate(&mut s);
        s.publish(K, A, BODY);
    }
    let eviction = s.begin_evict(K, A);
    s.restore(K, A, OTHER_CUT);
    let publication = s.open(fill, ActionKind::Publish, K, Some(B));
    s.close(publication, Some(if legal { REFUSED } else { ACK }));
    if cleared == Cleared::BehindTheRestore {
        invalidate(&mut s);
    }
    s.close(eviction, None);
    if !legal {
        let retry = s.begin_publish(K, A, BODY, None);
        s.close_custody(retry, timed_out);
    }
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn an_invalidation_behind_the_restore_leaves_the_eviction_waiting_for_the_keys_current_fill() {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let beside = |cleared: Cleared| {
        let (served, hit) = restored_inside_a_removal_beside_an_invalidation(cleared);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let eviction = (rows.iter())
            .find(|row| row.kind == ActionKind::Evict)
            .expect("the eviction");
        let restore = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Restore && row.cut == Some(OTHER_CUT))
            .expect("the restore inside the eviction");
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let fill = (rows.iter())
            .find(|row| row.kind == ActionKind::Fill && row.label == Some(B))
            .expect("the fill of the other label");
        let publication = (rows.iter())
            .find(|row| row.kind == ActionKind::Publish && row.label == Some(B))
            .expect("the fill's publication attempt");
        let invalidation = (rows.iter()).find(|row| row.kind == ActionKind::Invalidate);
        assert!(eviction.records_event() && !eviction.evidence.is_recovery());
        assert_eq!(fill.op, publication.op, "{cleared:?}");
        assert_eq!(fill.outcome, Some(Outcome::Acknowledged), "{cleared:?}");
        let tags = [fill, publication, eviction, restore, capture].map(|row| log.tag(row));
        assert_eq!(tags, [T1_SECOND; 5], "{cleared:?}");
        assert!(fill.responded < eviction.invoked, "{cleared:?}");
        assert!(eviction.invoked < restore.responded && restore.responded < publication.invoked);
        assert!(publication.responded < eviction.responded, "{cleared:?}");
        assert!(eviction.responded < capture.responded, "{cleared:?}");
        assert_eq!(capture.cut, Some(THIRD_CUT));
        assert_eq!(invalidation.is_some(), cleared != Cleared::Never);
        if let Some(invalidation) = invalidation {
            assert_eq!((invalidation.key(), invalidation.covers), (Some(K), None));
            assert_eq!(invalidation.outcome, Some(timed_out), "{cleared:?}");
            assert_eq!(log.tag(invalidation), T1_SECOND, "{cleared:?}");
            assert!(fill.responded < invalidation.invoked, "{cleared:?}");
            assert!(invalidation.responded < eviction.responded, "{cleared:?}");
            assert_eq!(
                restore.responded < invalidation.invoked,
                cleared == Cleared::BehindTheRestore,
                "{cleared:?}"
            );
            assert_eq!(
                invalidation.responded < eviction.invoked,
                cleared == Cleared::AheadOfTheRestore,
                "{cleared:?}"
            );
        }
        (served, hit)
    };
    let mut unexpected = Vec::new();
    for waited in [Cleared::Never, Cleared::BehindTheRestore] {
        let (served, hit) = beside(waited);
        if !revived_at(&served, hit) {
            unexpected.push(format!("{waited:?}: {:?}", check(&served)));
        }
    }
    let (held, _) = beside(Cleared::AheadOfTheRestore);
    if !restored_what_landed_above(&held) {
        unexpected.push(format!("AheadOfTheRestore: {:?}", check(&held)));
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waiting {
    FilledAheadOfTheCapture,
    PublishedInsideTheEviction,
    Unfilled,
    Expired,
}

fn captured_inside_a_removal_beside_a_fill(waiting: Waiting) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let publish = |s: &mut Script, fill: Option<OpId>| {
        if let Some(fill) = fill {
            let open = s.open(fill, ActionKind::Publish, K, Some(B));
            s.close(open, Some(Outcome::Acknowledged));
        }
    };
    let mut s = Script::new();
    let pending = s.begin_publish(K, A, BODY, None);
    s.close_custody(pending, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let dated = s.begin_publish(K, A, BODY, Some(1));
    s.close(dated, Some(Outcome::Acknowledged));
    let removal = if waiting == Waiting::Expired {
        s.begin_expire(K, A, 1)
    } else {
        s.begin_evict(K, A)
    };
    let mut fill = (waiting != Waiting::Unfilled).then(|| s.fill(K, B, BODY));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    if waiting == Waiting::PublishedInsideTheEviction {
        publish(&mut s, fill.take());
    }
    s.close(removal, None);
    publish(&mut s, fill);
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

#[test]
fn an_eviction_that_a_current_fill_orders_ahead_of_the_capture_ends_the_hold() {
    let beside = |waiting: Waiting| {
        let (served, hit) = captured_inside_a_removal_beside_a_fill(waiting);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let removal = (rows.iter())
            .find(|row| matches!(row.kind, ActionKind::Evict | ActionKind::Expire))
            .expect("the removal");
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let held = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish && row.label == Some(A))
            .nth(1)
            .expect("the cold tenure's publication");
        let fill = (rows.iter()).find(|row| row.kind == ActionKind::Fill && row.label == Some(B));
        let publication =
            (rows.iter()).find(|row| row.kind == ActionKind::Publish && row.label == Some(B));
        assert_eq!(
            removal.kind == ActionKind::Expire,
            waiting == Waiting::Expired
        );
        assert!(removal.records_event() && !removal.evidence.is_recovery());
        assert_eq!(held.outcome, Some(Outcome::Acknowledged));
        assert_eq!((log.tag(held), log.tag(removal)), (T1_SECOND, T1_SECOND));
        assert!(held.responded < removal.invoked, "{waiting:?}");
        assert!(removal.invoked < capture.responded && capture.responded < removal.responded);
        assert_eq!(capture.cut, Some(OTHER_CUT));
        assert_eq!(
            fill.is_some() && publication.is_some(),
            waiting != Waiting::Unfilled
        );
        if let (Some(fill), Some(publication)) = (fill, publication) {
            assert_eq!(fill.op, publication.op, "{waiting:?}");
            assert_eq!((fill.key(), publication.key()), (Some(K), Some(K)));
            assert_eq!(fill.outcome, Some(Outcome::Acknowledged), "{waiting:?}");
            assert_eq!(log.tag(fill), T1_SECOND);
            assert!(removal.invoked < fill.invoked && fill.responded < capture.responded);
            assert!(capture.responded < publication.invoked, "{waiting:?}");
            assert_eq!(
                publication.responded < removal.responded,
                waiting == Waiting::PublishedInsideTheEviction,
                "{waiting:?}"
            );
        }
        (served, hit)
    };
    let mut unexpected = Vec::new();
    let (served, hit) = beside(Waiting::FilledAheadOfTheCapture);
    if !revived_at(&served, hit) {
        unexpected.push(format!("FilledAheadOfTheCapture: {:?}", check(&served)));
    }
    for following in [
        Waiting::PublishedInsideTheEviction,
        Waiting::Unfilled,
        Waiting::Expired,
    ] {
        let held = check(&beside(following).0);
        if !matches!(held, Verdict::Pass(_)) {
            unexpected.push(format!("{following:?}: {held:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    FilledAheadOfTheCapture,
    PublishedInsideTheEnd,
    Unfilled,
    ByGraceEnd,
    InsideAnExpiry,
    BehindARestoredExpiry,
    InsideAnotherEnd,
}

fn captured_inside_an_end_beside_a_fill(ending: Ending) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let publish = |s: &mut Script, fill: Option<OpId>| {
        if let Some(fill) = fill {
            let open = s.open(fill, ActionKind::Publish, K, Some(B));
            s.close(open, Some(Outcome::Acknowledged));
        }
    };
    let restored = ending == Ending::BehindARestoredExpiry;
    let cause = if ending == Ending::ByGraceEnd {
        VisibilityCause::GraceEnd
    } else {
        VisibilityCause::Eviction
    };
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, Some(1));
    if restored {
        s.close(first, Some(Outcome::Acknowledged));
        s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    } else {
        s.close_custody(first, timed_out);
    }
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), restored.then_some(THIRD_CUT));
    if restored {
        s.restore(K, A, THIRD_CUT);
        s.expire(K, A, 1);
        s.restore(K, A, THIRD_CUT);
    } else {
        let dated = s.begin_publish(K, A, BODY, Some(1));
        s.close(dated, Some(Outcome::Acknowledged));
    }
    let expiry = (ending == Ending::InsideAnExpiry).then(|| s.begin_expire(K, A, 1));
    let outer = (ending == Ending::InsideAnotherEnd).then(|| s.begin_ended(K, A, cause));
    let end = s.begin_ended(K, A, cause);
    let mut fill = (ending != Ending::Unfilled).then(|| s.fill(K, B, BODY));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    if ending == Ending::PublishedInsideTheEnd {
        publish(&mut s, fill.take());
    }
    s.close(end, None);
    for around in [expiry, outer].into_iter().flatten() {
        s.close(around, None);
    }
    publish(&mut s, fill);
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

/// The key model refuses a visibility end by eviction of a resident label while a fill of the key is current,
/// and accepts one that observes an earlier removal.
#[test]
fn a_visibility_end_by_eviction_that_a_current_fill_orders_ahead_of_the_capture_ends_the_hold() {
    let beside = |ending: Ending| {
        let (served, hit) = captured_inside_an_end_beside_a_fill(ending);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let end = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        let ends = (rows.iter())
            .filter(|row| row.kind == ActionKind::VisibilityEnded)
            .count();
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let fill = (rows.iter()).find(|row| row.kind == ActionKind::Fill && row.label == Some(B));
        let publication =
            (rows.iter()).find(|row| row.kind == ActionKind::Publish && row.label == Some(B));
        let expiries: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Expire)
            .collect();
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore && log.tag(row) == T1_SECOND)
            .collect();
        assert_eq!(
            end.is_logical_eviction(),
            ending != Ending::ByGraceEnd,
            "{ending:?}"
        );
        assert!(end.records_event() && !end.evidence.is_recovery());
        assert_eq!((end.key(), end.label), (Some(K), Some(A)));
        assert_eq!((log.tag(end), capture.cut), (T1_SECOND, Some(OTHER_CUT)));
        assert!(end.invoked < capture.responded && capture.responded < end.responded);
        assert!(!rows.iter().any(|row| row.kind == ActionKind::Evict));
        assert_eq!(ends, 1 + usize::from(ending == Ending::InsideAnotherEnd));
        assert_eq!(
            fill.is_some() && publication.is_some(),
            ending != Ending::Unfilled
        );
        if let (Some(fill), Some(publication)) = (fill, publication) {
            assert_eq!(fill.op, publication.op, "{ending:?}");
            assert_eq!((fill.key(), publication.key()), (Some(K), Some(K)));
            assert_eq!(fill.outcome, Some(Outcome::Acknowledged), "{ending:?}");
            assert_eq!(publication.outcome, Some(Outcome::Acknowledged));
            assert_eq!(log.tag(fill), T1_SECOND);
            assert!(end.invoked < fill.invoked && fill.responded < capture.responded);
            assert!(capture.responded < publication.invoked, "{ending:?}");
            assert_eq!(
                publication.responded < end.responded,
                ending == Ending::PublishedInsideTheEnd,
                "{ending:?}"
            );
        }
        match ending {
            Ending::InsideAnExpiry => {
                let [expiry] = expiries[..] else {
                    panic!("one expiry around the end: {expiries:?}");
                };
                assert_eq!(log.tag(expiry), T1_SECOND);
                assert!(expiry.invoked < end.invoked && end.responded < expiry.responded);
                assert!(restores.is_empty());
            }
            Ending::BehindARestoredExpiry => {
                let ([expiry], [supplied, again]) = (&expiries[..], &restores[..]) else {
                    panic!("an expiry between two restores: {expiries:?} {restores:?}");
                };
                assert_eq!(log.tag(expiry), T1_SECOND);
                assert!(supplied.responded < expiry.responded);
                assert!(expiry.responded < again.responded && again.responded < end.invoked);
            }
            Ending::InsideAnotherEnd => {
                let outer = (rows.iter())
                    .rfind(|row| row.kind == ActionKind::VisibilityEnded)
                    .expect("the visibility end around the other");
                assert!(outer.is_logical_eviction() && outer.records_event());
                assert_eq!((outer.key(), outer.label), (Some(K), Some(A)));
                assert!(outer.invoked < end.invoked && end.responded < outer.responded);
                assert!(expiries.is_empty() && restores.is_empty());
            }
            _ => assert!(expiries.is_empty() && restores.is_empty(), "{ending:?}"),
        }
        (served, hit)
    };
    let mut unexpected = Vec::new();
    for selecting in [
        Ending::FilledAheadOfTheCapture,
        Ending::BehindARestoredExpiry,
        Ending::InsideAnotherEnd,
    ] {
        let (served, hit) = beside(selecting);
        if !revived_at(&served, hit) {
            unexpected.push(format!("{selecting:?}: {:?}", check(&served)));
        }
    }
    for following in [
        Ending::PublishedInsideTheEnd,
        Ending::Unfilled,
        Ending::ByGraceEnd,
        Ending::InsideAnExpiry,
    ] {
        let held = check(&beside(following).0);
        if !matches!(held, Verdict::Pass(_)) {
            unexpected.push(format!("{following:?}: {held:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

/// `T1` retains the entries from its activation of `CUT`.
#[test]
fn an_earlier_activation_of_the_cut_that_recorded_no_drop_keeps_its_retained_set() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    let entry = s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.activate(RECOVERED, Some(T1_SECOND), Some(CUT));
    s.dropped(RECOVERED, (T1_SECOND, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_THIRD), None);
    s.lookup(K, MISSING, None);
    let held = s.finish();
    let Verdict::Violation(failed) = check(&held) else {
        panic!("{:?}", check(&held));
    };
    assert_eq!(
        (failed.obligation, failed.rule.text(), failed.op),
        (Obligation::Restart, LOST, entry)
    );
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
    dropped_for(tenure, cut, LoadCause::Saved)
}

fn dropped_for(tenure: Tenure, cut: CutId, cause: LoadCause) -> [Step; 1] {
    [Step::Dropped { tenure, cut, cause }]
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
                (violation.obligation, violation.rule.text()),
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
    let renewed = steps(&[&first, &warm(S3, OTHER_CUT)]);
    assert_eq!(judge(&renewed), Ok(()));
}

/// A `Dropped` step counts when its cause is `Saved` or `Limit`. Under `Clock`, `S2`'s cutless fence expects `CUT`, so
/// `judge` reports an O3 violation at step 4, the cold recovery of `S2`.
#[test]
fn control_the_monitor_counts_no_drop_behind_a_load_refused_for_the_clock() {
    let list = |cause| steps(&[&warm(S1, CUT), &dropped_for(S1, CUT, cause), &cold(S2)]);
    for cause in [LoadCause::Saved, LoadCause::Limit] {
        assert_eq!(judge(&list(cause)), Ok(()), "{cause:?}");
    }
    let (planted, counted) = (list(LoadCause::Clock), list(LoadCause::Saved));
    let differing: Vec<_> = (planted.iter().zip(&counted))
        .enumerate()
        .filter(|(_, (planted, counted))| planted != counted)
        .collect();
    let clock = Step::Dropped {
        tenure: S1,
        cut: CUT,
        cause: LoadCause::Clock,
    };
    assert_eq!(differing, [(2, (&clock, &dropped(S1, CUT)[0]))]);
    let recovered =
        "a successor recovered from a cut other than the one its volume last made durable";
    assert_eq!(recovered, O3);
    assert_eq!(o3_at(&planted), 4);
    let uncounted = dropped_for(S1, CUT, LoadCause::Clock);
    let second = steps(&[&planted, &cold(S3)]);
    assert_eq!(o3_at(&second), 4);
    let unretired = steps(&[&warm(S1, CUT), &uncounted, &warm(S2, CUT)]);
    assert_eq!(judge(&unretired), Ok(()));
    let then_counted = steps(&[&warm(S1, CUT), &uncounted, &dropped(S1, CUT), &cold(S2)]);
    assert_eq!(judge(&then_counted), Ok(()));
    let counted_first = steps(&[&warm(S1, CUT), &dropped(S1, CUT), &uncounted, &cold(S2)]);
    assert_eq!(o3_at(&counted_first), 5);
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
    let redropped = steps(&[
        &warm(S1, CUT),
        &dropped(S1, CUT),
        &dropped(S1, OTHER_CUT),
        &[Step::Fenced {
            tenure: S2,
            durable: Some(CUT),
        }],
        &dropped(S2, CUT),
        &cold(S3),
    ]);
    assert_eq!(o3_at(&redropped), 7);
}

/// The retired cuts only grow: behind a counted drop of a second cut, a recovery that names the
/// first retired cut still fails O3. A fence that reads a retired cut expects that cut, so a
/// cold recovery of its tenure fails O3. Behind a cold tenure that follows the drop, a later
/// tenure's recovery that names the cut fails O3. A second `Recovered` step of the dropping
/// tenure that names the cut fails O3.
#[test]
fn a_retired_cut_stays_retired_behind_a_later_counted_drop_and_under_a_fence_that_reads_it() {
    let both = steps(&[
        &warm(S1, CUT),
        &dropped(S1, CUT),
        &warm(S2, OTHER_CUT),
        &dropped(S2, OTHER_CUT),
    ]);
    assert_eq!(judge(&both), Ok(()));
    assert_eq!(o3_at(&steps(&[&both, &warm(S3, CUT)])), 7);
    assert_eq!(o3_at(&steps(&[&both, &warm(S3, OTHER_CUT)])), 7);
    let reread = [
        Step::Fenced {
            tenure: S2,
            durable: Some(CUT),
        },
        Step::Recovered {
            tenure: S2,
            cut: None,
        },
    ];
    let cold_under_it = steps(&[&warm(S1, CUT), &dropped(S1, CUT), &reread]);
    assert_eq!(o3_at(&cold_under_it), 4);
    let behind_a_cold_tenure =
        steps(&[&warm(S1, CUT), &dropped(S1, CUT), &cold(S2), &warm(S3, CUT)]);
    assert_eq!(o3_at(&behind_a_cold_tenure), 6);
    let named_again = steps(&[
        &warm(S1, CUT),
        &dropped(S1, CUT),
        &[Step::Recovered {
            tenure: S1,
            cut: Some(CUT),
        }],
    ]);
    assert_eq!(o3_at(&named_again), 3);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Across {
    Covered,
    CoveredAheadOfTheRestore,
    Uncovered,
    CoveredAlone,
    Alone,
}

fn restored_across_the_hits_response(across: Across, refused: bool) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let invalidate = |s: &mut Script, at: Across| {
        if at == across {
            let mut cover = s.begin_invalidate(K);
            cover.set_covers(Cover::Range { lo: 2, hi: 2 });
            s.close(cover, Some(Outcome::Acknowledged));
        }
    };
    let later = OpId(900);
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, None);
    first.set_version(1);
    if refused {
        s.close(first, Some(REFUSED));
    } else {
        s.close_custody(first, timed_out);
    }
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let mut second = s.begin_publish(K, A, BODY, None);
    second.set_version(2);
    s.close_custody(second, timed_out);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    s.evict(K, A);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    invalidate(&mut s, Across::CoveredAheadOfTheRestore);
    let alone = matches!(across, Across::CoveredAlone | Across::Alone);
    let again = (!alone).then(|| s.open(later, ActionKind::Restore, K, Some(A)));
    invalidate(&mut s, Across::Covered);
    invalidate(&mut s, Across::CoveredAlone);
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    if let Some(again) = again {
        s.close(again, None);
    }
    let served = edited(&s.finish(), |rows| {
        for row in rows.iter_mut().filter(|row| row.op == later) {
            row.cut = Some(OTHER_CUT);
        }
    });
    (served, hit)
}

#[test]
fn a_cover_that_a_restore_across_the_hits_response_can_precede_leaves_the_hit_explained() {
    let across = |across: Across, refused: bool| {
        let (served, hit) = restored_across_the_hits_response(across, refused);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let publications: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish)
            .collect();
        let [first, retry] = publications[..] else {
            panic!("the first publication and the retry: {publications:?}");
        };
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore)
            .collect();
        let [removed, later] = restores[..] else {
            panic!("two restores in the hit's tenure: {restores:?}");
        };
        let eviction = (rows.iter())
            .find(|row| row.kind == ActionKind::Evict)
            .expect("the eviction");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        let invalidation = (rows.iter()).find(|row| row.kind == ActionKind::Invalidate);
        assert_eq!(first.pending_effect(), !refused, "{across:?}");
        assert_eq!((first.version, retry.version), (Some(1), Some(2)));
        assert!(retry.pending_effect() && log.tag(retry) == T1_SECOND);
        for row in [removed, later, eviction, lookup] {
            assert_eq!(log.tag(row), T1_THIRD, "{across:?}");
            assert!(row.records_event() && !row.evidence.is_recovery());
        }
        assert_eq!((removed.cut, later.cut), (Some(OTHER_CUT), Some(OTHER_CUT)));
        assert!(removed.responded < eviction.responded && eviction.responded < lookup.invoked);
        assert!(later.invoked.is_some() && lookup.invoked < later.invoked);
        assert!(later.invoked < lookup.responded && lookup.responded < later.responded);
        assert_eq!(
            invalidation.is_some(),
            across != Across::Uncovered,
            "{across:?}"
        );
        if let Some(invalidation) = invalidation {
            assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
            assert_eq!(invalidation.covers, Some(Cover::Range { lo: 2, hi: 2 }));
            assert_eq!(log.domain(invalidation), T1_THIRD, "{across:?}");
            assert!(lookup.invoked < invalidation.invoked, "{across:?}");
            assert!(invalidation.responded < lookup.responded, "{across:?}");
            assert_eq!(
                invalidation.responded < later.invoked,
                across == Across::CoveredAheadOfTheRestore,
                "{across:?}"
            );
        }
        (served, hit)
    };
    let mut unexpected = Vec::new();
    for (shape, refused) in [
        (Across::Covered, false),
        (Across::Covered, true),
        (Across::Uncovered, false),
        (Across::Uncovered, true),
    ] {
        let explained = check(&across(shape, refused).0);
        if !matches!(explained, Verdict::Pass(_)) {
            unexpected.push(format!("{shape:?} {refused}: {explained:?}"));
        }
    }
    let (served, hit) = across(Across::CoveredAheadOfTheRestore, false);
    if !revived_at(&served, hit) {
        unexpected.push(format!("CoveredAheadOfTheRestore: {:?}", check(&served)));
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[test]
fn a_cover_inside_the_hit_counts_where_a_removal_took_out_each_restore_the_hit_can_follow() {
    let judged = |across: Across| {
        let (served, hit) = restored_across_the_hits_response(across, false);
        let rows = served.rows();
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore)
            .collect();
        let eviction = (rows.iter())
            .find(|row| row.kind == ActionKind::Evict)
            .expect("the eviction");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        let invalidation = (rows.iter()).find(|row| row.kind == ActionKind::Invalidate);
        let alone = across != Across::Covered;
        assert_eq!(restores.len(), if alone { 1 } else { 2 }, "{across:?}");
        assert!(restores[0].responded < eviction.responded, "{across:?}");
        assert!(eviction.responded < lookup.invoked, "{across:?}");
        assert!(eviction.records_event() && !eviction.evidence.is_recovery());
        assert_eq!(
            invalidation.is_some(),
            across != Across::Alone,
            "{across:?}"
        );
        if let Some(invalidation) = invalidation {
            assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
            assert_eq!(invalidation.covers, Some(Cover::Range { lo: 2, hi: 2 }));
            assert!(lookup.invoked < invalidation.invoked, "{across:?}");
            assert!(invalidation.responded < lookup.responded, "{across:?}");
        }
        let mut zero = SearchBudget::new(0);
        let unsearched = check_within(&served, Geometry::GOLDEN, &mut zero);
        (unsearched, check(&served), hit)
    };
    let spent = Verdict::Inconclusive(Inconclusive::SearchBound { limit: 0 });
    let (unsearched, searched, _) = judged(Across::CoveredAlone);
    assert_eq!(unsearched, spent);
    let refused = rule(&searched).map(|(obligation, _)| obligation);
    assert_eq!(refused, Some(Obligation::History), "{searched:?}");
    let (unsearched, searched, _) = judged(Across::Alone);
    assert_eq!(unsearched, spent);
    let refused = rule(&searched).map(|(obligation, _)| obligation);
    assert_eq!(refused, Some(Obligation::History), "{searched:?}");
    let (unsearched, searched, _) = judged(Across::Covered);
    assert_eq!(unsearched, spent);
    assert!(matches!(searched, Verdict::Pass(_)), "{searched:?}");
}

fn captured_behind_a_sampled_retry(later: u64) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, None);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let mut retry = s.begin_publish(K, A, BODY, None);
    retry.set_clock(ClockSample::Seconds(2));
    retry.set_target(Place::AtLeast(Tenure::INITIAL));
    s.close_custody(retry, timed_out);
    let miss = s.begin_lookup(K, ClockSample::Seconds(later));
    s.end_lookup(miss, MISSING, None);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

/// One tenure's owner samples one monotonic timeline, so a retry that samples second 2 takes effect in no
/// tenure where a later row samples second 1.
#[test]
fn a_retry_whose_sample_a_later_sample_of_its_tenure_refuses_vouches_for_no_capture() {
    let behind = |later: u64| {
        let (served, hit) = captured_behind_a_sampled_retry(later);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's retry");
        let fill = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Fill)
            .expect("the retry's fill");
        let miss = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING))
            .expect("the miss");
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        assert!(retry.pending_effect() && retry.op == fill.op);
        assert_eq!((retry.sample(), miss.sample()), (Some(2), Some(later)));
        assert_eq!(log.place(retry), Place::AtLeast(Tenure::INITIAL));
        assert_eq!((log.tag(fill), log.latest(retry)), (T1_SECOND, T1_SECOND));
        assert_eq!((log.tag(miss), log.tag(capture)), (T1_SECOND, T1_SECOND));
        assert!(retry.custody_end < miss.invoked && miss.responded < capture.responded);
        assert_eq!(capture.cut, Some(OTHER_CUT));
        (served, hit)
    };
    let (refused, hit) = behind(1);
    assert!(revived_at(&refused, hit), "{:?}", check(&refused));
    let admitted = check(&behind(2).0);
    assert!(matches!(admitted, Verdict::Pass(_)), "{admitted:?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Current {
    UntilBehindTheExpiryEnd,
    UntilBehindTheEviction,
    UntilAnInvalidationBehindTheEviction,
    Unpublished,
    UntilAheadOfTheExpiryEnd,
    Never,
}

pub(super) fn evicted_beside_a_fill_around_an_expiry_end(current: Current) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let publish = |s: &mut Script, fill: Option<OpId>| {
        if let Some(fill) = fill {
            let open = s.open(fill, ActionKind::Publish, K, Some(B));
            s.close(open, Some(Outcome::Acknowledged));
        }
    };
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, Some(1));
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let retry = s.begin_publish(K, A, BODY, Some(3));
    s.close_custody(retry, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let mut fill = (current != Current::Never).then(|| s.fill(K, B, BODY));
    let evicting = s.begin_ended(K, A, VisibilityCause::Eviction);
    if current == Current::UntilAheadOfTheExpiryEnd {
        publish(&mut s, fill.take());
    }
    if current == Current::UntilBehindTheEviction {
        let expiring = s.begin_ended(K, A, VisibilityCause::Expiry);
        s.close(evicting, None);
        publish(&mut s, fill.take());
        s.close(expiring, None);
    } else {
        s.ended(K, A, VisibilityCause::Expiry);
        s.close(evicting, None);
    }
    match current {
        Current::UntilBehindTheExpiryEnd => publish(&mut s, fill),
        Current::UntilAnInvalidationBehindTheEviction => {
            s.invalidate(K, Outcome::Acknowledged);
        }
        _ => {}
    }
    (s.finish(), hit)
}

/// The key model refuses a logical eviction of a resident label while a fill of the key is current, so an
/// eviction that such a fill orders behind the expiry end leaves that end ahead of the retry's deadline.
/// A fill acknowledged before the eviction remains current at the eviction when every row that ends the
/// fill follows the eviction.
#[test]
fn an_eviction_that_a_current_fill_orders_behind_the_expiry_end_excuses_no_end() {
    let beside = |current: Current| {
        let (served, hit) = evicted_beside_a_fill_around_an_expiry_end(current);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let ended = |cause: VisibilityCause| {
            let mut ends = (rows.iter())
                .filter(|row| row.kind == ActionKind::VisibilityEnded && row.cause == Some(cause));
            let end = ends.next().expect("a visibility end of the cause");
            assert!(ends.next().is_none(), "{current:?}: two ends by {cause:?}");
            end
        };
        let (expired, evicting) = (
            ended(VisibilityCause::Expiry),
            ended(VisibilityCause::Eviction),
        );
        let retry = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish && row.label == Some(A))
            .nth(1)
            .expect("the cold tenure's retry");
        let fill = (rows.iter()).find(|row| row.kind == ActionKind::Fill && row.label == Some(B));
        let publication =
            (rows.iter()).find(|row| row.kind == ActionKind::Publish && row.label == Some(B));
        let invalidation = (rows.iter()).find(|row| row.kind == ActionKind::Invalidate);
        assert_eq!((retry.deadline, log.tag(retry)), (Some(3), T1_SECOND));
        assert!(evicting.is_logical_eviction() && evicting.records_event());
        assert_eq!(
            (log.tag(expired), log.tag(evicting)),
            (T1_SECOND, T1_SECOND)
        );
        let (began, lapsed) = (evicting.interval(), expired.interval());
        assert!(began.0 < lapsed.1 && lapsed.0 < began.1, "{current:?}");
        assert_eq!(fill.is_some(), current != Current::Never, "{current:?}");
        if let Some(fill) = fill {
            assert_eq!(fill.outcome, Some(Outcome::Acknowledged), "{current:?}");
            assert_eq!((log.tag(fill), fill.key()), (T1_SECOND, Some(K)));
            assert!(fill.responded < evicting.invoked, "{current:?}");
        }
        let stands = publication.map(|publication| {
            let fill = fill.expect("the publication's fill");
            assert_eq!(fill.op, publication.op, "{current:?}");
            assert_eq!(publication.outcome, Some(Outcome::Acknowledged));
            let (opened, closed) = publication.interval();
            (
                evicting.interval().1 < opened,
                expired.interval().1 < opened,
                closed < expired.interval().0,
            )
        });
        let published = match current {
            Current::UntilBehindTheExpiryEnd => Some((true, true, false)),
            Current::UntilBehindTheEviction => Some((true, false, false)),
            Current::UntilAheadOfTheExpiryEnd => Some((false, false, true)),
            Current::UntilAnInvalidationBehindTheEviction
            | Current::Unpublished
            | Current::Never => None,
        };
        assert_eq!(stands, published, "{current:?}");
        assert_eq!(
            invalidation.is_some(),
            current == Current::UntilAnInvalidationBehindTheEviction
        );
        if let Some(invalidation) = invalidation {
            assert_eq!(invalidation.outcome, Some(Outcome::Acknowledged));
            assert_eq!((invalidation.key(), invalidation.covers), (Some(K), None));
            assert_eq!(log.tag(invalidation), T1_SECOND);
            assert!(evicting.responded < invalidation.invoked);
        }
        (served, hit)
    };
    let spent = Verdict::Inconclusive(Inconclusive::SearchBound { limit: 0 });
    let unsearched =
        |served: &History| check_within(served, Geometry::GOLDEN, &mut SearchBudget::new(0));
    for current in [
        Current::UntilBehindTheExpiryEnd,
        Current::UntilBehindTheEviction,
        Current::UntilAnInvalidationBehindTheEviction,
        Current::Unpublished,
    ] {
        let (served, hit) = beside(current);
        let judged = check(&served);
        assert!(revived_at(&served, hit), "{current:?}: {judged:?}");
        assert_eq!(unsearched(&served), spent, "{current:?}");
    }
    for excused in [Current::UntilAheadOfTheExpiryEnd, Current::Never] {
        let (served, _) = beside(excused);
        let legal = check(&served);
        assert!(matches!(legal, Verdict::Pass(_)), "{excused:?}: {legal:?}");
        assert_eq!(unsearched(&served), spent, "{excused:?}");
    }
}

fn ended_across_a_sample_of_an_earlier_fill(served_other: bool) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, Some(1));
    s.close_custody(first, timed_out);
    let mut other = s.begin_publish(K, B, BODY, None);
    other.set_clock(ClockSample::Seconds(3));
    other.set_target(Place::AtLeast(Tenure::INITIAL));
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let retry = s.begin_publish(K, A, BODY, Some(3));
    s.close_custody(retry, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    if served_other {
        let open = s.begin_lookup(K, ClockSample::Seconds(2));
        let used = s.end_lookup(open, HIT, Some(B));
        s.deliver(used, K, B, BODY, Outcome::Complete, bytes(K, B, BODY));
    }
    s.ended(K, A, VisibilityCause::Expiry);
    s.close_custody(other, timed_out);
    (s.finish(), hit)
}

/// A hit needs a publication of its label to take hold, and a cancelled or timed-out publication lands only
/// in its fill's segment, so the only publication of a served label samples the clock of its fill's tenure.
#[test]
fn a_sample_of_a_publication_that_its_labels_hit_lands_in_an_earlier_tenure_excuses_no_expiry_end()
{
    let across = |served_other: bool| {
        let (served, hit) = ended_across_a_sample_of_an_earlier_fill(served_other);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish && row.label == Some(A))
            .expect("the cold tenure's retry");
        let other = (rows.iter())
            .find(|row| row.kind == ActionKind::Publish && row.label == Some(B))
            .expect("the publication of the other label");
        let filled = (rows.iter())
            .find(|row| row.kind == ActionKind::Fill && row.op == other.op)
            .expect("the other label's fill");
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        let used = (rows.iter()).find(|row| {
            row.kind == ActionKind::Lookup && row.outcome == Some(HIT) && row.label == Some(B)
        });
        assert_eq!((retry.deadline, other.sample()), (Some(3), Some(3)));
        assert_eq!(
            (log.tag(retry), log.tag(filled)),
            (T1_SECOND, Tenure::INITIAL)
        );
        assert!(other.pending_effect());
        assert_eq!(log.place(other), Place::AtLeast(Tenure::INITIAL));
        assert_eq!(
            (log.latest(other), log.clock_domain(other)),
            (T1_SECOND, None)
        );
        assert_eq!(ended.cause, Some(VisibilityCause::Expiry));
        assert_eq!(log.tag(ended), T1_SECOND);
        assert!(other.invoked < ended.responded && ended.responded < other.custody_end);
        assert_eq!(used.is_some(), served_other);
        if let Some(used) = used {
            assert_eq!((log.tag(used), used.sample()), (T1_SECOND, Some(2)));
            assert!(other.invoked < used.invoked && used.responded < ended.responded);
        }
        (served, hit)
    };
    let (elsewhere, hit) = across(true);
    assert!(revived_at(&elsewhere, hit), "{:?}", check(&elsewhere));
    let unforced = check(&across(false).0);
    assert!(matches!(unforced, Verdict::Pass(_)), "{unforced:?}");
}

fn ended_beside_a_lookup_of_another_key(across: bool) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, Some(1));
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let retry = s.begin_publish(K, A, BODY, Some(3));
    s.close_custody(retry, timed_out);
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let ended = s.begin_ended(K, A, VisibilityCause::Expiry);
    let sampled = s.begin_lookup(J, ClockSample::Seconds(3));
    if across {
        s.close(ended, None);
        s.end_lookup(sampled, MISSING, None);
    } else {
        s.end_lookup(sampled, MISSING, None);
        s.close(ended, None);
    }
    (s.finish(), hit)
}

/// The lookup of another key read the second of the end's deadline, and it is open when the end responds. One
/// clock had reached that second while both were open, so the end can have read it, and the retry explains the
/// hit. It need not have: an end that came a moment too early leaves the same rows. So the check says neither.
/// Where the lookup is answered first it bears the second out. The search of one key alone, which no capture
/// reaches, samples an expiry end at the latest sample of its tenure that ended before the end responded, and
/// refuses the history with the lookup still open there.
#[test]
fn an_expiry_end_can_have_read_a_sample_of_another_key_that_is_open_when_it_responds() {
    let beside = |across: bool| {
        let (served, hit) = ended_beside_a_lookup_of_another_key(across);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's retry");
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        let sampled = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.key() == Some(J))
            .expect("the lookup of the other key");
        assert_eq!((retry.deadline, sampled.sample()), (Some(3), Some(3)));
        assert_eq!(ended.cause, Some(VisibilityCause::Expiry));
        assert_eq!((ended.key(), sampled.acquired_key()), (Some(K), Some(J)));
        assert_eq!((log.tag(ended), log.tag(sampled)), (T1_SECOND, T1_SECOND));
        assert!(ended.invoked < sampled.invoked && sampled.invoked < ended.responded);
        assert_eq!(ended.responded < sampled.responded, across);
        (served, hit)
    };
    for across in [true, false] {
        let (served, _) = beside(across);
        let judged = check(&served);
        let due = match judged {
            Verdict::Inconclusive(Inconclusive::UnplacedSample { .. }) => across,
            Verdict::Pass(_) => !across,
            _ => false,
        };
        assert!(due, "{across}: {judged:?}");
        let alone = key_search(&retry_alone(&served));
        assert_eq!(alone.is_ok_and(|admitted| admitted.is_ok()), !across);
    }
}

fn restored_around_the_hit(around: bool) -> (History, OpId) {
    let later = OpId(900);
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(OTHER_CUT));
    let restore = around.then(|| s.open(later, ActionKind::Restore, K, Some(A)));
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    let restore = restore.unwrap_or_else(|| s.open(later, ActionKind::Restore, K, Some(A)));
    s.close(restore, None);
    let served = edited(&s.finish(), |rows| {
        for row in rows.iter_mut().filter(|row| row.op == later) {
            row.cut = Some(OTHER_CUT);
        }
    });
    (served, hit)
}

/// A restore takes effect between its invocation and its response, so one that is open across the whole
/// lookup can take effect before the hit.
#[test]
fn the_only_restore_of_a_warm_tenure_that_spans_its_hit_holds_the_member_before_the_hit() {
    let spanning = |around: bool| {
        let (served, hit) = restored_around_the_hit(around);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let restores: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Restore)
            .collect();
        let [restore] = restores[..] else {
            panic!("one restore in the warm tenure: {restores:?}");
        };
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        assert!(restore.records_event() && !restore.evidence.is_recovery());
        assert_eq!((restore.key(), restore.label), (Some(K), Some(A)));
        assert_eq!(
            (restore.cut, log.tag(restore)),
            (Some(OTHER_CUT), T1_SECOND)
        );
        assert_eq!(log.tag(lookup), T1_SECOND);
        assert!(restore.invoked.is_some() && lookup.responded < restore.responded);
        assert_eq!(restore.invoked < lookup.invoked, around);
        assert_eq!(lookup.responded < restore.invoked, !around);
        (served, hit)
    };
    let held = check(&spanning(true).0);
    assert!(matches!(held, Verdict::Pass(_)), "{held:?}");
    let (behind, hit) = spanning(false);
    assert!(revived_at(&behind, hit), "{:?}", check(&behind));
}

fn captured_ahead_of_a_pending_publication(deadline: Option<u64>) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    s.publish(K, A, BODY);
    let entry = s.captured(RECOVERED, (K, A), CUT, (0, 1));
    let other = s.begin_publish(K, B, BODY, deadline);
    s.close_custody(other, timed_out);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.lookup(K, MISSING, None);
    (s.finish(), entry)
}

/// Every segment's clock starts at second 0, so the key model lands no publication whose deadline is second
/// 0, and such a publication of another label takes no captured entry out of the retained set.
#[test]
fn a_pending_publication_whose_deadline_has_passed_at_second_0_leaves_the_captured_entry_retained()
{
    let judged = |deadline: Option<u64>| {
        let (history, entry) = captured_ahead_of_a_pending_publication(deadline);
        let rows: Vec<_> = history.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let other = (rows.iter())
            .find(|row| row.kind == ActionKind::Publish && row.label == Some(B))
            .expect("the publication of the other label");
        let capture = (rows.iter())
            .find(|row| row.kind == ActionKind::Captured)
            .expect("the capture");
        assert!(other.pending_effect() && !other.evidence.is_recovery());
        assert_eq!((other.deadline, other.sample()), (deadline, None));
        assert_eq!((other.key(), log.tag(other)), (Some(K), Tenure::INITIAL));
        assert!(capture.responded < other.invoked);
        assert!(!rows.iter().any(|row| row.kind == ActionKind::Restore));
        (check(&history), entry)
    };
    let (lost, entry) = judged(Some(0));
    let Verdict::Violation(failed) = lost else {
        panic!("a publication that cannot land: {lost:?}");
    };
    assert_eq!(
        (failed.obligation, failed.rule.text(), failed.op),
        (Obligation::Restart, LOST, entry)
    );
    for landing in [None, Some(1)] {
        let (excused, _) = judged(landing);
        assert!(
            matches!(excused, Verdict::Pass(_)),
            "{landing:?}: {excused:?}"
        );
    }
}

fn covered_around_an_expiry_end_of_another_label(ended: bool) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, None);
    first.set_version(1);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let mut retry = s.begin_publish(K, A, BODY, None);
    retry.set_version(2);
    s.close_custody(retry, timed_out);
    let mut other = s.begin_publish(K, B, BODY, Some(10));
    other.set_version(3);
    s.close(other, Some(Outcome::Acknowledged));
    let mut cover = s.begin_invalidate(K);
    cover.set_covers(Cover::Range { lo: 2, hi: 3 });
    if ended {
        s.ended(K, B, VisibilityCause::Expiry);
    }
    let open = s.begin_lookup(K, ClockSample::Seconds(1));
    s.close(cover, Some(Outcome::Acknowledged));
    let hit = s.end_lookup(open, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

/// The key model accepts a visibility end by expiry ahead of its label's deadline only once the label is
/// covered or removed, so a cover that alone excuses such an end of another label takes effect before it.
#[test]
fn a_cover_that_an_expiry_end_of_another_label_orders_ahead_of_the_hit_leaves_it_unexplained() {
    let around = |ended: bool| {
        let (served, hit) = covered_around_an_expiry_end_of_another_label(ended);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish && row.label == Some(A))
            .expect("the cold tenure's retry");
        let other = (rows.iter())
            .find(|row| row.kind == ActionKind::Publish && row.label == Some(B))
            .expect("the publication of the other label");
        let cover = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the cover");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        let end = (rows.iter()).find(|row| row.kind == ActionKind::VisibilityEnded);
        assert!(retry.pending_effect() && retry.version == Some(2));
        assert_eq!(other.outcome, Some(Outcome::Acknowledged));
        assert_eq!((other.version, other.deadline), (Some(3), Some(10)));
        assert_eq!((log.tag(retry), log.tag(other)), (T1_SECOND, T1_SECOND));
        assert_eq!(cover.outcome, Some(Outcome::Acknowledged));
        assert_eq!(cover.covers, Some(Cover::Range { lo: 2, hi: 3 }));
        assert_eq!((log.domain(cover), lookup.sample()), (T1_SECOND, Some(1)));
        assert!(other.responded < cover.invoked && cover.invoked < lookup.invoked);
        assert!(lookup.invoked < cover.responded && cover.responded < lookup.responded);
        assert_eq!(end.is_some(), ended);
        if let Some(end) = end {
            assert_eq!(end.cause, Some(VisibilityCause::Expiry));
            assert_eq!((end.key(), end.label), (Some(K), Some(B)));
            assert!(end.records_event() && log.tag(end) == T1_SECOND);
            assert!(cover.invoked < end.responded && end.responded < lookup.invoked);
        }
        (served, hit)
    };
    let (covered, hit) = around(true);
    assert!(revived_at(&covered, hit), "{:?}", check(&covered));
    let unordered = check(&around(false).0);
    assert!(matches!(unordered, Verdict::Pass(_)), "{unordered:?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lapsed {
    BehindTheRestore,
    BehindTheRestoreOfAnAcknowledgedRetry,
    AheadOfTheRestore,
}

fn restored_inside_an_expiry_end_ahead_of_its_sample(lapsed: Lapsed) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let acknowledged = lapsed == Lapsed::BehindTheRestoreOfAnAcknowledgedRetry;
    let mut s = Script::new();
    let mut first = s.begin_publish(K, A, BODY, None);
    first.set_version(1);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), Some(THIRD_CUT));
    let mut retry = s.begin_publish(K, A, BODY, Some(3));
    retry.set_version(2);
    if acknowledged {
        s.close(retry, Some(Outcome::Acknowledged));
    } else {
        s.close_custody(retry, timed_out);
    }
    let ended = s.begin_ended(K, A, VisibilityCause::Expiry);
    if lapsed == Lapsed::AheadOfTheRestore {
        let miss = s.begin_lookup(K, ClockSample::Seconds(3));
        s.end_lookup(miss, MISSING, None);
    }
    s.restore(K, A, THIRD_CUT);
    if lapsed == Lapsed::AheadOfTheRestore {
        s.close(ended, None);
    } else {
        let miss = s.begin_lookup(K, ClockSample::Seconds(3));
        s.close(ended, None);
        s.end_lookup(miss, MISSING, None);
    }
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    let mut cover = s.begin_invalidate(K);
    cover.set_covers(Cover::Range { lo: 1, hi: 1 });
    s.close(cover, Some(Outcome::Acknowledged));
    s.restore(K, A, OTHER_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

/// A visibility end by expiry of a label published in its tenure takes effect at a sample at or past the
/// deadline. An end that is open across a restore can stand behind it, so the end alone asks for no retry.
/// Here the cover bars the first version from the hit behind both restores, so the retry supplied that hit.
/// The label landed in the retry's tenure, and the restore there from the older cut is refused wherever the
/// sample stands.
#[test]
fn a_restore_over_an_attempt_of_its_own_tenure_is_refused_wherever_the_open_end_reads_its_second() {
    let across = |lapsed: Lapsed| {
        let (served, hit) = restored_inside_an_expiry_end_ahead_of_its_sample(lapsed);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the retry");
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        let restore = (rows.iter())
            .find(|row| row.kind == ActionKind::Restore)
            .expect("the restore inside the end");
        let miss = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.outcome == Some(MISSING))
            .expect("the miss");
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        let cover = (rows.iter())
            .find(|row| row.kind == ActionKind::Invalidate)
            .expect("the cover of the first version");
        let acknowledged = lapsed == Lapsed::BehindTheRestoreOfAnAcknowledgedRetry;
        assert_eq!(retry.pending_effect(), !acknowledged, "{lapsed:?}");
        assert_eq!((retry.version, retry.deadline), (Some(2), Some(3)));
        assert_eq!((log.tag(retry), miss.sample()), (T1_SECOND, Some(3)));
        assert_eq!(ended.cause, Some(VisibilityCause::Expiry));
        for row in [ended, restore, miss, capture] {
            assert_eq!(log.tag(row), T1_SECOND, "{lapsed:?}");
        }
        assert_eq!(
            (restore.cut, capture.cut),
            (Some(THIRD_CUT), Some(OTHER_CUT))
        );
        assert!(ended.invoked < restore.responded && restore.responded < ended.responded);
        assert!(ended.invoked < miss.invoked && ended.responded < capture.responded);
        assert_eq!(
            miss.responded < restore.responded,
            lapsed == Lapsed::AheadOfTheRestore,
            "{lapsed:?}"
        );
        if lapsed != Lapsed::AheadOfTheRestore {
            assert!(restore.responded < miss.invoked && miss.invoked < ended.responded);
        }
        assert_eq!(cover.covers, Some(Cover::Range { lo: 1, hi: 1 }));
        assert_eq!(log.domain(cover), T1_THIRD);
        (served, hit)
    };
    for lapsed in [
        Lapsed::AheadOfTheRestore,
        Lapsed::BehindTheRestore,
        Lapsed::BehindTheRestoreOfAnAcknowledgedRetry,
    ] {
        let (served, _) = across(lapsed);
        let refused = restored_what_landed_above(&served);
        assert!(refused, "{lapsed:?}: {:?}", check(&served));
    }
}

fn restored_behind_two_retries(carrying: bool, supplying: bool) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let retry = |s: &mut Script, retried: bool| {
        if retried {
            let retry = s.begin_publish(K, A, BODY, None);
            s.close_custody(retry, timed_out);
        }
    };
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, None);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    retry(&mut s, carrying);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    retry(&mut s, supplying);
    let ended = s.begin_ended(K, A, VisibilityCause::GraceEnd);
    s.restore(K, A, OTHER_CUT);
    s.close(ended, None);
    s.captured(RECOVERED, (K, A), THIRD_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_FOURTH), Some(THIRD_CUT));
    s.restore(K, A, THIRD_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

/// A label publishes once, so the retry that carries a capture of one tenure and the retry that supplies a
/// removal of a later tenure cannot both take hold.
#[test]
fn a_capture_carried_by_one_retry_and_a_removal_supplied_by_another_are_not_credited_together() {
    let behind = |carrying: bool, supplying: bool| {
        let (served, hit) = restored_behind_two_retries(carrying, supplying);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retries: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish)
            .skip(1)
            .collect();
        let tenures: Vec<_> = retries.iter().map(|retry| log.tag(retry)).collect();
        let expected: Vec<_> = [(carrying, T1_SECOND), (supplying, T1_THIRD)]
            .into_iter()
            .filter_map(|(retried, tenure)| retried.then_some(tenure))
            .collect();
        assert_eq!(tenures, expected);
        for retry in &retries {
            assert!(retry.pending_effect() && !retry.evidence.is_recovery());
            assert_eq!((retry.key(), retry.label), (Some(K), Some(A)));
        }
        let ended = (rows.iter())
            .find(|row| row.kind == ActionKind::VisibilityEnded)
            .expect("the visibility end");
        let restore = (rows.iter())
            .find(|row| row.kind == ActionKind::Restore)
            .expect("the restore inside the end");
        let captures: Vec<_> = (rows.iter())
            .filter(|row| row.kind == ActionKind::Captured)
            .collect();
        let [_, carried, held] = captures[..] else {
            panic!("a capture ahead of the drop and two behind it: {captures:?}");
        };
        assert_eq!(ended.cause, Some(VisibilityCause::GraceEnd));
        assert_eq!((log.tag(ended), log.tag(restore)), (T1_THIRD, T1_THIRD));
        assert!(ended.invoked < restore.responded && restore.responded < ended.responded);
        assert_eq!(
            (carried.cut, log.tag(carried)),
            (Some(OTHER_CUT), T1_SECOND)
        );
        assert_eq!((held.cut, log.tag(held)), (Some(THIRD_CUT), T1_THIRD));
        assert_eq!(restore.cut, Some(OTHER_CUT));
        assert!(ended.responded < held.responded);
        (served, hit)
    };
    let mut unexpected = Vec::new();
    for (carrying, supplying) in [(true, true), (true, false), (false, true), (false, false)] {
        let (served, hit) = behind(carrying, supplying);
        if !revived_at(&served, hit) {
            unexpected.push(format!("{carrying} {supplying}: {:?}", check(&served)));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

fn captured_behind_a_dated_retry(deadline: u64) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, None);
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let retry = s.begin_publish(K, A, BODY, Some(deadline));
    s.close_custody(retry, timed_out);
    s.captured(RECOVERED, (K, A), OTHER_CUT, (0, 1));
    s.activate(RECOVERED, Some(T1_THIRD), Some(OTHER_CUT));
    s.restore(K, A, OTHER_CUT);
    let hit = s.lookup(K, HIT, Some(A));
    s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
    (s.finish(), hit)
}

/// The capturing tenure records no sample, so the retry's deadline alone decides whether the retry holds the
/// member at the capture.
#[test]
fn a_retry_whose_deadline_has_passed_at_second_0_holds_no_member_at_the_capture() {
    let behind = |deadline: u64| {
        let (served, hit) = captured_behind_a_dated_retry(deadline);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Publish)
            .expect("the cold tenure's retry");
        let capture = (rows.iter())
            .rfind(|row| row.kind == ActionKind::Captured)
            .expect("the capture behind the drop");
        assert!(retry.pending_effect() && retry.deadline == Some(deadline));
        assert_eq!((log.tag(retry), log.tag(capture)), (T1_SECOND, T1_SECOND));
        assert!(retry.custody_end < capture.responded);
        let sampled = (rows.iter()).any(|row| log.tag(row) == T1_SECOND && row.sample().is_some());
        assert!(!sampled, "a sample in the capturing tenure");
        (served, hit)
    };
    let (lapsed, hit) = behind(0);
    assert!(revived_at(&lapsed, hit), "{:?}", check(&lapsed));
    let dated = check(&behind(1).0);
    assert!(matches!(dated, Verdict::Pass(_)), "{dated:?}");
}

/// The same history with its first publication refused, so that the retry is the only publication of the
/// member's label the key search can land.
fn retry_alone(served: &History) -> History {
    edited(served, |rows| {
        let first = (rows.iter_mut())
            .find(|row| row.kind == ActionKind::Publish)
            .expect("the first publication");
        assert!(first.pending_effect() && first.label == Some(A));
        first.outcome = Some(REFUSED);
        first.custody_end = None;
    })
}

/// The key search's own verdict on `history`, apart from every other judgment.
fn key_search(history: &History) -> Result<Result<(), super::verdict::Violation>, Inconclusive> {
    let all: Vec<_> = history.rows().iter().collect();
    let log = super::tenure::ActivationLog::of(&all).expect("an activation log");
    let live: Vec<_> = (all.iter().copied())
        .filter(|row| !row.evidence.is_recovery())
        .collect();
    let mut budget = SearchBudget::per_key();
    let mut activations = Activations::default();
    super::candidates::judge_candidates(&live, &log, &mut activations, |_, ops, constrain| {
        budget.start_key();
        super::search::linearize(ops, &constrain(ops), &mut budget)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unlandable {
    BesideAPendingCover { published: bool, evicted: bool },
    FilledInsideTheEvictionAheadOfTheRetry,
    FilledInsideTheEvictionBehindTheRetry,
    InvalidatedInsideTheRetry,
}

pub(super) fn retried_where_the_key_search_decides(shape: Unlandable) -> (History, OpId) {
    let timed_out = Outcome::NoInformation(NoInformation::TimedOut);
    let served_hit = |s: &mut Script| {
        let open = s.begin_lookup(K, ClockSample::Seconds(1));
        let hit = s.end_lookup(open, HIT, Some(A));
        s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
        hit
    };
    let mut s = Script::new();
    let first = s.begin_publish(K, A, BODY, Some(1));
    s.close_custody(first, timed_out);
    s.captured(RECOVERED, (K, A), CUT, (0, 1));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.activate(RECOVERED, Some(T1_SECOND), None);
    let hit = match shape {
        Unlandable::BesideAPendingCover { published, evicted } => {
            let retry = s.begin_publish(K, A, BODY, Some(3));
            let hit = served_hit(&mut s);
            let fill = s.fill(K, B, BODY);
            let pending = s.begin_invalidate(K);
            let evicting = s.begin_ended(K, A, VisibilityCause::Eviction);
            s.ended(K, A, VisibilityCause::Expiry);
            s.close(evicting, None);
            if published {
                let open = s.open(fill, ActionKind::Publish, K, Some(B));
                s.close(open, Some(Outcome::Acknowledged));
            }
            s.close_custody(pending, timed_out);
            s.close_custody(retry, timed_out);
            if evicted {
                s.activate(RECOVERED, Some(T1_THIRD), None);
                s.evict(K, A);
            }
            hit
        }
        Unlandable::FilledInsideTheEvictionAheadOfTheRetry => {
            let evicting = s.begin_ended(K, A, VisibilityCause::Eviction);
            s.fill(K, B, BODY);
            let retry = s.begin_publish(K, A, BODY, Some(3));
            s.close_custody(retry, timed_out);
            let hit = served_hit(&mut s);
            s.ended(K, A, VisibilityCause::Expiry);
            s.close(evicting, None);
            hit
        }
        Unlandable::FilledInsideTheEvictionBehindTheRetry => {
            let retry = s.begin_publish(K, A, BODY, Some(3));
            s.close_custody(retry, timed_out);
            let evicting = s.begin_ended(K, A, VisibilityCause::Eviction);
            s.fill(K, B, BODY);
            let hit = served_hit(&mut s);
            s.ended(K, A, VisibilityCause::Expiry);
            s.close(evicting, None);
            hit
        }
        Unlandable::InvalidatedInsideTheRetry => {
            s.fill(K, B, BODY);
            let retry = s.begin_publish(K, A, BODY, Some(3));
            let pending = s.begin_invalidate(K);
            s.close_custody(pending, timed_out);
            s.close_custody(retry, timed_out);
            let hit = served_hit(&mut s);
            let evicting = s.begin_ended(K, A, VisibilityCause::Eviction);
            s.ended(K, A, VisibilityCause::Expiry);
            s.close(evicting, None);
            hit
        }
    };
    (s.finish(), hit)
}

pub(super) const UNLANDABLE: [Unlandable; 6] = [
    Unlandable::BesideAPendingCover {
        published: true,
        evicted: true,
    },
    Unlandable::BesideAPendingCover {
        published: false,
        evicted: true,
    },
    Unlandable::BesideAPendingCover {
        published: true,
        evicted: false,
    },
    Unlandable::FilledInsideTheEvictionAheadOfTheRetry,
    Unlandable::FilledInsideTheEvictionBehindTheRetry,
    Unlandable::InvalidatedInsideTheRetry,
];

pub(super) const LANDABLE: Unlandable = Unlandable::BesideAPendingCover {
    published: false,
    evicted: false,
};

#[test]
fn a_retry_the_key_search_refuses_as_the_labels_one_publication_explains_no_hit() {
    let spent = Verdict::Inconclusive(Inconclusive::SearchBound { limit: 0 });
    let judged = |shape: Unlandable| {
        let (served, hit) = retried_where_the_key_search_decides(shape);
        let rows: Vec<_> = served.rows().iter().collect();
        let log = super::tenure::ActivationLog::of(&rows).expect("an activation log");
        let retry = (rows.iter())
            .filter(|row| row.kind == ActionKind::Publish && row.label == Some(A))
            .nth(1)
            .expect("the cold tenure's retry");
        let lookup = (rows.iter())
            .find(|row| row.kind == ActionKind::Lookup && row.op == hit)
            .expect("the hit");
        let ended = |cause: VisibilityCause| {
            (rows.iter())
                .find(|row| row.kind == ActionKind::VisibilityEnded && row.cause == Some(cause))
                .expect("a visibility end of the cause")
        };
        let (expired, evicting) = (
            ended(VisibilityCause::Expiry),
            ended(VisibilityCause::Eviction),
        );
        let fill = (rows.iter())
            .find(|row| row.kind == ActionKind::Fill && row.label == Some(B))
            .expect("the fill of the other label");
        let invalidation = (rows.iter()).find(|row| row.kind == ActionKind::Invalidate);
        assert!(retry.pending_effect() && retry.deadline == Some(3));
        assert_eq!((log.tag(retry), log.tag(lookup)), (T1_SECOND, T1_SECOND));
        assert_eq!((lookup.outcome, lookup.sample()), (Some(HIT), Some(1)));
        assert_eq!(
            (log.tag(expired), log.tag(evicting)),
            (T1_SECOND, T1_SECOND)
        );
        let (began, lapsed) = (evicting.interval(), expired.interval());
        assert!(began.0 < lapsed.1 && lapsed.0 < began.1, "{shape:?}");
        assert!(lookup.interval().1 < lapsed.0, "{shape:?}");
        assert_eq!(fill.outcome, Some(Outcome::Acknowledged), "{shape:?}");
        assert_eq!(
            fill.interval().1 < began.0,
            matches!(
                shape,
                Unlandable::BesideAPendingCover { .. } | Unlandable::InvalidatedInsideTheRetry
            ),
            "{shape:?}"
        );
        let inside = began.0 < fill.interval().0 && fill.interval().1 < began.1;
        assert_ne!(inside, fill.interval().1 < began.0, "{shape:?}");
        if let Some(invalidation) = invalidation {
            assert!(invalidation.pending_effect() && invalidation.covers.is_none());
            assert!(fill.interval().1 < invalidation.interval().0, "{shape:?}");
            assert!(invalidation.interval().0 < retry.interval().1, "{shape:?}");
        }
        assert_eq!(
            invalidation.is_some(),
            !matches!(
                shape,
                Unlandable::FilledInsideTheEvictionAheadOfTheRetry
                    | Unlandable::FilledInsideTheEvictionBehindTheRetry
            ),
            "{shape:?}"
        );
        let unsearched = check_within(&served, Geometry::GOLDEN, &mut SearchBudget::new(0));
        let alone = key_search(&retry_alone(&served));
        (served, hit, unsearched, alone)
    };
    for shape in UNLANDABLE {
        let (served, hit, unsearched, alone) = judged(shape);
        let refused = alone.map(|admitted| admitted.map_err(|refused| refused.obligation));
        assert_eq!(refused, Ok(Err(Obligation::History)), "{shape:?}");
        assert!(revived_at(&served, hit), "{shape:?}: {:?}", check(&served));
        assert_eq!(unsearched, spent, "{shape:?}");
    }
    let (served, _, unsearched, alone) = judged(LANDABLE);
    assert_eq!(alone, Ok(Ok(())));
    let admitted = check(&served);
    assert!(matches!(admitted, Verdict::Pass(_)), "{admitted:?}");
    assert_eq!(unsearched, spent);
}

/// The expiry-end rules stand in for the key model's judgment of the retry: a hit fails as revived exactly
/// where the key search does not admit the history once the retry is the label's only publication. The two part
/// where a sample of another key is open beside the end, which
/// [`an_expiry_end_can_have_read_a_sample_of_another_key_that_is_open_when_it_responds`] holds.
#[test]
fn the_expiry_end_rules_agree_with_the_key_search_of_the_retry_alone() {
    let unbound = Place::AtLeast(Tenure::INITIAL);
    let bound = Place::In(Tenure::INITIAL);
    let mut histories: Vec<(String, (History, OpId))> = Vec::new();
    let mut hold = |name: String, served: (History, OpId)| histories.push((name, served));
    for ended in [
        Ended::Alone,
        Ended::BehindAMiss(2),
        Ended::BehindAMiss(3),
        Ended::AheadOfAMiss(3),
        Ended::BehindAnEviction,
        Ended::BehindAnInvalidation,
        Ended::InsideAPublication(unbound),
        Ended::InsideAPublication(bound),
        Ended::Overlapping(None),
        Ended::Overlapping(Some(3)),
        Ended::InSequence,
        Ended::BesideAnInvalidation(Invalidation::Refused),
        Ended::BesideAnInvalidation(Invalidation::TimedOut),
        Ended::BesideAnInvalidation(Invalidation::TimedOutAheadOfTheRetry),
    ] {
        hold(format!("{ended:?}"), retried_ahead_of_an_expiry_end(ended));
    }
    for (target, later) in [(unbound, Some(2)), (unbound, None), (unbound, Some(3))] {
        let served = ended_across_an_unbound_sample(target, later);
        hold(format!("an unbound sample, {later:?}"), served);
    }
    for (covered, evicted) in [(true, true), (false, true), (false, false), (true, false)] {
        let served = retried_beside_a_pending_cover(covered, evicted);
        hold(format!("a pending cover, {covered} {evicted}"), served);
    }
    for current in [
        Current::UntilBehindTheExpiryEnd,
        Current::UntilBehindTheEviction,
        Current::UntilAnInvalidationBehindTheEviction,
        Current::Unpublished,
        Current::UntilAheadOfTheExpiryEnd,
        Current::Never,
    ] {
        let served = evicted_beside_a_fill_around_an_expiry_end(current);
        hold(format!("{current:?}"), served);
    }
    for served_other in [true, false] {
        let served = ended_across_a_sample_of_an_earlier_fill(served_other);
        hold(
            format!("a sample of an earlier fill, {served_other}"),
            served,
        );
    }
    let served = ended_beside_a_lookup_of_another_key(false);
    hold("a lookup of another key".to_string(), served);
    for shape in UNLANDABLE.into_iter().chain([LANDABLE]) {
        let served = retried_where_the_key_search_decides(shape);
        hold(format!("{shape:?}"), served);
    }
    let mut unexpected = Vec::new();
    let mut unplaced = Vec::new();
    for (name, (served, hit)) in &histories {
        let judged = check(served);
        let alone = key_search(&retry_alone(served));
        let agreed = match (&judged, &alone) {
            (Verdict::Pass(_), Ok(Ok(()))) => true,
            (_, Ok(Err(refused))) => {
                revived_at(served, *hit) && refused.obligation == Obligation::History
            }
            (_, Err(Inconclusive::UnplacedSample { .. })) => {
                unplaced.push(name.as_str());
                revived_at(served, *hit)
            }
            _ => false,
        };
        if !agreed {
            unexpected.push(format!("{name}: {judged:?} beside {alone:?}"));
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
    assert_eq!(unplaced, ["an unbound sample, Some(2)"]);
}
