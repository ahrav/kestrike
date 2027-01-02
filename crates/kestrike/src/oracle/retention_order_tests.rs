//! Cases of the retained sets' search beside the table of named histories in
//! [`retention_definition_tests`](super::retention_definition_tests): the controls
//! and the legal neighbours that the table leaves out, what the preservation
//! account reads of the orders, and what a search says near its bound. The
//! histories are lines of the [notation](super::retention_notation).

use super::Geometry;
use super::action::ActionKind;
use super::bounds::{SEARCH_BOUND, SearchBudget};
use super::checker::{check, check_within};
use super::coverage::Cover;
use super::golden::{A, ACK, B, BODY, HIT, J, K, MISSING, RECOVERED};
use super::ids::{ClockSample, CutId, OpId, Ordinal, Tenure};
use super::obligation::Obligation;
use super::outcome::{LoadCause, VisibilityCause};
use super::preservation::{NEVER_SERVED, preserved};
use super::retention_definition::{
    COVERED_HIT, COVERED_RESTORE, LIVE_ONLY, LOST, NOT_KNOWN, REVOKED, STALE, UNCAPTURED,
    UNRECORDED_CUT, definition, judged,
};
use super::retention_notation::{Act, Step, rows, steps, stored};
use super::script::Script;
use super::verdict::{Inconclusive, Verdict};

/// The rule and the row by which `check` fails `steps`, or `None` where it passes, with
/// [`NOT_KNOWN`] and the capture in their place where it says so of an entry.
/// The history is judged as recorded and with its rows backward, and both give one
/// verdict.
fn failure(steps: &[Step]) -> Result<Option<(&'static str, OpId)>, Inconclusive> {
    let rows = rows(steps).expect("a script");
    let judged = [check(&stored(&rows)), check(&stored(rows.iter().rev()))];
    let said = judged.map(|verdict| match verdict {
        Verdict::Pass(_) => Ok(None),
        Verdict::Violation(violation) => Ok(Some((violation.rule.text(), violation.op))),
        Verdict::Inconclusive(Inconclusive::UnknownExclusion { op }) => Ok(Some((NOT_KNOWN, op))),
        Verdict::Inconclusive(reason) => Err(reason),
    });
    assert_eq!(said[0], said[1]);
    said[0]
}

/// The rule alone.
fn word(steps: &[Step]) -> Result<Option<&'static str>, Inconclusive> {
    failure(steps).map(|said| said.map(|(text, _)| text))
}

/// The number of the step, from one, that records `op`.
fn step_of(steps: &[Step], op: OpId) -> usize {
    let records =
        |at: &usize| rows(&steps[..*at]).is_some_and(|rows| rows.iter().any(|row| row.op == op));
    (1..=steps.len()).find(records).unwrap_or(0)
}

#[test]
fn each_control_and_legal_neighbour_reads_as_the_definition_has_it() {
    for (history, due) in [
        // The upload of the activated tenure carries a label of its own, so it
        // explains its own hit and none of the live-only entry.
        ("A1w? 0<A T<0 B2? hB", None),
        ("A1w? 0<A T<0 B2? hA", Some(LIVE_ONLY)),
        (
            "A1w? 0<A T<0 B2?<5 hB@7",
            Some("a hit at or past the deadline"),
        ),
        // A retry that is open across the capture and whose sample fits its tenure.
        ("A1w? fA (1pA2?~@5 0<A T<0 )1 0'm@6", Some(LOST)),
        ("A1w? fA (1pA2?~@5 0<A T<0 )1 0'm@6 rA", None),
        ("A1w? fA (1pA2?~@5 0<A T<0 )1 0'm@3", None),
        // A retry of the key's other label supersedes where no row shows it refused.
        ("B1? A2w? A3? 0<A B4? T<0", None),
        ("A1? 0<A m@5 (1B3?~@6 T<0 )1", None),
        ("B1? A2? 0<A B3? T<0", None),
        // Either landing may have been taken out where no hit shows which one stood.
        ("A1? A2? 0<A x1? x2? T<0", None),
        // No end shows that the invalidation took hold ahead of the one publication.
        ("B1<50 fA x1-2? pA2w? 0<A T<0", None),
        // The tenure leaves both live-only entries out.
        ("A1w? B2w? 0<A 0<B T<0 A3?<50 B4?<50 x3-4?", None),
        // Each label's plain retry makes its entry owed, and the first capture is named.
        ("A1w? B3w? B4? A2? 0<A 0<B T<0", Some(LOST)),
        ("A1w? B3w? B4? A2? 0<B 0<A T<0", Some(LOST)),
        // No sample puts the invalidation ahead of the hit that is open across it.
        ("A1w? A2? 0<A (1hA@6 x2? )1 T<0", None),
        ("A1w? A2? 0<A (1hA@6 x2? m@7 )1 T<0", None),
        // An end by a grace or by a collision's collateral reports the refusal.
        ("A1w C2 0<A 0<C T<0 eA rC ngA", None),
        // An expiry is a use of the entry, ahead of the tenure's first restore and behind it.
        ("A1w? C2 0<A 0<C T<0 dA@9 rC", Some(LIVE_ONLY)),
        ("A1w? C2 0<A 0<C T<0 rC dA@9", Some(LIVE_ONLY)),
        // The request of A recorded no target tenure. It landed ahead of the miss.
        ("A1?~ m@0 0<A", None),
        // The second miss stands behind the restore. Ahead of the eviction it would put
        // that one behind the restore too.
        ("A1w C2 0<C T<0 m (1eA rC m )1", None),
        // The fill of B stays current and ended ahead of the restore, so the eviction
        // stands ahead of both.
        ("A1 C2 0<A 0<C T<0 (1eA fB rC )1", Some(STALE)),
        ("A1 C2 0<A 0<C T<0 (1eA rC )1", Some(LOST)),
        // A capture that a later row repeats is owed on its own.
        ("A1 0<A 0<A eA T<0", None),
        ("A1 0<A 1<A eA T<1 rA", None),
    ] {
        let steps = steps(history);
        let rows = rows(&steps).expect(history);
        let defined = [K, J].into_iter().find_map(|key| definition(&rows, key));
        let defined = defined.map(|fault| (fault.text, fault.op));
        assert_eq!(defined.map(|fault| fault.0), due, "{history}");
        assert_eq!(failure(&steps), Ok(defined), "{history}");
    }
}

