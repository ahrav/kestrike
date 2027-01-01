//! What the oracle concludes of one named binding from the intervals that a script acknowledges and from the fate
//! that the script states for the binding's removal.
//!
//! Each script states all of it. `T1` activates from no cut and publishes labels of `K`, each at its own version, and
//! `CUT` captures each on a row unit and a payload unit of its own. `T1` acknowledges invalidations by inclusive
//! interval, one row for each: two intervals with a hole between them stay two. The removal of the binding has one of
//! three fates ([`Fate`]). `T2` activates `CUT` and restores and delivers the binding whole, or misses the key with no
//! restore. Each case holds the rows that the script wrote to literals ahead of the verdict, so a writer that states
//! another version, cover or fate fails there.
//!
//! No cache runs here. The scripts show neither which receipt an owner returns, nor what a device holds, nor what a
//! load replays.

use super::action::ActionKind;
use super::checker::check;
use super::coverage::Cover;
use super::golden::{A, ACK, B, BODY, CONTENDED, HIT, K, MISSING, RECOVERED, bytes};
use super::history::History;
use super::ids::{Label, OpId};
use super::obligation::Obligation;
use super::outcome::Outcome;
use super::preservation::{Preserved, preserved};
use super::script::Script;
use super::stated_interval_tests::Effect::{Acknowledged, Published};
use super::stated_interval_tests::Stated::{Eviction, Invalidation, Publication};
use super::tenure_golden::{CUT, T1, T2};
use super::verdict::Verdict;

/// One effect of `T1` on `K`.
#[derive(Clone, Copy)]
enum Effect {
    /// The acknowledged publication of a label at a version, and its capture on a row unit and a payload unit.
    Published(Label, u64, (u32, u32)),
    /// One acknowledged invalidation of the versions from the first to the second, both included.
    Acknowledged(u64, u64),
}

/// What becomes of `T1`'s removal of a label, stated by the script and inferred from nothing.
#[derive(Clone, Copy)]
enum Fate {
    /// `T1` removes nothing: no eviction row.
    Kept,
    /// `T1` removes the label and `T2`'s load does not replay the removal: an eviction row without information.
    NotReplayed(Label),
    /// The removal is in effect at `T2`'s load: an eviction row that carries information.
    Effective(Label),
}

/// What `T2` shows of `K` behind its activation.
#[derive(Clone, Copy)]
enum Next {
    /// A restore of the label from `CUT`, and a hit whose delivery carries the label's whole bytes.
    Serves(Label),
    /// A miss, with no restore.
    Misses,
}

/// The history of `effects` in their order, then the removal's `fate`, then `T2`'s activation of `CUT` and `next`.
/// Operations count from 1: `T1`'s activation is 1, a publication and its capture take two, and every other row of
/// an effect, a fate, an activation, a restore or a lookup takes one.
fn scripted(effects: &[Effect], fate: Fate, next: Next) -> History {
    let mut s = Script::new();
    s.activate(RECOVERED, Some(T1), None);
    s.in_tenure(Some(T1));
    for &effect in effects {
        match effect {
            Published(label, version, units) => {
                let mut publication = s.begin_publish(K, label, BODY, None);
                publication.set_version(version);
                s.close(publication, Some(ACK));
                s.captured(RECOVERED, (K, label), CUT, units);
            }
            Acknowledged(lo, hi) => {
                let mut invalidation = s.begin_invalidate(K);
                invalidation.set_covers(Cover::Range { lo, hi });
                s.close(invalidation, Some(ACK));
            }
        }
    }
    match fate {
        Fate::Kept => {}
        Fate::NotReplayed(label) => {
            s.without_information_next();
            s.evict(K, label);
        }
        Fate::Effective(label) => s.evict(K, label),
    }
    s.activate(RECOVERED, Some(T2), Some(CUT));
    s.in_tenure(Some(T2));
    match next {
        Next::Serves(label) => {
            s.restore(K, label, CUT);
            let hit = s.lookup(K, HIT, Some(label));
            let whole = bytes(K, label, BODY);
            s.deliver(hit, K, label, BODY, Outcome::Complete, whole);
        }
        Next::Misses => {
            s.lookup(K, MISSING, None);
        }
    }
    s.finish()
}

