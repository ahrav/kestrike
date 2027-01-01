//! Retention and preservation read a `PageSaturated` row by its hypothesis,
//! its key and its place: ahead of an activation of its hypothesis it accounts
//! for each retained member of the key that no live row of the activated
//! tenure shows resident, where a `Loaded` row says that the tenure's load
//! of the cut committed and no row says that the tenure gave the cut
//! up. The account counts such a member as omitted where it is unserved and
//! recorded damage does not excuse it. The row accounts for no other member.

use super::action::ActionKind;
use super::checker::check;
use super::evidence::{DurableFact, Evidence, Qualified};
use super::golden::*;
use super::history::History;
use super::ids::{ClockSample, CutId, KeyId, Label, OpId, Ordinal, Subject, Tenure};
use super::obligation::Obligation;
use super::outcome::{LoadCause, Outcome, VisibilityCause};
use super::preservation::{NEVER_SERVED, Preserved, preserved};
use super::retention::used_drops;
use super::row::{Field, Row};
use super::rules::{Rule, without};
use super::script::Script;
use super::tenure_golden::{CUT, T1, T2};
use super::verdict::{Inconclusive, RuleText, Verdict, Violation};

/// The payload unit of `(K, A)`.
const PAYLOAD: u32 = 10;
/// A second at which each published entry has expired.
const LATE: u64 = u32::MAX as u64;

/// `CUT` captures the published entries `(K, A)` and `(J, C)`, each on units of its own. Returns the two captures.
fn captured(s: &mut Script) -> [OpId; 2] {
    s.publish(K, A, BODY);
    s.publish(J, C, BODY);
    [
        s.captured(RECOVERED, (K, A), CUT, (0, PAYLOAD)),
        s.captured(RECOVERED, (J, C), CUT, (1, 11)),
    ]
}

/// The capturing tenure stored the coverage page of `key` saturated.
fn saturated(s: &mut Script, key: KeyId) {
    s.page_saturated(RECOVERED, Tenure::INITIAL, key);
}

/// `tenure` activates `CUT`, and its load commits, restores the entries of `restored` and leaves out the rest of the
/// two that `CUT` holds.
fn loaded(s: &mut Script, tenure: Tenure, restored: &[(KeyId, Label)]) {
    s.activate(RECOVERED, Some(tenure), Some(CUT));
    s.load_ended(RECOVERED, (tenure, CUT), 2 - restored.len() as u64);
    for &(key, label) in restored {
        s.restore(key, label, CUT);
    }
}

/// A whole hit of `key` under `label`.
fn hit(s: &mut Script, key: KeyId, label: Label) {
    let op = s.lookup(key, HIT, Some(label));
    let read = bytes(key, label, BODY);
    s.deliver(op, key, label, BODY, Outcome::Complete, read);
}

/// `T1`'s load of `CUT` restores `(J, C)` alone. A GET of `K` misses, and one of `J` hits.
fn read_without_k(s: &mut Script) {
    loaded(s, T1, &[(J, C)]);
    s.lookup(K, MISSING, None);
    hit(s, J, C);
}

/// An activation's tenure, its members, the served ones and the omitted ones.
type Account = (Tenure, u32, u32, Vec<(KeyId, Label)>);

/// The account of each activation of a history that the checker passes, none of whose members is excused.
fn accounts(history: &History) -> Vec<Account> {
    let verdict = check(history);
    assert!(verdict.satisfies(&[Obligation::Restart]), "{verdict:?}");
    let accounts = preserved(history).unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let read = accounts.into_iter().map(|account| {
        assert_eq!(account.excused, []);
        let Preserved {
            tenure,
            members,
            served,
            omitted,
            ..
        } = account;
        (tenure, members, served, omitted)
    });
    read.collect()
}

/// Asserts that the checker fails `history` by `rule` at the capture `lost`.
fn assert_lost(history: &History, rule: RuleText, lost: OpId, what: &str) {
    let failed = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: lost,
        rule,
    });
    assert_eq!(check(history), failed, "{what}");
}

