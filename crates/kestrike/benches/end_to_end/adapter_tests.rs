//! The adapter's cases on the double: what the driver hears of each request, when a request is
//! submitted again, and what a phase's bound answers. Each case steps the double's clock by
//! hand.

use std::collections::BTreeMap;

use kestrike::native::hosted::{Outcome, Refusal};

use super::adapter::{Adapter, Snapshot, Tuning};
use super::client::{Admission, Bound, Client, Counters, Decided, Decision, Poll, Port, Readings};
use super::double_tests::{Call, Double, Ending, Step};
use super::samples::Phase;

/// Two slots, a get's wait of 100 microseconds and a put's of 200, a pause of 20.
const TUNING: Tuning = Tuning {
    slots: 2,
    get_wait_us: 100,
    put_wait_us: 200,
    put_ttl_ms: 86_400_000,
    pause_us: 20,
    port_wait_us: 50,
};

/// An adapter of `slots` slots over a double of `entries` entries, each of 64 bytes.
fn rig(slots: usize, entries: usize) -> (Adapter<Double>, Double) {
    let double = Double::default();
    {
        let mut table = double.0.borrow_mut();
        (table.entries, table.room) = (entries, 64);
    }
    let tuning = Tuning { slots, ..TUNING };
    (
        Adapter::new(double.clone(), tuning, BTreeMap::new()),
        double,
    )
}

/// Sets the double's clock.
fn at(double: &Double, now_us: u64) {
    double.0.borrow_mut().now_us = now_us;
}

/// Scripts the next submits of `key`.
fn script(double: &Double, key: u64, steps: &[Step]) {
    let steps = steps.iter().copied().collect();
    double.0.borrow_mut().script.insert(key, steps);
}

/// What one turn of the adapter hands over.
fn turn(adapter: &mut Adapter<Double>) -> Vec<Decided> {
    let mut decided = Vec::new();
    adapter.poll(&mut decided);
    decided
}

/// A request that the adapter decided itself: no owner and no instant of an engine's admission.
fn own(token: u64, decision: Decision) -> Decided {
    Decided {
        token,
        decision,
        owner: None,
        engine_us: None,
    }
}

/// The calls of the seam so far that submit a request or ask for a loan.
fn submits(double: &Double) -> Vec<Call> {
    let submit = |call: &&Call| matches!(call, Call::Get(_) | Call::Lend | Call::Put(_));
    double
        .0
        .borrow()
        .calls
        .iter()
        .filter(submit)
        .copied()
        .collect()
}

/// DECIDED ONCE, the room: with every slot held the driver hears `Busy`, for a get and for a
/// put, and the call leaves nothing with the handle; a slot whose request ended is room again.
/// A request that ends at the driver's call holds no slot. An adapter that counted no slot, or
/// one that counted a request already ended, answers otherwise.
#[test]
fn the_driver_hears_busy_only_while_every_slot_holds_a_request() {
    let (mut adapter, double) = rig(2, 8);
    script(&double, 1, &[Step::Pend(Outcome::Expired)]);
    script(&double, 2, &[Step::Pend(Outcome::Expired)]);
    assert_eq!(adapter.get(0, 1), Admission::Admitted);
    assert_eq!(adapter.put(1, 2, b"m", b"body"), Admission::Admitted);
    let calls = double.0.borrow().calls.len();
    assert_eq!(adapter.get(2, 3), Admission::Busy);
    assert_eq!(adapter.put(2, 3, b"m", b"body"), Admission::Busy);
    assert_eq!(double.0.borrow().calls.len(), calls);
    assert_eq!(turn(&mut adapter), []);
    // The get's first deadline is 100: the take there reads its terminal, and the room returns.
    at(&double, 100);
    let expired = Decided {
        token: 0,
        decision: Decision::Failed,
        owner: None,
        engine_us: None,
    };
    assert_eq!(turn(&mut adapter), [expired]);
    for token in 2..5 {
        script(&double, 9, &[Step::Refuse(Refusal::Invalid)]);
        assert_eq!(adapter.get(token, 9), Admission::Admitted);
    }
    assert_eq!(adapter.get(5, 3), Admission::Admitted);
    assert_eq!(adapter.get(6, 4), Admission::Busy);
}

/// A call that the handle refuses as `Invalid`, and a put whose bytes pass the entry's room, is
/// admitted and handed over as failed at the next turn, once, with no owner: it gets an error
/// row and no wait for a deadline, nothing of it is submitted again, and such a put is no
/// failed put of the phase's count. An adapter that answered `Busy`, kept the request for
/// another submit, put bytes it had not written or counted the put fails.
#[test]
fn a_call_the_handle_refuses_as_invalid_is_admitted_and_handed_over_as_failed_once() {
    let (mut adapter, double) = rig(4, 8);
    let _ = adapter.bound(Phase::Load, Bound::Begin);
    script(&double, 1, &[Step::Refuse(Refusal::Invalid)]);
    script(&double, 2, &[Step::Refuse(Refusal::Invalid)]);
    assert_eq!(adapter.get(0, 1), Admission::Admitted);
    assert_eq!(adapter.put(1, 2, b"m", b"body"), Admission::Admitted);
    // 65 bytes pass an entry's 64: the loan's write refuses them, and no put is called.
    assert_eq!(adapter.put(2, 3, &[7; 5], &[7; 60]), Admission::Admitted);
    let failed = [0, 1, 2].map(|token| own(token, Decision::Failed));
    assert_eq!(turn(&mut adapter), failed);
    at(&double, 1_000);
    assert_eq!(turn(&mut adapter), []);
    let calls = [Call::Get(1), Call::Lend, Call::Put(2), Call::Lend];
    assert_eq!(submits(&double), calls);
    assert!(double.0.borrow().requests.is_empty());
    assert_eq!(adapter.statuses(), [(Phase::Load, BTreeMap::new())]);
}

