//! Retention and preservation read a `LoadRefused` row by its tenure, its
//! cut and its unit: while the tenure made no use of the cut, it excuses the
//! members of a cut that the tenure's load refused whole, and only beside the
//! damage row of the journal block it names.

use super::checker::check;
use super::evidence::Hypothesis;
use super::golden::*;
use super::ids::{CutId, OpId, Tenure};
use super::obligation::Obligation;
use super::outcome::{NoInformation, Outcome};
use super::preservation::{NEVER_SERVED, preserved};
use super::recovery_tests::{attached, hit};
use super::retention_definition::judged;
use super::script::{Open, Script};
use super::tenure_golden::{CUT, T1, T2};
use super::verdict::{RuleText, Verdict, Violation};

const OTHER_CUT: CutId = CutId(2);
const T1_SECOND: Tenure = Tenure { g: 1, a: 2 };

/// The row unit of `(K, A)`, a checkpoint unit that holds no other entry of [`captured`].
const ROW: u32 = 0;
/// The unit of the journal block that `T1`'s refusal row names, and one of another journal block.
const BLOCK: u32 = 20;
const OTHER_BLOCK: u32 = 21;
/// Another scope than the activation's, as another device has under a qualified profile.
const OTHER_SCOPE: Hypothesis = Hypothesis("another device");

/// `CUT` captures the published entries `(K, A)` and `(J, C)`, each on a row unit and a payload unit of its own.
/// Returns the two captures.
fn captured(s: &mut Script) -> [OpId; 2] {
    s.publish(K, A, BODY);
    s.publish(J, C, BODY);
    [
        s.captured(RECOVERED, (K, A), CUT, (ROW, 10)),
        s.captured(RECOVERED, (J, C), CUT, (1, 11)),
    ]
}

/// `tenure` activates `CUT`.
fn activated(s: &mut Script, tenure: Tenure) {
    s.activate(RECOVERED, Some(tenure), Some(CUT));
}

/// A recorded fault of `BLOCK`.
fn damaged(s: &mut Script) {
    s.damaged(RECOVERED, Some(BLOCK));
}

/// A fault of `BLOCK` that `T1`'s load of `CUT` met, as the recorder writes one that it learns of behind the load: its
/// row begins ahead of the activation and is open until the caller closes it.
fn met(s: &mut Script) -> Open {
    let fault = s.begin_damaged(RECOVERED, Some(BLOCK));
    activated(s, T1);
    fault
}

/// A refusal row of `T1` and `CUT` that names `BLOCK`.
fn refused(s: &mut Script) {
    s.load_refused(RECOVERED, (T1, CUT), BLOCK);
}

/// `T1`'s load of `CUT` refuses whole, and its refusal row names `BLOCK`, whose fault is recorded ahead of the load.
fn excused(s: &mut Script) -> [OpId; 2] {
    let captures = captured(s);
    damaged(s);
    activated(s, T1);
    refused(s);
    captures
}

/// Asserts that the history of `s` fails `rule` at the capture `lost`.
fn assert_lost(s: Script, rule: RuleText, lost: OpId, what: &str) {
    let failed = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: lost,
        rule,
    });
    assert_eq!(check(&s.finish()), failed, "{what}");
}

#[test]
fn a_cut_refused_whole_on_recorded_journal_damage_passes_with_each_member_excused() {
    type Rows = fn(&mut Script);
    let cases: [(&str, Rows); 8] = [
        ("damage at rest", |s| _ = excused(s)),
        (
            "damage that ends behind the activation, as of a lying read",
            |s| {
                captured(s);
                let fault = met(s);
                s.close(fault, None);
                refused(s);
            },
        ),
        ("a first refusal row whose block no fault names", |s| {
            captured(s);
            damaged(s);
            activated(s, T1);
            s.load_refused(RECOVERED, (T1, CUT), OTHER_BLOCK);
            refused(s);
        }),
        ("a second refusal row whose block no fault names", |s| {
            excused(s);
            s.load_refused(RECOVERED, (T1, CUT), OTHER_BLOCK);
        }),
        ("a GET with no reply ahead of the end of the damage", |s| {
            captured(s);
            let fault = met(s);
            s.lookup(K, Outcome::NoInformation(NoInformation::TimedOut), None);
            s.close(fault, None);
            refused(s);
        }),
        ("a GET whose reply carries no information", |s| {
            excused(s);
            s.lookup(K, Outcome::NoInformation(NoInformation::Refused), None);
        }),
        ("a ledger lookup behind the damage", |s| {
            excused(s);
            s.recovered_lookup(RECOVERED, K, MISSING, None);
        }),
        (
            "a ledger lookup behind the end of a lying read's damage",
            |s| {
                captured(s);
                let fault = met(s);
                s.close(fault, None);
                s.recovered_lookup(RECOVERED, K, MISSING, None);
                refused(s);
            },
        ),
    ];
    for (what, rows) in cases {
        let mut s = Script::new();
        rows(&mut s);
        let history = s.finish();
        let verdict = check(&history);
        assert!(
            verdict.satisfies(&[Obligation::Restart]),
            "{what}: {verdict:?}"
        );
        let accounts = preserved(&history).unwrap_or_else(|verdict| panic!("{what}: {verdict:?}"));
        let [account] = accounts.as_slice() else {
            panic!("{what}: {accounts:?}");
        };
        let counts = (account.members, account.served, account.dropped);
        assert_eq!((account.tenure, counts), (T1, (2, 0, 0)), "{what}");
        assert_eq!(account.excused, [(K, A), (J, C)], "{what}");
    }
}