/// The member whose page is saturated is omitted and counted; the member off the page stays required and is served.
#[test]
fn a_member_on_a_saturated_page_is_omitted_beside_a_member_off_it_that_is_served() {
    let mut s = Script::new();
    captured(&mut s);
    saturated(&mut s, K);
    read_without_k(&mut s);
    assert_eq!(accounts(&s.finish()), [(T1, 2, 1, vec![(K, A)])]);
}

/// The control of the case above: its script with no row of the page fails as a loss, and so does its whole script
/// with the rule taken out.
#[test]
fn control_a_member_that_no_saturated_page_accounts_for_is_lost_on_host_loss() {
    let rule = rule!("a retained entry outside every damage set was lost on host loss");
    let mut s = Script::new();
    let [first, _] = captured(&mut s);
    let mut stored = s.clone();
    read_without_k(&mut s);
    assert_lost(&s.finish(), rule, first, "no row");

    saturated(&mut stored, K);
    read_without_k(&mut stored);
    let history = stored.finish();
    without(Rule::SaturatedPage, || {
        assert_lost(&history, rule, first, "no rule");
    });
}

#[test]
fn a_served_member_on_a_saturated_page_counts_as_served() {
    let mut s = Script::new();
    captured(&mut s);
    saturated(&mut s, K);
    loaded(&mut s, T1, &[(K, A), (J, C)]);
    hit(&mut s, K, A);
    hit(&mut s, J, C);
    assert_eq!(accounts(&s.finish()), [(T1, 2, 2, vec![])]);
}

/// The class is for a member that the load omits: one that the load restored and that only misses answer fails by the
/// rule of an unserved member, though the row names its key.
#[test]
fn a_restored_member_on_a_saturated_page_that_only_misses_answer_fails_as_unserved() {
    let mut s = Script::new();
    captured(&mut s);
    saturated(&mut s, K);
    loaded(&mut s, T1, &[(K, A), (J, C)]);
    s.lookup(K, MISSING, None);
    hit(&mut s, J, C);
    let history = s.finish();
    let verdict = check(&history);
    assert!(verdict.satisfies(&[Obligation::Restart]), "{verdict:?}");
    let unserved = preserved(&history).expect_err("an unserved member");
    assert_eq!(
        unserved.violated(),
        Some((Obligation::Restart, NEVER_SERVED))
    );
}

/// A row of another key, a row behind the activation, which tells of a value stored behind the load, and a row that
/// carries no information do not account for K at this activation.
#[test]
fn a_saturated_page_row_accounts_for_its_own_key_at_a_later_activation_alone() {
    let rule = rule!("a retained entry outside every damage set was lost on host loss");
    type Rows = fn(&mut Script);
    let cases: [(&str, Rows); 3] = [
        ("another key", |s| {
            saturated(s, J);
            read_without_k(s);
        }),
        ("behind the activation", |s| {
            loaded(s, T1, &[(J, C)]);
            s.page_saturated(RECOVERED, T1, K);
            s.lookup(K, MISSING, None);
            hit(s, J, C);
        }),
        ("no information", |s| {
            s.without_information_next();
            saturated(s, K);
            read_without_k(s);
        }),
    ];
    for (what, rows) in cases {
        let mut s = Script::new();
        let [first, _] = captured(&mut s);
        rows(&mut s);
        assert_lost(&s.finish(), rule, first, what);
    }
}

/// The page stays saturated, so the tenure that stored it keeps its own account and the next one omits the member.
#[test]
fn the_tenure_that_saturates_a_page_serves_the_member_that_the_next_one_omits() {
    let mut s = Script::new();
    captured(&mut s);
    loaded(&mut s, T1, &[(K, A), (J, C)]);
    hit(&mut s, K, A);
    hit(&mut s, J, C);
    s.page_saturated(RECOVERED, T1, K);
    loaded(&mut s, T2, &[(J, C)]);
    s.lookup(K, MISSING, None);
    hit(&mut s, J, C);
    assert_eq!(
        accounts(&s.finish()),
        [(T1, 2, 2, vec![]), (T2, 2, 1, vec![(K, A)])]
    );
}

