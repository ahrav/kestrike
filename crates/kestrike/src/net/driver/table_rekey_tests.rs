//! The table's one place for a rekey: every order of submits, cancels, asks and turns against a plain queue, and each answer a rekey's caller can read.

use std::collections::VecDeque;

use super::operation::{Limits, Refusal, Request, Submit};
use super::rekey_slot::{Decided, Rekey, Rekeyed};
use super::table::{Started, Table, Ticket, Work};
use crate::entropy::EntropyError;

const LIMITS: Limits = Limits {
    metadata_cap: 1,
    body_cap: 1,
};

const KEY: [u8; 32] = [0xA5; 32];

/// A deadline no call of a case reaches, and one that a case's clock passes.
const FAR_US: u64 = 1_000;
const DUE_US: u64 = 10;

fn ask(table: &mut Table, key_epoch: u32, deadline_us: u64) -> Result<(), Rekeyed> {
    table.ask_rekey(Rekey::new(key_epoch, KEY), deadline_us)
}

/// The epoch of the rekey the table's next piece of work is.
fn claimed(table: &mut Table, now_us: u64) -> Option<u32> {
    match table.next(now_us) {
        Some(Work::Rekey(rekey)) => {
            assert_eq!(rekey.key(), &KEY);
            Some(rekey.key_epoch())
        }
        None => None,
        other => panic!("the table holds no request: {other:?}"),
    }
}

fn counts(table: &Table) -> (u32, u64) {
    let counters = table.counters();
    (counters.key_epoch, counters.rekeys_decided)
}

fn unclaimed(cause: Refusal) -> Rekeyed {
    Rekeyed::Refused {
        cause,
        live: None,
        decision: None,
    }
}

/// One call of a walk.
#[derive(Debug, Clone, Copy)]
enum Call {
    Submit,
    CancelOldest,
    CancelNewest,
    /// A take behind the oldest request's deadline, which ends it in the inbox.
    ExpireOldest,
    Ask,
    /// The caller gives the unclaimed rekey up at its deadline.
    Withdraw,
    Next,
    /// The driver hands the last start back.
    Return,
}

const CALLS: [Call; 8] = [
    Call::Submit,
    Call::CancelOldest,
    Call::CancelNewest,
    Call::ExpireOldest,
    Call::Ask,
    Call::Withdraw,
    Call::Next,
    Call::Return,
];

/// The queue a walk is held against: requests and the rekey, in the order they were asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waits {
    Request(u32),
    Rekey,
}

/// Runs one walk over a table of `entries` and returns how often a rekey was claimed behind a request that left the queue some other way than by a start, and how often in all.
fn walk(calls: &[Call], entries: u32) -> (u32, u32) {
    let mut table = Table::new(entries, LIMITS);
    let mut queue: VecDeque<(Waits, Option<Ticket>)> = VecDeque::new();
    let mut last: Option<(Started, Submit, Ticket)> = None;
    let (mut claims, mut behind_a_leaving, mut left) = (0, 0, false);
    for call in calls {
        let place = |newest: bool, queue: &VecDeque<(Waits, Option<Ticket>)>| {
            let mut requests = (0..queue.len()).filter(|&at| queue[at].0 != Waits::Rekey);
            if newest {
                requests.next_back()
            } else {
                requests.next()
            }
        };
        let rekey = queue.iter().position(|(waits, _)| *waits == Waits::Rekey);
        match call {
            Call::Submit => {
                // A full table refuses the submit, which queues nothing.
                let Ok(ticket) = table.submit([0; 32], Request::Get, 0, FAR_US, 0) else {
                    continue;
                };
                queue.push_back((Waits::Request(ticket.entry), Some(ticket)));
            }
            Call::CancelOldest | Call::CancelNewest | Call::ExpireOldest => {
                let newest = matches!(call, Call::CancelNewest);
                let Some(at) = place(newest, &queue) else {
                    continue;
                };
                let (_, ticket) = queue.remove(at).expect("the place stands");
                let ticket = ticket.expect("a request has a ticket");
                left |= rekey.is_some_and(|rekey| at < rekey);
                match call {
                    Call::ExpireOldest => {
                        let _done = table.take(ticket, FAR_US);
                    }
                    _ => assert!(table.cancel(ticket)),
                }
            }
            Call::Ask => {
                let asked = ask(&mut table, 2, FAR_US);
                match rekey {
                    Some(_) => assert_eq!(asked, Err(unclaimed(Refusal::Busy)), "{calls:?}"),
                    None => {
                        assert_eq!(asked, Ok(()), "{calls:?}");
                        queue.push_back((Waits::Rekey, None));
                        left = false;
                    }
                }
            }
            Call::Withdraw => {
                let Some(at) = rekey else { continue };
                let answer = table.rekey_answer(FAR_US, FAR_US);
                assert_eq!(answer, Some(Rekeyed::Expired), "{calls:?}");
                queue.remove(at);
            }
            Call::Next => {
                let work = table.next(1);
                match (queue.pop_front(), work) {
                    (None, None) => {}
                    (Some((Waits::Rekey, _)), Some(Work::Rekey(_))) => {
                        claims += 1;
                        behind_a_leaving += u32::from(left);
                        table.decide_rekey(Decided::SameEpoch);
                        assert!(table.rekey_answer(1, FAR_US).is_some(), "{calls:?}");
                    }
                    (
                        Some((Waits::Request(entry), ticket)),
                        Some(Work::Start { started, submit }),
                    ) => {
                        assert_eq!(started.entry, entry, "{calls:?}");
                        last = Some((started, submit, ticket.expect("a request has a ticket")));
                    }
                    (expected, handed) => {
                        panic!("{calls:?}: {handed:?} in the place of {expected:?}")
                    }
                }
            }
            Call::Return => {
                let Some((started, submit, ticket)) = last.take() else {
                    continue;
                };
                assert!(table.unstarted(started, submit).is_ok(), "{calls:?}");
                queue.push_front((Waits::Request(started.entry), Some(ticket)));
            }
        }
        assert_eq!(table.waiting(), !queue.is_empty(), "{calls:?}");
    }
    (claims, behind_a_leaving)
}

