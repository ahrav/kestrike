//! Retention and preservation read a `LoadRefused` row by its tenure, its
//! cut and its unit: it excuses the members of a cut that the tenure's load
//! refused whole, and only beside the damage row of the journal block it
//! names.

use super::checker::check;
use super::golden::*;
use super::history::History;
use super::ids::{CutId, OpId, Tenure};
use super::obligation::Obligation;
use super::outcome::{NoInformation, Outcome};
use super::preservation::preserved;
use super::script::Script;
use super::tenure_golden::{CUT, T1};
use super::verdict::{Verdict, Violation};

const OTHER_CUT: CutId = CutId(2);
const T1_SECOND: Tenure = Tenure { g: 1, a: 2 };

/// The row units of `(K, A)` and of `(J, C)`; their payloads stand on units 10 and 11.
const ROWS: [u32; 2] = [0, 1];
/// The unit of the journal block on which `T1`'s load refused, and one of another journal block.
const BLOCK: u32 = 20;
const OTHER_BLOCK: u32 = 21;

/// How a history departs from the one in which `T1`'s load of `CUT` refuses whole on a recorded fault of `BLOCK`:
/// `CUT` captures `(K, A)` and `(J, C)`, a damage row names `BLOCK`, `T1` activates `CUT` and restores nothing, and
/// a refusal row of `T1` and `CUT` names `BLOCK`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum But {
    Nothing,
    /// The damage row stands behind the activation, as the row of a read that lied to the load does.
    DamageBehindTheActivation,
    /// A client's GET of `K` ends refused with no answer.
    RefusedGet,
    /// A ledger lookup of `K` misses behind the damage row.
    LedgerMiss,
    NoDamageRow,
    /// The damage row names a journal block that no refusal row names, as one the load did not read.
    DamageOnAnotherBlock,
    /// The damage row names the row unit of `(K, A)`, a checkpoint unit.
    DamageOnARowUnit,
    /// The damage row stands behind the ledger lookup of `LedgerMiss`, `T1`'s first answered lookup.
    DamageBehindTheFirstAnswer,
    UninformedDamage,
    UninformedRefusal,
    RefusalOfAnotherTenure,
    RefusalOfAnotherCut,
    RestoredOne,
    MissedOne,
    Published,
    Filled,
    Invalidated,
}

/// The history that departs from the refused load by `but`, and the captures of `(K, A)` and `(J, C)`.
fn refused(but: But) -> (Script, [OpId; 2]) {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.publish(J, C, BODY);
    let captured = [
        s.captured(RECOVERED, (K, A), CUT, (ROWS[0], 10)),
        s.captured(RECOVERED, (J, C), CUT, (ROWS[1], 11)),
    ];
    match but {
        But::NoDamageRow | But::DamageBehindTheActivation | But::DamageBehindTheFirstAnswer => {}
        But::DamageOnAnotherBlock => s.damaged(RECOVERED, Some(OTHER_BLOCK)),
        But::DamageOnARowUnit => s.damaged(RECOVERED, Some(ROWS[0])),
        But::UninformedDamage => {
            s.without_information_next();
            s.damaged(RECOVERED, Some(BLOCK));
        }
        _ => s.damaged(RECOVERED, Some(BLOCK)),
    }
    s.activate(RECOVERED, Some(T1), Some(CUT));
    let (mut tenure, mut cut) = (T1, CUT);
    match but {
        But::DamageBehindTheActivation => s.damaged(RECOVERED, Some(BLOCK)),
        But::UninformedRefusal => s.without_information_next(),
        But::RefusalOfAnotherTenure => {
            s.activate(RECOVERED, Some(T1_SECOND), Some(CUT));
            tenure = T1_SECOND;
        }
        But::RefusalOfAnotherCut => cut = OTHER_CUT,
        _ => {}
    }
    s.load_refused(RECOVERED, (tenure, cut), BLOCK);
    match but {
        But::RefusedGet => {
            s.lookup(K, Outcome::NoInformation(NoInformation::Refused), None);
        }
        But::LedgerMiss => s.recovered_lookup(RECOVERED, K, MISSING, None),
        But::DamageBehindTheFirstAnswer => {
            s.recovered_lookup(RECOVERED, K, MISSING, None);
            s.damaged(RECOVERED, Some(BLOCK));
        }
        But::RestoredOne => {
            s.restore(K, A, CUT);
        }
        But::MissedOne => {
            s.lookup(K, MISSING, None);
        }
        But::Published => {
            s.publish(J, B, BODY);
        }
        But::Filled => {
            s.fill(J, B, BODY);
        }
        But::Invalidated => {
            s.invalidate(K, ACK);
        }
        _ => {}
    }
    (s, captured)
}

