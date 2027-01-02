//! Cases of the retained sets' search beside the table of named histories in
//! [`retention_definition_tests`](super::retention_definition_tests): the controls
//! and the legal neighbours that the table leaves out, what the preservation
//! account reads of the orders, and what a search says near its bound. The
//! histories are lines of the [notation](super::retention_notation).

use super::Geometry;
use super::action::ActionKind;
use super::bounds::{SEARCH_BOUND, SearchBudget};
use super::checker::{check, check_within};
use super::evidence::{DurableFact, Evidence};
use super::golden::{A, ACK, B, BODY, HIT, J, K, MISSING, RECOVERED};
use super::ids::{ClockSample, CutId, OpId, Ordinal, Tenure};
use super::obligation::Obligation;
use super::outcome::{LoadCause, VisibilityCause};
use super::preservation::{NEVER_SERVED, preserved};
use super::retention_definition::{
    EARLY_END, LIVE_ONLY, LOST, STALE, UNCAPTURED, UNRECORDED_CUT, definition, is_doubted, judged,
};
use super::retention_notation::{Act, Step, rows, steps, stored};
use super::script::Script;
use super::verdict::{Inconclusive, Verdict};

/// The rule and the row by which `check` fails `steps`, or `None` where it passes.
/// The history is judged as recorded and with its rows backward, and both give one
/// verdict.
fn failure(steps: &[Step]) -> Result<Option<(&'static str, OpId)>, Inconclusive> {
    let rows = rows(steps).expect("a script");
    let judged = [check(&stored(&rows)), check(&stored(rows.iter().rev()))];
    let said = judged.map(|verdict| match verdict {
        Verdict::Pass(_) => Ok(None),
        Verdict::Violation(violation) => Ok(Some((violation.rule.text(), violation.op))),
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
/// that no capture left asks for, or the damaged one. Nothing says which, so the key has no
/// verdict. Where the eviction leaves a capture on each unit, or there is none, both units
/// are asked, and the damage is retired.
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
        if due.is_none() {
            let neither = matches!(said, Err(Inconclusive::UnknownExclusion { .. }));
            assert!(neither, "{history}: {said:?}");
            continue;
        }
        assert_eq!(said, Ok(due), "{history}");
    }
}

/// What the preservation account says of a history in which no delivery serves an
/// entry: a count of members, each excused by damage, the capture of a member that
/// nothing served, or the capture of an unknown exclusion. A capture is named by
/// the number of its step.
#[derive(Debug, PartialEq, Eq)]
enum Account {
    Members(u32),
    Unserved(usize),
    Unknown(usize),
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
        // The same with a witnessed attempt that the sample puts past its deadline.
        ("(1x* (2A2?@7 )1 C1?@5 )2 A3w?<5 0<A x2? T<0", unknown(7)),
        // That sample can also put the one landing without the witness past its
        // deadline, and the entry is live-only.
        // The landings would settle the account so, and `main` says unknown. So it is kept, here
        // and where a restore shows that an open cover had not taken hold.
        ("C1?@5 A2?<5 A3w? 0<A x2? T<0", unknown(4)),
        ("C1? A2?<5 A3w? 0<A x2? T<0", unknown(4)),
        ("A1<5 0<A T<0 (1rA x1? )1 qA", unknown(2)),
        ("A2<5 0<A T<0 (1rA x1? )1 qA", members(1)),
        ("A1<5 0<A T<0 rA qA", members(1)),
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
        ("A1w? A2? 0<A T<0 x2", members(0)),
        // A binding speaks of its own entry. That a cut which no load took up captured another
        // one with no publication on record leaves it standing.
        ("A1 0<A 1<B x1? bA T<0 m", unserved(2)),
        ("A1 0<A 1<B x1? T<0 m", unknown(2)),
        // A capture of B stands behind a landing of it in one order of the two that overlap,
        // and that order keeps A by the binding. The other one leaves the capture with
        // nothing to hold.
        ("(1B1 1<B A2 )1 0<A x2? bA T<0 m", unserved(5)),
        // An acknowledged cover had taken A out, so no order keeps it, whatever the range that
        // B's end shows did. That one covers nothing new, and the binding stands beside it.
        ("B1<5 A2 0<A x2 x1-2? nxB bA T<0 m", members(0)),
        // A was superseded where B at version 9 landed, and is owed where B at 8 did. Where the
        // cut holds B too, the order that owes no A owes B, which nothing served.
        ("B8? A1? B9? 0<A 0<B T<0 rB hB", unserved(5)),
        ("B8? A1? B9? 0<A 0<B T<0 rB", unserved(5)),
        ("B8? A1? B9? 0<A T<0", unknown(4)),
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
        // B's hit shows that its attempt landed, though it got no answer. An effect of unknown
        // outcome alone took A out all the same, and the account gives no word on that. With an
        // end of A, or an acknowledged cover of it, A is out for certain.
        ("A1 0<A B2? hB T<0", unknown(2)),
        ("A1 0<A B2? hB eB T<0", unknown(2)),
        ("A1 0<A eA B2? hB T<0", members(0)),
        ("A1 0<A B2? hB x1 T<0", members(0)),
        // Nor does it where an effect of unknown outcome stands beside what takes the entry out
        // by the orders alone: the end of a collision, or the place of the second attempt. With
        // no such effect, or beside an eviction, the entry is no member.
        ("A1 0<A ncA x1? T<0", unknown(2)),
        ("A1 0<A ncA B2? T<0", unknown(2)),
        ("A1? 0<A x1 A2? x2? T<0", unknown(2)),
        ("A1w? 0<A A2? x2? hA T<0", unknown(2)),
        ("A1?<5 0<A B2<5 T<0 A3?<5 x*?", unknown(2)),
        ("B1w 0<B A5w?<9 1<A C2?~@8 A4?<5 T<1", unknown(4)),
        ("A1<5 0<A ncA T<0 (1rA x*? )1", unknown(2)),
        ("A1w<5 0<A x*? T<0 A2?<5", members(0)),
        ("A1<5 0<A T<0 A2?<5 x*? x1", members(0)),
        ("A1<5 B2?<5 0<A 0<B x2 ncA T<0", members(0)),
        ("A1 0<A ncA T<0", members(0)),
        ("A1 0<A ncA x2? T<0", members(0)),
        ("A1 0<A neA x1? T<0", members(0)),
        // So it is with an end behind a cover of unknown outcome, which ended A or reports it.
        ("A1 0<A x1? neA T<0", members(0)),
        ("A1 x1? 0<A nxA T<0", members(0)),
        ("A1 x1? nxA 0<A T<0", unknown(4)),
        // The capture stands ahead of the one landing of its label. The damage excuses the
        // loss, and nobody can tell whether the cover took A out.
        ("A1? 0<A A2 T<0 qA x*?", unknown(2)),
        ("A1? 0<A A2 qA B3? T<0", unknown(2)),
        ("A1? 0<A A2 T<0 qA", members(1)),
        ("A1 0<A x1? T<0", unknown(2)),
        // A binding says that the unanswered invalidation left A in place. In the first two
        // B has not expired, so its end shows that the invalidation landed, over A as well.
        // In the third A's capture stands ahead of its one landing. So no order bears the
        // binding out, and A is the member that the fact makes it. Where the tenure dropped
        // the cut no membership is asked.
        ("B1<5 A2 0<A x1-2? nxB bA T<0 m", unserved(3)),
        ("B1<5 A2? 0<A x1-2? nxB bA T<0 m", unserved(3)),
        ("A1? 0<A A1 1<A x1? bA T<1 m", unserved(4)),
        ("B1<5 A2 0<A x1-2? nxB bA T<0 D0", members(0)),
        // An acknowledged cover took out the first attempt of A. The cut can hold the second
        // one, and by the binding each order in which that one landed keeps it. So it is a
        // member, as it is a loss with no invalidation left open.
        ("A1? x1 A2? 0<A x2? bA T<0 m", unserved(4)),
        ("A1? x1 A2? 0<A x2? T<0 m", unknown(4)),
        // A binding makes the entry a member whichever attempt gave it, so a capture ahead of
        // the second attempt counts for it too. In the first B superseded the first attempt.
        ("A2? 0<A B1<5 A2? x1-2? bA T<0 m", unserved(2)),
        ("A1? x1 0<A A2? x2? bA T<0 m", unserved(3)),
        ("(1A1? 0<A )1 x1 A2? x2? bA T<0 m", unserved(2)),
        ("A1? x1 0<A A2? 0<A x2? bA T<0 m", unserved(3)),
        // Without one the capture holds the first attempt alone.
        ("A1? 0<A x1 A2? T<0 m", members(0)),
        // The binding speaks of the covers ahead of it. The later one can have taken out the
        // first attempt, and not the second.
        ("A1? 0<A A2? x2? bA x1? T<0 m", unserved(2)),
    ] {
        let steps = steps(history);
        let rows = rows(&steps).expect(history);
        for rows in [stored(&rows), stored(rows.iter().rev())] {
            let said = match preserved(&rows) {
                Ok(accounts) => {
                    assert!(accounts.iter().all(|of| of.served == 0), "{history}");
                    members(accounts.iter().map(|of| of.members).sum())
                }
                Err(Verdict::Violation(failed)) => {
                    assert_eq!(failed.rule.text(), NEVER_SERVED, "{history}");
                    unserved(step_of(&steps, failed.op))
                }
                Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { op })) => {
                    unknown(step_of(&steps, op))
                }
                Err(verdict) => panic!("{history}: {verdict:?}"),
            };
            assert_eq!(said, due, "{history}");
        }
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
    // The other key was published behind the sample, ahead of a deadline that it had reached. So
    // the later tenure did not read it, and the end came too early.
    let refused = "B1w 0<B T<0 A1<5 C2?~@10 C3<9 nxA";
    assert_eq!(word(&steps(refused)), Ok(Some(EARLY_END)));
    // Second 6 bears the end out, and the restored attempt needs the later tenure's clock short of
    // its deadline. That tenure read second 6 behind second 10, or the other key was published
    // there behind it, so second 10 is the earlier one's. And a sample of the key itself is an
    // operation that its orders place.
    for history in [
        "T B1<5 C3?~@10 C4@6 C2?~@7 nxB A5?<9 0<A T<0 rA",
        "T B1<5 m@6 C3?~@10 C4<9 C2?~@7 nxB A5?<9 0<A T<0 rA",
        "T B1<5 C4@6 C2?~@7 nxB A5?~@8 0<A hA@9 T<0 rA",
    ] {
        assert_eq!(failure(&steps(history)), Ok(None), "{history}");
    }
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
        // read it. There it also keeps a later attempt from landing. No row places it all the
        // same, so where the first bears the history out the check says neither.
        "B1w 0<B m@11 T<0 A1<5 C2?~@10 nxA",
        "B1w 0<B m@11 T<0 C2?~@10 A1?<5 nxA",
        // The end needs second 10 in its own tenure. Then no clock is left that read second 8
        // behind the end and second 6 behind that. Without second 8 the earlier one read
        // second 6.
        "B1w 0<B (1C3?~@10 T<0 A2<5 nxA C5?~@8 )1 C2?~@6",
        "B1w 0<B (1C3?~@10 T<0 A2<5 nxA )1 C2?~@6",
        // No one tenure read both, so the end read one of the two. No row places either.
        "T A1<5 B4w? C3?~@10 C2?~@6 0<B nxA T<0",
    ] {
        let steps = steps(history);
        let defined = definition(&rows(&steps).expect(history), K);
        let defined = defined.map(|fault| (fault.text, fault.op));
        let said = failure(&steps);
        if defined.is_none() {
            let neither = matches!(said, Err(Inconclusive::UnplacedSample { .. }));
            assert!(neither, "{history}: {said:?}");
            continue;
        }
        assert_eq!(said, Ok(defined), "{history}");
    }
}

