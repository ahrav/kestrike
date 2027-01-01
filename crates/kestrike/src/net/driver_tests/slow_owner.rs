//! One link case that holds the session policy against an owner that is slow and healthy: the openings the driver starts over a slow span, the requests its READYs end, and the end of the openings once the owner answers in time again.
//!
//! The owner runs every round and answers handshake frames in their delivery round. Get replies arrive within the request's wait before and after the slow span. During the span, the simulated link delays get replies beyond both the wait and the silence floor. Each caller submits its next get as soon as the previous one ends.
//!
//! The link applies one [`Effect::Delay`] rule per frame kind in [`ANSWERS`]. CHALLENGE and READY pass through immediately. Before each slow-span round, the case sets the delay to [`BASE_ROUNDS`] plus [`PER_HELD_ROUNDS`] per answer the link still holds. A held DATA frame retains the device reference to its chunk, so the owner's draining record of its GET counts against the peer's request-slot share even after the slow span ends; a held ERROR or PARKED frame carries no chunk and keeps no reference. While that share is full, the owner refuses new GETs from the peer with `RequestPressure`.
//!
//! - Each opening must start at least `max(WAIT_US, silence_floor)` after the preceding READY. This gap limits the slow span to `ceil(SLOW_US / gap)` openings.
//! - The last opening must start at most [`HEAL_US`] after the end of the first request completed after the slow span, and every request submitted from that bound on must complete.

use std::ops::Range;

use crate::net::client::SessionState;
use crate::net::driver::{OperationId, Outcome, Request, Taken};
use crate::net::frame::{Kind, Status};
use crate::net::owner_tests::{key, payload};
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};

use super::{OPEN_US, POLICY, ROUND_US, Scene, scene_with, slot_zero};

/// The seed of the case's one scene.
const SEED: u64 = 0x510F;

/// Each caller gets a key of its own, holds one get at a time and asks again at once when its get ends.
const CALLERS: usize = 2;

/// The request deadline and the engine wait both expire this long after submission, before the fixtures' fetch ladder ends.
const WAIT_US: u64 = 8_000;

/// The span ahead of the slow one, in which the owner answers in time.
const HEALTHY_US: u64 = 20_000;

/// Seven and a half waits, so several openings fit the slow span.
const SLOW_US: u64 = 60_000;

/// The delay of an answer in the slow span, in rounds, where the link holds no other: longer than the wait and the floor.
const BASE_ROUNDS: u64 = 100;

/// The rounds each answer the link holds adds to that delay, so the requests asked again add to it.
const PER_HELD_ROUNDS: u64 = 2;

/// The specification's bound of a heal: the floor plus twice the opening time behind the end of the request that showed it.
const HEAL_US: u64 = POLICY.silence_floor_us + 2 * OPEN_US;

/// The span the case runs behind the slow one.
const HEALED_US: u64 = 2 * HEAL_US;

/// The length of each caller's stored object, one fragment.
const STORED_LEN: usize = 100;

/// The kinds of an owner's frames that answer a get; the link delays these and passes every other at once.
const ANSWERS: [Kind; 3] = [Kind::Data, Kind::Error, Kind::Parked];

/// One caller's request as it ended: its times, its terminal's outcome and status, and whether its bytes were the caller's stored object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ended {
    caller: usize,
    submitted_us: u64,
    decided_us: u64,
    outcome: Outcome,
    status: Option<Status>,
    matches_stored: bool,
}

impl Ended {
    fn answered(&self) -> bool {
        self.outcome == Outcome::Complete && self.matches_stored
    }

    fn waited(&self) -> bool {
        self.outcome == Outcome::Expired && self.decided_us == self.submitted_us + WAIT_US
    }

    fn by_ready(&self) -> bool {
        self.outcome == Outcome::Failed && self.status == Some(Status::SessionMismatch)
    }

    fn refused(&self) -> bool {
        self.outcome == Outcome::Pressure && self.status == Some(Status::RequestPressure)
    }
}

/// What the case read of one run: the slow span, the turns in which the peer row's session began an opening and counted an activation, the HELLOs the scene saw, every ended request, and the link's and the engine's counts.
struct Seen {
    slow: Range<u64>,
    until_us: u64,
    opened: Vec<u64>,
    activated: Vec<u64>,
    hellos: Vec<u64>,
    ended: Vec<Ended>,
    longest_rounds: u64,
    delayed: u64,
    full: u64,
    standing: usize,
    session_ended: u64,
}

impl Seen {
    fn openings(&self) -> usize {
        let opened = self.opened.iter();
        opened.filter(|at| self.slow.contains(at)).count()
    }

    fn ended_by_ready(&self) -> usize {
        let ended = self.ended.iter().filter(|ended| ended.by_ready());
        ended
            .filter(|ended| self.slow.contains(&ended.decided_us))
            .count()
    }

    fn healed_us(&self) -> Option<u64> {
        let answered = self.ended.iter().filter(|ended| ended.answered());
        answered
            .map(|ended| ended.decided_us)
            .find(|at| *at >= self.slow.end)
    }
}