/// A member that recorded damage accounts for as well stays among the excused, so no account lists it twice.
#[test]
fn a_damaged_member_on_a_saturated_page_stays_excused() {
    let mut s = Script::new();
    captured(&mut s);
    saturated(&mut s, K);
    s.damaged(RECOVERED, Some(PAYLOAD));
    read_without_k(&mut s);
    let accounts = preserved(&s.finish()).unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let [account] = accounts.as_slice() else {
        panic!("{accounts:?}");
    };
    assert_eq!((account.members, account.served), (2, 1));
    assert_eq!(account.excused, [(K, A)]);
    assert_eq!(account.omitted, []);
}

/// A load that omits an entry leaves it at no time resident, so a row that shows it resident in the activated tenure
/// takes the page's account away. Each history fails as it does with no row of the page: an eviction ahead of the
/// tenure's first restore stands in for a recorded one, and behind it, or beside another end, a hit or an expired
/// lookup, the entry is lost.
#[test]
fn a_member_that_its_tenure_shows_resident_is_no_omission() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let stale = rule!("a recovery-time stale refusal stood in for a recorded eviction");
    type Rows = fn(&mut Script);
    let cases: [(&str, RuleText, Rows); 7] = [
        ("a hit", lost, |s| {
            s.restore(J, C, CUT);
            hit(s, K, A);
        }),
        ("an end of its visibility at its expiry", lost, |s| {
            s.restore(J, C, CUT);
            s.ended(K, A, VisibilityCause::Expiry);
        }),
        ("an eviction ahead of the first restore", stale, |s| {
            s.evict(K, A);
            s.restore(J, C, CUT);
        }),
        ("an eviction behind the first restore", lost, |s| {
            s.restore(J, C, CUT);
            s.evict(K, A);
        }),
        ("an expiry", lost, |s| {
            s.restore(J, C, CUT);
            s.expire(K, A, LATE);
        }),
        ("an expired lookup", lost, |s| {
            s.restore(J, C, CUT);
            let lookup = s.begin_lookup(K, ClockSample::Seconds(LATE));
            s.end_lookup(lookup, Outcome::Expired, Some(A));
        }),
        ("an end of its visibility by eviction", stale, |s| {
            s.ended(K, A, VisibilityCause::Eviction);
            s.restore(J, C, CUT);
        }),
    ];
    for (what, rule, rows) in cases {
        for on_page in [false, true] {
            let mut s = Script::new();
            let [first, _] = captured(&mut s);
            if on_page {
                saturated(&mut s, K);
            }
            s.activate(RECOVERED, Some(T1), Some(CUT));
            s.load_ended(RECOVERED, (T1, CUT), 2);
            rows(&mut s);
            assert_lost(&s.finish(), rule, first, &format!("{what}, {on_page}"));
        }
    }
}

/// A tenure that stored a coverage page saturated served, so its drop of the cut releases it from no entry: the first
/// member lost is one off that page. A page that an earlier tenure stored is no use of the cut.
#[test]
fn a_tenure_that_saturates_a_page_has_used_the_cut_that_it_drops() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let dropped = |s: &mut Script| s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    let mut s = Script::new();
    let [first, _] = captured(&mut s);
    let mut earlier = s.clone();
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.page_saturated(RECOVERED, T1, J);
    dropped(&mut s);
    assert_lost(&s.finish(), lost, first, "the tenure's own page");

    saturated(&mut earlier, K);
    earlier.activate(RECOVERED, Some(T1), Some(CUT));
    dropped(&mut earlier);
    let accounts = preserved(&earlier.finish()).unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let [account] = accounts.as_slice() else {
        panic!("{accounts:?}");
    };
    assert_eq!((account.members, account.dropped), (0, 2));
}

