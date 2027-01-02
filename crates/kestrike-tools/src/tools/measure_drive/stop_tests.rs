//! What a run leaves on its client. A run that closes leaves it no request, since the driver ends a
//! phase when every admitted request has been decided. A run that stops offers no request and
//! takes no turn behind the turn of its stop, and leaves the client with the requests it had
//! admitted and not yet decided,
//! so that client serves no later run: a run's tokens count from 0, so a decision of the stopped
//! run reaches the later one under a token that names another request of it, or none in flight.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use super::span_tests::tape;
use super::support_tests::{Case, File, Rig};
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
    /// The count of the driver's offers and turns, and that count in the turn that handed the
    /// changed hit over.
    calls: usize,
    changed_at: Option<usize>,
    /// The count of the driver's reads of the clock.
    reads: Cell<usize>,
}

/// The offers, turns and clock reads of the driver that a client of these cases takes. The run
/// that closes spends 16,075 of them and the two runs on the
/// client that keeps a decision spend 208, so the bound is some twelve times the most a client
/// of the case spends. A driver that does not end its run, also one that waits on the clock and
/// takes no turn, fails the case at this count in place of hanging it.
const CALLS: usize = 200_000;

impl Keeping {
    /// Counts one offer or one turn of the driver against [`CALLS`].
    fn called(&mut self) {
        self.calls += 1;
        self.bounded();
    }

    /// Holds the driver's offers, turns and reads of the clock to [`CALLS`].
    fn bounded(&self) {
        let spent = self.calls + self.reads.get();
        assert!(
            spent <= CALLS,
            "the driver made {CALLS} offers, turns and clock reads"
        );
    }

    fn admit(&mut self, token: u64) {
        self.called();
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
        self.called();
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

    /// Counts the read against [`CALLS`].
    fn now_us(&self) -> u64 {
        self.reads.set(self.reads.get() + 1);
        self.bounded();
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
    let closed = drive(&mut client, &tape, false, None, &mut Vec::new());
    assert!(closed.is_ok(), "{closed:?}");
    assert!(client.admitted.is_empty(), "{:?}", client.admitted);

    // The client keeps the first steady GET in flight, and the first hit behind it differs.
    let mut client = Keeping {
        keeps: true,
        ..Keeping::default()
    };
    let stopped = drive(&mut client, &tape, false, None, &mut Vec::new());
    let steady = Phase::Steady;
    assert!(
        matches!(stopped, Err(Stop::Failed { phase, .. }) if phase == steady),
        "{stopped:?}"
    );
    // The driver offered nothing and took no turn behind the turn of its stop, and the client
    // holds the one request it had admitted and not yet decided.
    assert_eq!(Some(client.calls), client.changed_at);
    let held = client.first_get.expect("the run admitted a GET");
    assert_eq!(client.admitted, BTreeSet::from([held]));
    // A later run on that client counts its tokens from 0 again. Its load has the tokens 0 to 2
    // in flight where the client hands the kept decision over, which names none of them: the run
    // stops in that turn.
    client.keeps = false;
    let later = drive(&mut client, &tape, false, None, &mut Vec::new());
    let breach = "a decision names no request in flight";
    assert!(
        matches!(later, Err(Stop::Client(what)) if what == breach),
        "{later:?}"
    );
}

/// A driver that waits on the clock makes no offer and takes no turn. The client's bound holds
/// its reads of the clock as well, so the case of such a driver ends where its reads alone pass
/// the bound.
#[test]
#[should_panic(expected = "offers, turns and clock reads")]
fn control_a_clock_read_past_the_client_s_bound_with_no_offer_and_no_turn_fails_the_case() {
    let client = Keeping::default();
    for _ in 0..=CALLS {
        client.now_us();
    }
}

/// A client's name of what asks the run to stop ends the run ahead of the next turn. The rig
/// names itself from its third turn on, and the run stops with that name, in the driver's
/// sentence for it, behind three turns of the rig and no fourth. The file holds the load's
/// opening line as its one phase line and neither last line. Behind that line stand the rows
/// of the nine fills that had ended, by the keys of the tape's first nine fills in the tape's
/// order, and no row of the three fills that the rig held admitted at the stop. A driver that
/// asked behind a phase alone, that took the turn it had asked ahead of, that wrote a last
/// line, that left the ended rows out behind this stop or that wrote a row for a request in
/// flight fails.
#[test]
fn a_client_s_name_of_what_asks_the_run_to_stop_ends_the_run_ahead_of_the_next_turn() {
    let case = Case::new();
    let mut rig = Rig::default();
    rig.asks = Some(3);
    let mut file = Vec::new();
    let ended = drive(&mut rig, &case.tape, false, None, &mut file);
    let said = ended.as_ref().map_err(ToString::to_string);
    assert_eq!(said, Err("the run was asked to stop: the rig".to_owned()));
    assert!(matches!(ended, Err(Stop::Asked("the rig"))), "{ended:?}");
    assert_eq!(rig.turns().len(), 3);
    let file = String::from_utf8(file).expect("the samples file is UTF-8");
    let opens = |line: &&str, opening: &str| line.starts_with(opening);
    let phases: Vec<&str> = (file.lines())
        .filter(|line| opens(line, "{\"phase\":"))
        .collect();
    assert!(
        matches!(phases[..], [load] if load.starts_with("{\"phase\":\"load\",\"begin_us\":")),
        "{phases:?}"
    );
    let last = file.lines().last().expect("the file holds a line");
    assert!(
        !opens(&last, "{\"closed\":") && !opens(&last, "{\"failed\":"),
        "{last}"
    );
    // The rig admitted the tape's first twelve fills, and the last three were in flight.
    let admitted: Vec<u64> = rig.admissions.iter().map(|(_, key, _)| *key).collect();
    let planned: Vec<u64> = case.load.iter().map(|asked| asked.key).collect();
    assert_eq!(admitted, planned[..12]);
    let read = File::read(&file);
    let written: Vec<u64> = (read.span("load").rows.iter()).map(|row| row.key).collect();
    assert_eq!(written, planned[..9]);
    let in_flight = planned[9..12].iter().any(|key| written.contains(key));
    assert!(!in_flight, "{written:?}");
}