/// The answers the link holds toward the driver that are not yet due.
fn held(scene: &Scene<'_, '_>) -> u64 {
    let net = scene.net.borrow();
    (net.pending(0) - net.receivable(0)) as u64
}

/// Sets the link's delay of every answering kind to `rounds`.
fn answer_late(scene: &Scene<'_, '_>, rounds: u64) {
    let late = |kind| Rule::new(Selector::Kind(kind), Effect::Delay(rounds));
    let chain = Chain::new(ANSWERS.map(late).to_vec(), &[], &MANIFEST);
    (scene.net.borrow_mut()).set_rules(chain.expect("a chain within the manifest"));
}

/// The state and the activation count of the one endpoint's session, as the driver's peer row reads them.
fn session(scene: &Scene<'_, '_>) -> (SessionState, u64) {
    let row = scene.driver.peers().next().expect("the one endpoint's row");
    (row.session.state, row.session.activations)
}

/// Runs the three spans, healthy, slow and healthy again, with each caller asking again as its get ends, and returns what the rounds showed. The rounds end once every get has ended, and a get that stands with no terminal behind the turn at its deadline fails the case there, since no later round would end it.
fn a_slow_healthy_owner() -> Seen {
    let keys: [[u8; 32]; CALLERS] = std::array::from_fn(|at| key(1 + at as u8));
    let stored: [Vec<u8>; CALLERS] = std::array::from_fn(|at| payload(STORED_LEN, 40 + at as u64));
    let published: Vec<([u8; 32], usize, &[u8])> = (keys.iter().zip(&stored))
        .map(|(key, stored)| (*key, 0, stored.as_slice()))
        .collect();
    let mut seen = None;
    scene_with(SEED, slot_zero, &published, |mut scene| {
        scene.open(1);
        let first_hellos = scene.hellos.len();
        let slow_from = scene.now() + HEALTHY_US;
        let slow = slow_from..slow_from + SLOW_US;
        let until_us = slow.end + HEALED_US;
        let mut left = Seen {
            slow: slow.clone(),
            until_us,
            opened: Vec::new(),
            activated: Vec::new(),
            hellos: Vec::new(),
            ended: Vec::new(),
            longest_rounds: 0,
            delayed: 0,
            full: 0,
            standing: 0,
            session_ended: 0,
        };
        let mut holds: [Option<(OperationId, u64)>; CALLERS] = [None; CALLERS];
        let (mut state, mut activations) = session(&scene);
        while scene.now() < until_us || holds.iter().any(Option::is_some) {
            let now = scene.now();
            let rounds = if slow.contains(&now) {
                BASE_ROUNDS + PER_HELD_ROUNDS * held(&scene)
            } else {
                0
            };
            left.longest_rounds = left.longest_rounds.max(rounds);
            answer_late(&scene, rounds);
            for (at, hold) in holds.iter_mut().enumerate() {
                if hold.is_none() && now < until_us {
                    let id = scene.submit(keys[at], Request::Get, &[], WAIT_US);
                    *hold = Some((id, now));
                }
            }
            scene.round();
            let (next, count) = session(&scene);
            if next == SessionState::Opening && state != SessionState::Opening {
                left.opened.push(now);
            }
            if count > activations {
                left.activated.push(now);
            }
            (state, activations) = (next, count);
            for (at, hold) in holds.iter_mut().enumerate() {
                let Some((id, submitted_us)) = *hold else {
                    continue;
                };
                if let Taken::Done(terminal) = scene.take(id) {
                    left.ended.push(Ended {
                        caller: at,
                        submitted_us,
                        decided_us: terminal.decided_us,
                        outcome: terminal.outcome,
                        status: terminal.status,
                        matches_stored: terminal.bytes() == stored[at].as_slice(),
                    });
                    *hold = None;
                } else {
                    assert!(
                        now < submitted_us + WAIT_US,
                        "caller {at}'s get of {submitted_us} has no terminal behind the turn at {now}, the first at or after its deadline"
                    );
                }
            }
        }
        scene.drain();
        left.hellos = scene.hellos[first_hellos..].to_vec();
        let toward_driver = scene.net.borrow().report(0);
        (left.delayed, left.full) = (toward_driver.delayed, toward_driver.full);
        left.standing = scene.net.borrow().pending(0);
        left.session_ended = scene.driver.counters().fetch.outcomes.session_ended;
        seen = Some(left);
    });
    seen.expect("the scene ran")
}