#[test]
fn a_later_load_of_a_refused_cut_owes_its_restores() {
    let hit = |s: &mut Script, key, label| {
        let op = s.lookup(key, HIT, Some(label));
        let read = bytes(key, label, BODY);
        s.deliver(op, key, label, BODY, Outcome::Complete, read);
    };
    let accounts = |s: Script| {
        let accounts = preserved(&s.finish()).unwrap_or_else(|verdict| panic!("{verdict:?}"));
        let counts = accounts.iter().map(|account| {
            let excused = account.excused.len();
            (account.tenure, account.members, account.served, excused)
        });
        counts.collect::<Vec<_>>()
    };
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let mut s = Script::new();
    let [first, second] = excused(&mut s);
    let mut cold = s.clone();
    let reopened = cold.activate(RECOVERED, Some(T1_SECOND), None);
    let given_up = rule!("host loss replaced a retained cut with a cold start");
    assert_lost(cold, given_up, reopened, "a cold start with no drop");

    activated(&mut s, T1_SECOND);
    assert_lost(s.clone(), lost, first, "nothing restored");

    // The fault of the block lasts, so a second load whose refusal row names it is excused as the first is.
    let mut again = s.clone();
    again.load_refused(RECOVERED, (T1_SECOND, CUT), BLOCK);
    assert_eq!(accounts(again), [(T1, 2, 0, 2), (T1_SECOND, 2, 0, 2)]);

    s.restore(K, A, CUT);
    assert_lost(s.clone(), lost, second, "one entry restored");
    s.restore(J, C, CUT);
    hit(&mut s, K, A);
    hit(&mut s, J, C);
    // A hit serves the member of every activation at or below its tenure, the refused one's included.
    assert_eq!(accounts(s), [(T1, 2, 2, 0), (T1_SECOND, 2, 2, 0)]);
}