/// A rule, or [`NOT_KNOWN`] in its place, with the number of the step that it names, and none
/// where a history passes.
type Said = Option<(&'static str, usize)>;

/// What the check and the definition say of `history`, as one: the rule and the step at
/// which the operation that breaks it opened.
fn said(history: &str) -> Said {
    let steps = steps(history);
    let defined = judged(&rows(&steps).expect(history), &[K, J]);
    let defined = defined.map(|fault| (fault.text, step_of(&steps, fault.op)));
    let said = failure(&steps).map(|said| said.map(|(text, op)| (text, step_of(&steps, op))));
    assert_eq!(said, Ok(defined), "{history}");
    defined
}

/// The store judges version 0 by its key: each interval of the key excludes it. So an
/// invalidation of version 7 takes version 0 out, with its restore, its hit and a fill
/// that it meets, and leaves version 8. Whether a load that left the entry out did so by that
/// interval no row says. A publication of no version is no version 0.
#[test]
fn each_interval_of_a_key_covers_version_0_and_spares_another_version_outside_it() {
    for (history, due) in [
        ("A0 0<A x7 T<0 rA hA", Some((COVERED_RESTORE, 5))),
        ("A0 0<A x7 uA T<0 hA", Some((COVERED_HIT, 6))),
        ("A0 0<A x7 T<0 m", Some((NOT_KNOWN, 2))),
        ("x7 A0 hA", Some((COVERED_HIT, 3))),
        // The publication has the number of its fill's operation.
        ("fA x7 pA0", Some((REVOKED, 1))),
        ("A8 0<A x7 T<0 rA hA", None),
        ("A8 0<A x7 T<0 m", Some((LOST, 2))),
        ("x7 A8 hA", None),
        ("fA x7 pA8", None),
    ] {
        assert_eq!(said(history), due, "{history}");
    }
    for history in ["A8 0<A x7 T<0 rA hA", "A8 0<A x0 T<0 rA hA"] {
        let mut unversioned = rows(&steps(history)).expect("a script");
        unversioned.iter_mut().for_each(|row| row.version = None);
        let said = definition(&unversioned, K);
        assert_eq!(said, None, "{history}, of no version");
    }
    assert!(!Cover::Range { lo: 7, hi: 7 }.contains(None));
    assert!(!Cover::Range { lo: 0, hi: 0 }.contains(None));
}

/// A tenure owes each entry of its cut from its activation on, which is recorded behind the
/// end of its load. An INVALIDATE that the tenure acknowledged accounts for an entry that
/// it never restored only where the attempt was sent ahead of that row, wherever it was
/// answered. An attempt that nobody answered, one of a lower tenure and the cover of a
/// later activation have rules of their own.
#[test]
fn an_acknowledged_invalidation_accounts_for_an_omission_only_where_it_was_sent_ahead_of_the_activation()
 {
    let late = "a hit at or past the deadline";
    for (history, due) in [
        // Sent behind the activation: behind the miss, across it, and ahead of it.
        ("A1 0<A T<0 m x1", Some((LOST, 2))),
        ("A1 0<A T<0 (1x1 m )1", Some((LOST, 2))),
        ("A1 0<A T<0 (1m x1 )1", Some((LOST, 2))),
        ("A1 0<A T<0 x1 m", Some((LOST, 2))),
        ("A1 0<A T<0 x1", Some((LOST, 2))),
        // The plain attempt may be the one that landed, and then the entry was owed.
        ("A1w? A2? 0<A T<0 x2", Some((LOST, 3))),
        // Sent ahead of the activation and answered by the tenure behind it. The first attempt
        // may have taken hold nowhere, and then a loss passes here.
        ("A1 0<A (11'x1 T<0 m )1", None),
        ("A1 0<A (11'x1 T<0 )1", None),
        // The same, answered by the lower tenure.
        ("A1 0<A (1x1 T<0 m )1", None),
        ("A1 0<A (1x1 T<0 )1", None),
        // Each attempt is asked by itself: the one sent ahead accounts for the entry beside
        // a later one that was answered first. One that spares the entry's version lends its
        // place to none that names it, and each interval names version 0.
        ("A1 0<A (11'x1 T<0 m x1 )1", None),
        ("A1 0<A x1? T<0 m x1", None),
        ("A8 0<A (11'x7 T<0 x8 )1", Some((LOST, 2))),
        ("A0 0<A (11'x7 T<0 )1", Some((NOT_KNOWN, 2))),
        // Nobody answered the attempt, and it was sent ahead of the miss.
        ("A1 0<A T<0 x1? m x1", None),
        ("A1 0<A T<0 m x1?", Some((LOST, 2))),
        // The lower tenure acknowledged it behind the activation, and the order of the tenures
        // puts it below. So it hides a loss, though no request had been sent when the load
        // ended. At version 0 another interval of the key leaves the omission not known.
        ("A1 0<A T<0 0'x1 m", None),
        ("A0 0<A T<0 0'x7 m", Some((NOT_KNOWN, 2))),
        // The restore answers what the cut owes.
        ("A1 0<A T<0 rA hA x1 m", None),
        ("A1 0<A T<0 rA hA (1x1 m )1", None),
        // So it does where a lower tenure's attempt took no hold and the client sent it again.
        ("A1 0<A x1? T<0 rA hA x1 m", None),
        // The cover stands for a later operation and for a later activation. Each
        // activation asks an attempt against its own row.
        ("A1 0<A T<0 rA x1 hA", Some((COVERED_HIT, 6))),
        ("A1 0<A T<0 rA x1 T<0 m", None),
        ("A1 0<A T<0 rA T<0 x1 m", Some((LOST, 2))),
        ("A1 0<A T<0 rA (12'x1 T<0 )1", None),
        // The covered hit fails as well, and the loss stands ahead of it. The attempt that is
        // still to come accounts for no loss.
        ("A1? 0<A T<0 x1 A2? hA x1", Some((LOST, 2))),
        // Nor does one that nobody answered and that cannot land, with no clock reading. One
        // that can land accounts for it, and the late hit is the failure.
        ("A1?<5 0<A A2? T<0 0'hA@9 x1?@-", Some((LOST, 2))),
        ("A1?<5 0<A A2? T<0 0'hA@9 x1?", Some((late, 5))),
        // One that the lower tenure has still to take stands below the activation.
        ("A1?<5 0<A A2? T<0 0'hA@9 0'x1", Some((late, 5))),
        // One that the first hit overtook lands no more ahead of the second one.
        ("A1? 0<A A2? T<0 x1?~ hA x1 hA", Some((COVERED_HIT, 6))),
    ] {
        assert_eq!(said(history), due, "{history}");
    }
}

/// A tenure that no cut started recovered nothing, so its hit restores no live-only
/// entry. Damage of the whole volume lets it start so. The control starts it from
/// the cut.
#[test]
fn a_hit_in_a_tenure_that_no_cut_started_restores_no_live_only_entry() {
    for activated in [None, Some(CutId(0))] {
        let mut s = Script::new();
        s.untrusted_next(K);
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), CutId(0), (0, 1));
        s.damaged(RECOVERED, None);
        s.activate(RECOVERED, Some(Tenure { g: 1, a: 0 }), activated);
        s.lookup(K, HIT, Some(A));
        let said = match check(&s.finish()) {
            Verdict::Pass(_) => None,
            Verdict::Violation(violation) => Some(violation.rule.text()),
            verdict => panic!("{verdict:?}"),
        };
        assert_eq!(said, activated.map(|_| LIVE_ONLY));
    }
}

