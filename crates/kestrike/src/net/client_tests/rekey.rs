//! The two items of the engine's client that the request driver's rekey calls: `Client::can_rekey`, which answers what `Client::rekey` would and changes nothing, and `Client::rekey`, which moves a quiescent client to a new key and ends its session.

use super::*;
use crate::net::auth::KeyError;
use crate::net::client::SessionObserved;
use crate::net::requests::RequestCensus;
use crate::net::session::RekeyError;

const NEW: [u8; 32] = [0x5D; 32];
const NEXT: [u8; 16] = [0xCE; 16];

/// What a refusal leaves of a client: its session as the observer reads it, the session's epoch, its boot nonce and its own next deadline.
type Read = (SessionObserved, Option<u64>, [u8; 16], Option<u64>);

fn read<'m, D: Datagrams<'m>>(client: &Client<'m, D>) -> Read {
    (
        client.observe(),
        client.session_epoch(),
        client.boot_nonce(),
        client.next_deadline_us(),
    )
}

/// FOR EACH REFUSAL THE CHECK ANSWERS AS THE REKEY DOES, and neither changes the client: an active request, a key that is no 32 bytes, a principal the client does not speak for, a key given twice, no key, and the ring's own epoch. Behind all of them the client completes a get under its one session. A rekey the check passed then ends that session, drops the HELLO and the retired get's report that waited to leave, and the client asks for no turn until it is asked for a session.
#[test]
fn the_check_answers_each_refusal_as_the_rekey_does_and_changes_nothing() {
    let (pool, releases) = (receive_pool(), releases());
    let (client_end, mut owner_end, net) = network(64, 8400, 41, [Faults::default(); 2]);
    let object = object(3_000, 1);
    let mut owner = Owner::new(vec![([1; 32], object)]);
    let mut client = client(&pool, &releases, client_end);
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
    let principal = PRINCIPAL;
    let entry = |principal, key| KeyEntry { principal, key };
    let new = [entry(principal, &NEW[..])];
    let id = client.get([1; 32], 0, 1 << 20, turn * 100, 1_000_000);
    let id = id.expect("the session admits the get");
    let held = read(&client);
    let census = RequestCensus {
        active: 1,
        ..RequestCensus::default()
    };
    let busy = Err(RekeyError::Busy { census });
    assert_eq!(client.can_rekey(&new, 2), busy);
    assert_eq!(client.rekey(&new, 2, NEXT), busy);
    assert_eq!(read(&client), held, "a refusal for a live request");
    drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn,
        1_000,
        |client| {
            while client.take(id).is_some() {}
            client.outcome(id) == Some(Outcome::Complete)
        },
    );
    let ended = client.outcome(id);
    assert_eq!(ended, Some(Outcome::Complete), "premise: the get completed");
    assert!(client.retire(id), "the get completed under the one session");
    let held = read(&client);
    let other = principal + 1;
    let rows: [(&[KeyEntry<'_>], u32, KeyError); 5] = [
        (&new, 1, KeyError::SameEpoch { epoch: 1 }),
        (
            &[entry(principal, &NEW[..31])],
            2,
            KeyError::Malformed { principal, len: 31 },
        ),
        (
            &[entry(other, &NEW[..])],
            2,
            KeyError::Unknown { principal: other },
        ),
        (&[new[0], new[0]], 2, KeyError::Duplicate { principal }),
        (&[], 2, KeyError::Missing { principal }),
    ];
    for (entries, epoch, error) in rows {
        let refused = Err(RekeyError::Keys(error));
        assert_eq!(client.can_rekey(entries, epoch), refused);
        assert_eq!(client.rekey(entries, epoch, NEXT), refused);
        assert_eq!(read(&client), held, "{error:?}");
    }
    // A HELLO waits to leave under the old key when the rekey comes.
    client.session(turn * 100);
    assert_eq!(client.next_deadline_us(), Some(0), "premise: a frame waits");
    assert_eq!(client.can_rekey(&new, 2), Ok(()));
    assert_eq!(client.rekey(&new, 2, NEXT), Ok(()));
    let (session, epoch, nonce, due_us) = read(&client);
    let ended = SessionObserved {
        state: SessionState::Idle,
        active: None,
        ..held.0
    };
    assert_eq!((session, epoch, nonce, due_us), (ended, None, NEXT, None));
}

/// A REFUSED SEND'S RETRY TIME ENDS WITH THE COMMIT: the transport refused the HELLO of an opening, so the client names one bootstrap retry as its next time. The rekey ends that opening and the frame with it: the client then names no time, and the session asked for next names its own HELLO as due at once.
#[test]
fn a_commit_drops_the_retry_time_of_a_send_the_transport_refused() {
    let (pool, releases) = (receive_pool(), releases());
    let (client_end, _owner_end, net) = network(64, 8400, 43, [Faults::default(); 2]);
    let mut client = client(&pool, &releases, client_end);
    let refusing = Faults {
        would_block: 100,
        ..Faults::default()
    };
    client.session(0);
    net.borrow_mut().set_faults(1, refusing);
    let report = client.poll(0);
    assert_eq!(
        (report.blocked, report.sent),
        (true, 0),
        "premise: the transport refused the HELLO"
    );
    let retry_us = Some(CONFIG.bootstrap_retry_us);
    assert_eq!(
        client.next_deadline_us(),
        retry_us,
        "premise: a retry waits"
    );
    let new = [KeyEntry {
        principal: PRINCIPAL,
        key: &NEW[..],
    }];
    assert_eq!(client.rekey(&new, 2, NEXT), Ok(()));
    assert_eq!(client.next_deadline_us(), None, "behind the commit");
    client.session(100);
    assert_eq!(client.next_deadline_us(), Some(0), "the next HELLO is due");
}