/// The row counts for an activation of its own hypothesis alone. A row of qualified evidence accounts for no member,
/// also where the activation carries the same evidence: the retention judgment does not ask what the recovery ledger
/// asks of a qualified write, its incarnation and its predecessor commands among it.
#[test]
fn a_saturated_page_row_counts_under_the_hypothesis_of_its_activation_alone() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let written = qualified(1, None, 0);
    let cases: [(Evidence, Evidence, bool); 4] = [
        (RECOVERED.into(), RECOVERED.into(), true),
        (B_OR_MISS.into(), RECOVERED.into(), false),
        (written.into(), RECOVERED.into(), false),
        (written.into(), written.into(), false),
    ];
    for (row, load, counts) in cases {
        let mut s = Script::new();
        let [first, _] = captured(&mut s);
        s.page_saturated(row, Tenure::INITIAL, K);
        s.activate(load, Some(T1), Some(CUT));
        s.load_ended(load, (T1, CUT), 1);
        s.restore(J, C, CUT);
        s.lookup(K, MISSING, None);
        hit(&mut s, J, C);
        match counts {
            true => assert_eq!(accounts(&s.finish()), [(T1, 2, 1, vec![(K, A)])]),
            false => assert_lost(&s.finish(), lost, first, &format!("{row:?} {load:?}")),
        }
    }
}

/// The hypothesis is that of the row that activated the tenure. A restart that records nothing, of the same operation
/// and under the page's hypothesis, lends its own to no activation.
#[test]
fn a_saturated_page_row_takes_no_hypothesis_of_a_restart_that_activated_nothing() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let mut s = Script::new();
    let [first, _] = captured(&mut s);
    saturated(&mut s, K);
    s.without_information_next();
    let unread = s.activate(RECOVERED, Some(T1), Some(CUT));
    let restart = s.activate(B_OR_MISS, Some(T1), Some(CUT));
    s.load_ended(B_OR_MISS, (T1, CUT), 1);
    s.restore(J, C, CUT);
    s.lookup(K, MISSING, None);
    hit(&mut s, J, C);
    let history = edited(&s.finish(), |rows| {
        let row = rows.iter_mut().find(|row| row.op == restart);
        row.expect("the activation's row").op = unread;
    });
    assert_lost(&history, lost, first, "two restarts of one operation");
}

/// A load that refused or dropped its cut never committed, so it omitted none for a saturated page, also where the
/// pages of all its members are saturated and where the tenure served behind the drop.
#[test]
fn a_load_that_gave_its_cut_up_omitted_no_member() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    type Rows = fn(&mut Script);
    let cases: [(&str, Rows); 2] = [
        ("refused", |s| s.load_refused(RECOVERED, (T1, CUT), 20)),
        ("dropped", |s| {
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
            s.lookup(K, MISSING, None);
        }),
    ];
    for (what, rows) in cases {
        let mut s = Script::new();
        let [first, _] = captured(&mut s);
        saturated(&mut s, K);
        saturated(&mut s, J);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        rows(&mut s);
        assert_lost(&s.finish(), lost, first, what);
    }
}

/// `CUT` with the pages of both its members saturated, activated by `T1`. Returns the first capture.
fn activated_on_saturated_pages(s: &mut Script) -> OpId {
    let [first, _] = captured(s);
    saturated(s, K);
    saturated(s, J);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    first
}

/// A load that omits every member and a load that ended short of its commit restore nothing alike. The row of the load's
/// end alone tells the first one, and it needs no restore beside it: with the row both members are omitted, and with
/// none both are lost.
#[test]
fn a_load_that_restored_nothing_omitted_its_members_only_where_the_history_holds_its_end() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let mut s = Script::new();
    let first = activated_on_saturated_pages(&mut s);
    let mut ended = s.clone();
    assert_lost(&s.finish(), lost, first, "no row of the load's end");

    ended.load_ended(RECOVERED, (T1, CUT), 2);
    let both = vec![(K, A), (J, C)];
    assert_eq!(accounts(&ended.finish()), [(T1, 2, 0, both)]);
}

