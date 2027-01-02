//! One client holds a session with an owner that serves one object of several fragments, over a
//! link without faults. The client polls once per turn at `turn * 100` and admits each GET at a time that no
//! poll and no other admission has, so the poll or admission a decision time names is unambiguous. Four GETs
//! of that client run in turn. `Client::terminal` is read for each, and the client retires each of the first
//! three once its terminal is read, so the next GET finds a wire slot of the session:
//!
//! - The first GET completes. The first poll behind which the client reads its outcome is later than the first
//!   poll behind which it held a fragment, and its terminal carries the time passed to that poll, with its own id as the
//!   attempt, the `intended_us` given to `get_intended`, `Decider::Owner` and `Outcome::Complete`.
//! - The second GET is cancelled between two polls. Its terminal carries the time of the earlier poll with
//!   `Decider::Cancel`, and the later poll leaves the terminal as it was.
//! - The third GET waits past its deadline, which falls between two polls. Its terminal carries the time of
//!   the first poll at or after the deadline with `Decider::Wait`.
//! - The fourth GET names a key the owner holds no object under. Its terminal carries the time passed to the
//!   poll that received the owner's ERROR, with `Decider::Owner` and `Outcome::Missing`.
//!
//! The world (storage, owner, link and client) is dropped before any assertion runs.

use super::fetch::{Decider, Outcome, Releases, Terminal};
use super::frame::Status;
use super::link::{Faults, network};
use super::owner_tests::{client, drive, key, open, payload, pool, start};
use super::requests::RequestId;
use crate::storage::EngineBudget;
use crate::storage::owner_fixture::{arena, storage};

/// Length of the served object, several fragments on the fixture's link.
const TOTAL: usize = 40_000;
/// How long before its admission the caller intended each GET to arrive.
const LAG_US: u64 = 30;
/// How long after a poll each GET is admitted: the admission falls between two polls.
const ADMIT_AFTER_POLL_US: u64 = 50;
/// The third GET's wait: its deadline falls 80 microseconds after the first poll that follows its admission.
const WAIT_US: u64 = 130;

/// The time of the poll that turn `turn` runs.
fn poll_us(turn: u64) -> u64 {
    turn * 100
}

/// What the GET that completes showed.
struct Completed {
    id: RequestId,
    intended_us: u64,
    admitted_us: u64,
    /// The time of the first poll after which the client held a fragment, so the fragment that binds the manifest had arrived by it.
    started_poll_us: Option<u64>,
    /// The time of the first poll after which the outcome was decided.
    decided_poll_us: Option<u64>,
    terminal: Option<Terminal>,
}

/// What the GET cancelled between two polls showed.
struct Cancelled {
    id: RequestId,
    intended_us: u64,
    admitted_us: u64,
    /// The time of the poll that ran before the cancel.
    earlier_poll_us: u64,
    /// The time of the poll that ran after the cancel.
    later_poll_us: u64,
    /// The terminal before the cancel: `None` while the GET is undecided.
    before: Option<Terminal>,
    /// The terminal read between the cancel and the later poll.
    between: Option<Terminal>,
    /// The terminal read after the later poll.
    after: Option<Terminal>,
}

/// What the GET whose wait passes showed.
struct Waited {
    id: RequestId,
    intended_us: u64,
    admitted_us: u64,
    deadline_us: u64,
    /// The time of the first poll after its admission, which precedes the deadline.
    early_poll_us: u64,
    /// The terminal after that poll: `None` while the GET is undecided.
    early: Option<Terminal>,
    /// The time of the first poll at or after the deadline.
    deadline_poll_us: u64,
    terminal: Option<Terminal>,
}

/// What the GET of a key the owner holds no object under showed.
struct Refused {
    id: RequestId,
    intended_us: u64,
    admitted_us: u64,
    /// The time of the first poll after which the outcome was decided.
    decided_poll_us: Option<u64>,
    terminal: Option<Terminal>,
}

/// The four GETs' observations, or the premise that failed to form.
type Observed = Result<(Completed, Cancelled, Waited, Refused), String>;