/// With the sample in the later tenure only the plain attempt can have landed. It expired
/// ahead of its capture, and the next tenure lost it. With the sample in the earlier tenure the
/// live-only one landed. No order lands the plain attempt and loses nothing, and the cut can
/// have captured that one. So the entry is lost wherever the sample was read, as it is for
/// two such attempts with no sample beside them. With one attempt and a sample that alone puts
/// the plain one past its deadline, the readings part. Three controls lose the entry by a
/// sample of one tenure: one records
/// its tenure, one bears it out alone, and in the second only the earlier tenure can have
/// read it, from behind the activation, so the end that it makes legal stands behind the
/// activation too and takes nothing out of the cut. In the last three no order loses the entry
/// but one in which the plain attempt landed a second time, so the check says neither.
#[test]
fn a_landing_that_only_a_sample_of_either_tenure_admits_is_lost() {
    for history in [
        "T<0 A1w?<5 A2?<9 m@5 C3?~@10 nxA 1<A T<1",
        "T<0 A1w?<5 A2?<9 m@5 (1C3?~@10 nxA )1 1<A T<1",
        "T A1<5 C3?~@10 C2?~@6 nxA B4w? B5?<9 0<B T<0",
    ] {
        let rows = rows(&steps(history)).expect(history);
        let defined = definition(&rows, K).map(|fault| fault.text);
        assert_eq!(defined, Some(LOST), "{history}");
        assert_eq!(word(&steps(history)), Ok(Some(LOST)), "{history}");
    }
    let parts = failure(&steps("T A1<5 C3?~@10 nxA B4w? B5?<9 0<B T<0"));
    assert!(
        matches!(parts, Err(Inconclusive::UnplacedSample { .. })),
        "{parts:?}"
    );
    for placed in [
        "T<0 A1w?<5 A2?<9 m@5 C3?@10 nxA 1<A T<1",
        "A1<5 0<A (1nxA T<0 C2?~@10 )1 m@1",
        "A1w?<5 A2?<9 m@5 (1C3@10 nxA )1 0<A T<0",
    ] {
        assert_eq!(word(&steps(placed)), Ok(Some(LOST)), "{placed}");
    }
    // At second 7 the plain attempt is ahead of its deadline, so the end is that of the live-only
    // copy, with the sample ahead of it and open across it. The plain attempt can have landed
    // behind it all the same, and nobody can tell whether the cut holds that one.
    for history in [
        "T<0 A1w?<5 A2?<9 m@5 C3?~@10 m@6 nxA 1<A T<1",
        "A1w?<5 A2?<9 m@5 C3@7 nxA 0<A T<0",
        "A1w?<5 A2?<9 m@5 (1C3@7 nxA )1 0<A T<0",
    ] {
        let said = failure(&steps(history));
        let neither = matches!(said, Err(Inconclusive::UnknownExclusion { .. }));
        assert!(neither, "{history}: {said:?}");
    }
}