/// The row of the load's end states how many entries the load left out, and a history holds no more entries than that
/// as left out. A load can lose an entry ahead of the rule that leaves it out, while the row of the entry's page
/// stands: every other row is that of a load that left it out. Where the figure is below the members with a page row,
/// the row does not agree with the rows beside it and the rows do not tell which one was lost, so none counts; and a
/// row with no figure credits none. The recorder that writes the row decides over all its keys whether the load saw
/// every entry of its cut, which no history of two keys can.
#[test]
fn a_load_omitted_no_more_members_than_it_left_out() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let cases: [(&str, Option<u64>, bool); 5] = [
        ("one lost beside one restored", Some(0), true),
        ("one left out beside one restored", Some(1), true),
        ("one left out and one lost", Some(1), false),
        ("both left out", Some(2), false),
        ("no figure", None, false),
    ];
    for (what, left_out, restored) in cases {
        let mut s = Script::new();
        let first = activated_on_saturated_pages(&mut s);
        s.load_ended(RECOVERED, (T1, CUT), left_out);
        if restored {
            s.restore(J, C, CUT);
            hit(&mut s, J, C);
        }
        let history = s.finish();
        let expected = match (left_out, restored) {
            (Some(1), true) => vec![(K, A)],
            (Some(2), false) => vec![(K, A), (J, C)],
            _ => {
                assert_lost(&history, lost, first, what);
                continue;
            }
        };
        let served = u32::from(restored);
        assert_eq!(accounts(&history), [(T1, 2, served, expected)], "{what}");
    }
}

/// The figure counts entries. An entry that the cut captured twice stands twice among the members and among the
/// omitted ones, and it is one entry that the load left out.
#[test]
fn an_entry_with_two_capture_rows_is_one_that_the_load_left_out() {
    let mut s = Script::new();
    s.publish(K, A, BODY);
    s.captured(RECOVERED, (K, A), CUT, (0, PAYLOAD));
    s.captured(RECOVERED, (K, A), CUT, (2, PAYLOAD + 2));
    saturated(&mut s, K);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.load_ended(RECOVERED, (T1, CUT), 1);
    let twice = vec![(K, A), (K, A)];
    assert_eq!(accounts(&s.finish()), [(T1, 2, 0, twice)]);
}

/// A takeover history holds the drop of a cut as a row with no information where its tenure answered a lookup, so the
/// history shows neither a refusal nor a drop. The members are lost all the same, since no row shows that the load
/// committed.
#[test]
fn a_drop_that_lost_its_information_leaves_its_members_lost() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let mut s = Script::new();
    let first = activated_on_saturated_pages(&mut s);
    s.without_information_next();
    s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
    s.lookup(K, MISSING, None);
    assert_lost(&s.finish(), lost, first, "a used drop");
}

/// A row of a load's end counts for the activation of its own tenure, cut and hypothesis, in the activation's span,
/// and where it carries information. With each other row in its place `T1` loses its members, also where the next
/// tenure's load of the cut has a row of its own.
#[test]
fn a_row_of_a_loads_end_counts_for_its_own_activation_alone() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    type Rows = fn(&mut Script);
    let cases: [(&str, Rows); 5] = [
        ("another tenure", |s| {
            s.load_ended(RECOVERED, (Tenure::INITIAL, CUT), 2);
        }),
        ("no information", |s| {
            s.without_information_next();
            s.load_ended(RECOVERED, (T1, CUT), 2);
        }),
        ("behind the next activation", |s| {
            loaded(s, T2, &[]);
            s.load_ended(RECOVERED, (T1, CUT), 2);
        }),
        ("another cut", |s| {
            s.load_ended(RECOVERED, (T1, CutId(CUT.0 + 1)), 2);
        }),
        ("another hypothesis", |s| {
            s.load_ended(B_OR_MISS, (T1, CUT), 2);
        }),
    ];
    for (what, rows) in cases {
        let mut s = Script::new();
        let first = activated_on_saturated_pages(&mut s);
        rows(&mut s);
        assert_lost(&s.finish(), lost, first, what);
    }
}