/// ORDERED WITH THE SUBMITS: over every sequence of six calls, a turn is handed the rekey exactly where a plain queue of the requests and the rekey holds it: behind each request asked ahead of it that still waits, a start handed back among them, and ahead of every later one, however the earlier ones left. The walks run on a table of six entries, where no request takes an entry another one left, and on a table of one, where each request behind the first takes the entry that a request ahead of the rekey left.
#[test]
fn a_rekey_keeps_its_place_among_the_queued_requests_over_every_sequence_of_six_calls() {
    const LENGTH: u32 = 6;
    for entries in [6, 1] {
        let (mut claims, mut behind) = (0, 0);
        for number in 0..CALLS.len().pow(LENGTH) {
            let mut rest = number;
            let calls: [Call; LENGTH as usize] = std::array::from_fn(|_| {
                let call = CALLS[rest % CALLS.len()];
                rest /= CALLS.len();
                call
            });
            let (claimed, left) = walk(&calls, entries);
            (claims, behind) = (claims + claimed, behind + left);
        }
        assert!(
            claims > 0 && behind > 0,
            "the walks over {entries} claim: {claims}, {behind}"
        );
    }
}

/// Each decision's answer carries the count the counters then show, and only a commit moves the key epoch. The refusal of a second rekey, ahead of the first one's claim, behind it and behind its unread answer, is counted nowhere.
#[test]
fn each_answer_carries_the_decision_the_counters_show_with_the_epoch_in_force() {
    let mut table = Table::new(1, LIMITS).at_key_epoch(7);
    assert_eq!(counts(&table), (7, 0));
    let zero = EntropyError::Zero;
    let rows = [
        (Decided::Live(3), 7),
        (Decided::Done, 8),
        (Decided::SameEpoch, 8),
        (Decided::Draw(zero), 8),
    ];
    for ((decided, in_force), decision) in rows.into_iter().zip(1..) {
        let busy = Err(unclaimed(Refusal::Busy));
        assert_eq!(ask(&mut table, 8, FAR_US), Ok(()));
        assert_eq!(ask(&mut table, 9, FAR_US), busy, "ahead of the claim");
        assert_eq!(claimed(&mut table, 1), Some(8));
        assert_eq!(ask(&mut table, 9, FAR_US), busy, "behind the claim");
        assert_eq!(table.rekey_answer(1, FAR_US), None);
        assert_eq!(counts(&table).1, decision - 1, "the decision is unfinished");
        table.decide_rekey(decided);
        assert_eq!(counts(&table), (in_force, decision));
        assert_eq!(ask(&mut table, 9, FAR_US), busy, "behind the unread answer");
        let answer = match decided {
            Decided::Done => Rekeyed::Done { decision },
            Decided::Live(live) => Rekeyed::Refused {
                cause: Refusal::Busy,
                live: Some(live),
                decision: Some(decision),
            },
            Decided::SameEpoch => Rekeyed::SameEpoch { decision },
            Decided::Draw(error) => Rekeyed::Draw { error, decision },
        };
        // An answer that stands is read also behind the deadline.
        assert_eq!(table.rekey_answer(FAR_US, FAR_US), Some(answer));
    }
    assert_eq!(table.counters().busy, 0);
}