/// An end by expiry can have read a sample of the other key that is answered inside it. Behind
/// that second the plain attempt can have landed and expired, so the restore gives back its
/// entry and not the live-only one. Where the sample is still open at the end's answer, or two
/// tenures could hold it, it excuses no end for certain, and no end fails by the other reading
/// alone: the sample is the reason.
#[test]
fn a_sample_open_beside_an_end_explains_the_restore_of_what_expired() {
    for history in [
        "A1w?<5 A2?<9 m@5 (1nxA C3?~@10 )1 1<A T<1 rA",
        "A1w?<5 A2?<9 m@5 (1nxA C3@10 )1 1<A T<1 rA",
        "T<0 A1w?<5 A2?<9 m@5 (1nxA C3?@10 )1 1<A T<1 rA",
    ] {
        let rows = rows(&steps(history)).expect(history);
        assert!(definition(&rows, K).is_none(), "{history}");
        assert_eq!(failure(&steps(history)), Ok(None), "{history}");
    }
    for history in [
        "A1w?<5 A2?<9 m@5 (1C3?~@10 nxA )1 1<A T<1 rA",
        "A1w?<5 A2?<9 m@5 (1C3@10 nxA )1 1<A T<1 rA",
        "T<0 A1w?<5 A2?<9 m@5 (1C3?@10 nxA )1 1<A T<1 rA",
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
/// that hands the latest second on would refuse it, and one that hands none on would let the
/// deadline at second 5 by. The end need not have read either, so what does not fail has no
/// verdict.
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
        let fails = match check(&history) {
            Verdict::Violation(_) => true,
            Verdict::Inconclusive(Inconclusive::UnplacedSample { .. }) => false,
            verdict => panic!("{deadline}: {verdict:?}"),
        };
        assert_eq!(fails, due.is_some(), "{deadline}");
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

/// A lookup that was answered ahead of the record of a damage had answered without it, also
/// where the damage's request went out ahead of that answer. So the damage explains no loss,
/// of the entry's own unit or of a journal block that the load names. The record is the
/// bound as well where a lookup's own answer came behind it and a later second of its
/// tenure, read and answered ahead of the record, puts the lookup ahead of that.
#[test]
fn a_reply_ahead_of_the_record_of_a_damage_bounds_it_whenever_its_request_went_out() {
    for history in [
        "A1 0<A T<0 m! J L0",
        "A1 0<A T<0 m! uA",
        "A1 0<A T<0 (1m!@1 m?@2 J )1 L0",
    ] {
        let recorded = rows(&steps(history)).expect(history);
        let mut spanned = recorded.clone();
        for row in &mut spanned {
            for at in [&mut row.invoked, &mut row.responded, &mut row.custody_end] {
                *at = at.map(|at| Ordinal(2 * at.0 + 1));
            }
        }
        let miss = spanned.iter().find(|row| row.kind == ActionKind::Lookup);
        let began = miss.expect("the lookup").interval().0;
        let damage = spanned
            .iter_mut()
            .find(|row| row.kind == ActionKind::Damaged);
        damage.expect("the damage").invoked = Some(Ordinal(began - 1));
        for rows in [recorded, spanned] {
            let defined = definition(&rows, K).map(|fault| fault.text);
            assert_eq!(defined, Some(LOST), "{history}");
            let Verdict::Violation(failed) = check(&stored(&rows)) else {
                panic!("{history} passes");
            };
            assert_eq!(failed.rule.text(), LOST, "{history}");
        }
    }
}

/// A capture that bears one number twice can be that of a fill in the journal, and the number is
/// its payload unit's. Then a restore read the journal's record, and damage of the unit excuses
/// the capture ahead of it. It can be a checkpoint's as well, whose row unit the restore read
/// whole behind the damage, and then it does not. No row says which, so where the two part the
/// check says neither. The capture behind the damage is lost in both. With a row unit of its own
/// in each the first one is lost as well, and so is the first of two where the other one is a
/// capture on a third unit.
#[test]
fn damage_between_two_captures_of_a_fill_in_the_journal_excuses_the_first() {
    let (between, behind) = ("A1 0<A uA 0<A T<0 rA T<0", "A1 0<A 0<A uA T<0 rA T<0");
    for (history, units, damaged, due) in [
        (between, [(7, 7), (7, 7)], 7, Some(4)),
        (between, [(7, 8), (7, 8)], 7, Some(2)),
        (behind, [(0, 1), (7, 7)], 0, Some(2)),
        ("A1 0<A T<0 0<A uA rA T<0", [(7, 7), (7, 8)], 7, None),
        ("A1 0<A uA T<0 rA T<0", [(7, 7), (0, 0)], 7, None),
    ] {
        let steps = steps(history);
        let mut rows = rows(&steps).expect(history);
        let captures = rows.iter_mut().filter(|row| row.captured_units.is_some());
        for (row, units) in captures.zip(units) {
            row.captured_units = Some(units);
        }
        for row in &mut rows {
            row.damaged_unit = row.damaged_unit.map(|_| damaged);
        }
        let defined = definition(&rows, K).map(|fault| (fault.text, step_of(&steps, fault.op)));
        assert_eq!(defined, due.map(|due| (LOST, due)), "{units:?}");
        assert_eq!(is_doubted(&rows, &[K]), due.is_none(), "{units:?}");
        let said = match check(&stored(&rows)) {
            Verdict::Inconclusive(Inconclusive::UnknownExclusion { .. }) => None,
            Verdict::Violation(said) => Some((said.rule.text(), step_of(&steps, said.op))),
            verdict => panic!("{units:?}: {verdict:?}"),
        };
        assert_eq!(said, defined, "{units:?}");
    }
}

/// An exclusion leaves an entry out of the load, and a visibility end of it there shows that
/// the load brought it back, unless the end can report a removal that another row made. That
/// takes an order of the key in which the removal took the captured landing out ahead of the
/// end. In the second and the third history the acknowledged invalidation covers a version
/// that never landed: the cache refused the one attempt, and the other one came behind the
/// capture, which holds the first. In the fifth the hit of B puts the invalidation behind
/// B's publication, and that one behind the end. With no such hit it can stand ahead.
#[test]
fn a_visibility_end_reports_a_removal_where_one_order_holds_both() {
    let revived = "a recovery-safe exclusion was revived after restart";
    for (history, shown) in [
        ("A1 0<A x1 x2? bA T<0 nxA", false),
        ("A7! A3 0<A x7 x9? bA uA T<0 nxA", true),
        ("A3? 0<A x7 x9? bA A7? uA T<0 nxA", true),
        // Every landing of A stands behind the capture, so none is the captured one.
        ("A1? 0<A A3 x3 x9? bA uA T<0 nxA", true),
        ("A1 0<A x9? bA uA T<0 (1x1-2 nxA B2 hB )1", true),
        ("A1 0<A x9? bA uA T<0 (1x1-2 nxA B2 )1", false),
    ] {
        let mut rows = rows(&steps(history)).expect(history);
        let fact = rows.iter_mut().find(|row| row.fact.is_some());
        fact.expect("the fact").fact = Some(DurableFact::RecoveryExclusion);
        match preserved(&stored(&rows)) {
            Ok(accounts) => {
                let members: Vec<u32> = accounts.iter().map(|of| of.members).collect();
                assert_eq!((members, shown), (vec![0], false), "{history}");
            }
            Err(Verdict::Violation(said)) => {
                assert_eq!((said.rule.text(), shown), (revived, true), "{history}");
            }
            Err(verdict) => panic!("{history}: {verdict:?}"),
        }
    }
}

/// No check holds the second of a recovered lookup to those of the live rows, so it puts that
/// lookup ahead of nothing. The same lookup of a live client looked ahead of second 2, and so
/// ahead of the damage. A reply that a recovered one got ahead of the damage's record bounds
/// it as any other.
#[test]
fn a_recovered_lookup_is_placed_by_no_second() {
    let across = "A1 0<A T<0 (1m@1 C3@2 qA )1";
    for (history, recovered, due) in [
        (across, true, None),
        (across, false, Some(LOST)),
        ("A1 0<A T<0 m@1 qA", true, Some(LOST)),
    ] {
        let mut rows = rows(&steps(history)).expect(history);
        let lookup = rows.iter_mut().find(|row| row.kind == ActionKind::Lookup);
        if recovered {
            lookup.expect("the miss").evidence = Evidence::Abstract(RECOVERED);
        }
        let defined = judged(&rows, &[K, J]).map(|fault| fault.text);
        assert_eq!(defined, due, "{recovered}");
        let said = match check(&stored(&rows)) {
            Verdict::Pass(_) => None,
            Verdict::Violation(said) => Some(said.rule.text()),
            verdict => panic!("{recovered}: {verdict:?}"),
        };
        assert_eq!(said, due, "{recovered}");
    }
}

/// The last generation has none above it. A start that records its tenure asks for none.
#[test]
fn a_recorded_tenure_needs_no_generation_above_the_last_one() {
    let mut s = Script::new();
    for a in [0, 1] {
        s.activate(RECOVERED, Some(Tenure { g: u64::MAX, a }), None);
    }
    let history = s.finish();
    assert!(matches!(check(&history), Verdict::Pass(_)));
    assert_eq!(judged(history.rows(), &[K]), None);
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
/// damage. It may have read the other capture's as well, whole, and then nothing excuses
/// that one. So the check says neither. The whole-volume row alone excuses the first capture,
/// also where its own unit took no damage. The account of preservation reads no damage of the whole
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
            Verdict::Inconclusive(Inconclusive::UnknownExclusion { .. }) => None,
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
/// rule.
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
    // An entry that nothing served is a failure also beside the stop: one of the other key, and
    // one of the same key that no row can have taken out. Where one cover can have, the stop is
    // the reason.
    let unserved = Some((Obligation::Restart, NEVER_SERVED));
    let alone = |cover: &str| steps(&format!("A1? A2? 0<A {cover} {wide} T<0 rA"));
    for (restored, due) in [
        (covered("x1-2?", "rA rC"), unserved),
        (alone("m"), unserved),
        (alone("x1-2?"), None),
    ] {
        assert!(!matches!(word(&restored), Ok(Some(_))));
        let account = preserved(&stored(&rows(&restored).expect("a script")));
        let account = account.expect_err("a search that stops");
        assert_eq!(account.violated(), due);
        assert!(due.is_some() || account == Verdict::Inconclusive(stopped));
    }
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
