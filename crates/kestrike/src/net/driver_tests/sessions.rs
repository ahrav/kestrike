//! The session policy of the request driver: its decision against its table, the two link cases of its bounds, and the histories in which the driver serves again after an owner is relaunched in place.
//!
//! No case here opens a session: the driver's policy makes every opening, the first at its first turn. An owner is relaunched in place by [`Scene::kill`] and [`Scene::launch`]: the standing owner stops, and a new one starts at the same address from a boot nonce of its own, over a storage of its own, holding no session.

use crate::net::client::{ClientConfig, SessionState};
use crate::net::driver::{
    Action, Bounds, DriverConfig, DriverError, Outcome, Plant, Record, Request, SessionPolicy,
    Signal, Standing, decide,
};
use crate::net::frame::Kind;
use crate::net::link::Faults;
use crate::net::owner_tests::{client_config, key, payload};
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::storage::{CacheVersion, EngineBudget};

use super::{OPEN_US, POLICY, ROUND_US, Scene, config, plant, refusal, scene_built, slot_zero};

/// The time of every row of the decision's table.
const NOW: u64 = 1_000_000;

/// What a row of the decision's table gives, in terms of the row's record and of [`NOW`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    /// The record as it was, and no action.
    Same,
    /// An opening in flight from now, which the driver opens.
    Open,
    /// An opening in flight from now, which the engine holds already.
    Adopt,
    /// Down for the backoff of `k`, with `k` one more: a failed opening, which the driver ends where `abandon`.
    Fail { abandon: bool },
    /// Down for the backoff of `k`, with `k` as it was.
    Backoff,
    /// Up under the next generation, with `k` zero and no silence deadline.
    Activate,
    /// Up with this silence deadline.
    Silence(Option<u64>),
}

/// The standings of the table's rows: down with its next-open time come and still ahead; an opening one microsecond short of twice the opening time and at it; up with no silence deadline, with one ahead and with one come.
const STANDINGS: [Standing; 7] = [
    Standing::Down { next_open_us: NOW },
    Standing::Down {
        next_open_us: NOW + 1,
    },
    Standing::Opening {
        began_us: NOW - 2 * OPEN_US + 1,
    },
    Standing::Opening {
        began_us: NOW - 2 * OPEN_US,
    },
    Standing::Up { silence_us: None },
    Standing::Up {
        silence_us: Some(NOW + 1),
    },
    Standing::Up {
        silence_us: Some(NOW),
    },
];

/// The signals of the table's columns. The first silent request was admitted 5 ms before [`NOW`], so its deadline, one floor on, lies 2 ms back; the second was admitted at [`NOW`], so its deadline lies one floor ahead.
const SIGNALS: [Signal; 9] = [
    Signal::Tick,
    Signal::Activated,
    Signal::Failed,
    Signal::Reopened,
    Signal::Lost,
    Signal::Unrouted,
    Signal::Silent {
        admitted_us: NOW - 5_000,
    },
    Signal::Silent { admitted_us: NOW },
    Signal::Heard,
];

/// The decision's table, a row for each of [`STANDINGS`] and a column for each of [`SIGNALS`], written from the rule: the driver opens from down at its next-open time and from up at its silence deadline, on a lost session at once, and never on an `Unrouted` refusal, which backs off; one opening stands at a time and ends failed at twice the opening time; an activating READY starts the next generation; the earliest silent admission sets the silence deadline and a datagram clears it.
const TABLE: [[Row; 9]; 7] = {
    use Row::{Activate, Adopt, Backoff, Open, Same, Silence};
    let (failed, abandoned) = (Row::Fail { abandon: false }, Row::Fail { abandon: true });
    let (early, late) = (Silence(Some(NOW - 2_000)), Silence(Some(NOW + 3_000)));
    let cleared = Silence(None);
    [
        [Open, Activate, Same, Adopt, Same, Same, Same, Same, Same],
        [Same, Activate, Same, Adopt, Same, Same, Same, Same, Same],
        [Same, Activate, failed, Same, Same, Same, Same, Same, Same],
        [
            abandoned, Activate, failed, Same, Same, Same, Same, Same, Same,
        ],
        [
            Same, Activate, Same, Adopt, Open, Backoff, early, late, Same,
        ],
        [
            Same, Activate, Same, Adopt, Open, Backoff, early, Same, cleared,
        ],
        [
            Open, Activate, Same, Adopt, Open, Backoff, early, Same, cleared,
        ],
    ]
};