/// The two judges' failure of `history` by `rule` at the capture `lost`.
fn assert_lost(history: &History, rule: &'static str, lost: OpId, what: &str) {
    let failed = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: lost,
        rule,
    });
    assert_eq!(check(history), failed, "{what}");
    assert_eq!(preserved(history), Err(failed), "{what}");
}

#[test]
fn a_cut_refused_whole_on_recorded_journal_damage_passes_with_each_member_excused() {
    for but in [
        But::Nothing,
        But::DamageBehindTheActivation,
        But::RefusedGet,
        But::LedgerMiss,
    ] {
        let history = refused(but).0.finish();
        assert!(
            check(&history).satisfies(&[Obligation::Restart]),
            "{but:?}: {:?}",
            check(&history)
        );
        let accounts = preserved(&history).unwrap_or_else(|verdict| panic!("{but:?}: {verdict:?}"));
        let [account] = accounts.as_slice() else {
            panic!("{but:?}: {accounts:?}");
        };
        assert_eq!(
            (
                account.tenure,
                account.members,
                account.served,
                account.dropped
            ),
            (T1, 2, 0, 0),
            "{but:?}"
        );
        assert_eq!(account.excused, [(K, A), (J, C)], "{but:?}");
    }
}

#[test]
fn a_later_load_of_a_refused_cut_owes_its_restores() {
    let hit = |s: &mut Script, key, label| {
        let op = s.lookup(key, HIT, Some(label));
        let read = bytes(key, label, BODY);
        s.deliver(op, key, label, BODY, Outcome::Complete, read);
    };
    let lost = "a retained entry outside every damage set was lost on host loss";
    let (mut restored, [first, second]) = refused(But::Nothing);
    restored.activate(RECOVERED, Some(T1_SECOND), Some(CUT));
    assert_lost(&restored.clone().finish(), lost, first, "nothing restored");
    restored.restore(K, A, CUT);
    assert_lost(&restored.clone().finish(), lost, second, "one entry");
    restored.restore(J, C, CUT);
    hit(&mut restored, K, A);
    hit(&mut restored, J, C);
    let accounts = preserved(&restored.finish()).unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let counts = accounts.iter().map(|account| {
        let excused = account.excused.len();
        (account.tenure, account.members, account.served, excused)
    });
    // A hit behind an activation serves the member of that activation at its tenure or above, so the later tenure's
    // hits serve the refused activation's members as well.
    assert_eq!(
        counts.collect::<Vec<_>>(),
        [(T1, 2, 2, 0), (T1_SECOND, 2, 2, 0)]
    );
}

#[test]
fn a_refused_cut_loses_its_members_without_recorded_damage_on_a_block_its_unused_load_names() {
    let rule = "a retained entry outside every damage set was lost on host loss";
    // The capture the history loses first, that of `(K, A)` at 0 or of `(J, C)` at 1: a damaged row unit excuses its
    // own entry, a restored entry is not lost, and an invalidated entry is no member.
    for (but, lost) in [
        (But::NoDamageRow, 0),
        (But::DamageOnAnotherBlock, 0),
        (But::DamageOnARowUnit, 1),
        (But::DamageBehindTheFirstAnswer, 0),
        (But::UninformedDamage, 0),
        (But::UninformedRefusal, 0),
        (But::RefusalOfAnotherTenure, 0),
        (But::RefusalOfAnotherCut, 0),
        (But::RestoredOne, 1),
        (But::MissedOne, 0),
        (But::Published, 0),
        (But::Filled, 0),
        (But::Invalidated, 1),
    ] {
        let (history, captured) = refused(but);
        assert_lost(&history.finish(), rule, captured[lost], &format!("{but:?}"));
    }
}