/// A submit that finds no free entry in the table is kept and submitted again at each turn,
/// with no pause, under its first deadline, the clock at the driver's call plus the wait of
/// its kind, and a request the table never takes is refused at that deadline. An adapter that
/// failed the request at the refusal, paused it as one known unsent, or gave a later submit a
/// deadline of its own, fails.
#[test]
fn a_submit_that_finds_the_table_full_is_kept_under_its_first_deadline() {
    let (mut adapter, double) = rig(2, 0);
    assert_eq!(adapter.get(0, 7), Admission::Admitted);
    assert_eq!(adapter.put(1, 8, b"me", b"body"), Admission::Admitted);
    // Both slots hold a held request, which is no room either.
    assert_eq!(adapter.get(2, 9), Admission::Busy);
    at(&double, 5);
    assert_eq!(turn(&mut adapter), []);
    let again = [Call::Get(7), Call::Lend, Call::Get(7), Call::Lend];
    assert_eq!(submits(&double), again);
    double.0.borrow_mut().entries = 2;
    at(&double, 60);
    assert_eq!(turn(&mut adapter), []);
    let deadlines = |double: &Double| -> Vec<u64> {
        let table = double.0.borrow();
        table
            .requests
            .iter()
            .map(|request| request.deadline_us)
            .collect()
    };
    assert_eq!(deadlines(&double), [100, 200]);
    at(&double, 70);
    let ended = |token, decision| Decided {
        token,
        decision,
        owner: Some(0),
        engine_us: Some(70),
    };
    let ends = [ended(0, Decision::Miss), ended(1, Decision::Published)];
    assert_eq!(turn(&mut adapter), ends);

    let (mut adapter, double) = rig(2, 0);
    assert_eq!(adapter.get(0, 7), Admission::Admitted);
    at(&double, 99);
    assert_eq!(turn(&mut adapter), []);
    at(&double, 100);
    assert_eq!(turn(&mut adapter), [own(0, Decision::Refused)]);
    at(&double, 500);
    assert_eq!(turn(&mut adapter), []);
    assert_eq!(submits(&double), [Call::Get(7), Call::Get(7)]);
}

/// A request's wait runs from the clock's reading at the driver's call, which stands ahead of
/// the copy of a put's content into its slot, and not from the end of that copy. The call read
/// 1,000 and the clock reads 1,150 once the content is staged: the handle takes the put under
/// the deadline 1,200, the reading and the put's wait of 200. Where the clock reads 1,250 by
/// then, the wait passed inside the staging: the handle finds the deadline at its own reading,
/// and the put is refused at the next turn, holds no slot and is submitted once. An admission
/// that read the clock behind the staging hands the handle 1,350 in the first place and, in
/// the second, a whole new wait to 1,450, under which the put is published. A call of the
/// driver reads the clock once: on a clock that steps 7 at each reading from 1,000, a put's
/// deadline is 1,207 and the next get's 1,114, each its call's one reading and its wait, where
/// a second reading for the deadline gives 1,214.
#[test]
fn a_request_s_wait_runs_from_the_driver_s_call_and_not_from_the_end_of_its_staging() {
    let deadlines = |double: &Double| -> Vec<u64> {
        let table = double.0.borrow();
        let deadlines = table.requests.iter().map(|request| request.deadline_us);
        deadlines.collect()
    };
    let staged = |staged_us: u64| {
        let (mut adapter, double) = rig(2, 8);
        at(&double, staged_us);
        let put = Some((b"mebody".to_vec(), 2));
        let admitted = adapter.admit(0, 1, put, 1_000, TUNING.put_wait_us);
        assert_eq!(admitted, Admission::Admitted);
        let turns = [turn(&mut adapter), turn(&mut adapter)];
        (deadlines(&double), turns, submits(&double))
    };
    let published = Decided {
        token: 0,
        decision: Decision::Published,
        owner: Some(0),
        engine_us: Some(1_150),
    };
    let put = vec![Call::Lend, Call::Put(1)];
    assert_eq!(
        staged(1_150),
        (vec![1_200], [vec![published], vec![]], put.clone())
    );
    let refused = own(0, Decision::Refused);
    assert_eq!(staged(1_250), (vec![], [vec![refused], vec![]], put));

    let (mut adapter, double) = rig(2, 8);
    {
        let mut table = double.0.borrow_mut();
        (table.now_us, table.tick_us) = (1_000, 7);
    }
    assert_eq!(adapter.put(0, 1, b"me", b"body"), Admission::Admitted);
    assert_eq!(adapter.get(1, 2), Admission::Admitted);
    assert_eq!(deadlines(&double), [1_207, 1_114]);
}

/// NO REPLAY, the one case of a second submit: a request that ended `OwnerUnavailable`, a get
/// or a put, or a put that ended `NotStarted`, keeps its slot, is submitted again once its
/// pause of 20 has passed, with the put's bytes written again from the slot, and is refused at
/// its first deadline, also where it is the handle's own reading of the clock that finds the
/// deadline at a submit. An adapter that failed it at once, held a get alone as unsent,
/// submitted it again at every turn, let it run past its deadline or handed the handle's
/// refusal at the deadline over as failed, fails.
#[test]
fn a_request_known_unsent_waits_its_pause_and_is_refused_at_its_first_deadline() {
    let (mut adapter, double) = rig(2, 8);
    let unsent = |outcome| Step::End((outcome, None, None, None));
    script(&double, 1, &[unsent(Outcome::OwnerUnavailable); 4]);
    let (first, later) = (Outcome::NotStarted, Outcome::OwnerUnavailable);
    script(&double, 2, &[first, later, first, first].map(unsent));
    assert_eq!(adapter.get(0, 1), Admission::Admitted);
    assert_eq!(adapter.put(1, 2, b"me", b"body"), Admission::Admitted);
    let first = [Call::Get(1), Call::Lend, Call::Put(2)];
    // The turn at 10 reads both as unsent, and neither is submitted ahead of 30.
    for now_us in [10, 29] {
        at(&double, now_us);
        assert_eq!(turn(&mut adapter), []);
        assert_eq!(submits(&double), first);
    }
    at(&double, 30);
    assert_eq!(turn(&mut adapter), []);
    let second = [first, first].concat();
    assert_eq!(submits(&double), second);
    let written = |double: &Double| -> Vec<(Vec<u8>, (u32, u32))> {
        let puts = double.0.borrow();
        let puts = puts
            .requests
            .iter()
            .filter_map(|request| request.put.clone());
        puts.map(|(bytes, lengths, ..)| (bytes, lengths)).collect()
    };
    assert_eq!(written(&double), vec![(b"mebody".to_vec(), (2, 4)); 2]);
    // The turn at 31 reads both as unsent again, and submits neither ahead of its pause. At
    // 100 the get stands at its first deadline and the put, whose deadline is 200, is
    // submitted a third time.
    at(&double, 31);
    assert_eq!(turn(&mut adapter), []);
    assert_eq!(submits(&double), second);
    at(&double, 100);
    assert_eq!(turn(&mut adapter), [own(0, Decision::Refused)]);
    assert_eq!(
        submits(&double),
        [&second[..], &[Call::Lend, Call::Put(2)][..]].concat()
    );
    at(&double, 200);
    assert_eq!(turn(&mut adapter), [own(1, Decision::Refused)]);
    at(&double, 900);
    assert_eq!(turn(&mut adapter), []);
    assert_eq!(submits(&double).len(), 8);

    // The handle reads its own clock behind the adapter's. The clock steps 5 at each reading:
    // the turn reads 95, under the deadline of 100, the handle refuses the submit as it stands
    // at its deadline, and the reading behind that refusal is 100, the deadline itself.
    let (mut adapter, double) = rig(2, 8);
    let late = [
        unsent(Outcome::OwnerUnavailable),
        Step::Refuse(Refusal::Invalid),
    ];
    script(&double, 1, &late);
    assert_eq!(adapter.get(0, 1), Admission::Admitted);
    at(&double, 10);
    assert_eq!(turn(&mut adapter), []);
    at(&double, 90);
    double.0.borrow_mut().tick_us = 5;
    assert_eq!(turn(&mut adapter), [own(0, Decision::Refused)]);
}