/// The bounds the fixtures' client gives `policy`.
fn bounds(policy: SessionPolicy) -> Bounds {
    Bounds::new(policy, &client_config(0)).expect("a policy inside its bounds")
}

/// Checks the decision against every row and column of [`TABLE`] at [`NOW`] under [`POLICY`], from a record of generation 7 behind one failed opening, whose backoff is two opening times.
fn the_table_holds() {
    let bounds = bounds(POLICY);
    let opening = Standing::Opening { began_us: NOW };
    let backed_off = Standing::Down {
        next_open_us: NOW + 2 * OPEN_US,
    };
    for (standing, row) in STANDINGS.into_iter().zip(TABLE) {
        let record = Record {
            generation: 7,
            failed: 1,
            standing,
        };
        let stand = |standing| Record { standing, ..record };
        for (signal, cell) in SIGNALS.into_iter().zip(row) {
            let expected = match cell {
                Row::Same => (record, None),
                Row::Open => (stand(opening), Some(Action::Open)),
                Row::Adopt => (stand(opening), None),
                Row::Fail { abandon } => {
                    let failed = Record {
                        failed: 2,
                        ..stand(backed_off)
                    };
                    (failed, abandon.then_some(Action::Abandon))
                }
                Row::Backoff => (stand(backed_off), None),
                Row::Activate => {
                    let activated = Record {
                        generation: 8,
                        failed: 0,
                        standing: Standing::Up { silence_us: None },
                    };
                    (activated, None)
                }
                Row::Silence(silence_us) => (stand(Standing::Up { silence_us }), None),
            };
            assert_eq!(
                decide(&bounds, record, signal, NOW),
                expected,
                "the decision left its table at {standing:?} on {signal:?}"
            );
        }
    }
}

/// The next-open time and the count of failed openings that an opening failed at `now_us` leaves behind `failed` earlier ones, under a backoff ceiling of `ceiling_us`.
fn backed_off(ceiling_us: u64, failed: u32, now_us: u64) -> (u64, u32) {
    let policy = SessionPolicy {
        backoff_ceiling_us: ceiling_us,
        ..POLICY
    };
    let record = Record {
        generation: 0,
        failed,
        standing: Standing::Opening { began_us: now_us },
    };
    let (next, action) = decide(&bounds(policy), record, Signal::Failed, now_us);
    assert_eq!(action, None, "a failed opening asks nothing of the engine");
    let Standing::Down { next_open_us } = next.standing else {
        panic!("a failed opening leaves the record down: {next:?}");
    };
    (next_open_us, next.failed)
}

/// The decision follows its table over every standing and every signal ([`the_table_holds`]), and its backoff holds its formula at the ends of its range: behind failed opening `k` the next opening waits the opening time doubled `k` times, or the ceiling where that is less or the doubling passes 64 bits, and the next-open time and the count stop at the ends of their types.
#[test]
fn the_decision_follows_its_table_and_backs_off_without_overflow() {
    the_table_holds();
    let ceiling = POLICY.backoff_ceiling_us;
    let behind = [
        (0, OPEN_US),
        (1, 2 * OPEN_US),
        (2, ceiling),
        (3, ceiling),
        (64, ceiling),
        (u32::MAX, ceiling),
    ];
    for (failed, waits) in behind {
        assert_eq!(
            backed_off(ceiling, failed, NOW),
            (NOW + waits, failed.saturating_add(1)),
            "behind failed opening {failed}"
        );
    }
    // The opening time holds 15 bits, so 49 doublings are the last that 64 bits hold.
    let unbounded = [(49, OPEN_US << 49), (50, u64::MAX), (64, u64::MAX)];
    for (failed, waits) in unbounded {
        assert_eq!(
            backed_off(u64::MAX, failed, 0).0,
            waits,
            "{failed} doublings"
        );
    }
    let late = backed_off(ceiling, 0, u64::MAX - 1).0;
    assert_eq!(
        late,
        u64::MAX,
        "a next-open time stops at the end of its type"
    );
}