/// Runs the four GETs over one client and one owner and returns what `Client::terminal` reported; the world
/// is dropped before the return.
fn four_gets() -> Observed {
    let object = payload(TOTAL, 23);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20))
        .map_err(|_| "premise: the release board fits its budget".to_owned())?;
    let (client_end, owner_end, net) = network(64, 8400, 7, [Faults::default(); 2]);
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &receive,
        &[(key(1), 0, &object)],
        vec![owner_end],
    );
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);

    // The GET that completes: admitted between the poll of turn `turn - 1` and the poll of turn `turn`.
    let admitted_us = poll_us(turn - 1) + ADMIT_AFTER_POLL_US;
    let intended_us = admitted_us - LAG_US;
    let id = client
        .get_intended(key(1), 0, TOTAL as u32, intended_us, admitted_us, 5_000_000)
        .map_err(|refused| format!("premise: the session admits the first GET: {refused:?}"))?;
    let mut completed = Completed {
        id,
        intended_us,
        admitted_us,
        started_poll_us: None,
        decided_poll_us: None,
        terminal: None,
    };
    let mut polled = turn;
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        50_000,
        |clients| {
            let now_us = poll_us(polled);
            polled += 1;
            let mut took = false;
            while clients[0].take(id).is_some() {
                took = true;
            }
            if took && completed.started_poll_us.is_none() {
                completed.started_poll_us = Some(now_us);
            }
            if clients[0].outcome(id).is_some() {
                completed.decided_poll_us = Some(now_us);
            }
            completed.decided_poll_us.is_some()
        },
    );
    completed.terminal = client.terminal(id);
    if !client.retire(id) {
        return Err("premise: the first GET retires once it is decided".to_owned());
    }

    // The GET cancelled between two polls: admitted after the poll of turn `turn - 1`, polled once, cancelled,
    // polled again.
    let admitted_us = poll_us(turn - 1) + ADMIT_AFTER_POLL_US;
    let intended_us = admitted_us - LAG_US;
    let id = client
        .get_intended(key(1), 0, TOTAL as u32, intended_us, admitted_us, 5_000_000)
        .map_err(|refused| format!("premise: the session admits the second GET: {refused:?}"))?;
    let earlier_poll_us = poll_us(turn);
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        1,
        |_| false,
    );
    let before = client.terminal(id);
    client.cancel(id);
    let between = client.terminal(id);
    let later_poll_us = poll_us(turn);
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        1,
        |_| false,
    );
    let cancelled = Cancelled {
        id,
        intended_us,
        admitted_us,
        earlier_poll_us,
        later_poll_us,
        before,
        between,
        after: client.terminal(id),
    };
    if !client.retire(id) {
        return Err(
            "premise: the second GET retires after the poll that follows its cancel".to_owned(),
        );
    }

    // The GET whose wait passes: its deadline falls between the first and the second poll after its admission.
    let admitted_us = poll_us(turn - 1) + ADMIT_AFTER_POLL_US;
    let intended_us = admitted_us - LAG_US;
    let id = client
        .get_intended(key(1), 0, TOTAL as u32, intended_us, admitted_us, WAIT_US)
        .map_err(|refused| format!("premise: the session admits the third GET: {refused:?}"))?;
    let early_poll_us = poll_us(turn);
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        1,
        |_| false,
    );
    let early = client.terminal(id);
    let deadline_poll_us = poll_us(turn);
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        1,
        |_| false,
    );
    let waited = Waited {
        id,
        intended_us,
        admitted_us,
        deadline_us: admitted_us + WAIT_US,
        early_poll_us,
        early,
        deadline_poll_us,
        terminal: client.terminal(id),
    };
    if !client.retire(id) {
        return Err(
            "premise: the third GET retires after the poll that passed its deadline".to_owned(),
        );
    }

    // The GET the owner refuses: no object is published under its key, so the owner answers with an ERROR.
    let admitted_us = poll_us(turn - 1) + ADMIT_AFTER_POLL_US;
    let intended_us = admitted_us - LAG_US;
    let id = client
        .get_intended(key(9), 0, TOTAL as u32, intended_us, admitted_us, 5_000_000)
        .map_err(|refused| format!("premise: the session admits the fourth GET: {refused:?}"))?;
    let mut refused = Refused {
        id,
        intended_us,
        admitted_us,
        decided_poll_us: None,
        terminal: None,
    };
    let mut polled = turn;
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        5_000,
        |clients| {
            let now_us = poll_us(polled);
            polled += 1;
            if clients[0].outcome(id).is_some() {
                refused.decided_poll_us = Some(now_us);
            }
            refused.decided_poll_us.is_some()
        },
    );
    refused.terminal = client.terminal(id);

    // The owner takes the two CANCELs and returns its reads before the world is dropped.
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        2_000,
        |_| false,
    );
    Ok((completed, cancelled, waited, refused))
}