/// The mapping's rows that end a request at its completion, each handed over once with the
/// completion's endpoint as the owner and its instant of the engine's admission, and none
/// submitted again: NO REPLAY for a put that ended `Unknown` or `Expired` among them. A failed
/// put is the next case's, and no put of these rows is one, so the phase's count stays empty.
/// An adapter that sent an `Unknown` or an `Expired` put again, that handed a get's failure
/// over as a miss, or that counted every put it hands over as failed, fails its row.
#[test]
fn each_outcome_ends_its_request_as_its_row_states_and_is_never_submitted_again() {
    use Decision::{Failed, Miss, Published, Refused};
    let rows: [(bool, Outcome, Option<u16>, Decision); 21] = [
        (false, Outcome::Missing, None, Miss),
        (false, Outcome::Pressure, Some(7), Refused),
        (false, Outcome::Failed, Some(19), Failed),
        (false, Outcome::Expired, None, Failed),
        (false, Outcome::Cancelled, None, Failed),
        (false, Outcome::Stopped, None, Failed),
        (false, Outcome::Contained, None, Failed),
        (false, Outcome::Unknown, None, Failed),
        (false, Outcome::Published, None, Failed),
        (false, Outcome::NotStarted, None, Failed),
        (false, Outcome::Acknowledged, None, Failed),
        (true, Outcome::Published, None, Published),
        (true, Outcome::Unknown, None, Failed),
        (true, Outcome::Expired, None, Failed),
        (true, Outcome::Cancelled, None, Failed),
        (true, Outcome::Stopped, None, Failed),
        (true, Outcome::Contained, None, Failed),
        (true, Outcome::Complete, None, Failed),
        (true, Outcome::Missing, None, Failed),
        (true, Outcome::Pressure, Some(7), Failed),
        (true, Outcome::Acknowledged, None, Failed),
    ];
    let (mut adapter, double) = rig(rows.len(), 64);
    let _ = adapter.bound(Phase::Load, Bound::Begin);
    for (key, (put, outcome, status, _)) in (0..).zip(&rows) {
        let ending: Ending = (*outcome, *status, Some(3), Some(5));
        script(&double, key, &[Step::End(ending)]);
        let admitted = match put {
            true => adapter.put(key, key, b"m", b"body"),
            false => adapter.get(key, key),
        };
        assert_eq!(admitted, Admission::Admitted);
    }
    let submitted = submits(&double);
    at(&double, 50);
    let ends = (0..).zip(&rows).map(|(token, (.., decision))| Decided {
        token,
        decision: decision.clone(),
        owner: Some(3),
        engine_us: Some(5),
    });
    assert_eq!(turn(&mut adapter), ends.collect::<Vec<Decided>>());
    for now_us in [60, 100, 200, 10_000] {
        at(&double, now_us);
        assert_eq!(turn(&mut adapter), []);
    }
    assert_eq!(submits(&double), submitted);
    assert_eq!(adapter.statuses(), [(Phase::Load, BTreeMap::new())]);
}

/// A submit refused `Stopped` finds admission closed for good: the call is admitted and
/// handed over as failed once, a held request ends so at the submit that reads it, ahead of
/// its deadline, and a put that ends so counts under its phase as a put with no status; the
/// two gets count nothing. An adapter that kept such a request for a later submit, or left it
/// to its deadline, fails.
#[test]
fn a_submit_refused_stopped_fails_once_and_counts_a_put_with_no_status() {
    let (mut adapter, double) = rig(4, 0);
    let _ = adapter.bound(Phase::Load, Bound::Begin);
    assert_eq!(adapter.get(0, 1), Admission::Admitted);
    assert_eq!(adapter.put(1, 2, b"m", b"body"), Admission::Admitted);
    double.0.borrow_mut().stopped = true;
    assert_eq!(adapter.get(2, 3), Admission::Admitted);
    assert_eq!(adapter.put(3, 4, b"m", b"body"), Admission::Admitted);
    // The two calls behind the stop end at the call, and the two held ones at the turn at 10,
    // far ahead of their deadlines of 100 and 200.
    at(&double, 10);
    let failed = [2, 3, 0, 1].map(|token| own(token, Decision::Failed));
    assert_eq!(turn(&mut adapter), failed);
    at(&double, 300);
    assert_eq!(turn(&mut adapter), []);
    let stopped = [(Phase::Load, BTreeMap::from([(None, 2)]))];
    assert_eq!(adapter.statuses(), stopped);
    let calls = [
        Call::Get(1),
        Call::Lend,
        Call::Get(3),
        Call::Lend,
        Call::Get(1),
        Call::Lend,
    ];
    assert_eq!(submits(&double), calls);
}