/// The control of the table: with the decision's row for a withheld route taken out, so an `Unrouted` refusal changes nothing, the check fails at that row.
#[test]
#[should_panic(expected = "the decision left its table at Up { silence_us: None } on Unrouted")]
fn negative_control_a_decision_without_its_row_for_a_withheld_route_leaves_its_table() {
    let _planted = plant(Plant::WithheldRowRemoved);
    the_table_holds();
}

/// The policy's two values are refused at their bounds with a typed error, and a refused build leaves the budget as it was and draws no nonce ([`refusal`]). The ceiling stands at or above the opening time, five bootstrap frames of the fixtures' client 5 ms apart, and is refused where that time passes 64 bits; it is judged ahead of the floor. The floor stands at or above the larger retry interval, whichever of fetch and upload holds it.
#[test]
fn the_policys_two_values_are_refused_at_their_bounds() {
    let timing = client_config(0);
    let built = |ceiling, floor, client| {
        let policy = SessionPolicy {
            backoff_ceiling_us: ceiling,
            silence_floor_us: floor,
        };
        let config = DriverConfig {
            client,
            policy,
            ..config()
        };
        refusal(config, &mut EngineBudget::new(1 << 24))
    };
    let (ceiling, floor) = (DriverError::BackoffCeiling, DriverError::SilenceFloor);
    assert_eq!(built(OPEN_US, 3_000, timing), None, "both at their bounds");
    assert_eq!(built(OPEN_US - 1, 3_000, timing), Some(ceiling));
    assert_eq!(built(OPEN_US, 2_999, timing), Some(floor));
    assert_eq!(built(OPEN_US - 1, 2_999, timing), Some(ceiling));
    // Five frames a fifth of `u64::MAX` apart give an opening time of `u64::MAX`; one microsecond more passes it.
    let fifth = u64::MAX / 5;
    let apart = |bootstrap_retry_us| ClientConfig {
        bootstrap_retry_us,
        ..timing
    };
    assert_eq!(built(u64::MAX, 3_000, apart(fifth)), None);
    assert_eq!(built(u64::MAX - 1, 3_000, apart(fifth)), Some(ceiling));
    assert_eq!(built(u64::MAX, 3_000, apart(fifth + 1)), Some(ceiling));
    let (mut slow_fetch, mut slow_upload) = (timing, timing);
    slow_fetch.fetch.retry_us = 4_000;
    slow_upload.upload.retry_us = 4_000;
    for client in [slow_fetch, slow_upload] {
        assert_eq!(built(OPEN_US, 3_999, client), Some(floor));
        assert_eq!(built(OPEN_US, 4_000, client), None);
    }
}

/// What stalls an opening so that no bound of the engine ends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stall {
    /// The peer answers every HELLO and declines every CONFIRM: the link drops each CONFIRM, so the peer sees none.
    ConfirmDeclined,
    /// The port refuses every send.
    PortRefuses,
}

/// What a driver's openings under a stall left: the times at which the engine's state became `Opening`, the times at which it left it, and the times at which a HELLO left.
struct Stalled {
    opened: Vec<u64>,
    ended: Vec<u64>,
    hellos: Vec<u64>,
}

/// Turns a driver under `stall` from its first turn for `rounds` rounds. No session opens, and in every round the engine's count of bootstrap frames since the opening began or its last CHALLENGE was accepted stands within the engine's resend budget, so the engine's own bound ends no opening here.
fn stalled(stall: Stall, rounds: u64) -> Stalled {
    let (mut opened, mut ended, mut hellos) = (Vec::new(), Vec::new(), Vec::new());
    scene_built(0xC0F, slot_zero, &[], (POLICY, 0), |mut scene| {
        match stall {
            Stall::ConfirmDeclined => {
                let declined = Rule::new(Selector::Kind(Kind::Confirm), Effect::Drop);
                let chain = Chain::new(vec![declined], &[], &MANIFEST);
                (scene.net.borrow_mut()).set_rules(chain.expect("a chain within the manifest"));
            }
            Stall::PortRefuses => {
                let refusing = Faults {
                    would_block: 100,
                    ..Default::default()
                };
                scene.net.borrow_mut().set_faults(1, refusing);
            }
        }
        let budget = u64::from(client_config(0).bootstrap_attempts);
        let mut opening = false;
        for _ in 0..rounds {
            let now = scene.now();
            scene.round();
            let client = scene.driver.client();
            assert_ne!(client.state(), SessionState::Active, "under {stall:?}");
            assert!(
                client.bootstrap_sent() <= budget,
                "premise: the engine's resends are never spent under {stall:?}"
            );
            if (client.state() == SessionState::Opening) != opening {
                opening = !opening;
                if opening { &mut opened } else { &mut ended }.push(now);
            }
        }
        hellos.clone_from(&scene.hellos);
    });
    Stalled {
        opened,
        ended,
        hellos,
    }
}