/// Over the slow span the driver starts at most one opening a wait, each behind a request that ended in silence; once the owner answers in time the openings stop inside the heal's bound and every caller's requests complete. Each premise is asserted by name ahead of the bounds, and each message names the count of requests that a READY ended over the span.
#[test]
fn a_slow_healthy_owner_is_opened_at_most_once_a_wait_and_the_openings_stop_once_it_answers_in_time()
 {
    let gap_us = WAIT_US.max(POLICY.silence_floor_us);
    assert!(
        BASE_ROUNDS * ROUND_US > gap_us,
        "premise: the link holds an answer of the slow span longer than the wait and the floor"
    );
    let seen = a_slow_healthy_owner();
    let (openings, ended_by_ready) = (seen.openings(), seen.ended_by_ready());
    let slow = &seen.slow;
    let each_caller = |ended: &[&Ended]| {
        (0..CALLERS).all(|caller| ended.iter().any(|ended| ended.caller == caller))
    };
    let strange: Vec<&Ended> = (seen.ended.iter())
        .filter(|e| !(e.answered() || e.waited() || e.by_ready() || e.refused()))
        .collect();
    assert!(
        strange.is_empty(),
        "premise: each request ends by a reply of the owner, at its deadline or by a READY: {strange:?}"
    );
    let ahead: Vec<&Ended> = (seen.ended.iter())
        .filter(|ended| ended.decided_us <= slow.start)
        .collect();
    assert!(
        each_caller(&ahead)
            && ahead.iter().all(|ended| ended.answered())
            && seen.opened.iter().all(|at| *at >= slow.start),
        "premise: ahead of the slow span the owner answers each caller's gets in time and the driver opens nothing"
    );
    let inside: Vec<&Ended> = (seen.ended.iter())
        .filter(|ended| ended.submitted_us >= slow.start && ended.decided_us < slow.end)
        .collect();
    assert!(
        inside.iter().all(|e| e.waited() || e.by_ready()),
        "premise: each request of the slow span ends at its deadline or by a READY, ahead of its answer"
    );
    assert!(
        openings >= 1 && ended_by_ready >= 1,
        "premise: over the slow span the driver started {openings} openings and READYs ended {ended_by_ready} requests, at least one of each"
    );
    assert!(
        seen.delayed > 0 && seen.longest_rounds > BASE_ROUNDS,
        "premise: the link held {} answers back, the longest for {} rounds, longer than {BASE_ROUNDS} where it held others",
        seen.delayed,
        seen.longest_rounds
    );
    assert_eq!(
        (seen.full, seen.standing),
        (0, 0),
        "premise: the link refused no datagram of the owner's and delivered each answer it held"
    );
    let prompt =
        |(opened, activated): (&u64, &u64)| opened < activated && activated - opened <= OPEN_US;
    assert!(
        seen.opened.len() == seen.activated.len()
            && seen.opened.iter().zip(&seen.activated).all(prompt),
        "premise: the owner completes every handshake inside its opening: opened at {:?}, activated at {:?}",
        seen.opened,
        seen.activated
    );
    let sent: Vec<u64> = seen.opened.iter().map(|at| at + ROUND_US).collect();
    assert_eq!(
        seen.hellos, sent,
        "premise: each opening sends one HELLO, in the turn behind the one that starts it"
    );
    let by_ready: Vec<&Ended> = seen.ended.iter().filter(|e| e.by_ready()).collect();
    assert!(
        by_ready.len() as u64 == seen.session_ended
            && (by_ready.iter()).all(|ended| seen.activated.contains(&ended.decided_us)),
        "premise: the engine ended {} gets with their session, each in a turn that took an activating READY: {by_ready:?}",
        seen.session_ended
    );
    let unanswered = |at: &u64| {
        let mut waited = seen.ended.iter().filter(|ended| ended.waited());
        waited.any(|ended| ended.decided_us == *at)
    };
    assert!(
        seen.opened.iter().all(unanswered),
        "premise: silence starts each opening, in the turn that ends a request at its deadline: {:?}",
        seen.opened
    );
    for (activated, next) in seen.activated.iter().zip(seen.opened.iter().skip(1)) {
        assert!(
            *next >= activated + gap_us,
            "an opening started at {next}, sooner than {gap_us} microseconds after the READY at {activated}. Silence opens a session only for a request admitted under the generation that READY started, the floor after its admission and no sooner than its end, {WAIT_US} microseconds after its admission"
        );
    }
    let bound = SLOW_US.div_ceil(gap_us) as usize;
    assert!(
        openings <= bound,
        "over the slow span the driver started {openings} openings, above the {bound} that a span of {SLOW_US} microseconds holds of openings {gap_us} microseconds apart, and READYs ended {ended_by_ready} requests"
    );
    let counts = format!(
        "over the slow span the driver started {openings} openings and READYs ended {ended_by_ready} requests"
    );
    let Some(healed_us) = seen.healed_us() else {
        panic!("behind the slow span the owner answers no request in time; {counts}");
    };
    let serves_us = healed_us + HEAL_US;
    assert!(
        seen.until_us >= serves_us + WAIT_US,
        "premise: the rounds reach one wait past the heal's bound"
    );
    let last_us = seen.opened.last().copied().unwrap_or(0);
    assert!(
        last_us <= serves_us,
        "the last opening started at {last_us}, later than {HEAL_US} microseconds after {healed_us}, the end of the first request the owner answered in time; {counts}"
    );
    let served: Vec<&Ended> = (seen.ended.iter())
        .filter(|ended| ended.submitted_us >= serves_us)
        .collect();
    assert!(
        each_caller(&served) && served.iter().all(|ended| ended.answered()),
        "each caller's requests complete from {serves_us} on, {HEAL_US} microseconds after the end of the first request the owner answered in time; {counts}"
    );
}