/// A failed put takes its word from its wire status: refused with a status from 3 to 10,
/// failed with every other status and with none. Each is counted first, under the measured
/// phase whose begin the driver named last; the read-back opens no phase, so it takes no
/// entry, and a phase the driver never named has none, which is no count of zero. The header
/// states the list of the refused statuses as 2,040, which is 8 + 16 + 32 + 64 + 128 + 256 +
/// 512 + 1,024. An adapter that counted the word in the status's place, or all phases
/// together, fails.
#[test]
fn a_failed_put_takes_its_status_s_word_and_is_counted_under_its_phase() {
    use Decision::{Failed, Refused};
    let (mut adapter, double) = rig(8, 16);
    let words = [
        (Some(2), Failed),
        (Some(3), Refused),
        (Some(5), Refused),
        (Some(10), Refused),
        (Some(11), Failed),
        (Some(26), Failed),
        (None, Failed),
        (Some(3), Refused),
    ];
    let mut tokens = 0..;
    let mut puts = |adapter: &mut Adapter<Double>, statuses: &[(Option<u16>, Decision)]| {
        let mut ends = Vec::new();
        for ((status, decision), token) in statuses.iter().zip(&mut tokens) {
            let ending: Ending = (Outcome::Failed, *status, Some(0), Some(1));
            script(&double, token, &[Step::End(ending)]);
            assert_eq!(
                adapter.put(token, token, b"m", b"body"),
                Admission::Admitted
            );
            ends.push(decision.clone());
        }
        let decided = turn(adapter).into_iter().map(|one| one.decision);
        assert_eq!(decided.collect::<Vec<Decision>>(), ends);
    };
    let _ = adapter.bound(Phase::Load, Bound::Begin);
    puts(&mut adapter, &words[..3]);
    let _ = adapter.bound(Phase::Load, Bound::End);
    let _ = adapter.bound(Phase::Steady, Bound::Begin);
    puts(&mut adapter, &words[3..]);
    let _ = adapter.bound(Phase::Steady, Bound::End);
    let _ = adapter.bound(Phase::ReadBack, Bound::Begin);
    let _ = adapter.bound(Phase::ReadBack, Bound::End);
    let counted = [
        (
            Phase::Load,
            BTreeMap::from([(Some(2), 1), (Some(3), 1), (Some(5), 1)]),
        ),
        (
            Phase::Steady,
            BTreeMap::from([
                (None, 1),
                (Some(3), 1),
                (Some(10), 1),
                (Some(11), 1),
                (Some(26), 1),
            ]),
        ),
    ];
    assert_eq!(adapter.statuses(), counted);
    assert_eq!(adapter.members().get("put_refused_statuses"), Some(&2_040));
}

/// TIMELY HIT: a complete get is a hit of its exact bytes, cut at the metadata's length, only
/// where the clock behind its take reads ahead of its first deadline of 100; taken at that
/// deadline it is failed, whatever its own instants read. A complete get with no byte is a hit
/// of an empty object. An adapter that judged a completion by its stamps fails.
#[test]
fn a_completion_taken_at_or_behind_its_first_deadline_is_no_hit() {
    let complete = Step::End((Outcome::Complete, None, Some(1), Some(4)));
    let taken_at = |now_us: u64, object: &[u8]| {
        let (mut adapter, double) = rig(2, 8);
        if !object.is_empty() {
            double.0.borrow_mut().store.insert(6, (object.to_vec(), 2));
        }
        script(&double, 6, &[complete]);
        assert_eq!(adapter.get(0, 6), Admission::Admitted);
        at(&double, now_us);
        let mut decided = turn(&mut adapter);
        assert_eq!(decided.len(), 1);
        decided.remove(0)
    };
    let ended = |decision| Decided {
        token: 0,
        decision,
        owner: Some(1),
        engine_us: Some(4),
    };
    let hit = Decision::Hit {
        metadata: b"me".to_vec(),
        body: b"body".to_vec(),
    };
    assert_eq!(taken_at(99, b"mebody"), ended(hit));
    assert_eq!(taken_at(100, b"mebody"), ended(Decision::Failed));
    assert_eq!(taken_at(4_000, b"mebody"), ended(Decision::Failed));
    let empty = Decision::Hit {
        metadata: Vec::new(),
        body: Vec::new(),
    };
    assert_eq!(taken_at(99, b""), ended(empty));
}

/// A request names its key as the tape's number in the first eight bytes, least first, then
/// zeros, which the double's reading of a key holds; a put carries version 1, the stated life
/// and its two lengths; and one turn takes each open ticket once, ahead of the submit of a
/// held request, also where the held request stands in an earlier slot. An adapter that took
/// a ticket twice a turn, or that turned its slots in one pass and so submitted a held request
/// ahead of the take that returns its entry, fails the order.
#[test]
fn one_turn_takes_each_open_ticket_once_and_then_submits_the_held() {
    let (mut adapter, double) = rig(4, 2);
    script(
        &double,
        0x0807_0605_0403_0201,
        &[Step::Pend(Outcome::Expired)],
    );
    assert_eq!(adapter.get(0, 0x0807_0605_0403_0201), Admission::Admitted);
    assert_eq!(adapter.put(1, 2, b"me", b"body"), Admission::Admitted);
    // The table's two entries are held, so the third request waits in its slot.
    assert_eq!(adapter.get(2, 3), Admission::Admitted);
    let before = double.0.borrow().calls.len();
    at(&double, 10);
    let published = Decided {
        token: 1,
        decision: Decision::Published,
        owner: Some(0),
        engine_us: Some(10),
    };
    assert_eq!(turn(&mut adapter), [published]);
    let calls = double.0.borrow().calls[before..].to_vec();
    assert_eq!(calls, [Call::Take(0), Call::Take(1), Call::Get(3)]);
    let table = double.0.borrow();
    // The number 0x0807060504030201 is the bytes 1 to 8 in that order, least first.
    let named: [u8; 32] = std::array::from_fn(|at| if at < 8 { at as u8 + 1 } else { 0 });
    assert_eq!(table.requests[0].name, named);
    let put = table.requests[1]
        .put
        .as_ref()
        .expect("the second request is the put");
    assert_eq!(put, &(b"mebody".to_vec(), (2, 4), 1, 86_400_000));
    assert_eq!(table.requests[2].deadline_us, 100);
    drop(table);

    // A held request in an earlier slot than an open ticket: both entries are held when its
    // time has come, and the take of the published put returns the entry its submit has.
    let (mut adapter, double) = rig(4, 2);
    let unsent = (Outcome::OwnerUnavailable, None, None, None);
    script(&double, 7, &[Step::End(unsent)]);
    script(&double, 9, &[Step::Pend(Outcome::Expired)]);
    assert_eq!(adapter.get(0, 7), Admission::Admitted);
    at(&double, 5);
    assert!(turn(&mut adapter).is_empty());
    assert_eq!(adapter.put(1, 8, b"me", b"body"), Admission::Admitted);
    assert_eq!(adapter.get(2, 9), Admission::Admitted);
    let before = double.0.borrow().calls.len();
    at(&double, 25);
    let tokens: Vec<u64> = turn(&mut adapter).iter().map(|ended| ended.token).collect();
    assert_eq!(tokens, [1]);
    let calls = double.0.borrow().calls[before..].to_vec();
    assert_eq!(calls, [Call::Take(1), Call::Take(2), Call::Get(7)]);
}