/// A restore retires damage of a unit only where each unit that it may have read has
/// a capture that the later activation is held to. The first restored tenure answers
/// behind the second one's eviction and restores ahead of it in every order, so that
/// eviction takes the two earlier captures out, and the restore may have read a unit
/// that no capture left asks for. Where the eviction leaves a capture on each unit, or
/// there is none, both units are asked, and the damage is retired.
#[test]
fn a_restore_is_held_against_the_captures_that_the_order_leaves_the_activation() {
    for (history, due) in [
        ("A1 0<A 0<A+ 1<A+ T<0 T<1 eA 0<A+ qA+ 1'rA T<0", None),
        (
            "A1 0<A 0<A+ 1<A+ T<0 T<1 eA 0<A 0<A+ qA qA+ 1'rA T<0",
            Some((LOST, 8)),
        ),
        (
            "A1 0<A 0<A+ 1<A+ T<0 T<1 0<A+ qA+ 1'rA T<0",
            Some((LOST, 2)),
        ),
    ] {
        let steps = steps(history);
        let defined = definition(&rows(&steps).expect(history), K);
        let defined = defined.map(|fault| (fault.text, step_of(&steps, fault.op)));
        assert_eq!(defined, due, "{history}");
        let said = failure(&steps).map(|said| said.map(|(text, op)| (text, step_of(&steps, op))));
        assert_eq!(said, Ok(due), "{history}");
    }
}

/// What the preservation account says of a history in which no delivery serves an
/// entry: a count of members, each excused by damage, the capture of a member that
/// nothing served, the capture of an unknown exclusion, or the capture that the check fails
/// at as lost. A capture is named by the number of its step.
#[derive(Debug, PartialEq, Eq)]
enum Account {
    Members(u32),
    Unserved(usize),
    Unknown(usize),
    Lost(usize),
}

/// The account of `history`, one in both storage orders.
fn account(history: &str) -> Account {
    let steps = steps(history);
    let rows = rows(&steps).expect(history);
    let said = [stored(&rows), stored(rows.iter().rev())].map(|rows| match preserved(&rows) {
        Ok(accounts) => {
            assert!(accounts.iter().all(|of| of.served == 0), "{history}");
            Account::Members(accounts.iter().map(|of| of.members).sum())
        }
        Err(Verdict::Violation(failed)) => {
            let step = step_of(&steps, failed.op);
            match failed.rule.text() {
                NEVER_SERVED => Account::Unserved(step),
                LOST => Account::Lost(step),
                rule => panic!("{history}: {rule}"),
            }
        }
        Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { op })) => {
            Account::Unknown(step_of(&steps, op))
        }
        Err(verdict) => panic!("{history}: {verdict:?}"),
    });
    let [said, backward] = said;
    assert_eq!(said, backward, "{history}");
    said
}

/// Holds the check, with the definition beside it, and the account to their words on each
/// history.
fn hold_both(cases: &[(&str, Said, Account)]) {
    for (history, check, told) in cases {
        assert_eq!(said(history), *check, "{history}");
        assert_eq!(account(history), *told, "the account of {history}");
    }
}

/// The store excludes version 0 of a key by any interval of the key. Beside an acknowledged
/// INVALIDATE of another version the rows are those of a right omission and of a load that
/// lost the entry, so neither part gives a verdict. Neither does where the lower
/// tenure's row of it stands behind the start, since its page can have been written ahead of
/// the fence, unless that row shows that the request was sent behind a miss. The omission passes
/// where an exclusion says that a page holds the cover. It is a
/// loss where the recovering tenure took the request behind its load, where nobody answered
/// the request, and at each other version.
#[test]
fn an_omission_of_version_0_beside_an_acknowledged_interval_of_another_version_is_not_known() {
    use super::retention_order_tests::Account::{Lost, Members, Unknown, Unserved};
    let (open, lost) = (|at| Some((NOT_KNOWN, at)), |at| Some((LOST, at)));
    hold_both(&[
        ("A0 0<A x7 T<0 m", open(2), Unknown(2)),
        ("x7 A0 0<A T<0 m", open(3), Unknown(3)),
        ("A3 0<A x7 T<0 m", lost(2), Lost(2)),
        ("A0 0<A T<0 m", lost(2), Lost(2)),
        ("A0 0<A x0 T<0 m", None, Members(0)),
        // The acknowledgment stands behind the start.
        ("A0 0<A T<0 0'x7 m", open(2), Unknown(2)),
        ("A0 0<A T<0 (10'x7 m )1", open(2), Unknown(2)),
        ("A0 0<A (11'x7 T<0 )1", open(2), Unknown(2)),
        ("A1 0<A T<0 0'x1 m", None, Members(0)),
        // The request was sent behind the load: behind the miss, or to the tenure itself.
        ("A0 0<A T<0 m 0'x7", lost(2), Lost(2)),
        ("A0 0<A T<0 x7 m", lost(2), Lost(2)),
        ("A0 0<A T<0 (1x7 m )1", lost(2), Lost(2)),
        // Nobody answered it.
        ("A0 0<A x7? T<0 m", lost(2), Lost(2)),
        // A page holds the cover.
        ("A0 0<A x7 XA T<0 m", None, Members(0)),
        ("A3 0<A x7 XA T<0 m", lost(2), Lost(2)),
        ("A0 0<A XA T<0 0'x7 m", None, Members(0)),
        ("A0 0<A T<0 XA 0'x7 m", open(2), Unknown(2)),
        ("A0 0<A XA T<0 x7 m", lost(2), Lost(2)),
        // The omission has to be right for each landing that the cut may hold.
        ("A0? A7? 0<A x7 T<0 m", open(3), Unknown(3)),
        ("A0? A3? 0<A x7 T<0 m", lost(3), Lost(3)),
        // Damage excuses the loss. Whether the entry was a member stays open.
        ("A0 0<A x7 uA T<0 m", None, Unknown(2)),
        // The other key fails all the same: its entry is lost, or restored and never served.
        ("A0 C1 0<A 0<C x7 T<0 m", lost(4), Lost(4)),
        ("A0 C1 0<A 0<C x7 T<0 rC", open(3), Unserved(4)),
    ]);
}