/// A drop releases its tenure, and a refusal takes the page's account away, under the hypothesis of the row that
/// activated the tenure alone. A drop of another one releases nothing, so the first member is lost beside a page row of
/// that same hypothesis, which is no use of the cut. A refusal of another one leaves both members omitted.
#[test]
fn a_drop_or_a_refusal_of_another_hypothesis_tells_nothing_of_the_load() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let mut s = Script::new();
    let [first, _] = captured(&mut s);
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.page_saturated(B_OR_MISS, T1, J);
    s.dropped(B_OR_MISS, (T1, CUT), LoadCause::Saved);
    assert_lost(&s.finish(), lost, first, "a drop of another hypothesis");

    let mut s = Script::new();
    activated_on_saturated_pages(&mut s);
    s.load_ended(RECOVERED, (T1, CUT), 2);
    s.load_refused(B_OR_MISS, (T1, CUT), 20);
    let both = vec![(K, A), (J, C)];
    assert_eq!(accounts(&s.finish()), [(T1, 2, 0, both)]);
}

/// The verdict on a history that admission refuses for `field` of its one row of `kind`.
fn refused(history: &History, kind: ActionKind, field: Field) -> Verdict {
    let row = history.rows().iter().find(|row| row.kind == kind);
    let op = row.expect("a row of the kind").op;
    Verdict::Inconclusive(Inconclusive::Malformed { op, field })
}

/// No load both commits and gives its cut up, so a history that says both of one tenure, cut and hypothesis is refused
/// at the row of the refusal or the drop and is not judged. Judged, a drop would release the tenure from both members.
#[test]
fn a_history_of_a_load_that_committed_and_gave_its_cut_up_is_refused() {
    type Rows = fn(&mut Script);
    let cases: [(ActionKind, Rows); 2] = [
        (ActionKind::Dropped, |s| {
            s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        }),
        (ActionKind::LoadRefused, |s| {
            s.load_refused(RECOVERED, (T1, CUT), 20);
        }),
    ];
    for (kind, rows) in cases {
        let mut s = Script::new();
        activated_on_saturated_pages(&mut s);
        s.load_ended(RECOVERED, (T1, CUT), 2);
        rows(&mut s);
        let history = s.finish();
        let expected = refused(&history, kind, Field::Cut);
        assert_eq!(check(&history), expected);
        assert_eq!(preserved(&history), Err(expected));
    }
}

/// A load ends for its whole cut, so a row of its end that names one key, as its subject or as the key of a candidate,
/// is refused at admission. Judged, it would account for the member of the other key as well.
#[test]
fn a_row_of_a_loads_end_that_names_a_key_is_refused() {
    type Name = fn(&mut Row);
    let cases: [(Name, Field); 2] = [
        (|row| row.subject = Some(Subject::Key(K)), Field::Subject),
        (|row| row.candidate_key = Some(K), Field::Key),
    ];
    for (name, field) in cases {
        let mut s = Script::new();
        activated_on_saturated_pages(&mut s);
        s.load_ended(RECOVERED, (T1, CUT), 2);
        let history = edited(&s.finish(), |rows| {
            let row = rows.iter_mut().find(|row| row.kind == ActionKind::Loaded);
            name(row.expect("the row of the load's end"));
        });
        let expected = refused(&history, ActionKind::Loaded, field);
        assert_eq!(check(&history), expected);
    }
}

/// A refusal excuses the members of a cut beside damage of the journal block that it names, under the evidence of the
/// activation's row alone: a refusal of another hypothesis names no block for this load, and the member is lost.
#[test]
fn a_refusal_of_another_hypothesis_excuses_no_member_by_damage() {
    const BLOCK: u32 = 20;
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let mut s = Script::new();
    let [first, _] = captured(&mut s);
    s.damaged(RECOVERED, Some(BLOCK));
    s.activate(RECOVERED, Some(T1), Some(CUT));
    s.load_ended(RECOVERED, (T1, CUT), 0);
    s.load_refused(B_OR_MISS, (T1, CUT), BLOCK);
    assert_lost(&s.finish(), lost, first, "a refusal of another hypothesis");
}

