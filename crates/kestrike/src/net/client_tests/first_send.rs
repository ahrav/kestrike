//! The fetch ladder waits for a get's first GET. The engine ends a get for want of attempts only behind a GET frame of it that a poll handed to the transport: a tick that finds none handed over counts no retry, ends nothing and leaves the GET due, and the get's retry clock runs from the turn of the hand-over. A send the transport refused took no datagram, so the engine puts the frame back and the GET was not handed over. A send the transport failed is a hand-over: the frame counts as sent and lost, and the get's attempts are spent on it.
//!
//! Each case runs a client over a [`Throttled`] end of the simulated link, on a clock the case sets. The owner takes no turn once the session is active, so no get draws an answer and every frame the client sends waits on the link, where the case reads it.

use super::*;

const RETRY_US: u64 = CONFIG.fetch.retry_us;

/// Microseconds each get waits for its owner, far behind every retry time a case reaches.
const WAIT_US: u64 = 1_000_000;

/// A client whose gets resend `attempts` times, with an active session over a [`Throttled`] end and nothing in flight toward the owner, with its send limits, the link and the time its opening reached.
fn opened<'m>(
    pool: &'m PacketPool<'m>,
    releases: &'m Releases,
    attempts: u32,
) -> (
    Client<'m, Throttled<'m>>,
    Rc<Limits>,
    Rc<RefCell<Net<'m>>>,
    u64,
) {
    let (client_end, mut owner_end, net) = network(64, 8384, 41, [Faults::default(); 2]);
    let mut owner = Owner::new(vec![]);
    let (transport, limits) = Throttled::new(client_end);
    let config = ClientConfig {
        fetch: FetchConfig {
            attempts,
            ..CONFIG.fetch
        },
        ..CONFIG
    };
    let mut client = client_with(pool, releases, transport, config);
    client.session(0);
    let turn = drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        0,
        1_000,
        active,
    );
    assert!(active(&mut client), "premise: the session is active");
    assert!(
        take_toward(&net, 1).is_empty(),
        "premise: nothing is in flight"
    );
    (client, limits, net, turn * 100)
}

/// The kinds of the frames the client put on the link since the last read, in order, each a datagram of one frame.
fn sent_kinds(net: &Rc<RefCell<Net<'_>>>) -> Vec<Kind> {
    (take_toward(net, 1).iter())
        .map(|datagram| kind_request_sequence(datagram).0)
        .collect()
}

/// What a case reads of get `id` behind a poll: its outcome, the frames the poll sent and the GET retries counted so far.
fn read<'m>(
    client: &Client<'m, Throttled<'m>>,
    net: &Rc<RefCell<Net<'m>>>,
    id: RequestId,
) -> (Option<Outcome>, Vec<Kind>, u64) {
    (
        client.outcome(id),
        sent_kinds(net),
        client.fetch_report().get_retries,
    )
}

/// A get under a limit of `attempts` resends, admitted in a turn whose send the transport refuses, and the first poll past its retry interval, with the transport taking sends again: that poll finds the get pending, hands its first GET over, sends no CANCEL and counts no retry. Returns the client, the link, the get and the time of the hand-over, which lies 700 microseconds past the retry interval, so no later time of a case is a whole number of retry waits from the admission.
fn refused_first_send<'m>(
    pool: &'m PacketPool<'m>,
    releases: &'m Releases,
    attempts: u32,
) -> (
    Client<'m, Throttled<'m>>,
    Rc<RefCell<Net<'m>>>,
    RequestId,
    u64,
) {
    let (mut client, limits, net, now) = opened(pool, releases, attempts);
    limits.allowance.set(Some(0));
    let id = client.get([1; 32], 0, 1 << 20, now, WAIT_US).unwrap();
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, sent_kinds(&net)),
        (0, true, vec![]),
        "premise: the transport refused the send of the admitting turn"
    );
    limits.allowance.set(None);
    let handed = now + RETRY_US + 700;
    client.poll(handed);
    assert_eq!(
        read(&client, &net, id),
        (None, vec![Kind::Get], 0),
        "past the retry interval the get is pending: its first GET leaves, no CANCEL does, and no retry is counted"
    );
    (client, net, id, handed)
}