#[test]
fn a_refused_cut_loses_its_members_without_recorded_damage_on_a_block_its_unused_load_names() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    // Each case returns the capture its history loses first: that of `(K, A)`, or that of `(J, C)` where the damage
    // names the row unit of `(K, A)` alone, and where `(K, A)` is restored.
    type Rows = fn(&mut Script) -> OpId;
    let cases: [(&str, Rows); 20] = [
        ("no damage row", |s| {
            let [first, _] = captured(s);
            activated(s, T1);
            refused(s);
            first
        }),
        ("damage on a journal block the refusal does not name", |s| {
            let [first, _] = captured(s);
            s.damaged(RECOVERED, Some(OTHER_BLOCK));
            activated(s, T1);
            refused(s);
            first
        }),
        ("damage on a checkpoint unit", |s| {
            let [_, second] = captured(s);
            s.damaged(RECOVERED, Some(ROW));
            activated(s, T1);
            refused(s);
            second
        }),
        ("damage ahead of the capture", |s| {
            damaged(s);
            let [first, _] = captured(s);
            activated(s, T1);
            refused(s);
            first
        }),
        ("damage between two captures", |s| {
            s.publish(K, A, BODY);
            s.captured(RECOVERED, (K, A), CUT, (ROW, 10));
            damaged(s);
            s.publish(J, C, BODY);
            let second = s.captured(RECOVERED, (J, C), CUT, (1, 11));
            activated(s, T1);
            refused(s);
            second
        }),
        ("damage of the block under another scope", |s| {
            let [first, _] = captured(s);
            s.damaged(OTHER_SCOPE, Some(BLOCK));
            activated(s, T1);
            refused(s);
            first
        }),
        ("damage behind the activation", |s| {
            let [first, _] = captured(s);
            activated(s, T1);
            damaged(s);
            refused(s);
            first
        }),
        ("damage behind the first answered lookup", |s| {
            let [first, _] = captured(s);
            activated(s, T1);
            s.recovered_lookup(RECOVERED, K, MISSING, None);
            damaged(s);
            refused(s);
            first
        }),
        // In the next four the load met the damage, and the row's end alone stands behind the bound.
        ("damage open at a reply that carries no information", |s| {
            let [first, _] = captured(s);
            let fault = met(s);
            s.lookup(K, Outcome::NoInformation(NoInformation::Refused), None);
            s.close(fault, None);
            refused(s);
            first
        }),
        ("damage open at a ledger lookup", |s| {
            let [first, _] = captured(s);
            let fault = met(s);
            s.recovered_lookup(RECOVERED, K, MISSING, None);
            s.close(fault, None);
            refused(s);
            first
        }),
        ("damage open at the refusal row", |s| {
            let [first, _] = captured(s);
            let fault = met(s);
            refused(s);
            s.close(fault, None);
            first
        }),
        ("damage open at the first of two refusal rows", |s| {
            let [first, _] = captured(s);
            let fault = met(s);
            s.load_refused(RECOVERED, (T1, CUT), OTHER_BLOCK);
            s.close(fault, None);
            refused(s);
            first
        }),
        ("a refusal row behind the next activation", |s| {
            let [first, _] = captured(s);
            damaged(s);
            activated(s, T1);
            activated(s, T1_SECOND);
            refused(s);
            s.restore(K, A, CUT);
            s.restore(J, C, CUT);
            first
        }),
        ("a damage row with no information", |s| {
            let [first, _] = captured(s);
            s.without_information_next();
            damaged(s);
            activated(s, T1);
            refused(s);
            first
        }),
        ("a refusal row with no information", |s| {
            let [first, _] = captured(s);
            damaged(s);
            activated(s, T1);
            s.without_information_next();
            refused(s);
            first
        }),
        ("a refusal row of another tenure", |s| {
            let [first, _] = captured(s);
            damaged(s);
            activated(s, T1);
            s.load_refused(RECOVERED, (Tenure::INITIAL, CUT), BLOCK);
            first
        }),
        ("a refusal row of another cut", |s| {
            let [first, _] = captured(s);
            damaged(s);
            activated(s, T1);
            s.load_refused(RECOVERED, (T1, OTHER_CUT), BLOCK);
            first
        }),
        ("a restored entry", |s| {
            let [_, second] = excused(s);
            s.restore(K, A, CUT);
            second
        }),
        ("an answered lookup", |s| {
            let [first, _] = excused(s);
            s.lookup(K, MISSING, None);
            first
        }),
        // The invalidation was sent behind the activation, so it accounts for no entry that the
        // load left out, the one that it names among them.
        ("a write", |s| {
            let [first, _] = excused(s);
            s.invalidate(K, ACK);
            first
        }),
    ];
    for (what, rows) in cases {
        let mut s = Script::new();
        let first = rows(&mut s);
        assert_lost(s, lost, first, what);
    }
}

/// A block has its number on one device alone. Device 7 captured the cut and loads it: the fault and the refusal row
/// excuse the cut's members where both stand on device 7, and lose them where either stands on device 8. The
/// definition names the same lost capture in each arm.
#[test]
fn a_refusal_is_excused_by_a_fault_and_a_refusal_row_of_the_loads_own_device_alone() {
    for (fault, refusal) in [(7, 7), (8, 7), (7, 8), (8, 8)] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        let capture = s.captured(attached(7), (K, A), CUT, (ROW, 10));
        s.damaged(attached(fault), Some(BLOCK));
        s.activate(attached(7), Some(T1), Some(CUT));
        s.load_refused(attached(refusal), (T1, CUT), BLOCK);
        let what = format!("the fault on {fault}, the refusal on {refusal}");
        let history = s.clone().finish();
        let defined = judged(history.rows(), &[K]).map(|fault| (fault.text, fault.op));
        if (fault, refusal) == (7, 7) {
            assert_eq!(defined, None, "{what}");
            let accounts = preserved(&history);
            let accounts = accounts.unwrap_or_else(|verdict| panic!("{what}: {verdict:?}"));
            assert_eq!(accounts[0].excused, [(K, A)], "{what}");
        } else {
            let lost = rule!("a retained entry outside every damage set was lost on host loss");
            assert_eq!(defined, Some((lost.text(), capture)), "{what}");
            assert_lost(s, lost, capture, &what);
        }
    }
}