/// a GET's terminal observation carries the time of the client's latest turn or admission when its
/// outcome was decided. A completion is decided at the time of the first poll behind which the case reads the outcome, a passed wait at the time
/// of the first poll at or after the deadline, a cancel between two polls at the time of the earlier poll, and
/// an owner's ERROR at the time of the poll that received it; each terminal keeps the request's own id as its
/// attempt and the caller's intended arrival.
#[test]
fn each_terminal_carries_the_time_of_the_poll_that_decided_it() {
    let observed = four_gets();
    let (completed, cancelled, waited, refused) = match observed {
        Ok(observed) => observed,
        Err(premise) => panic!("{premise}"),
    };

    let (Some(started_poll_us), Some(decided_poll_us)) =
        (completed.started_poll_us, completed.decided_poll_us)
    else {
        panic!(
            "premise: the first GET delivers a fragment and is decided: first fragment after the poll at \
             {:?}, decided after the poll at {:?}",
            completed.started_poll_us, completed.decided_poll_us
        );
    };
    assert!(
        completed.admitted_us < started_poll_us && started_poll_us < decided_poll_us,
        "premise: the outcome is first read behind a later poll than the first fragment, and both after the admission: \
         admitted at {}, first fragment after the poll at {started_poll_us}, decided by the poll at \
         {decided_poll_us}",
        completed.admitted_us
    );
    assert_eq!(
        completed.terminal,
        Some(Terminal {
            attempt: completed.id,
            intended_us: completed.intended_us,
            decided_us: decided_poll_us,
            decided_by: Decider::Owner,
            outcome: Outcome::Complete,
        }),
        "the completed GET's terminal carries the time of the first poll behind which its outcome is read \
         ({decided_poll_us}), its own attempt, its intended arrival, the owner as its decider and the complete outcome"
    );

    assert_eq!(
        cancelled.before, None,
        "premise: the second GET is undecided after the poll that precedes its cancel"
    );
    assert!(
        cancelled.admitted_us < cancelled.earlier_poll_us
            && cancelled.earlier_poll_us < cancelled.later_poll_us,
        "premise: the cancel falls between two polls that follow the admission"
    );
    let cancel = Some(Terminal {
        attempt: cancelled.id,
        intended_us: cancelled.intended_us,
        decided_us: cancelled.earlier_poll_us,
        decided_by: Decider::Cancel,
        outcome: Outcome::Failed(Status::Cancelled),
    });
    assert_eq!(
        cancelled.between, cancel,
        "a GET cancelled between two polls carries the time of the earlier poll ({})",
        cancelled.earlier_poll_us
    );
    assert_eq!(
        cancelled.after, cancel,
        "the poll after the cancel (at {}) leaves the cancelled GET's terminal as it was",
        cancelled.later_poll_us
    );

    assert_eq!(
        waited.early, None,
        "premise: the third GET is undecided after the poll that precedes its deadline"
    );
    assert!(
        waited.admitted_us < waited.early_poll_us
            && waited.early_poll_us < waited.deadline_us
            && waited.deadline_us <= waited.deadline_poll_us,
        "premise: the deadline {} falls after the poll at {} and at or before the poll at {}",
        waited.deadline_us,
        waited.early_poll_us,
        waited.deadline_poll_us
    );
    assert_eq!(
        waited.terminal,
        Some(Terminal {
            attempt: waited.id,
            intended_us: waited.intended_us,
            decided_us: waited.deadline_poll_us,
            decided_by: Decider::Wait,
            outcome: Outcome::Failed(Status::TimedOut),
        }),
        "the GET whose wait passed carries the time of the first poll at or after its deadline \
         ({}), decided by the wait",
        waited.deadline_poll_us
    );

    let Some(decided_poll_us) = refused.decided_poll_us else {
        panic!("premise: the fourth GET is decided within its turns");
    };
    assert!(
        refused.admitted_us < decided_poll_us,
        "premise: the ERROR arrives in a poll after the admission: admitted at {}, decided by the poll at \
         {decided_poll_us}",
        refused.admitted_us
    );
    assert_eq!(
        refused.terminal,
        Some(Terminal {
            attempt: refused.id,
            intended_us: refused.intended_us,
            decided_us: decided_poll_us,
            decided_by: Decider::Owner,
            outcome: Outcome::Missing,
        }),
        "the GET of a key the owner holds no object under carries the time of the poll that received the \
         owner's ERROR ({decided_poll_us}), decided by the owner"
    );
}