/// A peer that answers every HELLO and declines every CONFIRM never lets the engine's own bound end an opening, since each accepted CHALLENGE gives the handshake its resends anew, and neither does a port that refuses every send, since a refused send spends no resend. The policy abandons each such opening at twice the opening time, and the next waits the backoff of the failed openings before it: one opening time, two, then the ceiling of four. From an abandonment to the next opening the engine's state stays `Failed`: no reply to a frame of the abandoned opening reopens it.
#[test]
fn an_opening_no_bound_of_the_engine_ends_is_abandoned_at_twice_the_opening_time() {
    let open = OPEN_US;
    for stall in [Stall::ConfirmDeclined, Stall::PortRefuses] {
        let run = stalled(stall, 16 * open / ROUND_US);
        assert_eq!(
            (run.opened, run.ended),
            (
                vec![0, 3 * open, 7 * open, 13 * open],
                vec![2 * open, 5 * open, 9 * open, 15 * open]
            ),
            "an opening under {stall:?} ends at twice the opening time, and the next waits its backoff"
        );
        // A declining peer's CHALLENGE brings three CONFIRMs, a retry interval apart, before the next HELLO; a refusing port lets no HELLO out.
        let answered = (run.hellos.get(1)).is_some_and(|second| *second > 3 * 5_000);
        assert_eq!(
            answered,
            stall == Stall::ConfirmDeclined,
            "{:?}",
            run.hellos
        );
        assert_eq!(run.hellos.is_empty(), stall == Stall::PortRefuses);
    }
}

/// A put of `len` bytes of seed `seed` at version 1.
fn put_of(len: usize, seed: u64) -> (Request, Vec<u8>) {
    let put = Request::Put {
        version: CacheVersion(1),
        metadata_len: 0,
        body_len: len as u32,
        ttl_ms: 60_000,
    };
    (put, payload(len, seed))
}

/// A put of 200,000 bytes whose owner stalls for fifteen rounds while its frames are in flight, and under it a get whose wait ends inside the stall, three rounds after its admission, with its first GET frame taken and no datagram since: the get sets the silence deadline one floor past its admission, and the owner's first datagram behind the stall, seven rounds on, clears it. Requires the put `Published`, no session beside the first, and no HELLO beside the first's.
fn a_short_wait_ends_under_a_long_put() {
    let (put, sent) = put_of(200_000, 11);
    scene_built(0x10AD, slot_zero, &[], (POLICY, 0), |mut scene| {
        scene.open(1);
        let long = scene.submit(key(2), put, &sent, 5_000_000);
        for _ in 0..4 {
            scene.round();
        }
        scene.silent = true;
        for _ in 0..5 {
            scene.round();
        }
        let short = scene.submit(key(1), Request::Get, &[], 3 * ROUND_US);
        let waited = scene.end(short, 4);
        let timed_out = scene.driver.counters().fetch.outcomes.timed_out;
        assert_eq!(
            (waited.outcome, timed_out),
            (Outcome::Expired, 1),
            "premise: the engine's wait ended the get"
        );
        let silence = scene.driver.record().standing;
        assert!(
            matches!(
                silence,
                Standing::Up {
                    silence_us: Some(_)
                }
            ),
            "premise: the get set the silence deadline: {silence:?}"
        );
        for _ in 0..6 {
            scene.round();
        }
        scene.silent = false;
        let outcome = scene.end(long, 5_000).outcome;
        assert_eq!(
            outcome,
            Outcome::Published,
            "the long put ended {outcome:?}"
        );
        scene.drain();
        assert_eq!(
            (scene.driver.session_generation(), scene.hellos.len()),
            (1, 1),
            "no session opened behind the first"
        );
        let cleared = Standing::Up { silence_us: None };
        assert_eq!(scene.driver.record().standing, cleared);
    });
}