/// A miss shows that the tenure does not hold the entry. An INVALIDATE that was first sent
/// behind it took nothing from what the miss had shown, whether it was answered or not, so
/// the load lost the entry. One that was sent ahead of the miss, or that it overlaps, can have
/// taken it out. So can one of a lower tenure, and one whose row names no tenure, since it can
/// be of a lower one. A lookup that was refused shows nothing.
#[test]
fn an_invalidation_first_sent_behind_a_miss_explains_no_omission_that_the_miss_shows() {
    use super::retention_order_tests::Account::{Lost, Unknown};
    let lost = Some((LOST, 2));
    hold_both(&[
        ("A0 0<A T<0 m B7<5 x7? nxB", lost, Lost(2)),
        ("A0 0<A T<0 m x7?", lost, Lost(2)),
        ("A1? 0<A T<0 A2? m x1?", lost, Lost(2)),
        ("A1? 0<A T<0 m A2? x1?", lost, Lost(2)),
        ("A1? 0<A A2? T<0 m x1?", lost, Lost(2)),
        ("A3? 0<A T<0 A7? m x3?", lost, Lost(2)),
        ("A1 0<A T<0 m x1", lost, Lost(2)),
        ("A1 0<A T<0 m x1?", lost, Lost(2)),
        ("A1 0<A T<0 m x*?", lost, Lost(2)),
        // The entry was lost at the first load, also where a later one is asked again.
        ("A1 0<A T<0 m x1? T<0 m", lost, Lost(2)),
        ("A1 0<A T<0 x1? m", None, Unknown(2)),
        ("A1 0<A T<0 (1m x1? )1", None, Unknown(2)),
        ("A1 0<A T<0 x1? m x1?", None, Unknown(2)),
        ("A1 0<A T<0 m! x1?", None, Unknown(2)),
        ("A1 0<A T<0 m 0'x1?", None, Unknown(2)),
        ("A1 0<A T<0 m x1?~", None, Unknown(2)),
        // Damage excuses the loss. Whether the entry was a member stays open, as beside each
        // request that nobody answered.
        ("A1 0<A uA T<0 m x1?", None, Unknown(2)),
    ]);
}

/// The check asks an omission for an INVALIDATE that holds the entry's version and reads no
/// exclusion in its place, so a recorded removal beside a request for another version leaves a
/// loss, behind each load and beside a binding too. Where damage excuses the loss, or the request
/// names the version, the account reads the facts.
#[test]
fn an_exclusion_excuses_no_omission_at_a_version_that_no_invalidation_names() {
    use super::retention_order_tests::Account::{Lost, Members, Unknown};
    let lost = Some((LOST, 2));
    hold_both(&[
        ("A3 0<A x7? XA T<0 m", lost, Lost(2)),
        ("A3 0<A x7? XA T<0 m T<0 m", lost, Lost(2)),
        ("A3 0<A x7? bA XA T<0 m", lost, Lost(2)),
        ("A3 0<A x7? XA uA T<0 m", None, Members(0)),
        ("A3 0<A x3? XA T<0 m", None, Members(0)),
        ("A3 0<A x3? bA XA T<0 m", None, Unknown(2)),
    ]);
}

#[test]
fn the_account_reads_each_member_from_the_orders_of_its_key() {
    let (members, unserved, unknown) = (Account::Members, Account::Unserved, Account::Unknown);
    for (history, due) in [
        // B's hit shows that the first invalidation took hold ahead of B, and so ahead
        // of A's fill. Only the last one can have taken A out.
        ("(1x* B1? (2A2? )1 )2 hB 0<A x2? T<0", unknown(7)),
        ("A3w? (1x* B1? (2A2? )1 )2 hB 0<A x2? T<0", unknown(8)),
        ("(1x* B1? (2A2? )1 )2 hB 0<A x2 T<0", members(0)),
        // Another key's sample orders the two as the hit does.
        ("(1x* (2A2?@7 )1 C1?@5 )2 0<A x2? T<0", unknown(6)),
        // That sample can also put the one landing without the witness past its
        // deadline, and the entry is live-only. It stays unknown, as it is without the
        // sample: nobody answered the one effect that can have taken it out.
        ("C1?@5 A2?<5 A3w? 0<A x2? T<0", unknown(4)),
        ("C1? A2?<5 A3w? 0<A x2? T<0", unknown(4)),
        // Or it puts the one with the witness past its deadline. Then the other one landed,
        // a member that the damage excuses, and without the sample either can have.
        ("C1?@5 A2w?<5 A3? 0<A uA T<0", members(1)),
        ("C1? A2w?<5 A3? 0<A uA T<0", unknown(4)),
        // The first sample of the other key bars the plain attempt where the later tenure
        // read it. The second one has the key judged in both readings, and the entry is a
        // member in some orders of one of them alone.
        (
            "T<0 A1w? C2?~@10 A3?<9 1<A uA T<1 B4<5 m@6 C5?~@12 nxB",
            unknown(5),
        ),
        // A cover that is open across the restore leaves the restored entry a member.
        ("A1w? A2? 0<A T<0 (1x2 rA )1", unserved(3)),
        ("A1w? A2? 0<A T<0 rA x2", unserved(3)),
        // An invalidation of the lower tenure takes the entry out. One that the activated tenure
        // acknowledged does as well where it was sent ahead of the activation.
        ("A1 0<A x1 T<0 m", members(0)),
        ("A1 0<A (1x1 T<0 m )1", members(0)),
        ("A1 0<A (11'x1 T<0 m )1", members(0)),
        ("A1 0<A (11'x1 T<0 m x1 )1", members(0)),
        ("A0 0<A (11'x7 T<0 )1", unknown(2)),
        // So does one that the lower tenure acknowledged behind the activation. It hides a loss.
        ("A0 0<A T<0 0'x7 m", unknown(2)),
        // Nobody knows whether the unanswered attempt took hold, and the one that the tenure
        // acknowledged was sent behind its activation.
        ("A1 0<A T<0 x1? m x1", unknown(2)),
        ("A1 0<A T<0 m x1?", Account::Lost(2)),
        ("A1 0<A x1? T<0 m x1", unknown(2)),
        ("A1 0<A x1? T<0 x1 m", unknown(2)),
        // A was superseded where B at version 9 landed, and is owed where B at 8 did.
        ("B8? A1? B9? 0<A 0<B T<0 rB hB", unknown(4)),
        ("B8? A1? B9? 0<A T<0", unknown(4)),
        // B's hit shows that its attempt landed and took A out. Nobody answered it, so A is
        // unknown as it is with no hit. An acknowledged invalidation behind it takes A out.
        ("A1 0<A B2? hB T<0", unknown(2)),
        ("A1 0<A B2? T<0", unknown(2)),
        ("A1 0<A B2? hB x1 T<0", members(0)),
        // The binding speaks of the unanswered invalidation alone, and the other one names no
        // version of A's second attempt. So that attempt stands by the rows that are left, and A
        // is a member, also where the cut captured it ahead of that attempt, where the first one
        // is live-only and where B's end contradicts the binding.
        ("A1? 0<A x1 A2? x2? bA T<0 m", unserved(2)),
        ("A1? x1 A2? 0<A x2? bA T<0 m", unserved(4)),
        ("A1w? A2? 0<A x2? bA T<0 m", unserved(3)),
        ("B1<5 A2 0<A x*? nxB bA T<0 m", unserved(3)),
        ("A1 0<A x1 x1? bA T<0 m", members(0)),
        ("B8? A1? 0<A B9 T<0", members(0)),
        // Two acknowledged publications that overlap: either may have superseded.
        ("(1A1 (2B2 )1 )2 0<A T<0", unknown(5)),
        ("(1A1 (2B2 )1 )2 0<A x1 T<0", members(0)),
        // An end that is open across the activation took A out on one side of it.
        ("A1 0<A (1eA T<0 )1", unknown(2)),
        ("A1 0<A eA T<0", members(0)),
        ("A1 0<A uA T<0", members(1)),
        // A later activation reads the restore of the one ahead of it.
        ("A3? 0<A eA A5? T<0 rA T<0 rA", unserved(2)),
    ] {
        assert_eq!(account(history), due, "{history}");
    }
}