/// NEVER A STALE COUNT: at a bound the port's six counts are handed over only from a snapshot
/// whose read of the port stands at or behind the bound's own reading of the clock. The
/// double's clock steps 10 at each reading and the wait is 50. A read that reaches the bound
/// at the third snapshot gives that snapshot's counts; reads that never reach it give six
/// missing counts once the wait has passed; and a snapshot with no read of the port gives
/// them at once, with one snapshot taken. An adapter that handed over the last counts it saw
/// fails the second row, and one that waited without a read fails the third.
#[test]
fn the_port_s_counts_are_handed_over_only_from_a_read_that_reached_the_bound() {
    let counts = |count: u64| Port {
        bw_in_allowance_exceeded: Some(count),
        rx_missed_frames: Some(0),
        ..Port::default()
    };
    let read = |count: u64, read_us: Option<u64>| Snapshot {
        port: counts(count),
        port_read_us: read_us,
        ..Snapshot::default()
    };
    let bound = |snapshots: &[Snapshot]| {
        let (mut adapter, double) = rig(2, 8);
        {
            let mut table = double.0.borrow_mut();
            (table.now_us, table.tick_us) = (1_000, 10);
            table.snapshots = snapshots.iter().cloned().collect();
        }
        let answered = adapter.bound(Phase::Steady, Bound::End);
        let taken = |call: &&Call| **call == Call::Snapshot;
        let taken = double.0.borrow().calls.iter().filter(taken).count();
        (answered.port, taken)
    };
    // The bound reads the clock as 1,010.
    let reached = [
        read(1, Some(900)),
        read(2, Some(1_009)),
        read(3, Some(1_010)),
    ];
    assert_eq!(bound(&reached), (counts(3), 3));
    assert_eq!(bound(&[read(1, Some(900))]).0, Port::default());
    assert_eq!(bound(&[read(1, None)]), (Port::default(), 1));
}

/// At a bound the adapter states the handle's counters under the names the snapshot gives
/// them, and its runtime's thread as the one that turns the poll, with the runtime's count of
/// that thread's turns or none: never the driver's thread, whose count of its own calls would
/// say nothing of the runtime's.
#[test]
fn a_bound_states_the_handle_s_counters_and_the_runtime_s_thread() {
    let (mut adapter, double) = rig(2, 8);
    let counters = BTreeMap::from([("fetch.get_retries".to_owned(), 4), ("busy".to_owned(), 0)]);
    let snapshot = Snapshot {
        counters: counters.clone(),
        turns: Some(77),
        ..Snapshot::default()
    };
    double.0.borrow_mut().snapshots = [snapshot].into();
    let answered = adapter.bound(Phase::Load, Bound::Begin);
    assert_eq!(
        (answered.handle, answered.poll),
        (
            counters,
            Poll::Runtime(Readings {
                turns: Some(77),
                ..Readings::default()
            })
        )
    );
    double.0.borrow_mut().snapshots = [Snapshot::default()].into();
    let answered = adapter.bound(Phase::Load, Bound::End);
    assert_eq!(
        (answered.handle, answered.poll),
        (BTreeMap::new(), Poll::Runtime(Readings::default()))
    );
}

/// The readings of the runtime's polling thread in a bound's answer.
fn read(answered: &Counters) -> Readings {
    match answered.poll {
        Poll::Runtime(readings) => readings,
        other => panic!("the adapter states {other:?}"),
    }
}

/// THE THREAD IS READ AT A BOUND: a bound's answer states the polling
/// thread's CPU time as the seam's read of that thread's clock gave it at that bound. The
/// double answers 5,000 microseconds at its first read and 70 more at each later one. The
/// first bound takes three snapshots, until one holds a read of the port that reached it, and
/// reads the thread's clock once; the second bound's answer states the second read. An
/// adapter that read the clock at each snapshot states 5,140 at the first bound, one that
/// kept its first reading states 5,000 twice, and one that handed on the count of turns alone
/// states no time.
///
/// A seam that gives no reading leaves the answer's time absent, and never a zero in its
/// place; a zero that the clock read is a reading.
#[test]
fn a_bound_states_the_polling_thread_s_cpu_time_from_one_read_of_its_clock() {
    let (mut adapter, double) = rig(2, 8);
    {
        let mut table = double.0.borrow_mut();
        (table.now_us, table.tick_us) = (1_000, 10);
        let reads = [Some(900), Some(1_009), Some(1_010)];
        table.snapshots = reads
            .map(|port_read_us| Snapshot {
                port_read_us,
                ..Snapshot::default()
            })
            .into();
        table.cpu_us = Some(|read, _| Some(5_000 + 70 * read));
    }
    let answered = adapter.bound(Phase::Steady, Bound::Begin);
    let taken = |call: &&Call| **call == Call::Snapshot;
    let snapshots = double.0.borrow().calls.iter().filter(taken).count();
    assert_eq!(snapshots, 3, "the premise: a bound of three snapshots");
    assert_eq!(read(&answered).cpu_us, Some(5_000));
    assert_eq!(
        double.0.borrow().cpu_reads,
        1,
        "one read of the clock a bound"
    );
    let answered = adapter.bound(Phase::Steady, Bound::End);
    assert_eq!(read(&answered).cpu_us, Some(5_070));
    assert_eq!(double.0.borrow().cpu_reads, 2);

    double.0.borrow_mut().cpu_us = None;
    let answered = adapter.bound(Phase::Saturation, Bound::Begin);
    assert_eq!(read(&answered).cpu_us, None, "no reading is no zero");
    double.0.borrow_mut().cpu_us = Some(|_, _| Some(0));
    let answered = adapter.bound(Phase::Saturation, Bound::End);
    assert_eq!(read(&answered).cpu_us, Some(0), "a zero that was read");
}