/// A drop under the qualified profile and identity of its activation's row releases its tenure, as one under the
/// activation's hypothesis does, whatever command each row names.
#[test]
fn a_drop_under_the_qualified_evidence_of_its_activation_releases_the_cut() {
    let mut s = Script::new();
    captured(&mut s);
    s.activate(qualified(1, None, 0), Some(T1), Some(CUT));
    s.dropped(qualified(2, None, 0), (T1, CUT), LoadCause::Saved);
    let accounts = preserved(&s.finish()).unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let counts = accounts.iter().map(|of| (of.members, of.dropped));
    assert_eq!(counts.collect::<Vec<_>>(), [(0, 2)]);
}

/// One row tells of one commit. A second informative row of the tenure's commit leaves the load no credit, whatever
/// each states and in either order: the recorder wrote one of them wrongly, and the rows do not tell which. The
/// history of the first two scripts is sound where the row with a count is the true one, a load that restored `J` and
/// left `K` out, and it fails all the same.
#[test]
fn a_second_row_of_one_commit_leaves_the_load_no_credit() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    for counts in [
        [Some(1), None],
        [None, Some(1)],
        [Some(2), Some(1)],
        [Some(1), Some(1)],
    ] {
        let mut s = Script::new();
        let first = activated_on_saturated_pages(&mut s);
        for left_out in counts {
            s.load_ended(RECOVERED, (T1, CUT), left_out);
        }
        s.restore(J, C, CUT);
        hit(&mut s, J, C);
        assert_lost(&s.finish(), lost, first, &format!("{counts:?}"));
    }

    let mut s = Script::new();
    activated_on_saturated_pages(&mut s);
    s.load_ended(RECOVERED, (T1, CUT), 1);
    s.restore(J, C, CUT);
    hit(&mut s, J, C);
    assert_eq!(accounts(&s.finish()), [(T1, 2, 1, vec![(K, A)])], "one row");
}

/// A load reads no payload, so it leaves a member with a damaged payload out for its page like any other, and that
/// member stands in the load's count though damage excuses it. A member whose row unit is damaged stands in the count
/// as well: no damage row takes an entry out of it. The third script is sound where the load lost `J` with its row
/// unit and left `K` out, and it fails: a load that lost an entry ahead of its conversion has no credit, since its
/// recorder cannot tell that entry from one lost unrecorded, and a row of one beside two such members is one that no
/// recorder with that rule writes.
#[test]
fn a_member_that_damage_excuses_counts_among_those_left_out() {
    let lost = rule!("a retained entry outside every damage set was lost on host loss");
    let (row, payload) = (1, 11);
    let cases: [(&str, u32, u64, bool); 5] = [
        ("K lost beside J left out", payload, 1, false),
        ("both left out", payload, 2, true),
        ("K left out beside J's row", row, 1, false),
        ("both left out beside J's row", row, 2, true),
        ("K lost beside J's row", row, 0, false),
    ];
    for (what, unit, left_out, passes) in cases {
        let mut s = Script::new();
        let [first, _] = captured(&mut s);
        saturated(&mut s, K);
        saturated(&mut s, J);
        s.damaged(RECOVERED, Some(unit));
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.load_ended(RECOVERED, (T1, CUT), left_out);
        let history = s.finish();
        if !passes {
            assert_lost(&history, lost, first, what);
            continue;
        }
        let accounts = preserved(&history).unwrap_or_else(|verdict| panic!("{what}: {verdict:?}"));
        let [account] = accounts.as_slice() else {
            panic!("{what}: {accounts:?}");
        };
        assert_eq!(account.excused, [(J, C)], "{what}");
        assert_eq!(account.omitted, [(K, A)], "{what}");
    }
}

