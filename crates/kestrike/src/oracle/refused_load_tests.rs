//! Retention and preservation read a `LoadRefused` row by its tenure, its
//! cut and its unit: while the tenure made no use of the cut, it excuses the
//! members of a cut that the tenure's load refused whole, and only beside the
//! damage row of the journal block it names.

use super::checker::check;
use super::golden::*;
use super::ids::{ClockSample, CutId, OpId, Tenure};
use super::obligation::Obligation;
use super::outcome::{NoInformation, Outcome};
use super::preservation::{NEVER_SERVED, preserved};
use super::script::Script;
use super::tenure_golden::{CUT, T1};
use super::verdict::{Inconclusive, RuleText, Verdict, Violation};

const OTHER_CUT: CutId = CutId(2);
const T1_SECOND: Tenure = Tenure { g: 1, a: 2 };

/// The row unit of `(K, A)`, a checkpoint unit that holds no other entry of [`captured`].
const ROW: u32 = 0;
/// The unit of the journal block that `T1`'s refusal row names, and one of another journal block.
const BLOCK: u32 = 20;
const OTHER_BLOCK: u32 = 21;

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

/// A GET of the other key that reads `second` and times out. It got no reply, so it bounds no damage by itself.
fn unanswered_across(s: &mut Script, second: ClockSample) {
    let get = s.begin_lookup(J, second);
    s.end_lookup(get, Outcome::NoInformation(NoInformation::TimedOut), None);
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
        ("damage behind the activation, as of a lying read", |s| {
            captured(s);
            activated(s, T1);
            damaged(s);
            refused(s);
        }),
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
        ("a GET with no reply ahead of the damage", |s| {
            captured(s);
            activated(s, T1);
            s.lookup(K, Outcome::NoInformation(NoInformation::TimedOut), None);
            damaged(s);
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
        // A later second would put the open GET ahead of the damage.
        ("a GET open across it, beside an equal second", |s| {
            captured(s);
            activated(s, T1);
            let open = s.begin_lookup(K, ClockSample::Seconds(1));
            unanswered_across(s, ClockSample::Seconds(1));
            damaged(s);
            s.end_lookup(open, Outcome::NoInformation(NoInformation::Refused), None);
            refused(s);
        }),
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
    // names the row unit of `(K, A)` alone, where `(K, A)` is restored, and where an invalidation removed it.
    type Rows = fn(&mut Script) -> OpId;
    let cases: [(&str, Rows); 17] = [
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
        ("damage behind the first answered lookup", |s| {
            let [first, _] = captured(s);
            activated(s, T1);
            s.recovered_lookup(RECOVERED, K, MISSING, None);
            damaged(s);
            refused(s);
            first
        }),
        ("damage behind a reply that carries no information", |s| {
            let [first, _] = captured(s);
            activated(s, T1);
            s.lookup(K, Outcome::NoInformation(NoInformation::Refused), None);
            damaged(s);
            refused(s);
            first
        }),
        ("damage behind the place of a reply that came later", |s| {
            let [first, _] = captured(s);
            activated(s, T1);
            let open = s.begin_lookup(K, ClockSample::Seconds(1));
            unanswered_across(s, ClockSample::Seconds(2));
            damaged(s);
            s.end_lookup(open, Outcome::NoInformation(NoInformation::Refused), None);
            refused(s);
            first
        }),
        ("damage behind the refusal row", |s| {
            let [first, _] = captured(s);
            activated(s, T1);
            refused(s);
            damaged(s);
            first
        }),
        ("damage between two refusal rows", |s| {
            let [first, _] = captured(s);
            activated(s, T1);
            s.load_refused(RECOVERED, (T1, CUT), OTHER_BLOCK);
            damaged(s);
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
        ("a write", |s| {
            let [_, second] = excused(s);
            s.invalidate(K, ACK);
            second
        }),
    ];
    for (what, rows) in cases {
        let mut s = Script::new();
        let first = rows(&mut s);
        assert_lost(s, lost, first, what);
    }
}

/// The preservation judgment bounds a member's own damage by the first reply to its own key, and the damage that a
/// refusal row names by the tenure's first reply to any key. Earlier damage of the whole volume, which preservation
/// does not read, carries each history past retention.
#[test]
fn journal_damage_behind_the_tenures_first_reply_leaves_a_refused_member_unserved() {
    for late in [false, true] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), CUT, (ROW, 10));
        s.damaged(RECOVERED, None);
        activated(&mut s, T1);
        if !late {
            damaged(&mut s);
        }
        s.lookup(J, Outcome::NoInformation(NoInformation::Refused), None);
        if late {
            damaged(&mut s);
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

/// One cut captures the entry twice, and the block that a later load of it names takes damage between the two. The
/// earlier tenure's restore may have read the first capture's row unit, which that damage excuses, and then the
/// damage of the second one's stands. It may have read the second one's as well, and then that capture was lost with
/// no excuse. So the check says neither. With no damage of the block the first capture is lost.
#[test]
fn a_restore_retires_no_damage_where_it_may_have_read_a_capture_that_a_refusal_excuses() {
    for block in [true, false] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), CUT, (ROW, 10));
        if block {
            damaged(&mut s);
        }
        let second = s.captured(RECOVERED, (K, A), CUT, (2, 12));
        s.damaged(RECOVERED, Some(2));
        activated(&mut s, T1);
        s.restore(K, A, CUT);
        let hit = s.lookup(K, HIT, Some(A));
        s.deliver(hit, K, A, BODY, Outcome::Complete, bytes(K, A, BODY));
        activated(&mut s, T1_SECOND);
        s.load_refused(RECOVERED, (T1_SECOND, CUT), BLOCK);
        let judged = preserved(&s.finish());
        if block {
            let op = second;
            let neither = Verdict::Inconclusive(Inconclusive::UnknownExclusion { op });
            assert_eq!(judged, Err(neither));
        } else {
            let lost = rule!("a retained entry outside every damage set was lost on host loss");
            let judged = judged.expect_err("no damage excuses the first capture");
            assert_eq!(judged.violated(), Some((Obligation::Restart, lost.text())));
        }
    }
}