/// THE COUNT AND THE LONGEST TURN SPEAK OF ONE RANGE: a closing bound's answer states the
/// longest of the polling thread's turns that were counted in its own phase, and an opening
/// bound's answer states none. A closing answer takes the count and the longest turn from one
/// snapshot: the bound's first, or, where that one counts a turn of the phase that has not
/// published its length, the first within the same wait whose last counted turn has. The double
/// states the longest
/// turn as the hosted handle does. A turn of 20 microseconds is counted ahead of the first
/// phase; turns of 3, 9 and 4 in it; a turn of 7 between the two phases; and turns of 5 and 2
/// in the second. The two closing answers state 9 and then 5. An adapter whose opening bound
/// took a plain snapshot opens no span and states no longest turn; one that kept the longest
/// turn of the run states 9 twice; and one that timed its own calls of the turn states
/// neither.
///
/// A phase in which no turn is counted states no longest turn, never a zero, and its closing
/// bound takes one snapshot: the read-back's two bounds stand next to each other.
///
/// In this case the first snapshot of the saturation's closing bound counts a
/// turn that has not returned, and the bound takes one further snapshot, which
/// states the turn's length once it has returned: 8 here, above the 6 of the
/// turn ahead of it. An adapter that took the first snapshot's word states no longest turn,
/// and one that opened a span at a closing bound loses the turn. Where the turn does not
/// return within the bound's wait, the answer states no longest turn and no zero.
#[test]
fn a_closing_bound_states_the_longest_turn_counted_in_its_own_phase() {
    let (mut adapter, double) = rig(2, 8);
    {
        let mut table = double.0.borrow_mut();
        (table.now_us, table.tick_us) = (1_000, 10);
        table.made = Some(Vec::new());
    }
    let counted = |turns: &[Option<u64>]| {
        let mut table = double.0.borrow_mut();
        table.made.as_mut().expect("made turns").extend(turns);
    };
    let snapshots = || {
        let taken = |call: &&Call| **call == Call::Snapshot;
        double.0.borrow().calls.iter().filter(taken).count()
    };
    let mut longest = |phase: Phase, bound: Bound| read(&adapter.bound(phase, bound)).longest_us;
    counted(&[Some(20)]);
    assert_eq!(longest(Phase::Load, Bound::Begin), None);
    counted(&[Some(3), Some(9), Some(4)]);
    assert_eq!(longest(Phase::Load, Bound::End), Some(9));
    counted(&[Some(7)]);
    assert_eq!(longest(Phase::Steady, Bound::Begin), None);
    counted(&[Some(5), Some(2)]);
    assert_eq!(longest(Phase::Steady, Bound::End), Some(5));

    assert_eq!(longest(Phase::ReadBack, Bound::Begin), None);
    let before = snapshots();
    assert_eq!(
        longest(Phase::ReadBack, Bound::End),
        None,
        "no turn, no zero"
    );
    assert_eq!(
        snapshots(),
        before + 1,
        "no turn is counted, so none is awaited"
    );

    // The turn of 6 has returned, and the one behind it returns at the bound's second snapshot.
    assert_eq!(longest(Phase::Saturation, Bound::Begin), None);
    counted(&[Some(6), None]);
    let before = snapshots();
    double.0.borrow_mut().returns = Some((before as u64 + 1, 8));
    assert_eq!(longest(Phase::Saturation, Bound::End), Some(8));
    assert_eq!(snapshots(), before + 2, "one further snapshot");

    // A turn that does not return within the wait of 50 microseconds.
    assert_eq!(longest(Phase::Load, Bound::Begin), None);
    counted(&[Some(6), None]);
    let before = snapshots();
    assert_eq!(
        longest(Phase::Load, Bound::End),
        None,
        "the wait ended first"
    );
    assert!(
        snapshots() > before + 1,
        "the bound waited for the turn's return"
    );
}

/// A double whose clock steps 10 at each reading from 1,000, with `made` as its made turns,
/// whose read of the polling thread's clock answers a thousand microseconds for each snapshot
/// taken ahead of the read and seven for each read ahead of it.
fn waited(made: &[Option<u64>]) -> (Adapter<Double>, Double) {
    let (adapter, double) = rig(2, 8);
    {
        let mut table = double.0.borrow_mut();
        (table.now_us, table.tick_us) = (1_000, 10);
        table.made = Some(made.to_vec());
        table.cpu_us = Some(|read, snapshots| Some(1_000 * snapshots + 7 * read));
    }
    (adapter, double)
}

/// A snapshot whose read of the port stands at `read_us` and counted `count` there.
fn port_read(count: u64, read_us: u64) -> Snapshot {
    Snapshot {
        port: Port {
            bw_in_allowance_exceeded: Some(count),
            ..Port::default()
        },
        port_read_us: Some(read_us),
        ..Snapshot::default()
    }
}

/// NO BOUND'S WAIT IS IN A PHASE, at a closing bound: the bound waits through three snapshots
/// whose read of the port is stale and takes the port's counts from the fourth, and each
/// snapshot counts one more turn of the polling thread, ten microseconds longer than the one
/// ahead of it. The answer states the thread's CPU time as read ahead of the bound's first
/// snapshot, and the count and the longest turn of that first snapshot: four turns, of which
/// three stand in the phase, and a longest turn of 10. An adapter that took the three from
/// the bound's last snapshot and read the clock behind it states seven turns, a longest turn
/// of 40 and a CPU time of 5,007, all of the wait for the port.
#[test]
fn a_closing_bound_states_the_thread_s_readings_from_ahead_of_its_wait_for_the_port() {
    let (mut adapter, double) = waited(&[Some(20)]);
    let opening = read(&adapter.bound(Phase::Load, Bound::Begin));
    let opened = Readings {
        turns: Some(1),
        cpu_us: Some(1_000),
        longest_us: None,
    };
    assert_eq!(opening, opened);
    {
        let mut table = double.0.borrow_mut();
        table
            .made
            .as_mut()
            .expect("made")
            .extend([Some(3), Some(9)]);
        table.turn_us = Some(|snapshot| 10 * snapshot);
        // The closing bound reads the clock as 1,020.
        let reads = [(1, 900), (2, 900), (3, 1_019), (4, 1_020)];
        table.snapshots = reads.map(|(count, us)| port_read(count, us)).into();
    }
    let answered = adapter.bound(Phase::Load, Bound::End);
    let taken = |call: &&Call| **call == Call::Snapshot;
    let snapshots = double.0.borrow().calls.iter().filter(taken).count();
    assert_eq!(
        snapshots, 5,
        "the premise: a closing bound of four snapshots"
    );
    assert_eq!(answered.port, port_read(4, 1_020).port);
    let closed = Readings {
        turns: Some(4),
        cpu_us: Some(1_007),
        longest_us: Some(10),
    };
    assert_eq!(read(&answered), closed);
}