/// A request's wait that ends while a healthy owner is slow opens no session: the owner is heard again inside the silence floor, and the put under way ends `Published` under the session it began in.
#[test]
fn a_short_wait_under_a_long_healthy_put_opens_nothing() {
    a_short_wait_ends_under_a_long_put();
}

/// The control of the short wait: at a zero floor the silence opens a session at once, whose READY replaces the session the long put runs under, and the put ends `Unknown`.
#[test]
#[should_panic(expected = "the long put ended Unknown")]
fn negative_control_at_a_zero_floor_the_long_put_ends_unknown() {
    let _planted = plant(Plant::ZeroFloor);
    a_short_wait_ends_under_a_long_put();
}

/// The time at which each HELLO train among `hellos` began: the first HELLO, and each one more than a bootstrap retry interval behind the HELLO before it.
fn trains(hellos: &[u64]) -> Vec<u64> {
    let retry_us = client_config(0).bootstrap_retry_us;
    let begins = |at: &usize| *at == 0 || hellos[*at] - hellos[*at - 1] > retry_us;
    let begun = (0..hellos.len()).filter(begins);
    begun.map(|at| hellos[at]).collect()
}

/// Serves under the standing session: a put of 20,000 bytes of seed `name` under key `name` ends `Published`, and, unless `puts_alone`, its get returns the bytes.
fn serve(scene: &mut Scene<'_, '_>, name: u8, puts_alone: bool) {
    let (put, sent) = put_of(20_000, u64::from(name));
    let id = scene.submit(key(name), put, &sent, 400_000);
    let published = scene.end(id, 4_000);
    assert_eq!(published.outcome, Outcome::Published, "put {name}");
    if !puts_alone {
        let id = scene.submit(key(name), Request::Get, &[], 400_000);
        let got = scene.end(id, 4_000);
        assert_eq!(got.outcome, Outcome::Complete, "get {name}");
        assert!(
            got.bytes() == sent.as_slice(),
            "get {name} returns the put's bytes"
        );
    }
}

/// One owner relaunch in place, through to the session behind it. The owner is killed, and its successor launches at once where `failed` is zero. The first request behind the kill, a put where `puts_alone` and else a get, waits `wait_us` and ends at its deadline with its frames taken and no datagram since its admission: in silence. That silence starts one HELLO train, at the later of the round behind the request's end and one floor past its admission; no HELLO leaves before it. Where `failed` is above zero the owner stays away while that many openings fail, each a train of the engine's five HELLOs a retry interval apart, and launches inside the backoff behind the last. The next opening brings the next session generation. Returns when each HELLO train began, counted from the first.
fn relaunch(scene: &mut Scene<'_, '_>, puts_alone: bool, wait_us: u64, failed: u32) -> Vec<u64> {
    let timing = client_config(0);
    scene.kill();
    if failed == 0 {
        scene.launch();
    }
    let before = (scene.hellos.len(), scene.driver.session_generation());
    let (timed_out, begun) = (
        scene.driver.counters().fetch.outcomes.timed_out,
        scene.begins.len(),
    );
    let admitted_us = scene.now();
    let (put, sent) = put_of(20_000, 99);
    let first = if puts_alone {
        scene.submit(key(99), put, &sent, wait_us)
    } else {
        scene.submit(key(99), Request::Get, &[], wait_us)
    };
    let ended = scene.end(first, wait_us / ROUND_US + 1);
    assert_eq!(
        (ended.outcome, ended.admitted_us, ended.decided_us),
        (Outcome::Expired, Some(admitted_us), admitted_us + wait_us),
        "premise: the first request behind the kill ends at its deadline"
    );
    // The engine ended the get by its own wait, and a send call was offered the put's BEGIN.
    let sent_once = (
        scene.driver.counters().fetch.outcomes.timed_out - timed_out,
        scene.begins.len() - begun,
    );
    assert_eq!(sent_once, (u64::from(!puts_alone), usize::from(puts_alone)));
    let opens_us = (ended.decided_us + ROUND_US).max(admitted_us + POLICY.silence_floor_us);
    while scene.now() <= opens_us {
        scene.round();
    }
    let left = &scene.hellos[before.0..];
    assert!(
        !left.is_empty(),
        "no HELLO train left behind the request that ended in silence"
    );
    assert_eq!(left, [opens_us], "the train leaves at the silence deadline");
    // Each failed opening is one train; the owner launches a round behind the last failure, inside its backoff.
    let mut opening_us = opens_us;
    for behind in 0..failed {
        while scene.now() <= opening_us + OPEN_US {
            scene.round();
        }
        let state = scene.driver.client().state();
        assert_eq!(state, SessionState::Failed, "opening {behind} failed");
        let train: Vec<u64> = (0..=u64::from(timing.bootstrap_attempts))
            .map(|resend| opening_us + resend * timing.bootstrap_retry_us)
            .collect();
        let hellos = &scene.hellos[scene.hellos.len() - train.len()..];
        assert_eq!(hellos, train, "one HELLO train left for opening {behind}");
        opening_us += OPEN_US + (OPEN_US << behind).min(POLICY.backoff_ceiling_us);
    }
    if failed > 0 {
        scene.launch();
    }
    scene.open(before.1 + 1);
    let begun = trains(&scene.hellos[before.0..]);
    if failed == 0 {
        assert_eq!(
            scene.hellos.len(),
            before.0 + 1,
            "one HELLO opened the session"
        );
    }
    begun.into_iter().map(|train| train - opens_us).collect()
}