/// What a load left out is settled at its commit. The loss of the whole volume behind the commit, ahead of the
/// tenure's first lookup, takes the member out of no count: it stays omitted for its page, as it is with no such row.
#[test]
fn a_volume_lost_behind_the_commit_leaves_the_member_omitted() {
    for lost in [false, true] {
        let mut s = Script::new();
        s.publish(K, A, BODY);
        s.captured(RECOVERED, (K, A), CUT, (0, PAYLOAD));
        saturated(&mut s, K);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        s.load_ended(RECOVERED, (T1, CUT), 1);
        if lost {
            s.damaged(RECOVERED, None);
        }
        let omitted = vec![(K, A)];
        assert_eq!(accounts(&s.finish()), [(T1, 1, 0, omitted)], "{lost}");
    }
}

/// No row activated the initial tenure, so it has no hypothesis: a restart that records nothing, at the ordinal zero at
/// which the log starts that tenure, lends it none, and the tenure's page row is no use of a cut that it drops.
#[test]
fn a_restart_at_ordinal_zero_lends_the_initial_tenure_no_hypothesis() {
    let mut s = Script::new();
    s.without_information_next();
    let unread = s.activate(RECOVERED, Some(T1), Some(CUT));
    s.page_saturated(RECOVERED, Tenure::INITIAL, K);
    s.dropped(RECOVERED, (Tenure::INITIAL, CUT), LoadCause::Saved);
    let history = edited(&s.finish(), |rows| {
        let row = rows.iter_mut().find(|row| row.op == unread);
        row.expect("the restart's row").responded = Some(Ordinal(0));
    });
    assert_eq!(used_drops(&history), [false]);
}

/// A page row counts as a use of the cut under the hypothesis of the row that activated its tenure alone. `T1` drops
/// an empty cut and `T2` activates it again, which fails unless `T1` used the cut: a page row of `T1` under another
/// hypothesis, or one of qualified evidence, does not keep the drop from retiring the cut.
#[test]
fn a_saturated_page_row_of_another_hypothesis_is_no_use_of_the_cut() {
    let retired = "host loss activated a cut no capture recorded";
    let submitted = Qualified {
        boundary: "submission",
        ..qualified(1, None, 0)
    };
    let cases: [(Option<Evidence>, bool); 4] = [
        (None, false),
        (Some(RECOVERED.into()), true),
        (Some(B_OR_MISS.into()), false),
        (Some(submitted.into()), false),
    ];
    for (page, used) in cases {
        let mut s = Script::new();
        s.cut_recorded(RECOVERED, CUT);
        s.activate(RECOVERED, Some(T1), Some(CUT));
        if let Some(page) = page {
            s.page_saturated(page, T1, K);
        }
        s.dropped(RECOVERED, (T1, CUT), LoadCause::Saved);
        s.activate(RECOVERED, Some(T2), Some(CUT));
        let verdict = check(&s.finish());
        match used {
            true => assert!(matches!(verdict, Verdict::Pass(_)), "{page:?}: {verdict:?}"),
            false => assert_eq!(
                verdict.violated(),
                Some((Obligation::Restart, retired)),
                "{page:?}"
            ),
        }
    }
}

/// A recovery-ledger lookup is evidence about a recovery and no read of the live tenure, so it shows no entry
/// resident there and the member stays omitted.
#[test]
fn a_ledger_lookup_shows_no_member_resident() {
    let mut s = Script::new();
    s.fact(B_OR_MISS, K, A, DurableFact::PortableExpiry);
    for fact in ADMISSION {
        s.fact(B_OR_MISS, K, A, fact);
    }
    s.admission(B_OR_MISS, K, A);
    s.restart(B_OR_MISS, K);
    captured(&mut s);
    s.page_saturated(RECOVERED, Tenure::INITIAL, K);
    loaded(&mut s, T2, &[(J, C)]);
    s.recovered_lookup(B_OR_MISS, K, Outcome::Expired, Some(A));
    s.lookup(K, MISSING, None);
    hit(&mut s, J, C);
    assert_eq!(accounts(&s.finish()), [(T2, 2, 1, vec![(K, A)])]);
}