/// NO BOUND'S WAIT IS IN A PHASE, at an opening bound: the bound takes a snapshot whose read
/// of the port is stale and then one whose read reached it, and the second counts a turn of
/// 500 microseconds that the polling thread took between the two. The phase opens at the
/// last snapshot: the opening answer states its count of two turns and the CPU time read
/// behind it, and the closing answer, behind turns of 3 and 9, states four turns and a longest
/// turn of 9. An adapter whose span stood open from the bound's first snapshot states a
/// longest turn of 500, and one that read the clock ahead of the snapshots states a CPU time
/// of 0.
#[test]
fn an_opening_bound_of_several_snapshots_opens_its_phase_at_the_last() {
    let (mut adapter, double) = waited(&[]);
    {
        let mut table = double.0.borrow_mut();
        table.turn_us = Some(|snapshot| [20, 500][snapshot as usize]);
        // The opening bound reads the clock as 1,010.
        table.snapshots = [port_read(1, 900), port_read(2, 1_010)].into();
    }
    let answered = adapter.bound(Phase::Steady, Bound::Begin);
    assert_eq!(answered.port, port_read(2, 1_010).port);
    let opened = Readings {
        turns: Some(2),
        cpu_us: Some(2_000),
        longest_us: None,
    };
    assert_eq!(read(&answered), opened);
    {
        let mut table = double.0.borrow_mut();
        table
            .made
            .as_mut()
            .expect("made")
            .extend([Some(3), Some(9)]);
        table.turn_us = None;
        table.snapshots = [Snapshot::default()].into();
    }
    let closed = Readings {
        turns: Some(4),
        cpu_us: Some(2_007),
        longest_us: Some(9),
    };
    assert_eq!(read(&adapter.bound(Phase::Steady, Bound::End)), closed);
}

/// A snapshot whose read of the port stands at `read_us` and counted `counts` there, the six
/// in the order of the port's fields.
fn port_counted(counts: [u64; 6], read_us: u64) -> Snapshot {
    let [bw_in, bw_out, pps, conntrack, linklocal, rx_missed] = counts.map(Some);
    Snapshot {
        port: Port {
            bw_in_allowance_exceeded: bw_in,
            bw_out_allowance_exceeded: bw_out,
            pps_allowance_exceeded: pps,
            conntrack_allowance_exceeded: conntrack,
            linklocal_allowance_exceeded: linklocal,
            rx_missed_frames: rx_missed,
        },
        port_read_us: Some(read_us),
        ..Snapshot::default()
    }
}

/// A CLOSING BOUND ENDS THE SPAN, over the double's made turns. The phase opens at a count of
/// 40 turns, where the clock reads 1,010 and the port was read. Turn 41 is counted and has
/// not returned where the phase ends, at a clock of 5,010. The closing bound's first snapshot
/// counts 41 turns, states no longest turn and holds the opening bound's read of the port,
/// which is stale. Ahead of the second snapshot turn 41 returns with 30 microseconds, a turn
/// of 90 is counted and returns, and the port is read. The answer states 41 turns and a
/// longest turn of 30, the CPU time of 1,007 that the bound read once, ahead of its first
/// snapshot, and the six counts of the port of the last snapshot. An adapter that takes a
/// plain snapshot at a closing bound states 42 turns and a longest turn of 90: it charges
/// the phase with a turn that ran inside the bound's own wait.
#[test]
fn a_closing_bound_states_the_count_of_its_first_snapshot_and_no_turn_of_its_own_wait() {
    let (mut adapter, double) = waited(&[Some(1); 40]);
    {
        let mut table = double.0.borrow_mut();
        table.closes = true;
        table.snapshots = [port_counted([1, 2, 3, 4, 5, 6], 1_010)].into();
    }
    let opened = Readings {
        turns: Some(40),
        cpu_us: Some(1_000),
        longest_us: None,
    };
    assert_eq!(read(&adapter.bound(Phase::Steady, Bound::Begin)), opened);
    at(&double, 5_000);
    {
        let mut table = double.0.borrow_mut();
        table.made.as_mut().expect("made").push(None);
        table.snapshots = [
            port_counted([1, 2, 3, 4, 5, 6], 1_010),
            port_counted([11, 12, 13, 14, 15, 16], 5_015),
        ]
        .into();
        // The closing bound's second snapshot is the third of the run.
        (table.returns, table.follows) = (Some((2, 30)), Some((2, 90)));
    }
    let answered = adapter.bound(Phase::Steady, Bound::End);
    assert_eq!(
        double.0.borrow().snapshots(),
        3,
        "the premise: a closing bound of two snapshots"
    );
    let closed = Readings {
        turns: Some(41),
        cpu_us: Some(1_007),
        longest_us: Some(30),
    };
    assert_eq!(read(&answered), closed);
    let last = Port {
        bw_in_allowance_exceeded: Some(11),
        bw_out_allowance_exceeded: Some(12),
        pps_allowance_exceeded: Some(13),
        conntrack_allowance_exceeded: Some(14),
        linklocal_allowance_exceeded: Some(15),
        rx_missed_frames: Some(16),
    };
    assert_eq!(answered.port, last);
    assert_eq!(
        double.0.borrow().cpu_reads,
        2,
        "one read of the thread's clock a bound"
    );
}