/// Two captures of a label can share an operation, as the two rows of one pass do, and
/// each stays an obligation of its own. The eviction takes the first one out alone.
#[test]
fn captures_that_share_an_operation_are_each_held() {
    let shared = |history: &str| {
        let mut rows = rows(&steps(history)).expect(history);
        let captures = rows
            .iter_mut()
            .filter(|row| row.kind == ActionKind::Captured);
        let captures: Vec<_> = captures.collect();
        let op = captures[0].op;
        captures.into_iter().for_each(|row| row.op = op);
        rows
    };
    let lost = shared("A1 0<A eA 0<A T<0");
    let defined = definition(&lost, K).map(|fault| fault.text);
    assert_eq!(defined, Some(LOST));
    let Verdict::Violation(failed) = check(&stored(&lost)) else {
        panic!("the second capture is owed");
    };
    assert_eq!(failed.rule.text(), LOST);
    let restored = stored(&shared("A1 0<A eA 0<A T<0 rA"));
    assert!(matches!(check(&restored), Verdict::Pass(_)));
    let account = preserved(&restored).expect_err("an unserved member");
    let unserved = Some((Obligation::Restart, NEVER_SERVED));
    assert_eq!(account.violated(), unserved);
}

/// A restart can share its operation's number with a lookup of the tenure ahead of it. It
/// stands at its own answer, whichever of the two is stored first.
#[test]
fn an_activation_that_shares_an_operation_stands_at_its_own_answer() {
    let mut rows = rows(&steps("m@2 m@5 T<0")).expect("a history");
    let op = rows[0].op;
    let restart = rows.iter_mut().find(|row| row.kind == ActionKind::Restart);
    restart.expect("the activation").op = op;
    for _ in 0..2 {
        let defined = definition(&rows, K).map(|fault| fault.text);
        assert_eq!(defined, None);
        assert!(matches!(check(&stored(&rows)), Verdict::Pass(_)));
        rows.reverse();
    }
}

/// An activation takes effect at its answer. Its request can go out ahead of rows that
/// the tenure below it still records: the restore stands ahead of the second activation
/// all the same, and undoes the eviction for it.
#[test]
fn an_activation_whose_request_spans_a_restore_stands_behind_it() {
    let history = "A1 0<A eA T<0 rA (1hA T<0 )1";
    let recorded = rows(&steps(history)).expect(history);
    let mut spanned = recorded.clone();
    for row in &mut spanned {
        for at in [&mut row.invoked, &mut row.responded, &mut row.custody_end] {
            *at = at.map(|at| Ordinal(2 * at.0 + 1));
        }
    }
    let restore = spanned.iter().find(|row| row.kind == ActionKind::Restore);
    let began = restore.expect("the restore").interval().0;
    let last = spanned
        .iter_mut()
        .rfind(|row| row.kind == ActionKind::Restart);
    last.expect("the second activation").invoked = Some(Ordinal(began - 1));
    for rows in [recorded, spanned] {
        let defined = definition(&rows, K).map(|fault| fault.text);
        assert_eq!(defined, Some(LOST));
        let Verdict::Violation(failed) = check(&stored(&rows)) else {
            panic!("the second tenure owes the restored entry");
        };
        assert_eq!(failed.rule.text(), LOST);
    }
}

/// A drop by the last tenure excuses nothing that an earlier tenure did with the same
/// cut: neither its restore of an entry that only it published, nor its use of a
/// live-only entry beside an attempt that the capture bars.
#[test]
fn a_later_drop_of_the_cut_excuses_no_earlier_tenure() {
    let last = Tenure { g: 2, a: 0 };
    let mut s = Script::new();
    s.dropped(RECOVERED, (last, CutId(0)), LoadCause::Saved);
    let dropped = s.finish().rows()[0].clone();
    for (history, due) in [
        ("0<A T<0 A1 rA T<0", UNCAPTURED),
        ("A1w? 0<A A2? T<0 hA T<0", LIVE_ONLY),
    ] {
        let kept = rows(&steps(history)).expect(history);
        let mut given_up = kept.clone();
        let (op, at) = given_up.iter().fold((0, 0), |(op, at), row| {
            (op.max(row.op.0), at.max(row.interval().1))
        });
        let mut dropped = dropped.clone();
        (dropped.op, dropped.responded) = (OpId(op + 1), Some(Ordinal(at + 1)));
        given_up.push(dropped);
        for rows in [kept, given_up] {
            let Verdict::Violation(failed) = check(&stored(&rows)) else {
                panic!("{history} passes");
            };
            assert_eq!(failed.rule.text(), due, "{history}");
        }
    }
}