/// At a limit of zero resends, a get whose first send the transport refused is not ended by the first tick past its retry interval: no GET of it was handed over. It ends `OwnerUnavailable` one retry wait behind the turn that handed its GET over, with its CANCEL and no resend.
#[test]
fn a_get_at_zero_attempts_ends_only_behind_a_first_get_that_was_handed_over() {
    let (pool, releases) = (receive_pool(), releases());
    let (mut client, net, id, handed) = refused_first_send(&pool, &releases, 0);
    client.poll(handed + RETRY_US - 1);
    assert_eq!(
        read(&client, &net, id),
        (None, vec![], 0),
        "one microsecond short of a retry wait behind the hand-over"
    );
    client.poll(handed + RETRY_US);
    assert_eq!(
        read(&client, &net, id),
        (
            Some(Outcome::Failed(Status::OwnerUnavailable)),
            vec![Kind::Cancel],
            0
        ),
        "one retry wait behind the hand-over the get ends, with no resend"
    );
}

/// At a limit of one resend, a refused first send spends no attempt: the first retry falls one retry wait behind the turn that handed the GET over, the limit's one resend leaves then, and the get ends one doubled wait behind that resend.
#[test]
fn a_refused_first_send_counts_no_attempt_and_the_retry_clock_runs_from_the_hand_over() {
    let (pool, releases) = (receive_pool(), releases());
    let (mut client, net, id, handed) = refused_first_send(&pool, &releases, 1);
    client.poll(handed + RETRY_US - 1);
    assert_eq!(
        read(&client, &net, id),
        (None, vec![], 0),
        "one microsecond short of a retry wait behind the hand-over"
    );
    let resent = handed + RETRY_US;
    client.poll(resent);
    assert_eq!(
        read(&client, &net, id),
        (None, vec![Kind::Get], 1),
        "the first retry falls one retry wait behind the hand-over"
    );
    client.poll(resent + 2 * RETRY_US - 1);
    assert_eq!(
        read(&client, &net, id),
        (None, vec![], 1),
        "one microsecond short of the doubled wait behind the resend"
    );
    client.poll(resent + 2 * RETRY_US);
    assert_eq!(
        read(&client, &net, id),
        (
            Some(Outcome::Failed(Status::OwnerUnavailable)),
            vec![Kind::Cancel],
            1
        ),
        "the get ends behind the one resend its limit allows"
    );
}

/// At a limit of zero resends, a get whose first send the transport failed ends `OwnerUnavailable` one retry wait behind the turn of that send, with no resend: the failed call lost the GET, the engine put no frame back, and the get's attempts are spent on the GET that was handed over.
#[test]
fn a_failed_first_send_is_a_hand_over_and_the_get_ends_one_retry_wait_behind_it() {
    let (pool, releases) = (receive_pool(), releases());
    let (mut client, limits, net, now) = opened(&pool, &releases, 0);
    limits.fail_next.set(true);
    let id = client.get([1; 32], 0, 1 << 20, now, WAIT_US).unwrap();
    let report = client.poll(now);
    assert_eq!(
        (report.sent, report.blocked, report.failed, sent_kinds(&net)),
        (0, false, Some(Some(libc::EIO)), vec![]),
        "premise: the transport failed the send of the admitting turn and lost its GET"
    );
    client.poll(now + RETRY_US - 1);
    assert_eq!(
        read(&client, &net, id),
        (None, vec![], 0),
        "one microsecond short of a retry wait behind the failed send: no GET is due"
    );
    client.poll(now + RETRY_US);
    assert_eq!(
        read(&client, &net, id),
        (
            Some(Outcome::Failed(Status::OwnerUnavailable)),
            vec![Kind::Cancel],
            0
        ),
        "one retry wait behind the failed send the get ends, with no resend"
    );
}
