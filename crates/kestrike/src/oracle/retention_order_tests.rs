//! Cases of the retained sets' search beside the table of named histories in
//! [`retention_definition_tests`](super::retention_definition_tests): the controls
//! and the legal neighbours that the table leaves out, what the preservation
//! account reads of the orders, and what a search says near its bound. The
//! histories are lines of the [notation](super::retention_notation).

use super::checker::check;
use super::golden::{J, K};
use super::ids::OpId;
use super::obligation::Obligation;
use super::preservation::{NEVER_SERVED, preserved};
use super::retention_definition::{LIVE_ONLY, LOST, definition};
use super::retention_notation::{Act, Step, rows, steps, stored};
use super::verdict::{Inconclusive, Verdict};

/// The word of `check` on `steps`, or `None` where it passes. The history is judged
/// as recorded and with its rows backward, and both give one verdict.
fn word(steps: &[Step]) -> Result<Option<&'static str>, Inconclusive> {
    let rows = rows(steps).expect("a script");
    let judged = [check(&stored(&rows)), check(&stored(rows.iter().rev()))];
    let said = judged.map(|verdict| match verdict {
        Verdict::Pass(_) => Ok(None),
        Verdict::Violation(violation) => Ok(Some((violation.op, violation.rule.text()))),
        Verdict::Inconclusive(reason) => Err(reason),
    });
    assert_eq!(said[0], said[1]);
    said[0].map(|said| said.map(|(_, text)| text))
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
        // No sample puts the invalidation ahead of the hit that is open across it.
        ("A1w? A2? 0<A (1hA@6 x2? )1 T<0", None),
        ("A1w? A2? 0<A (1hA@6 x2? m@7 )1 T<0", None),
        // An end by a grace or by a collision's collateral reports the refusal.
        ("A1w C2 0<A 0<C T<0 eA rC ngA", None),
        // A capture that a later row repeats is owed on its own.
        ("A1 0<A 0<A eA T<0", None),
        ("A1 0<A 1<A eA T<1 rA", None),
    ] {
        let steps = steps(history);
        let rows = rows(&steps).expect(history);
        let defined = [K, J].into_iter().find_map(|key| definition(&rows, key));
        assert_eq!(defined.map(|fault| fault.text), due, "{history}");
        assert_eq!(word(&steps), Ok(due), "{history}");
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
        // That sample can also put the one landing without the witness past its
        // deadline, and the entry is live-only.
        ("C1?@5 A2?<5 A3w? 0<A x2? T<0", members(0)),
        ("C1? A2?<5 A3w? 0<A x2? T<0", unknown(4)),
        // A cover that is open across the restore leaves the restored entry a member.
        ("A1w? A2? 0<A T<0 (1x2 rA )1", unserved(3)),
        ("A1w? A2? 0<A T<0 rA x2", unserved(3)),
        ("A1w? A2? 0<A T<0 x2", members(0)),
        // A was superseded where B at version 9 landed, and is owed where B at 8 did.
        ("B8? A1? B9? 0<A 0<B T<0 rB hB", unknown(4)),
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
/// enough of them stop the search.
#[test]
fn a_search_that_stops_gives_its_reason_and_hides_no_failure_of_the_other_key() {
    let covered = |misses: &str, rest: &str| {
        let covers = (1..=9).map(|name| format!("({name}x{}?", 20 + name));
        let covers: Vec<String> = covers.collect();
        let shut: Vec<String> = (1..=9).map(|name| format!("){name}")).collect();
        let history = format!(
            "A1? A2? C3 0<A 0<C {misses} {} {} T<0 {rest}",
            covers.join(" "),
            shut.join(" ")
        );
        word(&steps(&history))
    };
    let limit = super::bounds::SEARCH_BOUND;
    let stopped = Err(Inconclusive::SearchBound { limit });
    assert_eq!(covered("x1-2", "rC"), stopped);
    assert_eq!(covered("x1-2", ""), Ok(Some(LOST)));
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