/// The other key's sample belongs to the clock of either tenure. In the later one it
/// puts A past its deadline, and in the earlier one it says nothing, so the end of A
/// proves no failure. The control records the sample's tenure.
#[test]
fn an_end_that_rests_on_a_sample_of_either_tenure_proves_no_failure() {
    let unplaced = "B1w 0<B T<0 A1<5 C2?~@10 nxA";
    let said = failure(&steps(unplaced));
    assert!(
        matches!(said, Err(Inconclusive::UnplacedSample { .. })),
        "{said:?}"
    );
    assert_eq!(failure(&steps("B1w 0<B T<0 A1<5 C2?@10 nxA")), Ok(None));
    // Another failure of the key stands on no sample.
    let lost = "B1 0<B T<0 A1<5 C2?~@10 nxA";
    assert_eq!(word(&steps(lost)), Ok(Some(LOST)));
    for history in [
        // Each reading fails. With the sample the end is a legal one, and the capture
        // behind it is owed.
        "B1w 0<B T<0 A1<5 C2?~@10 nxA 1<A T<1",
        // A was published ahead of a deadline that the sample had reached, so the later
        // tenure did not read it.
        "A1w?<5 0<A T<0 B2?~@10 A3<5 nxA",
        // The earlier tenure's clock stood past the sample ahead of it, so the later one
        // read it. There it also keeps a later attempt from landing.
        "B1w 0<B m@11 T<0 A1<5 C2?~@10 nxA",
        "B1w 0<B m@11 T<0 C2?~@10 A1?<5 nxA",
    ] {
        let steps = steps(history);
        let defined = definition(&rows(&steps).expect(history), K);
        let defined = defined.map(|fault| (fault.text, fault.op));
        assert_eq!(failure(&steps), Ok(defined), "{history}");
    }
}

/// With the sample in the later tenure only the plain attempt can have landed. It expired
/// ahead of its capture, and the next tenure lost it. Without the sample the live-only one
/// landed, and nothing is owed. So the key does not pass, with the sample ahead of the end
/// and open beside it. Three controls lose the entry by a sample of one tenure: one records
/// its tenure, one bears it out alone, and in the second only the earlier tenure can have
/// read it, from behind the activation, so the end that it makes legal stands behind the
/// activation too and takes nothing out of the cut. In the next a later second of the
/// tenure refuses the sample.
#[test]
fn a_landing_that_only_a_sample_of_either_tenure_admits_takes_the_pass_away() {
    let unplaced = "T<0 A1w?<5 A2?<9 m@5 C3?~@10 nxA 1<A T<1";
    for history in [unplaced, "T<0 A1w?<5 A2?<9 m@5 (1C3?~@10 nxA )1 1<A T<1"] {
        let said = failure(&steps(history));
        assert!(
            matches!(said, Err(Inconclusive::UnplacedSample { .. })),
            "{history}: {said:?}"
        );
        let rows = rows(&steps(history)).expect(history);
        let defined = definition(&rows, K).map(|fault| fault.text);
        assert_eq!(defined, Some(LOST), "{history}");
    }
    let account = preserved(&stored(&rows(&steps(unplaced)).expect(unplaced)));
    assert!(
        matches!(
            account,
            Err(Verdict::Inconclusive(Inconclusive::UnplacedSample { .. }))
        ),
        "{account:?}"
    );
    for placed in [
        "T<0 A1w?<5 A2?<9 m@5 C3?@10 nxA 1<A T<1",
        "A1<5 0<A (1nxA T<0 C2?~@10 )1 m@1",
        "A1w?<5 A2?<9 m@5 (1C3@10 nxA )1 0<A T<0",
    ] {
        assert_eq!(word(&steps(placed)), Ok(Some(LOST)), "{placed}");
    }
    let refused = steps("T<0 A1w?<5 A2?<9 m@5 C3?~@10 m@6 nxA 1<A T<1");
    assert_eq!(failure(&refused), Ok(None));
    // At second 7 the plain attempt is ahead of its deadline, so the pass stands, with the
    // sample ahead of the end and open across it.
    for history in [
        "A1w?<5 A2?<9 m@5 C3@7 nxA 0<A T<0",
        "A1w?<5 A2?<9 m@5 (1C3@7 nxA )1 0<A T<0",
    ] {
        assert_eq!(failure(&steps(history)), Ok(None), "{history}");
    }
}

/// An end by expiry can have read a sample of the other key that is open beside it. Behind
/// that second the plain attempt can have landed and expired, so the restore gives back its
/// entry and not the live-only one. Where two tenures could hold the sample it excuses no
/// end for certain, and no end fails by the other reading alone: the sample is the reason.
#[test]
fn a_sample_open_beside_an_end_explains_the_restore_of_what_expired() {
    for history in [
        "A1w?<5 A2?<9 m@5 (1C3?~@10 nxA )1 1<A T<1 rA",
        "A1w?<5 A2?<9 m@5 (1C3@10 nxA )1 1<A T<1 rA",
        "T<0 A1w?<5 A2?<9 m@5 (1C3?@10 nxA )1 1<A T<1 rA",
    ] {
        let rows = rows(&steps(history)).expect(history);
        assert!(definition(&rows, K).is_none(), "{history}");
        assert_eq!(failure(&steps(history)), Ok(None), "{history}");
    }
    for history in [
        "A1w<5 0<A T<0 B2<5 (1C3?~@10 nxB )1",
        "A1w<5 0<A (1nxA T<0 (2C3?~@10 )1 )2",
    ] {
        let said = failure(&steps(history));
        assert!(
            matches!(said, Err(Inconclusive::UnplacedSample { .. })),
            "{history}: {said:?}"
        );
        let rows = rows(&steps(history)).expect(history);
        assert!(definition(&rows, K).is_none(), "{history}");
    }
}