/// NEVER A STALE COUNT, where a closing bound waits for a turn's return. The phase opens at a
/// count of one turn. Where it ends, at a clock of 3,010, turns of 6 and of a length not yet
/// known are counted in it. The bound's first snapshot holds a read of the port that reached
/// the bound, and its last counted turn has not returned. In the second snapshot that turn
/// has returned with 8 microseconds, and the runtime has withdrawn the port's counts. The
/// answer states three turns and a longest turn of 8, and no count of the port. A bound that
/// keeps the port of the first snapshot whose read reached it hands over that snapshot's six
/// counts beside readings of a later one.
#[test]
fn a_closing_bound_that_waits_for_a_turn_hands_over_no_count_of_a_port_withdrawn_meanwhile() {
    let (mut adapter, double) = waited(&[Some(20)]);
    let opened = read(&adapter.bound(Phase::Load, Bound::Begin));
    assert_eq!((opened.turns, opened.longest_us), (Some(1), None));
    at(&double, 3_000);
    {
        let mut table = double.0.borrow_mut();
        table.made.as_mut().expect("made").extend([Some(6), None]);
        table.snapshots = [
            port_counted([21, 22, 23, 24, 25, 26], 3_010),
            Snapshot::default(),
        ]
        .into();
        // The closing bound's second snapshot is the third of the run.
        table.returns = Some((2, 8));
    }
    let answered = adapter.bound(Phase::Load, Bound::End);
    assert_eq!(
        double.0.borrow().snapshots(),
        3,
        "the premise: a closing bound of two snapshots"
    );
    let closed = Readings {
        turns: Some(3),
        cpu_us: Some(1_007),
        longest_us: Some(8),
    };
    assert_eq!(read(&answered), closed);
    let withdrawn = Port {
        bw_in_allowance_exceeded: None,
        bw_out_allowance_exceeded: None,
        pps_allowance_exceeded: None,
        conntrack_allowance_exceeded: None,
        linklocal_allowance_exceeded: None,
        rx_missed_frames: None,
    };
    assert_eq!(answered.port, withdrawn);
}

/// A bound's wait ends at `port_wait_us`, 50 microseconds here, by the look at the clock
/// ahead of each further snapshot: a look that reads one microsecond below the limit takes
/// the snapshot, and a look that reads exactly the limit takes none. The phase ends at a
/// clock of 2,000, and the bound reads the clock one step later. Its first snapshot holds a
/// read of the port from ahead of the bound, and the one behind it a read that reached the
/// bound. Over a clock that steps 49 at each reading the bound takes both and hands over the
/// second one's six counts; over one that steps 50 it takes the first alone and hands over
/// none. A wait that ends with `<=` in place of `<` takes the second snapshot at the limit
/// and hands over its counts.
#[test]
fn a_bound_s_wait_takes_a_snapshot_below_its_limit_and_none_at_the_limit() {
    let bound = |tick_us: u64| {
        let (mut adapter, double) = waited(&[]);
        {
            let mut table = double.0.borrow_mut();
            (table.now_us, table.tick_us) = (2_000, tick_us);
            table.snapshots = [
                port_counted([1, 2, 3, 4, 5, 6], 1_500),
                port_counted([31, 32, 33, 34, 35, 36], 2_000 + tick_us),
            ]
            .into();
        }
        let answered = adapter.bound(Phase::Steady, Bound::End);
        (answered.port, double.0.borrow().snapshots())
    };
    let reached = Port {
        bw_in_allowance_exceeded: Some(31),
        bw_out_allowance_exceeded: Some(32),
        pps_allowance_exceeded: Some(33),
        conntrack_allowance_exceeded: Some(34),
        linklocal_allowance_exceeded: Some(35),
        rx_missed_frames: Some(36),
    };
    assert_eq!(bound(49), (reached, 2), "a look that reads 49");
    assert_eq!(bound(50), (Port::default(), 1), "a look that reads 50");
}

/// A closing bound whose turn settles ahead of its port waits on for the port and keeps the
/// turn's reading. The phase opens at a count of 40 turns and ends at a clock of 5,010, with
/// turn 41 counted and not returned. The bound's first snapshot states 41 turns, no longest
/// turn and a read of the port from ahead of the bound. In the second, turn 41 has returned
/// with 30 microseconds, and the port's read is still the one from ahead of the bound. Ahead
/// of the third a turn of 90 is counted and returns, and the port is read. The answer states
/// 41 turns, a longest turn of 30 and the six counts of the third snapshot's port, with the
/// CPU time of 1,007 that the bound read once, ahead of its first snapshot. A bound
/// whose loop ends where the longest turn first comes takes two snapshots and hands over no
/// count of the port, and one that reads the thread's clock again where the longest turn
/// comes and the port's read is still stale states a CPU time of 3,014.
#[test]
fn a_closing_bound_whose_turn_settles_ahead_of_its_port_states_that_turn_and_the_later_port() {
    let (mut adapter, double) = waited(&[Some(1); 40]);
    {
        let mut table = double.0.borrow_mut();
        table.closes = true;
        table.snapshots = [port_counted([1, 2, 3, 4, 5, 6], 1_010)].into();
    }
    let opened = read(&adapter.bound(Phase::Steady, Bound::Begin));
    assert_eq!((opened.turns, opened.longest_us), (Some(40), None));
    at(&double, 5_000);
    {
        let mut table = double.0.borrow_mut();
        table.made.as_mut().expect("made").push(None);
        table.snapshots = [
            port_counted([1, 2, 3, 4, 5, 6], 1_010),
            port_counted([1, 2, 3, 4, 5, 6], 1_010),
            port_counted([41, 42, 43, 44, 45, 46], 5_025),
        ]
        .into();
        // The closing bound's second and third snapshots are the third and the fourth of the
        // run.
        (table.returns, table.follows) = (Some((2, 30)), Some((3, 90)));
    }
    let answered = adapter.bound(Phase::Steady, Bound::End);
    let closed = read(&answered);
    assert_eq!((closed.turns, closed.longest_us), (Some(41), Some(30)));
    let whole = Readings {
        turns: Some(41),
        cpu_us: Some(1_007),
        longest_us: Some(30),
    };
    assert_eq!(closed, whole, "the CPU time of the bound's one read");
    assert_eq!(
        double.0.borrow().cpu_reads,
        2,
        "one read of the thread's clock a bound"
    );
    let last = Port {
        bw_in_allowance_exceeded: Some(41),
        bw_out_allowance_exceeded: Some(42),
        pps_allowance_exceeded: Some(43),
        conntrack_allowance_exceeded: Some(44),
        linklocal_allowance_exceeded: Some(45),
        rx_missed_frames: Some(46),
    };
    assert_eq!(answered.port, last);
    assert_eq!(
        double.0.borrow().snapshots(),
        4,
        "a closing bound of three snapshots"
    );
}
