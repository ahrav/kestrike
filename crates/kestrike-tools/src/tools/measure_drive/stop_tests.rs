//! What a run leaves on its client. A run that closes leaves it no request, since the driver ends a
//! phase when every admitted request has been decided. A run that stops makes no call behind the
//! turn of its stop and leaves the client with the requests it had admitted and not yet decided,
//! so that client serves no later run: a run's tokens count from 0, and a decision of the stopped
//! run names no request of the later one.

use std::collections::{BTreeMap, BTreeSet};

use super::span_tests::tape;
use super::{Admission, Client, Decided, Decision, Phase, StandIn, Stop, drive};

/// The stand-in with a count of the driver's calls and the tokens it holds admitted. While
/// `keeps`, it keeps the decision of the first GET it admits and hands over the first hit it
/// decides behind that one with the last byte of its body changed. Once `keeps` is off, its next
/// turn hands the kept decision over.
#[derive(Default)]
struct Keeping {
    inner: StandIn,
    keeps: bool,
    /// The token of the first GET the client admitted.
    first_get: Option<u64>,
    kept: Option<Decided>,
    /// The tokens admitted and not yet handed over.
    admitted: BTreeSet<u64>,
    /// The count of the driver's calls, and that count in the turn that handed the changed hit
    /// over.
    calls: usize,
    changed_at: Option<usize>,
}

impl Keeping {
    fn admit(&mut self, token: u64) {
        self.calls += 1;
        let fresh = self.admitted.insert(token);
        assert!(fresh, "two admitted requests share token {token}");
    }
}

impl Client for Keeping {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.admit(token);
        self.first_get.get_or_insert(token);
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.admit(token);
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.calls += 1;
        let mut fresh = Vec::new();
        self.inner.poll(&mut fresh);
        if !self.keeps {
            fresh.extend(self.kept.take());
        }
        for mut one in fresh {
            if self.keeps && Some(one.token) == self.first_get {
                self.kept = Some(one);
                continue;
            }
            let changes = self.kept.is_some() && self.changed_at.is_none();
            if let (true, Decision::Hit { body, .. }) = (changes, &mut one.decision) {
                *body.last_mut().expect("the hit holds a body") ^= 1;
                self.changed_at = Some(self.calls);
            }
            self.admitted.remove(&one.token);
            decided.push(one);
        }
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.inner.members()
    }

    fn now_us(&self) -> u64 {
        self.inner.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.inner.unix_us()
    }
}

#[test]
fn a_run_that_closes_leaves_its_client_no_request_and_one_that_stops_leaves_those_in_flight() {
    let tape = tape();
    let mut client = Keeping::default();
    let closed = drive(&mut client, &tape, &mut Vec::new());
    assert!(closed.is_ok(), "{closed:?}");
    assert!(client.admitted.is_empty(), "{:?}", client.admitted);

    // The client keeps the first steady GET in flight, and the first hit behind it differs.
    let mut client = Keeping {
        keeps: true,
        ..Keeping::default()
    };
    let stopped = drive(&mut client, &tape, &mut Vec::new());
    let steady = Phase::Steady;
    assert!(
        matches!(stopped, Err(Stop::Failed { phase, .. }) if phase == steady),
        "{stopped:?}"
    );
    // The driver made no call behind the turn of its stop, and the client holds the one request
    // it had admitted and not yet decided.
    assert_eq!(Some(client.calls), client.changed_at);
    let held = client.first_get.expect("the run admitted a GET");
    assert_eq!(client.admitted, BTreeSet::from([held]));
    // A later run on that client counts its tokens from 0 again, so the decision the client still
    // holds names no request of it: the run stops in the turn that hands the decision over.
    client.keeps = false;
    let later = drive(&mut client, &tape, &mut Vec::new());
    let breach = "a decision names no request in flight";
    assert!(
        matches!(later, Err(Stop::Client(what)) if what == breach),
        "{later:?}"
    );
}