/// The history of two owner relaunches in place, with a get first behind each kill, or with puts alone. The driver serves; the owner is killed and stays away for two failed openings; the driver serves under the second session generation; the owner is killed again and stays away for one failed opening; the driver serves under the third. The first relaunch's request waits longer than the silence floor, so its train leaves a round behind its end; the second's waits less, so its train leaves one floor past its admission. Behind the first relaunch the openings begin at the backoffs of none, one and two failed openings: an opening time for the failed train and one more for its backoff, then an opening time and two. The READY that ends the first relaunch resets that count, so the one failed opening of the second relaunch is followed by the backoff's floor again.
fn the_driver_serves_after_each_of_two_relaunches(puts_alone: bool) {
    scene_built(0x2E1A, slot_zero, &[], (POLICY, 2), |mut scene| {
        scene.open(1);
        serve(&mut scene, 1, puts_alone);
        let first = relaunch(&mut scene, puts_alone, 4_000, 2);
        assert_eq!(
            first,
            [0, 2 * OPEN_US, 5 * OPEN_US],
            "each opening waits the backoff of the failed ones before it"
        );
        serve(&mut scene, 2, puts_alone);
        let second = relaunch(&mut scene, puts_alone, 1_000, 1);
        assert_eq!(second.len(), 2, "one failed opening and the one that heals");
        assert_eq!(
            second[1] - OPEN_US,
            OPEN_US,
            "the second relaunch found the backoff above its floor"
        );
        serve(&mut scene, 3, puts_alone);
        scene.drain();
        assert_eq!(scene.driver.session_generation(), 3);
    });
}

/// After each of two owner relaunches in place, with no case code opening a session, the driver's first request ends in silence, one HELLO train leaves, and a later put ends `Published` and its get returns the bytes ([`the_driver_serves_after_each_of_two_relaunches`]).
#[test]
fn the_driver_serves_a_put_and_its_get_after_each_of_two_owner_relaunches() {
    the_driver_serves_after_each_of_two_relaunches(false);
}

/// The same history with puts alone: a put that ends with its BEGIN offered to a send call and no reply shows the silence as a get's spent wait does.
#[test]
fn the_driver_serves_puts_alone_after_each_of_two_owner_relaunches() {
    the_driver_serves_after_each_of_two_relaunches(true);
}

/// The control of the relaunch history: with no silent request reported to the policy, no HELLO leaves behind the first relaunch.
#[test]
#[should_panic(expected = "no HELLO train left behind the request that ended in silence")]
fn negative_control_with_the_silence_trigger_off_no_session_opens_after_a_relaunch() {
    let _planted = plant(Plant::SilenceOff);
    the_driver_serves_after_each_of_two_relaunches(false);
}

/// The control of the history of puts alone: with the silence trigger held to gets, a put that ends in silence starts no opening.
#[test]
#[should_panic(expected = "no HELLO train left behind the request that ended in silence")]
fn negative_control_with_the_silence_trigger_held_to_gets_puts_alone_open_no_session() {
    let _planted = plant(Plant::SilenceOfGetsAlone);
    the_driver_serves_after_each_of_two_relaunches(true);
}