/// `Expired` never starts: at its deadline a rekey is given to no turn, whichever comes first, the turn or the caller, and the next one takes the slot.
#[test]
fn a_rekey_no_turn_claimed_by_its_deadline_reads_expired_and_is_never_claimed() {
    for turn_first in [true, false] {
        let mut table = Table::new(1, LIMITS).at_key_epoch(1);
        assert_eq!(ask(&mut table, 2, DUE_US), Ok(()));
        assert_eq!(table.rekey_answer(DUE_US - 1, DUE_US), None);
        if turn_first {
            assert_eq!(claimed(&mut table, DUE_US), None);
            assert!(!table.waiting(), "a lapsed rekey is no work");
        }
        let answer = table.rekey_answer(DUE_US, DUE_US);
        assert_eq!(answer, Some(Rekeyed::Expired));
        assert_eq!(claimed(&mut table, 1), None);
        assert_eq!(counts(&table), (1, 0));
        assert_eq!(ask(&mut table, 3, FAR_US), Ok(()));
        assert_eq!(claimed(&mut table, 1), Some(3));
    }
}

/// `Unknown` carries the decision that the count then takes. The three reads behind it: below the decision while the turn still holds the claim, equal once it is finished, with the epoch in force behind it, and above behind a later one. The slot is taken until the turn is done with it.
#[test]
fn a_claimed_rekey_reads_unknown_at_the_deadline_and_its_decision_is_counted_all_the_same() {
    let mut table = Table::new(1, LIMITS).at_key_epoch(1);
    assert_eq!(ask(&mut table, 2, DUE_US), Ok(()));
    assert_eq!(claimed(&mut table, DUE_US - 1), Some(2));
    let answer = table.rekey_answer(DUE_US, DUE_US);
    assert_eq!(answer, Some(Rekeyed::Unknown { decision: 1 }));
    assert_eq!(counts(&table), (1, 0), "below: not published");
    let busy = Err(unclaimed(Refusal::Busy));
    assert_eq!(ask(&mut table, 3, FAR_US), busy, "the turn holds the claim");
    table.decide_rekey(Decided::Done);
    assert_eq!(
        counts(&table),
        (2, 1),
        "equal: the epoch in force behind it"
    );
    assert_eq!(ask(&mut table, 3, FAR_US), Ok(()));
    assert_eq!(claimed(&mut table, 1), Some(3));
    table.decide_rekey(Decided::Done);
    assert_eq!(counts(&table), (3, 2), "above: a later decision's epoch");
}

/// A close and a containment refuse a later rekey with their cause and answer one that waits so. A claimed one goes on behind a close, and reads `Unknown` behind a containment ahead of its deadline.
#[test]
fn a_closed_table_refuses_a_rekey_and_a_containment_leaves_a_claimed_one_unknown() {
    let close: fn(&mut Table) = Table::close;
    let contain: fn(&mut Table) = |table| table.contain(1);
    for (end, cause) in [(close, Refusal::Stopped), (contain, Refusal::Contained)] {
        let mut table = Table::new(1, LIMITS).at_key_epoch(1);
        assert_eq!(ask(&mut table, 2, FAR_US), Ok(()));
        end(&mut table);
        assert_eq!(claimed(&mut table, 1), None, "a closed table gives none");
        assert_eq!(table.rekey_answer(1, FAR_US), Some(unclaimed(cause)));
        assert_eq!(ask(&mut table, 2, FAR_US), Err(unclaimed(cause)));
        let mut table = Table::new(1, LIMITS).at_key_epoch(1);
        assert_eq!(ask(&mut table, 2, FAR_US), Ok(()));
        assert_eq!(claimed(&mut table, 1), Some(2));
        end(&mut table);
        let unknown = (cause == Refusal::Contained).then_some(Rekeyed::Unknown { decision: 1 });
        assert_eq!(table.rekey_answer(1, FAR_US), unknown);
        table.decide_rekey(Decided::Done);
        assert_eq!(counts(&table), (2, 1));
    }
}

/// The key prints in no form of the work that carries it.
#[test]
fn a_rekey_prints_its_epoch_and_no_byte_of_its_key() {
    let printed = format!("{:?}", Work::Rekey(Rekey::new(9, KEY)));
    assert_eq!(printed, "Rekey(Rekey { key_epoch: 9, .. })");
}