/// Two lookups of the other key are open beside the end and read seconds 5 and 9. Second 5
/// explains the end, so a publication behind it with a deadline at second 7 stands. A rule
/// that hands the latest second on would refuse it, and one that hands none on would pass the
/// deadline at second 5.
#[test]
fn an_end_by_expiry_hands_on_the_least_second_that_explains_it() {
    for (deadline, due) in [
        (7, None),
        (5, Some("a publication at or past its deadline")),
    ] {
        let mut s = Script::new();
        let first = s.begin_publish(K, A, BODY, Some(5));
        s.close(first, Some(ACK));
        s.captured(RECOVERED, (K, A), CutId(0), (0, 1));
        let late = s.begin_lookup(J, ClockSample::Seconds(9));
        let early = s.begin_lookup(J, ClockSample::Seconds(5));
        let end = s.begin_ended(K, A, VisibilityCause::Expiry);
        s.close(end, None);
        let next = s.begin_publish(K, B, BODY, Some(deadline));
        s.close(next, Some(ACK));
        s.end_lookup(early, MISSING, None);
        s.end_lookup(late, MISSING, None);
        s.activate(RECOVERED, Some(Tenure { g: 1, a: 0 }), Some(CutId(0)));
        let history = s.finish();
        let defined = judged(history.rows(), &[K, J]).map(|fault| fault.text);
        assert_eq!(defined, due, "{deadline}");
        let passes = matches!(check(&history), Verdict::Pass(_));
        assert_eq!(passes, due.is_none(), "{deadline}");
    }
}

/// The first tenure records generation 2 and the second one none, so the second is
/// generation 3. The drop is the first tenure's, which used its cut, and it excuses nothing of
/// the second.
#[test]
fn a_start_with_no_recorded_tenure_follows_the_generation_ahead_of_it() {
    let (first, cut) = (Tenure { g: 2, a: 0 }, CutId(0));
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.captured(RECOVERED, (K, A), cut, (0, 1));
    s.activate(RECOVERED, Some(first), Some(cut));
    s.in_tenure(Some(first));
    s.restore(K, A, cut);
    s.in_tenure(None);
    s.activate(RECOVERED, None, Some(cut));
    s.dropped(RECOVERED, (first, cut), LoadCause::Saved);
    let history = s.finish();
    let defined = judged(history.rows(), &[K]).map(|fault| fault.text);
    assert_eq!(defined, Some(LOST));
    let Verdict::Violation(said) = check(&history) else {
        panic!("the later tenure dropped no cut");
    };
    assert_eq!(said.rule.text(), LOST);
}

/// The rows name no key, and the second start takes up a cut that the first one dropped.
#[test]
fn a_start_is_judged_where_no_key_is() {
    let rows = rows(&steps("T<0 D0 T<0")).expect("a script");
    let defined = judged(&rows, &[]).map(|fault| fault.text);
    assert_eq!(defined, Some(UNRECORDED_CUT));
    assert_eq!(word(&steps("T<0 D0 T<0")), Ok(defined));
}

/// The captures take the joined search past a bound that the key search of the live rows
/// stays within, and that one rests on a sample of either tenure. What lies behind the stop
/// is not read, so the bound is the reason.
#[test]
fn a_search_that_stops_is_named_ahead_of_a_sample_of_either_tenure() {
    let history = "B1w 0<B 0<B 0<B 0<B 0<B 0<B 0<B 0<B 0<B 0<B T<0 A1<5 C2?~@10 nxA";
    let history = stored(&rows(&steps(history)).expect(history));
    let judged = |limit| check_within(&history, Geometry::GOLDEN, &mut SearchBudget::new(limit));
    let stopped = Inconclusive::SearchBound { limit: 8 };
    assert_eq!(judged(8), Verdict::Inconclusive(stopped));
    assert!(matches!(
        judged(SEARCH_BOUND),
        Verdict::Inconclusive(Inconclusive::UnplacedSample { .. })
    ));
}

/// Damage of the whole volume behind the first capture still excuses it where a
/// restore read its row unit, so the restore may have read that unit and retires no
/// damage. The whole-volume row alone excuses the capture, also where the capture's
/// own unit took no damage. The account of preservation reads no damage of the whole
/// volume, so the restore retires the rows on the entry's units there and the entry is
/// owed a witness.
#[test]
fn damage_of_the_whole_volume_excuses_a_capture_whose_unit_a_restore_may_have_read() {
    for (volume, own, due) in [
        (true, true, None),
        (true, false, None),
        (false, true, Some(LOST)),
    ] {
        let (first, second) = (Tenure { g: 1, a: 0 }, Tenure { g: 2, a: 0 });
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), CutId(0), (0, 1));
        if volume {
            s.damaged(RECOVERED, None);
        }
        s.captured(RECOVERED, (K, A), CutId(0), (2, 3));
        if own {
            s.damaged(RECOVERED, Some(0));
        }
        s.damaged(RECOVERED, Some(2));
        s.activate(RECOVERED, Some(first), Some(CutId(0)));
        s.restore(K, A, CutId(0));
        s.activate(RECOVERED, Some(second), Some(CutId(0)));
        s.lookup(K, MISSING, None);
        let history = s.finish();
        let defined = definition(history.rows(), K).map(|fault| fault.text);
        assert_eq!(defined, due);
        let said = match check(&history) {
            Verdict::Pass(_) => None,
            Verdict::Violation(failed) => Some(failed.rule.text()),
            verdict => panic!("{verdict:?}"),
        };
        assert_eq!(said, due);
        let account = preserved(&history).expect_err("an unserved member");
        let owed = due.unwrap_or(NEVER_SERVED);
        assert_eq!(account.violated(), Some((Obligation::Restart, owed)));
    }
}

/// The eviction stands under the last activation that a history has rows for, and the
/// key never held its label.
#[test]
fn a_refused_row_under_the_last_activation_of_a_full_history_is_named() {
    for count in [126, 127] {
        let mut s = Script::new();
        for g in 1..=count {
            s.activate(RECOVERED, Some(Tenure { g, a: 0 }), Some(CutId(0)));
        }
        s.in_tenure(Some(Tenure { g: count, a: 0 }));
        s.evict(K, A);
        let Verdict::Violation(failed) = check(&s.finish()) else {
            panic!("the eviction removes nothing after {count} activations");
        };
        let named = "a removal of a label the key never held";
        assert_eq!(failed.rule.text(), named, "{count}");
    }
}