/// Each refusal row of the tenure and the cut ends the load's reads, one of another device too. The load met the fault
/// of block 20, whose row is still open at the first of two refusal rows, so it excuses nothing, on whichever device
/// that first row stands.
#[test]
fn a_refusal_row_of_any_device_bounds_the_fault_that_the_next_one_names() {
    for first in [7, 8] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        let capture = s.captured(attached(7), (K, A), CUT, (ROW, 10));
        let fault = s.begin_damaged(attached(7), Some(BLOCK));
        s.activate(attached(7), Some(T1), Some(CUT));
        s.load_refused(attached(first), (T1, CUT), OTHER_BLOCK);
        s.close(fault, None);
        s.load_refused(attached(7), (T1, CUT), BLOCK);
        let what = format!("the first refusal row on {first}");
        let history = s.clone().finish();
        let defined = judged(history.rows(), &[K]).map(|fault| (fault.text, fault.op));
        let lost = rule!("a retained entry outside every damage set was lost on host loss");
        assert_eq!(defined, Some((lost.text(), capture)), "{what}");
        assert_lost(s, lost, capture, &what);
    }
}

/// The damage that a refusal names is not asked which copy an earlier restore read. The cut captures A on row unit 10
/// and C on unit 20, a journal block that a suffix holds its insert in. A fault of unit 20 is recorded, the cut captures
/// A on row unit 11 as well, and unit 11 fails. A first load restores and serves both entries, so it read unit 20 whole
/// behind the fault, and the second refuses the cut with a row for that unit. The refusal excuses C and the capture of A
/// on unit 10. It does not say that the first load read unit 10, so the restore of A retires the fault of unit 11, and by
/// both judges A is lost at its capture there. The short history, of A alone, stands in
/// `retention_order_tests::a_restore_is_held_against_the_captures_that_the_order_leaves_the_activation`.
#[test]
fn a_refusal_does_not_say_which_copy_an_earlier_restore_read() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.publish(J, C, BODY);
    s.captured(RECOVERED, (K, A), CUT, (10, 40));
    s.captured(RECOVERED, (J, C), CUT, (BLOCK, 41));
    damaged(&mut s);
    let second = s.captured(RECOVERED, (K, A), CUT, (11, 42));
    s.damaged(RECOVERED, Some(11));
    activated(&mut s, T1);
    for (key, label) in [(K, A), (J, C)] {
        s.restore(key, label, CUT);
    }
    hit(&mut s, K, A);
    hit(&mut s, J, C);
    activated(&mut s, T2);
    s.load_refused(RECOVERED, (T2, CUT), BLOCK);
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let history = s.clone().finish();
    let defined = [K, J].map(|key| judged(history.rows(), &[key]).map(|of| (of.text, of.op)));
    assert_eq!(defined, [Some((lost.text(), second)), None]);
    assert_lost(s, lost, second, "a second entry on the unit of the block");
}

/// The preservation judgment bounds a member's own damage by the first reply to its own key, and the damage that a
/// refusal row names by the tenure's first reply to any key, each at the end of the damage row. The load met the fault
/// in both histories. Earlier damage of the whole volume, which preservation
/// does not read, carries each history past retention.
#[test]
fn journal_damage_behind_the_tenures_first_reply_leaves_a_refused_member_unserved() {
    for late in [false, true] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), CUT, (ROW, 10));
        s.damaged(RECOVERED, None);
        let mut fault = Some(met(&mut s));
        if !late {
            s.close(fault.take().unwrap(), None);
        }
        s.lookup(J, Outcome::NoInformation(NoInformation::Refused), None);
        if let Some(fault) = fault {
            s.close(fault, None);
        }
        refused(&mut s);
        s.lookup(K, Outcome::NoInformation(NoInformation::Refused), None);
        let history = s.finish();
        let verdict = check(&history);
        assert!(verdict.satisfies(&[Obligation::Restart]), "{verdict:?}");
        match preserved(&history) {
            Ok(accounts) => assert_eq!((late, &accounts[0].excused[..]), (false, &[(K, A)][..])),
            Err(verdict) => {
                let unserved = Some((Obligation::Restart, NEVER_SERVED));
                assert_eq!((late, verdict.violated()), (true, unserved));
            }
        }
    }
}