/// What one row states of `K` in `T1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stated {
    Publication(Label, Option<u64>),
    Invalidation(Option<Cover>),
    /// A removal, by the outcome of its row: none where it is in effect, [`CONTENDED`] where it says nothing.
    Eviction(Label, Option<Outcome>),
}

const fn range(lo: u64, hi: u64) -> Stated {
    Invalidation(Some(Cover::Range { lo, hi }))
}

/// Every publication, invalidation and eviction row of `history`, in its order and with its operation.
fn stated(history: &History) -> Vec<(u32, Stated)> {
    let stated = history.rows().iter().filter_map(|row| {
        let label = || row.label.expect("the row names a label");
        let of_row = match row.kind {
            ActionKind::Publish | ActionKind::Replace => Publication(label(), row.version),
            ActionKind::Invalidate => Invalidation(row.covers),
            ActionKind::Evict => Eviction(label(), row.outcome),
            _ => return None,
        };
        assert_eq!((row.key(), row.tenure), (Some(K), Some(T1)), "{row:?}");
        let acknowledged = matches!(of_row, Eviction(..)) || row.outcome == Some(ACK);
        assert!(acknowledged, "{row:?}");
        Some((row.op.0, of_row))
    });
    stated.collect()
}

/// The violated rule, with the operation that the violation names.
type Broken = (Obligation, &'static str, OpId);

/// `T2` owes no member.
const OWES_NONE: Result<Preserved, Broken> = Ok(Preserved {
    tenure: T2,
    members: 0,
    served: 0,
    served_bytes: 0,
    excused: Vec::new(),
    dropped: 0,
});

/// `T2` owes one member and delivers its 8 bytes of metadata and 40 bytes of body.
const SERVES_ONE: Result<Preserved, Broken> = Ok(Preserved {
    tenure: T2,
    members: 1,
    served: 1,
    served_bytes: 48,
    excused: Vec::new(),
    dropped: 0,
});

/// The loss of the member that operation `capture` captured.
const fn lost(capture: u32) -> Result<Preserved, Broken> {
    let rule = "a retained entry outside every damage set was lost on host loss";
    Err((Obligation::Restart, rule, OpId(capture)))
}

/// Holds the rows of `history` to `rows`, then the oracle to `expected`: [`check`] passes exactly where an account is
/// expected, and [`preserved`] gives `T2`'s account alone, or the same violation as `check`.
#[track_caller]
fn concludes(history: &History, rows: &[(u32, Stated)], expected: Result<Preserved, Broken>) {
    assert_eq!(stated(history), rows);
    let broken = |verdict: &Verdict| match verdict {
        Verdict::Violation(broken) => (broken.obligation, broken.rule.text(), broken.op),
        other => panic!("neither an account nor a violated rule: {other:?}"),
    };
    let checked = match check(history) {
        Verdict::Pass(_) => None,
        other => Some(broken(&other)),
    };
    assert_eq!(checked, expected.as_ref().err().copied());
    let judged = preserved(history).map_err(|verdict| broken(&verdict));
    assert_eq!(judged, expected.map(|account| vec![account]));
}

/// Control: an interval covers its two ends and what lies between them, so a restore of the label at version 20 fails
/// behind each interval that names 20. The violation names the restore, operation 6.
#[test]
fn a_restore_of_a_version_that_an_acknowledged_interval_names_fails_as_covered() {
    let covered = "a recorded restore of a covered version";
    for (lo, hi) in [(20, 20), (20, 22), (18, 20), (19, 21)] {
        let effects = [Published(A, 20, (0, 10)), Acknowledged(lo, hi)];
        let rows = [(2, Publication(A, Some(20))), (4, range(lo, hi))];
        let history = scripted(&effects, Fate::Kept, Next::Serves(A));
        concludes(
            &history,
            &rows,
            Err((Obligation::History, covered, OpId(6))),
        );
    }
}

/// `[21, 21]` names no version of the label at 20, so the removal's fate alone decides what `T2` owes. In effect, it
/// leaves no member and the miss passes. Not replayed, it leaves the member: `T2` passes where it restores and
/// delivers it, and its miss is a loss of the capture, operation 3.
#[test]
fn an_interval_above_the_version_leaves_the_binding_to_the_stated_fate_of_its_removal() {
    let silent = (5, Eviction(A, Some(CONTENDED)));
    for (fate, removal, next, expected) in [
        (
            Fate::Effective(A),
            (5, Eviction(A, None)),
            Next::Misses,
            OWES_NONE,
        ),
        (Fate::NotReplayed(A), silent, Next::Serves(A), SERVES_ONE),
        (Fate::NotReplayed(A), silent, Next::Misses, lost(3)),
    ] {
        let effects = [Published(A, 20, (0, 10)), Acknowledged(21, 21)];
        let rows = [(2, Publication(A, Some(20))), (4, range(21, 21)), removal];
        concludes(&scripted(&effects, fate, next), &rows, expected);
    }
}

/// `[3, 19]` ends one below the label's version and `T1` removes nothing, so `T2` still owes the label at 20.
#[test]
fn an_interval_below_the_version_with_no_removal_leaves_the_binding_owed() {
    for (next, expected) in [(Next::Serves(A), SERVES_ONE), (Next::Misses, lost(3))] {
        let effects = [Published(A, 20, (0, 10)), Acknowledged(3, 19)];
        let rows = [(2, Publication(A, Some(20))), (4, range(3, 19))];
        concludes(&scripted(&effects, Fate::Kept, next), &rows, expected);
    }
}

/// `[20, 20]` covers the first label. The label published behind it stands at its own version, 22, in its row, and
/// `T2` owes that label alone: its miss is a loss of the second capture, operation 6. A writer that gives the second
/// publication version 21 leaves both verdicts as they are and fails at the row.
#[test]
fn a_label_published_behind_the_interval_is_owed_at_the_version_of_its_own_publication() {
    for (next, expected) in [(Next::Serves(B), SERVES_ONE), (Next::Misses, lost(6))] {
        let effects = [
            Published(A, 20, (0, 10)),
            Acknowledged(20, 20),
            Published(B, 22, (1, 11)),
        ];
        let rows = [
            (2, Publication(A, Some(20))),
            (4, range(20, 20)),
            (5, Publication(B, Some(22))),
        ];
        concludes(&scripted(&effects, Fate::Kept, next), &rows, expected);
    }
}

/// A known version of zero is a version: `[0, 0]` covers the publication at 0 and no later one. Until `[22, 22]` is
/// acknowledged `T2` owes the label at 22, whose capture is operation 6, and behind it `T2` owes nothing.
#[test]
fn an_interval_at_version_zero_covers_that_publication_and_leaves_a_later_one_to_its_own_interval()
{
    let effects = [
        Published(A, 0, (0, 10)),
        Acknowledged(0, 0),
        Published(B, 22, (1, 11)),
        Acknowledged(22, 22),
    ];
    let rows = [
        (2, Publication(A, Some(0))),
        (4, range(0, 0)),
        (5, Publication(B, Some(22))),
        (7, range(22, 22)),
    ];
    for (acknowledged, expected) in [(3, lost(6)), (4, OWES_NONE)] {
        let history = scripted(&effects[..acknowledged], Fate::Kept, Next::Misses);
        concludes(&history, &rows[..acknowledged], expected);
    }
}

/// `[21, 21]` and `[30, 30]` are two rows, and neither names 25, the version between them. `T1` removed the label at
/// 25 behind the second and `T2`'s load did not replay the removal, so `T2` owes the label. One interval from 21 to
/// 30 would cover it: the restore would fail and the miss would pass.
#[test]
fn a_version_in_the_hole_between_two_acknowledged_intervals_stays_owed() {
    for (next, expected) in [(Next::Serves(A), SERVES_ONE), (Next::Misses, lost(3))] {
        let effects = [
            Published(A, 25, (0, 10)),
            Acknowledged(21, 21),
            Acknowledged(30, 30),
        ];
        let rows = [
            (2, Publication(A, Some(25))),
            (4, range(21, 21)),
            (5, range(30, 30)),
            (6, Eviction(A, Some(CONTENDED))),
        ];
        concludes(
            &scripted(&effects, Fate::NotReplayed(A), next),
            &rows,
            expected,
        );
    }
}