/// The control of the backoff's reset: with the count of failed openings kept across an activating READY, the second relaunch's one failed opening is followed by the backoff of three, the ceiling.
#[test]
#[should_panic(expected = "the second relaunch found the backoff above its floor")]
fn negative_control_with_an_exponent_never_reset_the_second_relaunch_backs_off_above_its_floor() {
    let _planted = plant(Plant::ExponentKept);
    the_driver_serves_after_each_of_two_relaunches(false);
}

/// The distinguishing history. A get is admitted while the port refuses every send and cancelled before a frame of it is taken, so the client's lifetime counts hold one GET decided unsent from then on. The owner is relaunched in place, its successor up at once. A second get is taken by the transport and ends by the engine's wait, with no datagram since its admission. The request's own bit says it was sent, so the driver opens: one HELLO, and the next session generation.
fn a_taken_get_behind_an_unsent_one_opens_a_session() {
    scene_built(0xD157, slot_zero, &[], (POLICY, 1), |mut scene| {
        scene.open(1);
        let refusing = Faults {
            would_block: 100,
            ..Default::default()
        };
        scene.net.borrow_mut().set_faults(1, refusing);
        let unsent = scene.submit(key(1), Request::Get, &[], 40_000);
        scene.round();
        assert!(scene.cancel(unsent), "a pending get takes its cancel");
        assert_eq!(scene.end(unsent, 1).outcome, Outcome::Cancelled);
        scene.net.borrow_mut().set_faults(1, Faults::default());
        scene.drain();
        let counts = |scene: &Scene<'_, '_>| {
            let fetch = scene.driver.counters().fetch;
            (
                fetch.outcomes.total(),
                fetch.first_sends.iter().sum::<u64>(),
            )
        };
        assert_eq!(
            counts(&scene),
            (1, 0),
            "premise: no frame of the first get was taken"
        );
        let opened = relaunch(&mut scene, false, 4_000, 0);
        assert_eq!(counts(&scene), (2, 1), "premise: the second get was sent");
        assert_eq!(opened, [0], "one opening");
        serve(&mut scene, 2, false);
        scene.drain();
    });
}

/// A get that is taken and ends by the wait opens a session whatever an earlier get's history left in the client's counts ([`a_taken_get_behind_an_unsent_one_opens_a_session`]).
#[test]
fn a_get_cancelled_unsent_leaves_a_later_gets_silence_to_open_a_session() {
    a_taken_get_behind_an_unsent_one_opens_a_session();
}

/// The control of the distinguishing history: judged by the client's lifetime counts in place of the request's own bit, the second get reads as unsent beside the first, and the driver never opens.
#[test]
#[should_panic(expected = "no HELLO train left behind the request that ended in silence")]
fn negative_control_lifetime_counts_in_place_of_first_taken_hide_the_silence() {
    let _planted = plant(Plant::LifetimeCounts);
    a_taken_get_behind_an_unsent_one_opens_a_session();
}

/// An owner drops every frame of a session it does not hold. An owner relaunched in place receives a get's and a put's frames under the session its predecessor held: its session table refuses each, no handler sees one, and it sends nothing. Both requests end inside the silence floor, so no HELLO has left when the owner's counts are read.
#[test]
fn an_owner_drops_every_frame_of_a_session_it_does_not_hold() {
    scene_built(0x0DD, slot_zero, &[], (POLICY, 1), |mut scene| {
        scene.open(1);
        scene.kill();
        scene.launch();
        let (put, sent) = put_of(20_000, 5);
        let asked = [
            scene.submit(key(1), Request::Get, &[], 2_000),
            scene.submit(key(2), put, &sent, 2_000),
        ];
        let ended = asked.map(|id| scene.end(id, 21).outcome);
        assert_eq!(ended, [Outcome::Expired; 2]);
        assert_eq!(scene.hellos.len(), 1, "premise: no HELLO left yet");
        let report = (scene.owner.as_ref()).expect("an owner stands").report();
        let refused = report.dropped_by[crate::net::owner::DropReason::Session as usize];
        assert!(
            report.received >= 2,
            "premise: both requests' frames arrived"
        );
        assert_eq!(
            (refused, report.handled, report.sent),
            (report.received, 0, 0),
            "the session table refused every frame, and the owner answered none"
        );
    });
}