/// The first pass refuses each order of the key and the second one names the failure. At
/// each bound below the end of the second one the search gives its reason, and no part
/// of a diagnosis.
#[test]
fn a_search_that_stops_ahead_of_the_last_order_names_no_failure() {
    let history = stored(&rows(&steps("A1w 0<A T<0 rA m")).expect("a history"));
    let judged = |limit| check_within(&history, Geometry::GOLDEN, &mut SearchBudget::new(limit));
    let Verdict::Violation(failed) = judged(SEARCH_BOUND) else {
        panic!("no cut restores a live-only entry");
    };
    assert_eq!(failed.rule.text(), LIVE_ONLY);
    let stopped =
        |&limit: &u32| judged(limit) == Verdict::Inconclusive(Inconclusive::SearchBound { limit });
    let bounds = (1..=8).filter(stopped).collect::<Vec<u32>>();
    assert_eq!(bounds, [1, 2, 3, 4]);
    for limit in 5..=8 {
        assert_eq!(judged(limit), Verdict::Violation(failed));
    }
    // The caller's budget tells how far the longest pass went.
    let mut budget = SearchBudget::new(8);
    check_within(&history, Geometry::GOLDEN, &mut budget);
    assert_eq!(budget.high_water(), 5);
}

/// `history` with `misses` lookups that miss, each open from ahead of step `from` to
/// behind step `to`, from one.
fn beside_misses(history: &str, misses: u8, (from, to): (usize, usize)) -> Vec<Step> {
    let mut steps = steps(history);
    let names = 10..10 + misses;
    let miss = match super::retention_notation::steps("m")[0] {
        Step::Whole(op) => op,
        _ => unreachable!("a miss is one step"),
    };
    assert_eq!(miss.act, Act::Miss);
    let shut = names.clone().map(Step::Shut);
    steps.splice(to..to, shut);
    let open = names.map(|name| Step::Open(name, miss));
    steps.splice(from - 1..from - 1, open);
    steps
}

/// Misses that overlap have as many orders as they have sets, and none of them
/// changes a word.
#[test]
fn misses_that_overlap_leave_each_word_exact_within_the_bound() {
    for (history, across, due) in [
        // The retry behind the hit can only be refused, and the landing is covered.
        ("A1w? hA A2? 0<A x1-2 T<0", (2, 2), None),
        ("A1w? hA A2? 0<A T<0 rA", (2, 2), Some(LIVE_ONLY)),
        // An eviction that is open across the tenure's first restore may be its refusal.
        ("A1w C2 0<A 0<C T<0 (1eA rC )1", (7, 7), None),
        ("A1 C2 0<A 0<C T<0 (1neA rC )1", (7, 7), Some(LOST)),
    ] {
        assert_eq!(word(&steps(history)), Ok(due), "{history}");
        assert_eq!(
            word(&beside_misses(history, 22, across)),
            Ok(due),
            "{history} beside 22 misses"
        );
    }
}

/// Invalidations of unknown outcome that overlap multiply the states of a key, so
/// enough of them stop a search that reads every order. The account reads every
/// order of a key with such an outcome, and the check stops at one that breaks no
/// rule. A is restored and never served in the last two histories. In the first none of the
/// invalidations names a version of it, so no order is asked whether it is a member, and the
/// account fails it. In the second one of them does, and the stopped search is the reason.
#[test]
fn a_search_that_stops_gives_its_reason_and_hides_no_failure_of_the_other_key() {
    let covers = (1..=9).map(|name| format!("({name}x{}?", 20 + name));
    let wide: Vec<String> = covers
        .chain((1..=9).map(|name| format!("){name}")))
        .collect();
    let wide = wide.join(" ");
    let covered =
        |covers: &str, rest: &str| steps(&format!("A1? A2? C3 0<A 0<C {covers} {wide} T<0 {rest}"));
    let limit = super::bounds::SEARCH_BOUND;
    let stopped = Inconclusive::SearchBound { limit };
    assert_eq!(word(&covered("x1-2", "rC")), Err(stopped));
    assert_eq!(word(&covered("x1-2", "")), Ok(Some(LOST)));
    // One order bears this history out. The pass over every order stops among those that
    // restore the live-only landing, ahead of it, and names none of their failures.
    let landed = "B3? B4? A1w? A2? 0<A 0<B T<0 rA T<0 rA";
    assert_eq!(word(&steps(landed)), Ok(None));
    assert_eq!(word(&steps(&format!("{landed} {wide}"))), Err(stopped));
    let restored = covered("", "rA rC");
    assert_eq!(word(&restored), Ok(None));
    let account = |steps: &[Step]| preserved(&stored(&rows(steps).expect("a script")));
    let Err(Verdict::Violation(failed)) = account(&restored) else {
        panic!("{:?}", account(&restored));
    };
    let unserved = (failed.rule.text(), step_of(&restored, failed.op));
    assert_eq!(unserved, (NEVER_SERVED, 4));
    let doubtful = covered("x1-2? uC", "rA rC");
    assert_eq!(account(&doubtful), Err(Verdict::Inconclusive(stopped)));
}

/// A tenure that starts from a cut that no row recorded fails at its activation, and
/// of two failures the one whose row stands first is named.
#[test]
fn a_failed_start_and_a_failed_set_are_named_by_the_first_row() {
    let unrecorded = "host loss activated a cut no capture recorded";
    for (history, rule, step) in [
        ("A1w? 0<A T<3 T<0 rA", unrecorded, 3),
        ("A1w? 0<A T<0 rA T<3", LIVE_ONLY, 4),
        ("A1 0<A T<3 T<0", unrecorded, 3),
        ("A1 0<A T<0 T<3", LOST, 2),
    ] {
        let steps = steps(history);
        let said = failure(&steps).map(|said| said.map(|(text, op)| (text, step_of(&steps, op))));
        assert_eq!(said, Ok(Some((rule, step))), "{history}");
    }
}

/// A failure of a retained set is one of the restart obligation, also where the
/// broken rule is the key model's.
#[test]
fn a_rule_of_the_key_model_that_no_joint_order_keeps_fails_the_restart_obligation() {
    let history = "A1? 0<A A5? x1 T<0 rA";
    let steps = steps(history);
    let Verdict::Violation(failed) = check(&stored(&rows(&steps).expect(history))) else {
        panic!("{history} passes");
    };
    assert_eq!(failed.obligation, Obligation::Restart);
    assert_eq!(
        (failed.rule.text(), step_of(&steps, failed.op)),
        ("a recorded restore of a covered version", 6)
    );
}
