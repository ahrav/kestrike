//! The session policy of the request driver: its decision against its table, the two link cases of its bounds, the histories in which the driver serves again after an owner is relaunched in place, the history in which invalidates alone behind such a relaunch open no session, and the cases in which datagrams the driver's client drops keep arriving: behind such a relaunch, where the driver still opens again, under a healthy owner, whose own datagram alone clears a silence deadline, and at an idle driver, which opens nothing; beside them the case of a put that ended unknown behind a datagram the client accepted, which shows no silence. Four further cases pin which request shows silence, which admission counts and when the silence opens: a put that ended not started shows none, a put the caller cancelled behind its first frame shows it as any put that ended unknown, of two gets that end in one turn the earlier admission sets the deadline, and a get that its ladder ends under a floor above the ladder opens one floor past its admission, behind its ending. Further cases pin what a handshake brings whose replies reach the client later than one bootstrap resend interval: inside the interval and at its end the opening brings the session; later than it the session opens behind the spent HELLO train, through the CHALLENGE to the train's last HELLO and a READY to a CONFIRM of the handshake it resumes, also beside a session that served, where one get whose wait ends ahead of its reply starts the opening; a READY read behind the draw that dropped its handshake opens no session, while the owner ends the one the client holds; and where a resend train ends in a CONFIRM, the READY to a CONFIRM of that train opens the session where the client reads it ahead of the next opening's HELLO, and is refused behind that HELLO. Two cases pin the limit of a turn's one receive: the owner's datagram inside the batch of the deadline's turn clears the deadline behind dropped datagrams, and behind a full batch of them it stands unread and the driver opens. Three cases run a get that the owner parked behind a fill: a slow fill completes the get and opens nothing, which its control fails under an owner that answers no parked get; an owner that stops answering a get it answered while parked is not shown as silent by that get, while a get admitted behind the stop opens the session; and a wait that ends behind an accepted PARKED answer arms nothing, while a get left unanswered behind it opens at the floor. Two cases pin the time from the owner's last datagram to the opening while two gets stand in flight: one fetch ladder and two rounds where the client has a request slot free for the get that then ends in silence, and two ladders and two rounds where those two gets hold every request slot. The two rounds are the one that follows that datagram, whose turn admits a get that finds a slot free and whose poll folds the release of the fragment that the datagram brought, from which the ladder of a get in flight runs, and the one whose poll hands over the first GET of the get that then ends in silence, from which that get's ladder runs. Four cases pin the event from which the ladder of a get in flight runs, each with a retry spent ahead of it: the fragment that binds the get's manifest; an advance of its receipt base with the fold of a grant that the next turn brings; and that advance and that fold each alone, behind a turn that comes late, since the next turn's poll folds a grant behind each advance of these histories, which leaves its get undecided. A fifth case pins a fragment that is no such event: one that the get newly holds above a gap behind its binding restarts the clock and leaves the count, so the get ends by the waits it had left. Two cases pin the admission from which the silence floor counts, under a floor above the ladder: that of the get that ended in silence, with a slot free and at the slot cap, where it lies 6,830 rounds behind that get's submit. One more case pins the turn that a put costs at the slot cap: a put that takes the only freed request slot and expires unsent admits the get that waits behind it one turn later and shows no silence; its second history pins the order of the offers, in which a get submitted ahead of the put takes the freed slot and the put ends unadmitted at its deadline. The cases of a get the caller cancels pin the silence floor as the age from which the cancel shows silence: a cancel at the floor or past it, with the get's first frame taken in an earlier turn and no datagram accepted since its admission, opens as the get's own wait at that instant does, and a sooner cancel opens no session.
//!
//! No case here opens a session of the driver's: the driver's policy makes every opening, the first at its first turn. An owner is relaunched in place by [`Scene::kill`] and [`Scene::launch`]: the standing owner stops, and a new one starts at the same address from a boot nonce of its own, over a storage of its own, holding no session. The cases of a parked get hold a fill open at the owner through the scene's uploader, a second client of the owner on a link of its own, whose one session the fixture opens.

use crate::failover::route::HighWater;
use crate::net::adapters::FRAGMENT;
use crate::net::client::{Client, ClientConfig, SessionState};
use crate::net::driver::{
    Action, Bounds, DriverConfig, DriverError, Outcome, Record, Request, SessionPolicy, Signal,
    Standing, Taken, decide,
};
use crate::net::fetch::FetchConfig;
use crate::net::frame::{Kind, Status};
use crate::net::link::{Faults, LinkEnd, TxRelease};
use crate::net::owner_tests::{FOUR_SLOTS, client_config, key, payload};
use crate::net::parked_tests::NAME;
use crate::net::put_tests::dropped_unrun;
use crate::net::requests::RequestId;
use crate::net::rules::{Chain, Effect, MANIFEST, Message, Rule, Selector};
use crate::net::upload::{PrepareRefused, UploadOutcome};
use crate::net::{CONFIRM_REPEATS, Caps, OwnerConfig, RETRY_DOUBLINGS};
use crate::storage::owner_fixture::SimControl;
use crate::storage::{CacheVersion, EngineBudget};

use super::session_limits::end_shown;
use super::{
    OPEN_US, POLICY, Plant, ROUND_US, SIZES, Scene, Sizes, config, deliveries_of, plant, refusal,
    scene_built, scene_sized, sent_by_the_owner, slot_zero,
};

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

/// The standings of the table's rows: down with its next-open time come and still ahead; an opening one microsecond short of twice the opening time and at it; up with no silence deadline, with one ahead and with one come. The decision is total, so the rows that read up carry the table's one failed opening too, which no driver's record holds beside that standing.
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

/// The signals of the table's columns. The first silent request was admitted 5 ms before [`NOW`], so its deadline, one floor on, lies 2 ms back; the second was admitted at [`NOW`], so its deadline lies one floor ahead. The three cancelled gets were admitted 5 ms before [`NOW`] too, and ended one microsecond ahead of that deadline, at it and at [`NOW`].
const SIGNALS: [Signal; 12] = [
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
    Signal::GivenUp {
        admitted_us: NOW - 5_000,
        ended_us: NOW - 2_001,
    },
    Signal::GivenUp {
        admitted_us: NOW - 5_000,
        ended_us: NOW - 2_000,
    },
    Signal::GivenUp {
        admitted_us: NOW - 5_000,
        ended_us: NOW,
    },
];

/// The decision's table, a row for each of [`STANDINGS`] and a column for each of [`SIGNALS`], written from the rule: the driver opens from down at its next-open time and from up at its silence deadline, on a lost session at once, and never on an `Unrouted` refusal, which backs off; one opening stands at a time and ends failed at twice the opening time; an activating READY starts the next generation; the earliest silent admission sets the silence deadline and a datagram clears it; a cancelled get sets the deadline as a silent request does where it ended at or past the deadline its admission sets, and leaves the record where it ended sooner.
const TABLE: [[Row; 12]; 7] = {
    use Row::{Activate, Adopt, Backoff, Open, Same, Silence};
    let (failed, abandoned) = (Row::Fail { abandon: false }, Row::Fail { abandon: true });
    let (early, late) = (Silence(Some(NOW - 2_000)), Silence(Some(NOW + 3_000)));
    let cleared = Silence(None);
    [
        [
            Open, Activate, Same, Adopt, Same, Same, Same, Same, Same, Same, Same, Same,
        ],
        [
            Same, Activate, Same, Adopt, Same, Same, Same, Same, Same, Same, Same, Same,
        ],
        [
            Same, Activate, failed, Same, Same, Same, Same, Same, Same, Same, Same, Same,
        ],
        [
            abandoned, Activate, failed, Same, Same, Same, Same, Same, Same, Same, Same, Same,
        ],
        [
            Same, Activate, Same, Adopt, Open, Backoff, early, late, Same, Same, early, early,
        ],
        [
            Same, Activate, Same, Adopt, Open, Backoff, early, Same, cleared, Same, early, early,
        ],
        [
            Open, Activate, Same, Adopt, Open, Backoff, early, Same, cleared, Same, early, early,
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

/// The decision follows its table over every standing and every signal ([`the_table_holds`]), its generation stands at its last value, and its backoff holds its formula at the ends of its range: behind failed opening `k` the next opening waits the opening time doubled `k` times, or the ceiling where that is less or the doubling passes 64 bits, and the next-open time and the count stop at the ends of their types.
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
    let last = Record {
        generation: u64::MAX,
        ..Record::START
    };
    let (activated, _) = decide(&bounds(POLICY), last, Signal::Activated, NOW);
    assert_eq!(
        activated.generation,
        u64::MAX,
        "the generation stands at its last value"
    );
}

/// The decision's two other times stop at the end of their type as the next-open time does, and its backoff holds its formula at an opening time of one microsecond. An opening in flight since the last microsecond but one is not abandoned in that microsecond: twice the opening time past its beginning stops at the last microsecond, and the abandonment comes there, with the next-open time stopped there too. A request admitted in the last microsecond but one sets the silence deadline at the last microsecond. Under a ceiling of the last `u64`, an opening time of one microsecond doubles 63 times, and from the 64th failed opening on, where the doubling passes 64 bits, the next opening waits the ceiling.
#[test]
fn the_decisions_times_stop_at_the_end_of_their_type_and_one_microsecond_doubles_63_times() {
    let late = u64::MAX - 1;
    let opening = Record {
        generation: 0,
        failed: 0,
        standing: Standing::Opening { began_us: late },
    };
    assert_eq!(
        decide(&bounds(POLICY), opening, Signal::Tick, late),
        (opening, None),
        "an opening is not abandoned in the microsecond it began in"
    );
    let (abandoned, action) = decide(&bounds(POLICY), opening, Signal::Tick, u64::MAX);
    let down = Standing::Down {
        next_open_us: u64::MAX,
    };
    assert_eq!(
        (abandoned.standing, abandoned.failed, action),
        (down, 1, Some(Action::Abandon)),
        "the abandonment time stops at the end of its type"
    );
    let up = Record {
        standing: Standing::Up { silence_us: None },
        ..opening
    };
    let admitted = Signal::Silent { admitted_us: late };
    let (silent, action) = decide(&bounds(POLICY), up, admitted, late);
    let deadline = Standing::Up {
        silence_us: Some(u64::MAX),
    };
    assert_eq!(
        (silent.standing, action),
        (deadline, None),
        "a silence deadline stops at the end of its type"
    );
    let given_up = |ended_us| Signal::GivenUp {
        admitted_us: late,
        ended_us,
    };
    assert_eq!(
        decide(&bounds(POLICY), up, given_up(late), late),
        (up, None),
        "a get cancelled ahead of the stopped deadline leaves the record"
    );
    let (silent, action) = decide(&bounds(POLICY), up, given_up(u64::MAX), u64::MAX);
    assert_eq!(
        (silent.standing, action),
        (deadline, None),
        "a get cancelled at the stopped deadline sets it"
    );
    let brief = ClientConfig {
        bootstrap_attempts: 0,
        bootstrap_retry_us: 1,
        ..client_config(0)
    };
    let unbounded = SessionPolicy {
        backoff_ceiling_us: u64::MAX,
        ..POLICY
    };
    let bounds = Bounds::new(unbounded, &brief).expect("an opening time of one microsecond");
    let behind = [
        (0, 1),
        (62, 1 << 62),
        (63, 1 << 63),
        (64, u64::MAX),
        (65, u64::MAX),
        (u32::MAX, u64::MAX),
    ];
    for (failed, waits) in behind {
        let record = Record {
            generation: 0,
            failed,
            standing: Standing::Opening { began_us: 0 },
        };
        let (next, _) = decide(&bounds, record, Signal::Failed, 0);
        let down = Standing::Down {
            next_open_us: waits,
        };
        assert_eq!(
            next.standing, down,
            "behind failed opening {failed} of one microsecond"
        );
    }
}

/// The decision keeps the floor and the ceiling its policy names, also where they differ from the fixtures' values, in which the floor is the retry interval and half the ceiling is twice the opening time. Under a floor of 7 ms a silent request sets its deadline 7 ms past its admission. Under a ceiling at the opening time the opening behind one failed opening waits that ceiling, and an opening in flight is still abandoned at twice the opening time and not a microsecond before: the abandonment is no backoff and takes no ceiling.
#[test]
fn the_decision_keeps_the_floor_and_the_ceiling_its_policy_names() {
    let named = SessionPolicy {
        backoff_ceiling_us: OPEN_US,
        silence_floor_us: 7_000,
    };
    let up = Record {
        generation: 1,
        failed: 0,
        standing: Standing::Up { silence_us: None },
    };
    let admitted = Signal::Silent { admitted_us: NOW };
    let (silent, _) = decide(&bounds(named), up, admitted, NOW);
    let deadline = Standing::Up {
        silence_us: Some(NOW + 7_000),
    };
    assert_eq!(silent.standing, deadline, "the floor the policy names");
    let given_up = |ended_us| Signal::GivenUp {
        admitted_us: NOW,
        ended_us,
    };
    let short = decide(&bounds(named), up, given_up(NOW + 6_999), NOW + 6_999);
    let (at, _) = decide(&bounds(named), up, given_up(NOW + 7_000), NOW + 7_000);
    assert_eq!(
        (short, at.standing),
        ((up, None), deadline),
        "a cancelled get is weighed against the floor the policy names"
    );
    assert_eq!(
        backed_off(OPEN_US, 1, NOW),
        (NOW + OPEN_US, 2),
        "the ceiling the policy names"
    );
    let opening = Record {
        standing: Standing::Opening { began_us: NOW },
        ..up
    };
    let ends_us = NOW + 2 * OPEN_US;
    assert_eq!(
        decide(&bounds(named), opening, Signal::Tick, ends_us - 1),
        (opening, None),
        "an opening under a ceiling at the opening time is not abandoned ahead of twice that time"
    );
    let (abandoned, action) = decide(&bounds(named), opening, Signal::Tick, ends_us);
    let down = Standing::Down {
        next_open_us: ends_us + OPEN_US,
    };
    assert_eq!(
        (abandoned.standing, abandoned.failed, action),
        (down, 1, Some(Action::Abandon)),
        "the abandonment comes at twice the opening time"
    );
}

/// The control of the table: with the decision's row for a withheld route taken out, so an `Unrouted` refusal changes nothing, the check fails at that row.
#[test]
#[should_panic(expected = "the decision left its table at Up { silence_us: None } on Unrouted")]
fn negative_control_a_decision_without_its_row_for_a_withheld_route_leaves_its_table() {
    let _planted = plant(Plant::WithheldRowRemoved);
    the_table_holds();
}

/// The policy's two values are refused at their bounds with a typed error, and a refused build leaves the budget as it was and draws no nonce ([`refusal`]). The ceiling stands at or above the opening time, five bootstrap frames of the fixtures' client 5 ms apart, and is refused where that time is zero or passes 64 bits; it is judged ahead of the floor. The floor stands at or above the larger retry interval, whichever of fetch and upload holds it. A client batch above the engine's inbox of INVALIDATED frames is refused ahead of both, as the driver's build judges it.
#[test]
fn the_policys_two_values_are_refused_at_their_bounds() {
    let timing = client_config(0);
    let built = |ceiling, floor, client| {
        let policy = SessionPolicy {
            backoff_ceiling_us: ceiling,
            silence_floor_us: floor,
        };
        let config = DriverConfig {
            clients: &[client],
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
    let wide = ClientConfig {
        batch: 65,
        ..timing
    };
    assert_eq!(built(OPEN_US - 1, 2_999, wide), Some(DriverError::Batch));
    // Five frames a fifth of `u64::MAX` apart give an opening time of `u64::MAX`; one microsecond more passes it.
    let fifth = u64::MAX / 5;
    let apart = |bootstrap_retry_us| ClientConfig {
        bootstrap_retry_us,
        ..timing
    };
    assert_eq!(built(u64::MAX, 3_000, apart(fifth)), None);
    assert_eq!(built(u64::MAX - 1, 3_000, apart(fifth)), Some(ceiling));
    assert_eq!(built(u64::MAX, 3_000, apart(fifth + 1)), Some(ceiling));
    assert_eq!(built(u64::MAX, 3_000, apart(0)), Some(ceiling));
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

/// What a driver's openings under a stall left: the times at which the engine's state became `Opening`, the times at which it left it, and the times at which the scene listed a HELLO.
struct Stalled {
    opened: Vec<u64>,
    ended: Vec<u64>,
    hellos: Vec<u64>,
}

/// Makes the owner a peer that answers every HELLO and declines every CONFIRM: the link drops each CONFIRM, so the owner sees none.
pub(super) fn decline_confirms(scene: &Scene<'_, '_>) {
    let declined = Rule::new(Selector::Kind(Kind::Confirm), Effect::Drop);
    let chain = Chain::new(vec![declined], &[], &MANIFEST);
    (scene.net.borrow_mut()).set_rules(chain.expect("a chain within the manifest"));
}

/// Makes the driver's port refuse every send, or take every send again.
fn refuse_sends(scene: &Scene<'_, '_>, refuse: bool) {
    let faults = Faults {
        would_block: if refuse { 100 } else { 0 },
        ..Default::default()
    };
    scene.net.borrow_mut().set_faults(1, faults);
}

/// Rounds until `reached` holds of the scene, at most `rounds` of them.
pub(super) fn rounds_until(
    scene: &mut Scene<'_, '_>,
    rounds: u64,
    reached: impl Fn(&Scene<'_, '_>) -> bool,
) {
    for _ in 0..rounds {
        if reached(scene) {
            return;
        }
        scene.round();
    }
    assert!(
        reached(scene),
        "the scene reaches its mark within {rounds} rounds"
    );
}

/// Turns a driver under `stall` from its first turn for `rounds` rounds. No session opens, and in every round the engine's count of bootstrap frames since the opening began or its last CHALLENGE was accepted stands within the engine's resend budget, so the engine's own bound ends no opening here. A turn that leaves the record down returns the record's next-open time, which is all the driver waits for.
fn stalled(stall: Stall, rounds: u64) -> Stalled {
    let (mut opened, mut ended, mut hellos) = (Vec::new(), Vec::new(), Vec::new());
    scene_built(0xC0F, slot_zero, &[], 0, |mut scene| {
        match stall {
            Stall::ConfirmDeclined => decline_confirms(&scene),
            Stall::PortRefuses => refuse_sends(&scene, true),
        }
        let budget = u64::from(client_config(0).bootstrap_attempts);
        let mut opening = false;
        for _ in 0..rounds {
            let now = scene.now();
            let returned = scene.round();
            let client = scene.driver.client();
            let state = client.state();
            assert!(
                matches!(state, SessionState::Opening | SessionState::Failed),
                "under {stall:?} the engine's state reads {state:?}"
            );
            assert!(
                client.bootstrap_sent() <= budget,
                "premise: the engine's resends are never spent under {stall:?}"
            );
            let changed = (client.state() == SessionState::Opening) != opening;
            if changed {
                opening = !opening;
                if opening { &mut opened } else { &mut ended }.push(now);
            }
            // The turn that opens returns at once, for the HELLO that waits to leave in the next. The abandoning turn may still return the retry time of a send the port refused in its poll.
            if changed && opening {
                assert_eq!(returned, Some(0), "the turn that opens returns at once");
            }
            if let Standing::Down { next_open_us } = scene.driver.record().standing
                && !changed
            {
                assert_eq!(
                    returned,
                    Some(next_open_us),
                    "the turn returns the next-open time"
                );
            }
            // A turn that leaves an opening in flight asks for a turn no later than the opening's abandonment.
            if let Standing::Opening { began_us } = scene.driver.record().standing
                && !changed
            {
                assert!(
                    returned.is_some_and(|at| at <= began_us + 2 * OPEN_US),
                    "the turn returned {returned:?} behind the abandonment of the opening of {began_us}"
                );
            }
        }
        assert_eq!(scene.allocated, 0, "no driver call allocated");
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
pub(super) fn put_of(len: usize, seed: u64) -> (Request, Vec<u8>) {
    let put = Request::Put {
        version: CacheVersion(1),
        metadata_len: 0,
        body_len: len as u32,
        ttl_ms: 60_000,
    };
    (put, payload(len, seed))
}

/// Puts `ahead` datagrams that do not parse on the link toward the driver, ahead of every datagram that stands there, and returns how many stood there.
fn crowd(scene: &Scene<'_, '_>, ahead: usize) -> usize {
    let mut net = scene.net.borrow_mut();
    let mut standing = Vec::new();
    net.retain(0, |bytes| {
        standing.push(bytes.to_vec());
        false
    });
    let dropped = std::iter::repeat_n(&UNPARSEABLE[..], ahead);
    for bytes in dropped.chain(standing.iter().map(Vec::as_slice)) {
        net.inject(0, bytes);
    }
    standing.len()
}

/// A put of 200,000 bytes whose owner stalls while its frames are in flight, and under it a get whose wait ends inside the stall, three rounds after its admission, with its first GET frame taken and no datagram since: the get sets the silence deadline one floor past its admission. The owner takes its next turn one round ahead of that deadline, and `ahead` datagrams that do not parse then stand on the link ahead of what it sent. The poll of the deadline's own turn makes one receive call of one batch. With fewer than a batch ahead that call returns the owner's first datagram, which clears the deadline ahead of the time's judging: requires the put `Published`, the deadline set and cleared, no session beside the first and no HELLO beside the first's. With a batch ahead the call returns dropped datagrams alone and the owner's stand unread: requires the opening begun in the deadline's turn, the put `Unknown`, the second generation and the opening's one HELLO.
fn a_short_wait_ends_under_a_long_put(ahead: usize) {
    let (put, sent) = put_of(200_000, 11);
    let batch = SIZES.batch as usize;
    scene_built(0x10AD, slot_zero, &[], 0, |mut scene| {
        scene.open(1);
        let long = scene.submit(key(2), put, &sent, 5_000_000);
        for _ in 0..4 {
            scene.round();
        }
        scene.silent = true;
        for _ in 0..5 {
            scene.round();
        }
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(1), Request::Get, &[], 3 * ROUND_US);
        let waited = scene.end(short, 4);
        let timed_out = scene.driver.counters().fetch.outcomes.timed_out;
        assert_eq!(
            (waited.outcome, timed_out),
            (Outcome::Expired, 1),
            "premise: the engine's wait ended the get"
        );
        let set = scene.driver.record().standing;
        while scene.now() < deadline_us - ROUND_US {
            scene.round();
        }
        scene.silent = false;
        scene.round();
        let stood = crowd(&scene, ahead);
        let before = arrivals(&scene).0;
        scene.round();
        let received = arrivals(&scene).0 - before;
        let judged = scene.driver.record().standing;
        assert_eq!(
            (stood > 0, received as usize),
            (true, batch.min(ahead + stood)),
            "premise: the deadline's turn received one batch, with datagrams of the owner on the link behind the dropped ones"
        );
        let (weighed, ended, sessions) = if ahead < batch {
            (
                Standing::Up { silence_us: None },
                Outcome::Published,
                (1, 1),
            )
        } else {
            let opening = Standing::Opening {
                began_us: deadline_us,
            };
            (opening, Outcome::Unknown, (2, 2))
        };
        let outcome = scene.end(long, 5_000).outcome;
        assert_eq!(outcome, ended, "the long put ended {outcome:?}");
        let deadline = Standing::Up {
            silence_us: Some(deadline_us),
        };
        assert_eq!(
            (set, judged),
            (deadline, weighed),
            "the get set the deadline, and the deadline's turn weighed what its one receive returned"
        );
        scene.drain();
        assert_eq!(
            (scene.driver.session_generation(0), scene.hellos.len()),
            sessions,
            "the sessions and the HELLOs behind the deadline's turn"
        );
    });
}

/// A request's wait that ends while a healthy owner is slow opens no session: the owner is heard again inside the silence floor, and the put under way ends `Published` under the session it began in.
#[test]
fn a_short_wait_under_a_long_healthy_put_opens_nothing() {
    a_short_wait_ends_under_a_long_put(0);
}

/// The control of the short wait: at a zero floor the silence opens a session at once, whose READY replaces the session the long put runs under, and the put ends `Unknown`.
#[test]
#[should_panic(expected = "the long put ended Unknown")]
fn negative_control_at_a_zero_floor_the_long_put_ends_unknown() {
    let _planted = plant(Plant::ZeroFloor);
    a_short_wait_ends_under_a_long_put(0);
}

/// The owner's datagram inside the batch of the deadline's turn clears the deadline behind dropped datagrams: one fewer than a batch of them stands ahead of it, the one receive returns it last, and the put ends `Published` under its session.
#[test]
fn an_owners_datagram_inside_the_deadline_turns_batch_clears_the_deadline() {
    a_short_wait_ends_under_a_long_put(SIZES.batch as usize - 1);
}

/// The limit of a turn's one receive: a full batch of dropped datagrams ahead of the owner's datagram at the deadline's turn opens a session over a healthy owner. The receive returns the dropped datagrams alone, the deadline is judged with the owner's datagram unread on the link, and the READY of the opening that follows ends the put under way `Unknown`.
#[test]
fn a_due_deadline_opens_behind_a_batch_of_dropped_datagrams_with_the_owners_datagram_unread() {
    a_short_wait_ends_under_a_long_put(SIZES.batch as usize);
}

pub(super) const LATE_READ: Sizes = Sizes {
    policy: SessionPolicy {
        silence_floor_us: crate::native::hosted::SILENCE_FLOOR_US,
        ..POLICY
    },
    boxes: 8 * super::WIDE.owner.caps.window,
    ..super::WIDE
};

pub(super) fn pending_reads(scene: &Scene<'_, '_>) -> Vec<crate::storage::CommandToken> {
    (scene.control.held().into_iter())
        .filter(|command| {
            !command.posted && matches!(command.operation, crate::storage::Operation::Read)
        })
        .map(|command| command.token)
        .collect()
}

struct Cleared {
    behind_admission_us: u64,
    parked_answers: u64,
}

fn a_get_given_up_ahead_of_reads_held(held_us: u64) -> Cleared {
    const GIVEN_UP_US: u64 = 20_000;
    let objects: Vec<Vec<u8>> = (1..=8).map(|name| payload(1_000, name)).collect();
    let published: Vec<([u8; 32], usize, &[u8])> = (objects.iter().zip(1..))
        .map(|(bytes, name)| (key(name), 0, &bytes[..]))
        .collect();
    let mut shown = None;
    scene_sized(0x1A7E, slot_zero, &published, LATE_READ, |mut scene| {
        scene.open(1);
        let (before, delivered) = (fetched(&scene), arrivals(&scene).0);
        let admitted_us = scene.now();
        let short = scene.submit(key(8), Request::Get, &[], GIVEN_UP_US);
        let waiting: Vec<_> = (1..8)
            .map(|name| scene.submit(key(name), Request::Get, &[], 1_000_000))
            .collect();
        let step = |scene: &mut Scene<'_, '_>| {
            scene.round();
            let held = scene.now() < admitted_us + held_us;
            for token in pending_reads(scene) {
                match held {
                    true => drop(scene.control.try_hold(token)),
                    false => scene.control.release(token),
                }
            }
        };
        let mut gave_up = None;
        while gave_up.is_none() && scene.now() <= admitted_us + GIVEN_UP_US + 4 * ROUND_US {
            step(&mut scene);
            gave_up = match scene.take(short) {
                Taken::Done(terminal) => Some(terminal),
                _ => None,
            };
        }
        let gave_up = gave_up.expect("the short get ends by its deadline");
        let set = scene.driver.record().standing;
        let (ended, sent) = (fetched(&scene).1 - before.1, fetched(&scene).2 - before.2);
        assert_eq!(
            (
                (gave_up.outcome, gave_up.admitted_us),
                (ended, sent),
                arrivals(&scene).0 - delivered - scene.driver.questions(),
                pending_reads(&scene).is_empty(),
            ),
            ((Outcome::Expired, Some(admitted_us)), (1, 8), 0, false),
            "premise: the engine's wait ended the short get with the eight gets sent, reads out at the device and no datagram of the owner since the admission but the HOLDER of each question"
        );
        let mut ends = vec![None; waiting.len()];
        let mut cleared = None;
        while ends.contains(&None) && scene.now() <= admitted_us + held_us + 1_000_000 {
            step(&mut scene);
            if cleared.is_none() && scene.driver.record().standing == FIRST_UP.0 {
                cleared = Some(Cleared {
                    behind_admission_us: scene.now() - ROUND_US - admitted_us,
                    parked_answers: fetched(&scene).0 - before.0,
                });
            }
            for (end, (id, object)) in ends.iter_mut().zip(waiting.iter().zip(&objects)) {
                if let Taken::Done(terminal) = scene.take(*id) {
                    *end = Some((
                        terminal.outcome,
                        terminal.status,
                        terminal.bytes() == object,
                    ));
                }
            }
        }
        assert_eq!(
            (ends, scene.driver.session_generation(0), scene.hellos.len()),
            (vec![Some((Outcome::Complete, None, true)); 7], 1, 1),
            "the seven gets whose wait covers their read complete with their bytes under the driver's one session, which sent one HELLO"
        );
        let deadline_us = admitted_us + LATE_READ.policy.silence_floor_us;
        assert_eq!(
            set,
            Standing::Up {
                silence_us: Some(deadline_us)
            },
            "the short get's end set the silence deadline one floor past its admission"
        );
        scene.drain();
        shown = cleared;
    });
    shown.expect("a datagram of the owner cleared the deadline")
}

#[test]
fn the_hosted_program_s_silence_floor_stands_above_the_owner_s_answer_spacing_and_one_capped_resend()
 {
    let spacing_us = crate::net::serve::READ_ANSWER_US;
    let resend_us = FetchConfig::DEFAULT_RETRY_US << RETRY_DOUBLINGS;
    assert_eq!(
        (spacing_us, resend_us, spacing_us + resend_us),
        (100_000, 24_000, 124_000),
        "the owner's spacing and the capped resend wait give the 124 ms that the hosted client's guide states"
    );
    let floor_us = crate::native::hosted::SILENCE_FLOOR_US;
    assert!(
        floor_us > spacing_us + resend_us,
        "a floor of {floor_us} microseconds stands above the two"
    );
}

/// Reads held 100 ms: their return clears the deadline inside the floor, and the driver keeps its one session.
#[test]
fn a_get_given_up_at_20_ms_ahead_of_reads_held_100_ms_opens_no_session_beside_seven_gets_in_flight()
{
    let cleared_us = a_get_given_up_ahead_of_reads_held(100_000).behind_admission_us;
    let floor_us = LATE_READ.policy.silence_floor_us;
    assert!(
        (100_000..floor_us).contains(&cleared_us),
        "the reads' return cleared the deadline {cleared_us} microseconds behind the admission, inside the floor of {floor_us}"
    );
}

/// Reads held 300 ms: the owner's PARKED answer clears the deadline, at most one capped resend wait and one link round trip behind the spacing.
#[test]
fn the_owner_s_answer_for_reads_held_300_ms_clears_the_deadline_of_a_get_given_up_at_20_ms_inside_the_floor()
 {
    let cleared = a_get_given_up_ahead_of_reads_held(300_000);
    let (cleared_us, answers) = (cleared.behind_admission_us, cleared.parked_answers);
    let spacing_us = crate::net::serve::READ_ANSWER_US;
    let resend_us = client_config(0).fetch.retry_us << RETRY_DOUBLINGS;
    let floor_us = LATE_READ.policy.silence_floor_us;
    assert!(
        answers > 0
            && (spacing_us..=spacing_us + resend_us + 2 * ROUND_US).contains(&cleared_us)
            && cleared_us < floor_us,
        "{answers} answers cleared the deadline {cleared_us} microseconds behind the admission, inside the floor of {floor_us}"
    );
}

/// The time at which each HELLO train among `hellos` began: the first HELLO, and each one more than a bootstrap retry interval behind the HELLO before it.
fn trains(hellos: &[u64]) -> Vec<u64> {
    let retry_us = client_config(0).bootstrap_retry_us;
    let begins = |at: &usize| *at == 0 || hellos[*at] - hellos[*at - 1] > retry_us;
    let begun = (0..hellos.len()).filter(begins);
    begun.map(|at| hellos[at]).collect()
}

/// Serves under the standing session: a put of 20,000 bytes of seed `name` under key `name` ends `Published`, and, unless `puts_alone`, its get returns the bytes.
pub(super) fn serve(scene: &mut Scene<'_, '_>, name: u8, puts_alone: bool) {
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
    let before = (scene.hellos.len(), scene.driver.session_generation(0));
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
    // The turn at the later of the request's end and the silence deadline opens, and the HELLO leaves in the next.
    let silence_us = admitted_us + POLICY.silence_floor_us;
    let opens_us = ended.decided_us.max(silence_us) + ROUND_US;
    while scene.now() <= opens_us {
        let ahead = scene.now() + ROUND_US == silence_us;
        let returned = scene.round();
        if ahead {
            assert_eq!(returned, Some(silence_us), "the turn returns the deadline");
        }
    }
    let left = &scene.hellos[before.0..];
    assert!(
        !left.is_empty(),
        "no HELLO train left behind the request that ended in silence"
    );
    assert_eq!(left, [opens_us], "the train leaves at the silence deadline");
    // Each failed opening is one train; the owner launches a round behind the last failure, inside its backoff. The turn at the backoff's end opens, and the next train's first HELLO leaves a round on.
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
        opening_us += OPEN_US + (OPEN_US << behind).min(POLICY.backoff_ceiling_us) + ROUND_US;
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

/// The history of two owner relaunches in place, with a get first behind each kill, or with puts alone. The driver serves; the owner is killed and stays away for two failed openings; the driver serves under the second session generation; the owner is killed again and stays away for one failed opening; the driver serves under the third. The first relaunch's request waits longer than the silence floor, so its end starts the opening; the second's waits less, so the opening starts one floor past its admission. Behind the first relaunch the trains begin at the backoffs of none, one and two failed openings: an opening time for the failed train, one more for its backoff and the round in which the next HELLO leaves, then an opening time, two and a round. The READY that ends the first relaunch resets that count, so the one failed opening of the second relaunch is followed by the backoff's floor again.
fn the_driver_serves_after_each_of_two_relaunches(puts_alone: bool) {
    scene_built(0x2E1A, slot_zero, &[], 2, |mut scene| {
        scene.open(1);
        serve(&mut scene, 1, puts_alone);
        let first = relaunch(&mut scene, puts_alone, 4_000, 2);
        assert_eq!(
            first,
            [0, 2 * OPEN_US + ROUND_US, 5 * OPEN_US + 2 * ROUND_US],
            "each opening waits the backoff of the failed ones before it"
        );
        serve(&mut scene, 2, puts_alone);
        let second = relaunch(&mut scene, puts_alone, 1_000, 1);
        assert_eq!(second.len(), 2, "one failed opening and the one that heals");
        assert_eq!(
            second[1] - OPEN_US - ROUND_US,
            OPEN_US,
            "the second relaunch found the backoff above its floor"
        );
        serve(&mut scene, 3, puts_alone);
        scene.drain();
        assert_eq!(scene.driver.session_generation(0), 3);
    });
}

#[test]
fn a_driver_holds_in_flight_the_slots_each_later_owner_gives_and_none_of_its_gets_is_refused() {
    let giving = |slots| OwnerConfig {
        caps: Caps {
            slots,
            ..FOUR_SLOTS.caps
        },
        request_slots: slots + FOUR_SLOTS.put.puts,
        peer_requests: 2,
        peer_put_reserve: 1,
        common_gets: slots - 1,
        ..FOUR_SLOTS
    };
    let gets = |scene: &mut Scene<'_, '_>, name| {
        let ids = [(); 5].map(|()| scene.submit(key(name), Request::Get, &[], 400_000));
        scene.round();
        let (census, _) = scene.driver.client().admission_state();
        let ends = ids.map(|id| scene.end(id, 4_000).outcome);
        (census.active + census.draining, ends)
    };
    scene_built(0x2E1B, slot_zero, &[], 2, |mut scene| {
        scene.open(1);
        serve(&mut scene, 1, false);
        assert_eq!(gets(&mut scene, 1), (4, [Outcome::Complete; 5]));
        for (name, slots) in [(2, 2), (3, 3)] {
            scene.later = giving(slots);
            relaunch(&mut scene, false, 4_000, 0);
            serve(&mut scene, name, false);
            assert_eq!(
                gets(&mut scene, name),
                (slots, [Outcome::Complete; 5]),
                "a driver that kept the slots of its last session would send past the owner's {slots}"
            );
        }
        scene.drain();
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

/// The control of the backoff's reset: with the count of failed openings kept across an activating READY, the second relaunch's one failed opening is followed by the backoff behind the first relaunch's two, the ceiling of four opening times.
#[test]
#[should_panic(expected = "the second relaunch found the backoff above its floor")]
fn negative_control_with_an_exponent_never_reset_the_second_relaunch_backs_off_above_its_floor() {
    let _planted = plant(Plant::ExponentKept);
    the_driver_serves_after_each_of_two_relaunches(false);
}

/// Of two requests that end in silence in one turn, the earlier admission sets the silence deadline, whichever of the two the turn's step reads first. The owner is relaunched in place, its successor up at once. A get is admitted, and a second one five rounds later with half the wait, so the engine's wait ends both in the poll of one turn, each with its first GET frame taken and no datagram since its admission. That turn shows the policy both endings: the deadline stands one floor past the first get's admission, its turn opens, one HELLO leaves in the next, and a put and its get are served under the second generation. Where `reused`, an invalidate holds the table's first entry while the first get is submitted and has expired and been taken before the second, which takes that entry: the step then reads the later admission first.
fn two_gets_end_in_silence_in_one_turn(reused: bool) {
    scene_built(0x7E0, slot_zero, &[], 1, |mut scene| {
        scene.open(1);
        scene.kill();
        scene.launch();
        assert_eq!(reads(&scene), FIRST_UP, "premise: no trigger stands");
        let sent = |scene: &Scene<'_, '_>| {
            let fetch = scene.driver.counters().fetch;
            (
                fetch.outcomes.timed_out,
                fetch.first_sends.iter().sum::<u64>(),
            )
        };
        let before = sent(&scene);
        let began_us = scene.now();
        let held = Request::Invalidate { low: 0, high: 1 };
        let held = reused.then(|| scene.submit(key(9), held, &[], 3 * ROUND_US));
        let first = scene.submit(key(1), Request::Get, &[], 10 * ROUND_US);
        if let Some(held) = held {
            assert_eq!(scene.end(held, 4).outcome, Outcome::Expired, "premise");
        }
        while scene.now() < began_us + 5 * ROUND_US {
            scene.round();
        }
        let second = scene.submit(key(2), Request::Get, &[], 5 * ROUND_US);
        let first = scene.end(first, 6);
        let Taken::Done(second) = scene.take(second) else {
            panic!("premise: both gets end in one turn")
        };
        let ended_us = began_us + 10 * ROUND_US;
        assert_eq!(
            [
                (first.outcome, first.admitted_us, first.decided_us),
                (second.outcome, second.admitted_us, second.decided_us)
            ],
            [
                (Outcome::Expired, Some(began_us), ended_us),
                (Outcome::Expired, Some(began_us + 5 * ROUND_US), ended_us)
            ],
            "premise: both gets end at their deadline, in one turn"
        );
        let after = sent(&scene);
        assert_eq!(
            (after.0 - before.0, after.1 - before.1),
            (2, 2),
            "premise: the engine's wait ended both gets, each with its first GET frame taken"
        );
        let silence_us = began_us + POLICY.silence_floor_us;
        let armed = Standing::Up {
            silence_us: Some(silence_us),
        };
        assert_eq!(
            scene.driver.record().standing,
            armed,
            "the earlier admission sets the deadline: {reused}"
        );
        while scene.now() < silence_us {
            scene.round();
            assert_eq!(scene.driver.record().standing, armed, "{reused}");
        }
        scene.open(2);
        assert_eq!(
            scene.hellos[1..],
            [silence_us + ROUND_US],
            "the deadline's turn opens, and one HELLO opened the session: {reused}"
        );
        serve(&mut scene, 3, false);
        scene.drain();
    });
}

/// The oldest admission among the requests that ended in silence sets the deadline, in either order of the table's entries ([`two_gets_end_in_silence_in_one_turn`]).
#[test]
fn of_two_gets_that_end_in_silence_in_one_turn_the_earlier_admission_sets_the_deadline() {
    for reused in [false, true] {
        two_gets_end_in_silence_in_one_turn(reused);
    }
}

/// Leaves the scene's standing owner with a write of a put pending at its device, unexecuted, and returns the device's control with the count of events the device has logged by then. A round's tick runs ahead of the owner's poll, so a write that poll hands the device is pending until the next round.
fn pending_at_the_owners_device(scene: &mut Scene<'_, '_>) -> (SimControl, u64) {
    let (put, sent) = put_of(20_000, 7);
    let _flying = scene.submit(key(7), put, &sent, 400_000);
    rounds_until(scene, 200, |scene| scene.control.pending() > 0);
    (scene.control.clone(), scene.control.logged())
}

/// A device control kept past a relaunch scene's builder holds no pending command, for the first owner's device and for a successor's. A pending command names memory of the scene's arenas, which the builder unmaps as it returns, so the builder drops each device's pending commands first, without running them.
#[test]
fn a_control_kept_past_a_relaunch_scene_holds_no_pending_command() {
    for relaunched in [false, true] {
        let mut kept = None;
        scene_built(0xC0DE, slot_zero, &[], 1, |mut scene| {
            scene.open(1);
            if relaunched {
                relaunch(&mut scene, false, 4_000, 0);
            }
            kept = Some(pending_at_the_owners_device(&mut scene));
        });
        dropped_unrun(&kept.expect("the body kept the control"));
    }
}

/// A successor's control kept past a relaunch scene whose body unwound holds no pending command either: the builder drops the pending commands as its frame unwinds, ahead of the arenas.
#[test]
fn a_control_kept_past_an_unwound_relaunch_scene_holds_no_pending_command() {
    let mut kept = None;
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scene_built(0xC0DF, slot_zero, &[], 1, |mut scene| {
            scene.open(1);
            relaunch(&mut scene, false, 4_000, 0);
            kept = Some(pending_at_the_owners_device(&mut scene));
            panic!("a body that unwinds with a command pending at its device");
        });
    }));
    assert!(unwound.is_err(), "the body unwound through its builder");
    dropped_unrun(&kept.expect("the body kept the control"));
}

/// The limit of a client that only invalidates, with its control. An expired invalidate is no silence. The owner is relaunched in place, its successor up at once with a coverage of its own, while the session reads up at the driver, the route still binds that session's tenure and no get or put is admitted. Three invalidates of one key follow, one behind the other, each with a wait above the silence floor: the transport takes each one's INVALIDATE, the successor's session table refuses every frame and the successor answers none, and each ends `Expired` at its deadline. Through the silence floor and two opening times behind the last expiry the record stays up with no silence deadline, the session generation stays 1 and no HELLO leaves. The control is a get of that key in the same scene: the engine's wait ends it with its first GET frame taken, its silence opens the next session with one HELLO, and an invalidate under that session is acknowledged.
#[test]
fn invalidates_alone_behind_an_owners_relaunch_open_no_session_and_a_get_of_their_key_opens_one() {
    let wait_us = 4_000;
    scene_built(0x1A11, slot_zero, &[], 1, |mut scene| {
        scene.open(1);
        let first = scene.owner.as_ref().expect("an owner stands");
        let shard = first.tenure().shard();
        let route = scene.routes.route(shard);
        assert!(
            matches!(route, Some(HighWater::Bound(_))),
            "premise: the route binds the session's tenure"
        );
        scene.kill();
        scene.launch();
        scene.fence();
        let read = |scene: &Scene<'_, '_>| {
            (
                scene.driver.record().standing,
                scene.driver.session_generation(0),
                scene.driver.client().state(),
                scene.hellos.len(),
            )
        };
        let up = (
            Standing::Up { silence_us: None },
            1,
            SessionState::Active,
            1,
        );
        let asked = Request::Invalidate { low: 0, high: 9 };
        let mut expired_us = 0;
        for _ in 0..3 {
            let admitted_us = scene.now();
            let id = scene.submit(key(1), asked, &[], wait_us);
            let ended = scene.end(id, wait_us / ROUND_US + 1);
            assert_eq!(
                (ended.outcome, ended.admitted_us, ended.decided_us),
                (Outcome::Expired, Some(admitted_us), admitted_us + wait_us),
                "premise: the transport took the INVALIDATE, and the deadline ended its invalidate"
            );
            expired_us = ended.decided_us;
            assert_eq!(read(&scene), up, "an expired invalidate showed silence");
        }
        while scene.now() <= expired_us + POLICY.silence_floor_us + 2 * OPEN_US + ROUND_US {
            scene.round();
            assert_eq!(read(&scene), up, "invalidates alone opened a session");
        }
        let report = (scene.owner.as_ref()).expect("an owner stands").report();
        let refused = report.dropped_by[crate::net::owner::DropReason::Session as usize];
        assert!(
            report.received >= 3,
            "premise: each invalidate's frame arrived"
        );
        assert_eq!(
            (refused, report.handled, report.sent),
            (report.received, 0, 0),
            "premise: the session table refused every frame, and the owner answered none"
        );
        assert_eq!(
            scene.routes.route(shard),
            route,
            "premise: the route still binds the session's tenure"
        );
        let sent = |scene: &Scene<'_, '_>| {
            let fetch = scene.driver.counters().fetch;
            (
                fetch.outcomes.timed_out,
                fetch.first_sends.iter().sum::<u64>(),
            )
        };
        let before = sent(&scene);
        let get = scene.submit(key(1), Request::Get, &[], wait_us);
        let ended = scene.end(get, wait_us / ROUND_US + 1).outcome;
        let (waited, taken) = sent(&scene);
        assert_eq!(
            (ended, waited - before.0, taken - before.1),
            (Outcome::Expired, 1, 1),
            "the control's get ends by the engine's wait with its first GET frame taken"
        );
        scene.open(2);
        assert_eq!(scene.hellos.len(), 2, "one HELLO opened the session");
        let fresh = scene.submit(key(1), asked, &[], 40_000);
        assert_eq!(
            scene.end(fresh, 100).outcome,
            Outcome::Acknowledged,
            "the control's invalidate is acknowledged under the session its get opened"
        );
        scene.drain();
    });
}

/// The limit of a caller that cancels, with its control. The owner is relaunched in place, its successor up at once, while the session reads up at the driver with no silence deadline and the route still binds that session's tenure. A get is admitted, the transport takes its first GET frame, the successor's session table refuses it and answers nothing, and the caller cancels the get ahead of the engine's wait and of its first resend: it ends `Cancelled`, the engine counts one cancel and no wait ended, and through the get's own wait and through the silence floor and two opening times behind the cancel the record stays up with no silence deadline, the session generation stays 1, the route binds the same tenure and no HELLO leaves. The control is a get of the same slot in the same scene that the caller leaves alone: the engine's wait ends it with its first GET frame taken, its silence opens the next session with one HELLO, and a put and its get are served under it.
fn a_sent_get_is_cancelled_behind_a_relaunch_in_place() {
    let wait_us = 4_000;
    scene_built(0xCA9C, slot_zero, &[], 1, |mut scene| {
        scene.open(1);
        let first = scene.owner.as_ref().expect("an owner stands");
        let shard = first.tenure().shard();
        let route = scene.routes.route(shard);
        assert!(
            matches!(route, Some(HighWater::Bound(_))),
            "premise: the route binds the session's tenure"
        );
        scene.kill();
        scene.launch();
        let read = |scene: &Scene<'_, '_>| {
            (
                scene.driver.record().standing,
                scene.driver.session_generation(0),
                scene.driver.client().state(),
                scene.hellos.len(),
            )
        };
        let up = (
            Standing::Up { silence_us: None },
            1,
            SessionState::Active,
            1,
        );
        assert_eq!(read(&scene), up, "premise: no trigger stands");
        let sent = |scene: &Scene<'_, '_>| {
            let fetch = scene.driver.counters().fetch;
            (
                fetch.outcomes.timed_out,
                fetch.first_sends.iter().sum::<u64>(),
                fetch.outcomes.cancelled,
            )
        };
        let before = sent(&scene);
        let admitted_us = scene.now();
        let cancelled = scene.submit(key(1), Request::Get, &[], 10 * wait_us);
        // The first round's turn admits the get, and the next round's poll hands its first frame to the transport.
        scene.round();
        scene.round();
        let taken = sent(&scene);
        assert_eq!(
            (taken.0 - before.0, taken.1 - before.1, taken.2 - before.2),
            (0, 1, 0),
            "premise: the transport took the get's first frame, and neither its wait nor a cancel has ended it"
        );
        assert!(scene.cancel(cancelled), "a pending get takes its cancel");
        let ended = scene.end(cancelled, 1);
        assert_eq!(ended.outcome, Outcome::Cancelled);
        let cancelled_us = ended.decided_us;
        assert_eq!(read(&scene), up, "a cancelled get showed silence");
        let watched_us = (admitted_us + 10 * wait_us)
            .max(cancelled_us + POLICY.silence_floor_us + 2 * OPEN_US)
            + ROUND_US;
        while scene.now() <= watched_us {
            scene.round();
            assert_eq!(read(&scene), up, "a cancelled get opened a session");
        }
        let counted = sent(&scene);
        assert_eq!(
            (
                counted.0 - before.0,
                counted.2 - before.2,
                scene.routes.route(shard)
            ),
            (0, 1, route),
            "premise: one cancel and no wait of the engine ended a get, and the route still binds the session's tenure"
        );
        let report = (scene.owner.as_ref()).expect("an owner stands").report();
        let refused = report.dropped_by[crate::net::owner::DropReason::Session as usize];
        assert!(report.received >= 1, "premise: the get's frame arrived");
        assert_eq!(
            (refused, report.handled, report.sent),
            (report.received, 0, 0),
            "premise: the session table refused every frame, and the owner answered none"
        );
        let before = sent(&scene);
        let get = scene.submit(key(1), Request::Get, &[], wait_us);
        let ended = scene.end(get, wait_us / ROUND_US + 1).outcome;
        let after = sent(&scene);
        assert_eq!(
            (ended, after.0 - before.0, after.1 - before.1),
            (Outcome::Expired, 1, 1),
            "the control's get ends by the engine's wait with its first GET frame taken"
        );
        scene.open(2);
        assert_eq!(scene.hellos.len(), 2, "one HELLO opened the session");
        serve(&mut scene, 2, false);
        scene.drain();
    });
}

/// A get the caller cancels behind its first frame, sooner than the silence floor behind its admission, shows the policy no silence and opens no session, and a get of the same slot whose wait ends opens one ([`a_sent_get_is_cancelled_behind_a_relaunch_in_place`]).
#[test]
fn a_get_cancelled_short_of_the_floor_behind_its_first_frame_opens_no_session_and_a_get_its_wait_ends_opens_one()
 {
    a_sent_get_is_cancelled_behind_a_relaunch_in_place();
}

/// The control of the cancelled get: with a get the caller's cancel ended weighed as one the engine's wait ended, the cancelled get sets the silence deadline in the turn that ends it.
#[test]
#[should_panic(expected = "a cancelled get showed silence")]
fn negative_control_a_cancel_weighed_as_a_wait_shows_silence_behind_a_cancelled_get() {
    let _planted = plant(Plant::CancelAsWait);
    a_sent_get_is_cancelled_behind_a_relaunch_in_place();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    Cancel,
    Wait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meets {
    NoDatagram,
    EverySendRefused,
    CancelUnsent,
    ReadyCopyBehindAdmission,
    ReadyCopyOnEndingTurn,
    FirstSendARoundAhead,
    FirstSendOnEndingTurn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Left {
    ended: Standing,
    watched: (Standing, u64),
    hellos: Vec<u64>,
}

/// The get leaves the first-generation session up, its silence deadline unset, and `hellos` empty.
fn unmoved() -> Left {
    let up = Standing::Up { silence_us: None };
    Left {
        ended: up,
        watched: (up, 1),
        hellos: Vec::new(),
    }
}

fn opened(age_us: u64) -> Left {
    Left {
        ended: Standing::Opening { began_us: age_us },
        watched: (Standing::Up { silence_us: None }, 2),
        hellos: vec![age_us + ROUND_US],
    }
}

fn counted_from(standing: Standing, from_us: u64) -> Standing {
    match standing {
        Standing::Down { next_open_us } => Standing::Down {
            next_open_us: next_open_us - from_us,
        },
        Standing::Opening { began_us } => Standing::Opening {
            began_us: began_us - from_us,
        },
        Standing::Up { silence_us } => Standing::Up {
            silence_us: silence_us.map(|deadline_us| deadline_us - from_us),
        },
    }
}

fn opened_keeping_its_ready(scene: &mut Scene<'_, '_>) -> Vec<u8> {
    let mut ready = None;
    for _ in 0..5_000 {
        if scene.driver.session_generation(0) == 1 {
            return ready.expect("the first session's READY stood on the link");
        }
        scene.round();
        scene.net.borrow_mut().retain(0, |bytes| {
            let header = Message::decode(0, 0, 0, bytes).header;
            if header.is_some_and(|header| header.kind == Kind::Ready) {
                ready = Some(bytes.to_vec());
            }
            true
        });
    }
    panic!("session generation 1 is reached");
}

/// After the owner relaunches in place, the caller cancels the get or the engine's wait ends it `age_us` microseconds after its admission. The cancellation turn delivers the cancel to the engine. `NoDatagram` leaves the get unanswered after the transport takes its frames. `EverySendRefused` starts refusing sends before the admission; `CancelUnsent` starts on the ending turn, keeping the request unretired throughout the watch. `ReadyCopyBehindAdmission` accepts a duplicate first-session READY on the turn after the admission; `ReadyCopyOnEndingTurn` accepts it on the ending turn. `FirstSendARoundAhead` and `FirstSendOnEndingTurn` start refusing sends before the admission and take them again one round ahead of the ending turn and on the ending turn. The watch covers the silence floor and two opening times unless it reaches the second generation first. A put and a subsequent get verify that generation serves requests.
fn a_get_ends_behind_a_relaunch_in_place(age_us: u64, ends: Ends, meets: Meets) -> Left {
    let mut left = None;
    scene_built(0xCA9E, slot_zero, &[], 1, |mut scene| {
        let ready = opened_keeping_its_ready(&mut scene);
        scene.kill();
        scene.launch();
        assert_eq!(reads(&scene), FIRST_UP, "premise: no trigger stands");
        let counted = |scene: &Scene<'_, '_>| {
            let fetch = scene.driver.counters().fetch;
            [
                fetch.outcomes.cancelled,
                fetch.outcomes.timed_out,
                fetch.first_sends.iter().sum::<u64>(),
            ]
        };
        let held = matches!(
            meets,
            Meets::FirstSendARoundAhead | Meets::FirstSendOnEndingTurn
        );
        refuse_sends(&scene, held || meets == Meets::EverySendRefused);
        let (before, heard) = (counted(&scene), arrivals(&scene));
        let admitted_us = scene.now();
        let ended_us = admitted_us + age_us;
        let (wait_us, outcome, by) = match ends {
            Ends::Cancel => (age_us + 40_000, Outcome::Cancelled, [1, 0]),
            Ends::Wait => (age_us, Outcome::Expired, [0, 1]),
        };
        let get = scene.submit(key(1), Request::Get, &[], wait_us);
        while scene.now() < ended_us {
            if meets == Meets::ReadyCopyBehindAdmission && scene.now() == admitted_us + ROUND_US {
                scene.net.borrow_mut().inject(0, &ready);
            }
            if meets == Meets::FirstSendARoundAhead && scene.now() == ended_us - ROUND_US {
                refuse_sends(&scene, false);
            }
            scene.round();
            assert_eq!(reads(&scene), FIRST_UP, "a get in flight moved the record");
        }
        match meets {
            Meets::ReadyCopyOnEndingTurn => scene.net.borrow_mut().inject(0, &ready),
            Meets::CancelUnsent => refuse_sends(&scene, true),
            Meets::FirstSendOnEndingTurn => refuse_sends(&scene, false),
            Meets::NoDatagram
            | Meets::EverySendRefused
            | Meets::ReadyCopyBehindAdmission
            | Meets::FirstSendARoundAhead => {}
        }
        if ends == Ends::Cancel {
            assert!(scene.cancel(get), "a pending get takes its cancel");
        }
        let ended = scene.end(get, 1);
        assert_eq!(
            (ended.outcome, ended.admitted_us, ended.decided_us),
            (outcome, Some(admitted_us), ended_us),
            "premise: the turn {age_us} microseconds behind the admission ended the get"
        );
        let standing = scene.driver.record().standing;
        let (after, since) = (counted(&scene), arrivals(&scene));
        let taken = match meets {
            Meets::EverySendRefused => 0,
            Meets::FirstSendOnEndingTurn => u64::from(ends == Ends::Cancel),
            Meets::NoDatagram
            | Meets::CancelUnsent
            | Meets::ReadyCopyBehindAdmission
            | Meets::ReadyCopyOnEndingTurn
            | Meets::FirstSendARoundAhead => 1,
        };
        let copies = matches!(
            meets,
            Meets::ReadyCopyBehindAdmission | Meets::ReadyCopyOnEndingTurn
        );
        assert_eq!(
            (
                [0, 1, 2].map(|at| after[at] - before[at]),
                since.0 - heard.0,
                since.1 - heard.1
            ),
            ([by[0], by[1], taken], u64::from(copies), 0),
            "premise: who ended the get, whether the transport took its first frame, and the datagrams that reached the client since its admission, none of which its session table refused"
        );
        let watched_us = ended_us + POLICY.silence_floor_us + 2 * OPEN_US;
        while scene.now() <= watched_us && scene.driver.session_generation(0) == 1 {
            scene.round();
            if meets == Meets::CancelUnsent {
                assert_eq!(
                    scene.driver.counters().entries_in_use,
                    1,
                    "premise: the get's request waits to retire"
                );
            }
        }
        let watched = (
            counted_from(scene.driver.record().standing, admitted_us),
            scene.driver.session_generation(0),
        );
        refuse_sends(&scene, false);
        if watched.1 == 2 {
            serve(&mut scene, 2, false);
        }
        scene.drain();
        left = Some(Left {
            ended: counted_from(standing, admitted_us),
            watched,
            hellos: (scene.hellos[1..].iter())
                .map(|hello_us| hello_us - admitted_us)
                .collect(),
        });
    });
    left.expect("the scene ran")
}

/// Cancelling a get one round below the silence floor leaves the first-generation session up. At the floor or one round above it, the cancellation opens a session in the same turn.
#[test]
fn a_get_cancelled_at_the_silence_floor_or_past_it_opens_a_session_and_one_cancelled_a_round_sooner_opens_none()
 {
    let floor_us = POLICY.silence_floor_us;
    let cancelled =
        |age_us| a_get_ends_behind_a_relaunch_in_place(age_us, Ends::Cancel, Meets::NoDatagram);
    assert_eq!(
        cancelled(floor_us - ROUND_US),
        unmoved(),
        "a round short of the floor"
    );
    assert_eq!(cancelled(floor_us), opened(floor_us), "at the floor");
    assert_eq!(
        cancelled(floor_us + ROUND_US),
        opened(floor_us + ROUND_US),
        "a round past the floor"
    );
}

#[test]
#[should_panic(expected = "at the floor")]
fn negative_control_with_the_silence_trigger_off_a_get_cancelled_at_the_floor_opens_no_session() {
    let _planted = plant(Plant::SilenceOff);
    let floor_us = POLICY.silence_floor_us;
    let left = a_get_ends_behind_a_relaunch_in_place(floor_us, Ends::Cancel, Meets::NoDatagram);
    assert_eq!(left, opened(floor_us), "at the floor");
}

#[test]
fn a_get_cancelled_past_the_floor_whose_first_frame_the_transport_did_not_take_opens_no_session() {
    let age_us = POLICY.silence_floor_us + ROUND_US;
    let left = a_get_ends_behind_a_relaunch_in_place(age_us, Ends::Cancel, Meets::EverySendRefused);
    assert_eq!(left, unmoved());
}

#[test]
fn a_get_cancelled_past_the_floor_behind_a_datagram_the_client_accepted_opens_no_session() {
    let age_us = POLICY.silence_floor_us + ROUND_US;
    for meets in [
        Meets::ReadyCopyBehindAdmission,
        Meets::ReadyCopyOnEndingTurn,
    ] {
        let left = a_get_ends_behind_a_relaunch_in_place(age_us, Ends::Cancel, meets);
        assert_eq!(left, unmoved(), "{meets:?}");
    }
}

#[test]
fn a_get_cancelled_short_of_the_floor_whose_request_retires_past_it_opens_no_session() {
    let age_us = POLICY.silence_floor_us - ROUND_US;
    let left = a_get_ends_behind_a_relaunch_in_place(age_us, Ends::Cancel, Meets::CancelUnsent);
    assert_eq!(left, unmoved());
}

#[test]
fn a_cancel_at_the_instant_a_wait_would_end_the_get_leaves_what_that_wait_leaves() {
    let floor_us = POLICY.silence_floor_us;
    for age_us in [floor_us, floor_us + ROUND_US] {
        for (meets, expected) in [
            (Meets::NoDatagram, opened(age_us)),
            (Meets::ReadyCopyBehindAdmission, unmoved()),
            (Meets::ReadyCopyOnEndingTurn, unmoved()),
            (Meets::FirstSendARoundAhead, opened(age_us)),
            (Meets::FirstSendOnEndingTurn, unmoved()),
        ] {
            let cancelled = a_get_ends_behind_a_relaunch_in_place(age_us, Ends::Cancel, meets);
            let waited = a_get_ends_behind_a_relaunch_in_place(age_us, Ends::Wait, meets);
            assert_eq!(
                (&cancelled, &waited),
                (&expected, &expected),
                "the cancel and the wait at {age_us} under {meets:?}"
            );
        }
    }
}

fn a_caller_takes_each_get_for_a_time_and_cancels_it(
    age_us: u64,
    gets: usize,
) -> (Vec<(Outcome, Option<u32>)>, u64, usize) {
    let mut left = None;
    scene_built(0xCA9F, slot_zero, &[], 1, |mut scene| {
        scene.open(1);
        scene.kill();
        scene.launch();
        assert_eq!(reads(&scene), FIRST_UP, "premise: no trigger stands");
        let mut ended = Vec::new();
        for _ in 0..gets {
            let cancel_us = scene.now() + age_us;
            let get = scene.submit(key(1), Request::Get, &[], 1_000_000);
            let mut taken = None;
            while scene.now() < cancel_us && taken.is_none() {
                scene.round();
                if let Taken::Done(terminal) = scene.take(get) {
                    taken = Some(terminal);
                }
            }
            let terminal = taken.unwrap_or_else(|| {
                assert!(scene.cancel(get), "a pending get takes its cancel");
                scene.end(get, 1)
            });
            ended.push((terminal.outcome, terminal.endpoint));
        }
        scene.drain();
        let sessions = scene.driver.session_generation(0);
        left = Some((ended, sessions, scene.hellos.len()));
    });
    left.expect("the scene ran")
}

#[test]
fn a_caller_that_cancels_each_get_past_the_floor_opens_one_session_behind_a_relaunch_and_is_answered()
 {
    let age_us = POLICY.silence_floor_us + 2_000;
    let (ended, sessions, hellos) = a_caller_takes_each_get_for_a_time_and_cancels_it(age_us, 6);
    let answered = (Outcome::Missing, Some(0));
    assert_eq!(
        ended,
        [
            (Outcome::Cancelled, None),
            (Outcome::Failed, None),
            answered,
            answered,
            answered,
            answered
        ],
        "the first get's cancel opens, the opening's READY ends the second, and the owner answers each later one"
    );
    assert_eq!((sessions, hellos), (2, 2), "one session behind the first");
}

#[test]
fn a_caller_that_cancels_each_get_sooner_than_the_floor_stays_on_the_session_of_the_owner_that_left()
 {
    let age_us = POLICY.silence_floor_us / 3;
    let (ended, sessions, hellos) = a_caller_takes_each_get_for_a_time_and_cancels_it(age_us, 12);
    assert_eq!(ended, [(Outcome::Cancelled, None); 12]);
    assert_eq!((sessions, hellos), (1, 1), "the first session alone");
}

const LATE_ROUNDS: u64 = 20;

fn a_slow_owner_answers_gets_that_end_past_the_floor(ends: Ends, gets: u64) -> (u64, usize) {
    let age_us = POLICY.silence_floor_us + 2 * ROUND_US;
    let settled = 2 * OPEN_US / ROUND_US;
    let apart = 4 * LATE_ROUNDS - 10;
    let mut left = None;
    scene_built(0x510E, slot_zero, &[], 0, |mut scene| {
        scene.open(1);
        deliver_late(&scene, LATE_ROUNDS);
        let asked_us = scene.now();
        let alone = scene.submit(key(1), Request::Get, &[], 40_000);
        let answer = scene.end(alone, 400);
        assert_eq!(
            (
                answer.outcome,
                answer.endpoint,
                answer.decided_us > asked_us + age_us
            ),
            (Outcome::Missing, Some(0), true),
            "premise: the owner answers a get, later than {age_us} microseconds behind its admission"
        );
        for _ in 0..settled {
            scene.round();
        }
        assert_eq!(
            reads(&scene),
            FIRST_UP,
            "premise: an answered get opens nothing"
        );
        let began = scene.turn;
        for at in 0..gets {
            while scene.turn < began + at * apart {
                scene.round();
            }
            let (wait_us, outcome) = match ends {
                Ends::Cancel => (age_us + 40_000, Outcome::Cancelled),
                Ends::Wait => (age_us, Outcome::Expired),
            };
            let ended_us = scene.now() + age_us;
            let get = scene.submit(key(1), Request::Get, &[], wait_us);
            while scene.now() < ended_us {
                scene.round();
            }
            if ends == Ends::Cancel {
                assert!(scene.cancel(get), "a pending get takes its cancel");
            }
            let ended = scene.end(get, 1);
            assert_eq!(
                (ended.outcome, ended.decided_us),
                (outcome, ended_us),
                "premise: get {at} ends {age_us} microseconds behind its admission, ahead of its answer"
            );
        }
        for _ in 0..settled {
            scene.round();
        }
        scene.drain();
        left = Some((scene.driver.session_generation(0), scene.hellos.len()));
    });
    left.expect("the scene ran")
}

#[test]
fn gets_cancelled_past_the_floor_under_a_slow_owner_open_no_more_sessions_than_gets_that_wait_as_long()
 {
    let gets = 4;
    let waited = a_slow_owner_answers_gets_that_end_past_the_floor(Ends::Wait, gets);
    let cancelled = a_slow_owner_answers_gets_that_end_past_the_floor(Ends::Cancel, gets);
    assert_eq!(
        waited,
        (3, 3),
        "premise: {gets} gets that wait, closer together than one handshake, open two sessions with one HELLO each"
    );
    assert!(
        cancelled.0 <= waited.0 && cancelled.1 <= waited.1,
        "the cancelled gets opened {cancelled:?} against {waited:?}"
    );
}

#[test]
fn the_loser_of_a_hedged_pair_cancelled_past_the_floor_behind_the_winners_answer_opens_no_session()
{
    scene_built(0x4ED6, slot_zero, &[], 0, |mut scene| {
        scene.open(1);
        let sent = |scene: &Scene<'_, '_>| {
            let fetch = scene.driver.counters().fetch;
            fetch.first_sends.iter().sum::<u64>()
        };
        let before = (sent(&scene), arrivals(&scene));
        scene.lost = true;
        let admitted_us = scene.now();
        let first = scene.submit(key(1), Request::Get, &[], 40_000);
        while scene.now() <= admitted_us + ROUND_US + POLICY.silence_floor_us {
            scene.round();
        }
        assert_eq!(
            (arrivals(&scene), reads(&scene)),
            (before.1, FIRST_UP),
            "premise: the first get stands unanswered one floor behind its admission"
        );
        scene.lost = false;
        let hedge = scene.submit(key(1), Request::Get, &[], 40_000);
        let answer = scene.end(hedge, 20);
        assert_eq!(
            (answer.outcome, answer.endpoint, scene.take(first)),
            (Outcome::Missing, Some(0), Taken::Pending),
            "premise: the owner answers the hedge while the first get is in flight"
        );
        assert!(scene.cancel(first), "a pending get takes its cancel");
        let ended = scene.end(first, 1);
        let since = arrivals(&scene);
        assert_eq!(
            (
                ended.outcome,
                ended.admitted_us,
                ended.decided_us >= admitted_us + POLICY.silence_floor_us,
                sent(&scene) - before.0,
                since.0 > before.1.0,
                since.1 - before.1.1
            ),
            (Outcome::Cancelled, Some(admitted_us), true, 2, true, 0),
            "premise: the cancel ends the first get past the floor, with the first frame of each get taken and a datagram accepted since its admission"
        );
        let watched_us = ended.decided_us + POLICY.silence_floor_us + 2 * OPEN_US;
        while scene.now() <= watched_us {
            assert_eq!(
                reads(&scene),
                FIRST_UP,
                "the hedge's loser moved the record"
            );
            scene.round();
        }
        scene.drain();
    });
}

#[test]
fn two_gets_in_flight_together_and_cancelled_in_one_turn_past_the_floor_open_one_session() {
    scene_built(0x4ED7, slot_zero, &[], 1, |mut scene| {
        scene.open(1);
        scene.kill();
        scene.launch();
        assert_eq!(reads(&scene), FIRST_UP, "premise: no trigger stands");
        let admitted_us = scene.now();
        let first = scene.submit(key(1), Request::Get, &[], 40_000);
        for _ in 0..5 {
            scene.round();
        }
        let hedged_us = scene.now();
        let hedge = scene.submit(key(1), Request::Get, &[], 40_000);
        let cancel_us = hedged_us + POLICY.silence_floor_us;
        while scene.now() < cancel_us {
            scene.round();
            assert_eq!(reads(&scene), FIRST_UP, "a get in flight moved the record");
        }
        assert!(
            scene.cancel(first) && scene.cancel(hedge),
            "each pending get takes its cancel"
        );
        let first = scene.end(first, 1);
        let Taken::Done(hedge) = scene.take(hedge) else {
            panic!("premise: one turn ends both gets")
        };
        assert_eq!(
            [
                (first.outcome, first.admitted_us, first.decided_us),
                (hedge.outcome, hedge.admitted_us, hedge.decided_us)
            ],
            [
                (Outcome::Cancelled, Some(admitted_us), cancel_us),
                (Outcome::Cancelled, Some(hedged_us), cancel_us)
            ],
            "premise: one turn cancels both gets, the later one floor behind its admission"
        );
        let opening = Standing::Opening {
            began_us: cancel_us,
        };
        assert_eq!(
            scene.driver.record().standing,
            opening,
            "the turn that ends both gets opens"
        );
        scene.open(2);
        serve(&mut scene, 2, false);
        scene.drain();
        assert_eq!(
            (scene.driver.session_generation(0), &scene.hellos[1..]),
            (2, &[cancel_us + ROUND_US][..]),
            "one HELLO opened the one session behind the pair"
        );
    });
}

/// A put the caller cancels behind its first frame is weighed as any put the engine ends `Unknown`: the cancel hides no silence. The owner is relaunched in place, its successor up at once, while the session reads up at the driver with no silence deadline. A put is admitted, a send call takes its BEGIN, the successor's session table refuses it and answers nothing, and the caller cancels the put. The engine sends the put's cancel and its resends, each refused alike, and while they run the record stays up with no deadline. With the resends spent the engine ends the put `Unknown`, behind the floor past its admission and ahead of its deadline, with no datagram since that admission: the turn that writes the terminal shows the policy its silence and opens, one HELLO leaves in the next turn, and a put and its get are served under the second generation. The scene reads the put's frames off the link: one BEGIN of the cancelled put ever left, and its PUT CANCEL left once and at each of its resends.
#[test]
fn a_put_cancelled_behind_its_first_frame_ends_unknown_and_its_silence_opens_a_session() {
    let (put, sent) = put_of(20_000, 6);
    let upload = client_config(0).upload;
    // The deadline stands past the engine's resends of the put's cancel.
    let wait_us = 2 * upload.retry_us * u64::from(upload.attempts);
    scene_built(0xCA9D, slot_zero, &[], 1, |mut scene| {
        scene.open(1);
        scene.kill();
        scene.launch();
        assert_eq!(reads(&scene), FIRST_UP, "premise: no trigger stands");
        let earlier = scene.begins.clone();
        let admitted_us = scene.now();
        let cancelled = scene.submit(key(1), put, &sent, wait_us);
        // The first round's turn admits the put, and the next round's poll hands its BEGIN to the transport.
        scene.round();
        scene.round();
        let begun: Vec<u64> = scene.begins.difference(&earlier).copied().collect();
        let [wire] = begun[..] else {
            panic!("premise: a send call took the put's BEGIN, and no other put's: {begun:?}");
        };
        assert!(scene.cancel(cancelled), "a pending put takes its cancel");
        let ended = loop {
            assert!(
                scene.now() <= admitted_us + wait_us,
                "premise: the cancelled put ends by its deadline"
            );
            scene.round();
            if let Taken::Done(terminal) = scene.take(cancelled) {
                break terminal;
            }
            assert_eq!(
                reads(&scene),
                FIRST_UP,
                "a put whose cancel is unsettled showed the policy an ending"
            );
        };
        assert_eq!(
            (ended.outcome, ended.endpoint, ended.admitted_us),
            (Outcome::Unknown, None, Some(admitted_us)),
            "premise: the engine ended the cancelled put unknown, by no reply"
        );
        assert!(
            admitted_us + POLICY.silence_floor_us < ended.decided_us
                && ended.decided_us < admitted_us + wait_us,
            "premise: the cancel's resends ran out behind the floor and ahead of the deadline"
        );
        assert_eq!(
            (
                scene.put_frames_of(Kind::PutBegin, wire),
                scene.put_frames_of(Kind::PutCancel, wire)
            ),
            (1, upload.attempts as usize + 1),
            "one BEGIN of the cancelled put left, and its PUT CANCEL left once and at each of its resends"
        );
        let report = (scene.owner.as_ref()).expect("an owner stands").report();
        let refused = report.dropped_by[crate::net::owner::DropReason::Session as usize];
        assert!(report.received >= 2, "premise: the put's frames arrived");
        let asked = scene.driver.questions();
        assert_eq!(
            (refused + asked, report.handled, report.sent),
            (report.received, asked, asked),
            "premise: the session table refused every frame of the put, and the owner answered the driver's questions alone"
        );
        let opening = Standing::Opening {
            began_us: ended.decided_us,
        };
        assert_eq!(
            scene.driver.record().standing,
            opening,
            "a cancelled put that ended unknown with no datagram since its admission showed no silence"
        );
        scene.open(2);
        assert_eq!(
            scene.hellos[1..],
            [ended.decided_us + ROUND_US],
            "one HELLO opened the session"
        );
        serve(&mut scene, 2, false);
        assert_eq!(
            (
                scene.put_frames_of(Kind::PutBegin, wire),
                scene.begins.len() - earlier.len()
            ),
            (1, 2),
            "one BEGIN of the cancelled put ever left, and one request field began behind the READY"
        );
        scene.drain();
    });
}

/// The distinguishing history. A get is admitted while the port refuses every send and cancelled before a frame of it is taken, and a second ends by the engine's wait behind the same port, also with no frame taken: neither shows silence, and the client's lifetime counts hold two GETs decided unsent from then on. The owner is relaunched in place, its successor up at once. A third get is taken by the transport and ends by the engine's wait, with no datagram since its admission. The request's own bit says it was sent, so the driver opens: one HELLO, and the next session generation.
fn a_taken_get_behind_an_unsent_one_opens_a_session() {
    scene_built(0xD157, slot_zero, &[], 1, |mut scene| {
        scene.open(1);
        refuse_sends(&scene, true);
        let unsent = scene.submit(key(1), Request::Get, &[], 40_000);
        scene.round();
        assert!(scene.cancel(unsent), "a pending get takes its cancel");
        assert_eq!(scene.end(unsent, 1).outcome, Outcome::Cancelled);
        // A second get behind the refusing port ends by the engine's wait with no frame taken: no send reached the owner, so it shows no silence, and no opening starts once the floor has passed.
        let waited = scene.submit(key(1), Request::Get, &[], 3 * ROUND_US);
        assert_eq!(scene.end(waited, 4).outcome, Outcome::Expired);
        refuse_sends(&scene, false);
        for _ in 0..POLICY.silence_floor_us / ROUND_US + 2 {
            scene.round();
        }
        scene.drain();
        let counts = |scene: &Scene<'_, '_>| {
            let fetch = scene.driver.counters().fetch;
            (
                fetch.outcomes.timed_out,
                fetch.outcomes.total(),
                fetch.first_sends.iter().sum::<u64>(),
            )
        };
        assert_eq!(
            (counts(&scene), scene.hellos.len()),
            ((1, 2, 0), 1),
            "premise: no frame of the first two gets was taken, and neither opened a session"
        );
        let opened = relaunch(&mut scene, false, 4_000, 0);
        assert_eq!(counts(&scene), (2, 3, 1), "premise: the third get was sent");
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

/// The control of the distinguishing history: judged by the client's lifetime counts in place of the request's own bit, the third get reads as unsent beside the first two, and the driver never opens.
#[test]
#[should_panic(expected = "no HELLO train left behind the request that ended in silence")]
fn negative_control_lifetime_counts_in_place_of_first_taken_hide_the_silence() {
    let _planted = plant(Plant::LifetimeCounts);
    a_taken_get_behind_an_unsent_one_opens_a_session();
}

/// An abandoned opening leaves the session that stands, and no reply to a frame of it reopens it. Under a session that serves, a get's silence opens a second one against a peer that declines every CONFIRM. The owner then takes no turn from behind its third CHALLENGE on, so the opening's fourth HELLO waits at its address when the driver abandons the opening at twice the opening time. The owner's CHALLENGE to that HELLO, the last frame the opening sent, changes nothing: the engine's state stays `Failed` through the backoff, the session generation stays 1, and a get under the standing session completes.
#[test]
fn an_abandoned_opening_leaves_the_standing_session_and_no_late_reply_reopens_it() {
    let stored = payload(100, 6);
    scene_built(0xABA, slot_zero, &[(key(1), 0, &stored)], 0, |mut scene| {
        scene.open(1);
        decline_confirms(&scene);
        scene.silent = true;
        let began_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(1), Request::Get, &[], 3 * ROUND_US);
        assert_eq!(scene.end(short, 4).outcome, Outcome::Expired);
        rounds_until(&mut scene, 40, |scene| scene.hellos.len() == 2);
        let opening = Standing::Opening { began_us };
        assert_eq!(scene.driver.record().standing, opening, "premise");
        scene.silent = false;
        rounds_until(&mut scene, 400, |scene| scene.hellos.len() == 4);
        for _ in 0..3 {
            scene.round();
        }
        scene.silent = true;
        let failed = |scene: &Scene<'_, '_>| scene.driver.client().state() == SessionState::Failed;
        rounds_until(&mut scene, 400, failed);
        assert_eq!(
            (scene.now() - ROUND_US, scene.hellos.len()),
            (began_us + 2 * OPEN_US, 5),
            "the abandonment comes behind the opening's fourth HELLO"
        );
        scene.silent = false;
        let got = scene.submit(key(1), Request::Get, &[], 40_000);
        assert!(scene.end(got, 100).bytes() == stored.as_slice());
        while scene.now() < began_us + 3 * OPEN_US {
            scene.round();
            assert!(failed(&scene), "no reply reopens the abandoned opening");
        }
        assert_eq!(scene.driver.session_generation(0), 1);
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

/// An opening the engine reopens is taken as the one in flight. The owner takes no turn while the first opening's five HELLOs wait at its address and the engine fails the opening, which leaves the record down for one opening time. The owner's CHALLENGE to the last HELLO then reopens the engine's handshake: the record reads an opening begun in that turn, the driver sends no HELLO of its own beside it, and the session stands ahead of the backoff's end.
#[test]
fn an_opening_the_engine_reopens_is_taken_as_the_one_in_flight() {
    scene_built(0xAD0, slot_zero, &[], 0, |mut scene| {
        scene.silent = true;
        let state = |scene: &Scene<'_, '_>| scene.driver.client().state();
        rounds_until(&mut scene, 300, |scene| {
            state(scene) == SessionState::Failed
        });
        let next_open_us = scene.now() - ROUND_US + OPEN_US;
        let down = Standing::Down { next_open_us };
        assert_eq!(scene.driver.record().standing, down, "a failed opening");
        scene.silent = false;
        rounds_until(&mut scene, 10, |scene| {
            state(scene) == SessionState::Opening
        });
        let reopened = Standing::Opening {
            began_us: scene.now() - ROUND_US,
        };
        assert_eq!(scene.driver.record().standing, reopened);
        scene.open(1);
        assert!(scene.now() < next_open_us, "ahead of the backoff's end");
        assert_eq!(scene.hellos.len(), 5, "no HELLO beside the failed train");
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

/// A first train that is lost, and the opening behind it. No owner stands at the address through the driver's first opening: its five HELLOs vanish and the engine fails it, which leaves the record down for one opening time. An owner starts inside that backoff and no reply reopens the lost train. The turn at the next-open time opens again, the one HELLO of that opening brings the first session generation, and a put and its get are served under it.
#[test]
fn the_driver_opens_again_behind_a_lost_first_train_and_serves() {
    scene_built(0xF1A5, slot_zero, &[], 1, |mut scene| {
        scene.kill();
        let state = |scene: &Scene<'_, '_>| scene.driver.client().state();
        rounds_until(&mut scene, 300, |scene| {
            state(scene) == SessionState::Failed
        });
        let next_open_us = scene.now() - ROUND_US + OPEN_US;
        let down = Standing::Down { next_open_us };
        assert_eq!(
            (scene.driver.record().standing, scene.hellos.len()),
            (down, 5),
            "premise: the first opening failed behind one train"
        );
        scene.launch();
        while scene.now() <= next_open_us {
            scene.round();
        }
        let opening = Standing::Opening {
            began_us: next_open_us,
        };
        assert_eq!(
            (scene.driver.record().standing, scene.hellos.len()),
            (opening, 5),
            "the turn at the next-open time opens, and no HELLO left ahead of it"
        );
        scene.open(1);
        assert_eq!(
            scene.hellos[5..],
            [next_open_us + ROUND_US],
            "one HELLO opened the session"
        );
        serve(&mut scene, 1, false);
        scene.drain();
    });
}

/// An earlier session serves through the backoff, and the scheduled opening replaces it. Under a session that serves, the link loses every datagram: a get ends in silence, the opening its silence starts loses its one HELLO train, and the engine fails it, which leaves the record down for one opening time. The link returns to the same owner, which still holds the first session: a get reads the stored bytes under it while the record reads down and the engine's state `Failed`. Twenty rounds ahead of the next-open time every reply but the handshake's and each INVALIDATED behind the first is cut, and four requests are admitted under the first session: a put of 200,000 bytes whose BEGIN leaves, a get, an invalidate that is sent, and a second invalidate of its key and interval, which waits unoffered behind it. The turn at the next-open time opens with one HELLO, and the turn that takes its READY ends the put `Unknown`, the get `Failed` with the status of a session that no longer matches and no endpoint or object, and the sent invalidate `Failed`, each at that turn's time; it offers the waiting invalidate under the second session, and the owner's INVALIDATED for it passes the cut. One BEGIN of the long put was ever sent, and a put and its get behind the READY are served. The stall that a reply ends inside the floor and the relaunch in place are the controls beside it ([`a_short_wait_under_a_long_healthy_put_opens_nothing`], [`the_driver_serves_a_put_and_its_get_after_each_of_two_owner_relaunches`]).
#[test]
fn an_earlier_session_serves_through_the_backoff_and_the_scheduled_opening_replaces_it() {
    let stored = payload(100, 6);
    let (long, sent) = put_of(200_000, 12);
    scene_built(
        0xBAC0,
        slot_zero,
        &[(key(1), 0, &stored)],
        0,
        |mut scene| {
            scene.open(1);
            scene.lost = true;
            let short = scene.submit(key(1), Request::Get, &[], 3 * ROUND_US);
            assert_eq!(scene.end(short, 4).outcome, Outcome::Expired);
            let state = |scene: &Scene<'_, '_>| scene.driver.client().state();
            rounds_until(&mut scene, 400, |scene| {
                state(scene) == SessionState::Failed
            });
            let next_open_us = scene.now() - ROUND_US + OPEN_US;
            let down = Standing::Down { next_open_us };
            assert_eq!(
                (scene.driver.record().standing, scene.hellos.len()),
                (down, 6),
                "premise: the opening lost its one train, and the record backs off"
            );
            scene.lost = false;
            let got = scene.submit(key(1), Request::Get, &[], 40_000);
            let served = scene.end(got, 100);
            assert!(
                served.bytes() == stored.as_slice(),
                "the earlier session serves the stored bytes"
            );
            let read = |scene: &Scene<'_, '_>| {
                (
                    scene.driver.record().standing,
                    scene.driver.session_generation(0),
                    state(scene),
                )
            };
            assert_eq!(
                read(&scene),
                (down, 1, SessionState::Failed),
                "the earlier session served while the record reads down"
            );
            while scene.now() < next_open_us - 20 * ROUND_US {
                scene.round();
            }
            let later = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Deliver);
            scene.cut_replies_but(Some(later.window(1, u32::MAX)));
            let begun = scene.begins.len();
            let put = scene.submit(key(2), long, &sent, 5_000_000);
            let flying = scene.submit(key(1), Request::Get, &[], 400_000);
            let asked = Request::Invalidate { low: 0, high: 9 };
            let first = scene.submit(key(3), asked, &[], 400_000);
            let second = scene.submit(key(3), asked, &[], 400_000);
            let mut ready_us = 0;
            while scene.driver.session_generation(0) == 1 {
                assert!(
                    scene.now() < next_open_us + OPEN_US,
                    "the scheduled opening brought no session"
                );
                ready_us = scene.now();
                scene.round();
            }
            let open = Chain::new(Vec::new(), &[], &MANIFEST).expect("a chain within the manifest");
            scene.net.borrow_mut().set_rules(open);
            assert_eq!(
                (&scene.hellos[6..], scene.begins.len() - begun),
                (&[next_open_us + ROUND_US][..], 1),
                "one further train of one HELLO opened the session, and one BEGIN of the long put left"
            );
            let ended = |scene: &mut Scene<'_, '_>, id| match scene.take(id) {
                Taken::Done(terminal) => terminal,
                _ => panic!("the replacing READY left a request of the earlier session pending"),
            };
            let put = ended(&mut scene, put);
            assert_eq!(
                (put.outcome, put.endpoint, put.decided_us),
                (Outcome::Unknown, None, ready_us),
                "the put that spanned the opening"
            );
            let flying = ended(&mut scene, flying);
            assert_eq!(
                (flying.outcome, flying.status, flying.endpoint),
                (Outcome::Failed, Some(Status::SessionMismatch), None),
                "the get in flight at the replacement"
            );
            assert_eq!(
                (flying.object.is_none(), flying.decided_us),
                (true, ready_us)
            );
            let first = ended(&mut scene, first);
            assert_eq!(
                (first.outcome, first.decided_us),
                (Outcome::Failed, ready_us),
                "the invalidate sent under the earlier session"
            );
            let second = scene.end(second, 100);
            assert_eq!(
                (second.outcome, second.admitted_us),
                (Outcome::Acknowledged, Some(ready_us)),
                "the waiting invalidate is offered under the second session and acknowledged"
            );
            serve(&mut scene, 4, false);
            assert_eq!(
                (
                    scene.begins.len() - begun,
                    scene.driver.session_generation(0)
                ),
                (2, 2),
                "the long put was sent once, and the put behind the READY once"
            );
            scene.drain();
        },
    );
}

/// The turn that opens asks for the next turn at once, also behind a send its poll's transport refused. Under a session that serves, a get's silence sets the silence deadline. Once that get's engine request has retired, the port refuses every send, and a second get is admitted whose first frame every poll offers and the port refuses, which leaves the engine a retry time ahead of each turn's own time. The turn at the silence deadline opens a session and returns its own time, not that retry time, so the caller turns again at once and the next turn's poll offers the HELLO.
#[test]
fn the_turn_that_opens_returns_its_own_time_behind_a_send_its_poll_refused() {
    scene_built(0x0BE9, slot_zero, &[], 0, |mut scene| {
        scene.open(1);
        scene.silent = true;
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(1), Request::Get, &[], 3 * ROUND_US);
        assert_eq!(scene.end(short, 4).outcome, Outcome::Expired);
        let set = Standing::Up {
            silence_us: Some(deadline_us),
        };
        assert_eq!(scene.driver.record().standing, set, "premise: the deadline");
        // The ended get's CANCEL leaves and its engine request retires, so no ended request asks for a turn.
        rounds_until(&mut scene, 10, |scene| {
            scene.driver.counters().entries_in_use == 0
        });
        refuse_sends(&scene, true);
        let taken = |scene: &Scene<'_, '_>| {
            let fetch = scene.driver.counters().fetch;
            fetch.first_sends.iter().sum::<u64>()
        };
        let before = taken(&scene);
        let _refused = scene.submit(key(2), Request::Get, &[], 400_000);
        // The first turn admits the get, whose frame then waits to leave; from the next turn on the port refuses it in every poll.
        scene.round();
        let mut last = None;
        while scene.now() <= deadline_us {
            let now = scene.now();
            let returned = scene.round();
            if now < deadline_us {
                assert!(
                    returned.is_some_and(|at| at > now),
                    "premise: ahead of the deadline the turn returns a later time"
                );
            }
            last = returned;
        }
        let opening = Standing::Opening {
            began_us: deadline_us,
        };
        assert_eq!(
            (scene.driver.record().standing, taken(&scene) - before),
            (opening, 0),
            "premise: the deadline's turn opened, and the port took no frame of the second get"
        );
        assert!(
            last.is_some_and(|at| at <= deadline_us),
            "the turn that opens returned {last:?}, behind its own time {deadline_us}"
        );
        refuse_sends(&scene, false);
        scene.round();
        assert_eq!(
            scene.hellos.last(),
            Some(&(deadline_us + ROUND_US)),
            "the HELLO leaves in the next turn's poll"
        );
    });
}

/// The two ways a withdrawn route reaches the policy. With no request in flight, the next request is refused `Unrouted`: the record goes down for one opening time, no HELLO leaves before it has passed, and the opening behind it brings the next generation. With a get in flight, the engine ends the get by its session: that is a lost session, and the driver opens in the same turn.
#[test]
fn an_unrouted_refusal_backs_off_one_opening_time_and_a_get_the_route_ends_opens_at_once() {
    let stored = payload(30_000, 3);
    scene_built(0x0A7, slot_zero, &[(key(1), 0, &stored)], 0, |mut scene| {
        scene.open(1);
        scene.withdraw_route();
        let next_open_us = scene.now() + OPEN_US;
        let refused = scene.submit(key(1), Request::Get, &[], 40_000);
        assert_eq!(scene.end(refused, 1).outcome, Outcome::OwnerUnavailable);
        let down = Standing::Down { next_open_us };
        assert_eq!(scene.driver.record().standing, down);
        scene.open(2);
        assert_eq!(scene.hellos, [ROUND_US, next_open_us + ROUND_US]);
    });
    scene_built(0x0A7, slot_zero, &[(key(1), 0, &stored)], 0, |mut scene| {
        scene.open(1);
        let flying = scene.submit(key(1), Request::Get, &[], 40_000);
        scene.round();
        scene.round();
        scene.withdraw_route();
        let ended = scene.end(flying, 2);
        assert_eq!(ended.outcome, Outcome::Failed, "the get's session ended it");
        let opening = Standing::Opening {
            began_us: ended.decided_us,
        };
        assert_eq!(scene.driver.record().standing, opening);
        scene.round();
        assert_eq!(scene.hellos, [ROUND_US, ended.decided_us + ROUND_US]);
    });
}

/// A session that a spent send sequence ended shows as `NoSession` at the next admission, and the driver opens in that turn. The session's send sequence stands at its end when an invalidate is offered: the engine's call finds no sequence, ends the session and leaves the invalidate waiting, with no get and no put in flight, so that turn returns its own time plus the interval of the engine's client, which lies inside the invalidate's deadline. The next turn's offer is refused `NoSession`, which ends the invalidate `OwnerUnavailable` with no admission and opens a session, and a later invalidate is acknowledged under the next generation. The client's count of invalidate request fields stands one below its last value throughout, so that later invalidate takes the last field: neither refused offer took one, or the engine would refuse it for its spent request numbers.
#[test]
fn a_session_a_spent_send_sequence_ended_opens_at_the_next_admissions_refusal() {
    scene_built(0x5E9, slot_zero, &[], 0, |mut scene| {
        scene.open(1);
        let owner = crate::net::datagram::PeerId(0);
        (scene.driver.client_mut().sessions_mut()).set_send(owner, u64::MAX);
        (scene.driver.client_mut()).seed_invalidate_request(u64::MAX - 1);
        let asked = Request::Invalidate { low: 0, high: 1 };
        let spent = scene.submit(key(1), asked, &[], 40_000);
        let now = scene.now();
        assert_eq!(
            scene.round(),
            Some(now + 3_000),
            "the turn that spends the send sequence returns its time plus the interval"
        );
        let up = Standing::Up { silence_us: None };
        assert_eq!(scene.driver.record().standing, up, "no refusal yet");
        let ended = scene.end(spent, 1);
        assert_eq!(
            (ended.outcome, ended.admitted_us),
            (Outcome::OwnerUnavailable, None)
        );
        let opening = Standing::Opening {
            began_us: ended.decided_us,
        };
        assert_eq!(scene.driver.record().standing, opening);
        scene.open(2);
        let again = scene.submit(key(1), asked, &[], 40_000);
        assert_eq!(scene.end(again, 100).outcome, Outcome::Acknowledged);
    });
}

/// An opening the session table refuses fails in the next turn and backs off as any failed opening. The client's bootstrap sequence stands at its last value when a refusal for no session opens: the engine's `session` finds no sequence to draw and reads `Failed` at once, with no HELLO to send. The turn behind the one that opened shows the policy that state, though the engine read `Failed` when the turn began: the record goes down for one opening time with one failed opening counted. The opening at that next-open time is refused alike, and the record goes down for two opening times. No HELLO leaves beside the first session's, and the generation stays 1.
#[test]
fn an_opening_the_session_table_refuses_fails_in_the_next_turn_and_backs_off() {
    scene_built(0x5EA, slot_zero, &[], 0, |mut scene| {
        scene.open(1);
        let owner = crate::net::datagram::PeerId(0);
        let sessions = scene.driver.client_mut().sessions_mut();
        let issued = sessions.view(owner).issued;
        sessions.set_counters(owner, issued, u64::MAX);
        sessions.set_send(owner, u64::MAX);
        let asked = Request::Invalidate { low: 0, high: 1 };
        let spent = scene.submit(key(1), asked, &[], 40_000);
        scene.round();
        let refused = scene.end(spent, 1);
        let opened_us = refused.decided_us;
        let read = |scene: &Scene<'_, '_>| {
            let record = scene.driver.record();
            (
                record.standing,
                record.failed,
                scene.driver.client().state(),
            )
        };
        let opening = Standing::Opening {
            began_us: opened_us,
        };
        assert_eq!(
            (refused.outcome, read(&scene)),
            (
                Outcome::OwnerUnavailable,
                (opening, 0, SessionState::Failed)
            ),
            "premise: a refusal for no session opened, and the session table refused the opening at once"
        );
        scene.round();
        let next_open_us = opened_us + ROUND_US + OPEN_US;
        let down = Standing::Down { next_open_us };
        assert_eq!(
            read(&scene),
            (down, 1, SessionState::Failed),
            "the refused opening fails in the next turn and backs off one opening time"
        );
        while scene.now() <= next_open_us + ROUND_US {
            scene.round();
        }
        let again = Standing::Down {
            next_open_us: next_open_us + ROUND_US + 2 * OPEN_US,
        };
        assert_eq!(
            read(&scene),
            (again, 2, SessionState::Failed),
            "the next opening is refused alike and backs off two opening times"
        );
        assert_eq!(
            (scene.hellos.len(), scene.driver.session_generation(0)),
            (1, 1),
            "no HELLO left beside the first session's"
        );
    });
}

/// A get that its session ends inside a turn's offers shows the session policy the lost session in that turn. A get's GET has left, and no reply reaches the driver, when the session's send sequence is set to its end. The offer of an invalidate finds no sequence: the engine ends the session there, behind the turn's step, and the get with it, and the INVALIDATE stays unsent. The turn's second read writes the get's terminal at that turn's time and shows the policy its ending ahead of the request's retirement, so the record reads an opening begun in that turn and the HELLO leaves in the next. With that ending unshown the record stood up until the invalidate's next offer was refused, one turn later.
#[test]
fn a_get_its_session_ends_inside_a_turns_offers_opens_in_that_turn() {
    let stored = payload(30_000, 3);
    scene_built(0x0FE, slot_zero, &[(key(1), 0, &stored)], 0, |mut scene| {
        scene.open(1);
        scene.cut_replies();
        let flying = scene.submit(key(1), Request::Get, &[], 40_000);
        scene.round();
        scene.round();
        let owner = crate::net::datagram::PeerId(0);
        (scene.driver.client_mut().sessions_mut()).set_send(owner, u64::MAX);
        let asked = Request::Invalidate { low: 0, high: 1 };
        let unsent = scene.submit(key(2), asked, &[], 40_000);
        let now = scene.now();
        scene.round();
        let Taken::Done(ended) = scene.take(flying) else {
            panic!("the get's ending inside the offers was left unread")
        };
        assert_eq!(
            (ended.outcome, ended.decided_us),
            (Outcome::Failed, now),
            "its session ended the get"
        );
        let opening = Standing::Opening { began_us: now };
        assert_eq!(
            scene.driver.record().standing,
            opening,
            "the ending decided inside the offers was not shown in its turn"
        );
        assert_eq!(
            scene.take(unsent),
            Taken::Pending,
            "premise: the invalidate's refusal has not come"
        );
        scene.round();
        assert_eq!(scene.hellos, [ROUND_US, now + ROUND_US]);
    });
}

/// A put that its session ends inside a turn's offers is weighed as any put the engine ends `Unknown`: the turn's second read writes its terminal and shows the session policy its silence in that turn. The put's BEGIN has left, and no reply reaches the driver, when an invalidate's offer finds the send sequence spent and the engine ends the session and the put there. From that turn the record holds a silence deadline one floor past the put's admission. The invalidate's next offer is refused `NoSession` one turn later and opens ahead of that deadline.
#[test]
fn a_put_its_session_ends_inside_a_turns_offers_sets_the_silence_deadline_in_that_turn() {
    let (put, sent) = put_of(20_000, 5);
    scene_built(0x0FD, slot_zero, &[], 0, |mut scene| {
        scene.open(1);
        scene.cut_replies();
        let flying = scene.submit(key(1), put, &sent, 40_000);
        scene.round();
        scene.round();
        let owner = crate::net::datagram::PeerId(0);
        (scene.driver.client_mut().sessions_mut()).set_send(owner, u64::MAX);
        let asked = Request::Invalidate { low: 0, high: 1 };
        let unsent = scene.submit(key(2), asked, &[], 40_000);
        let now = scene.now();
        scene.round();
        let Taken::Done(ended) = scene.take(flying) else {
            panic!("the put's ending inside the offers was left unread")
        };
        assert_eq!(
            (ended.outcome, ended.decided_us),
            (Outcome::Unknown, now),
            "its session ended a put whose BEGIN had left"
        );
        // The engine's observer behind that ending: the spent send sequence took the session out of the engine's session table, so the observer reads no active session, while the engine's state still reads `Active` and its count of activating READYs stands at one.
        let seen = (scene.driver.peers().next())
            .expect("the one endpoint's row")
            .session;
        assert_eq!(
            (seen.state, seen.activations, seen.active),
            (SessionState::Active, 1, None),
            "the observer behind a spent send sequence"
        );
        let admitted_us = ended.admitted_us.expect("the engine admitted the put");
        let silent = Standing::Up {
            silence_us: Some(admitted_us + POLICY.silence_floor_us),
        };
        assert_eq!(
            scene.driver.record().standing,
            silent,
            "the ending decided inside the offers was not shown in its turn"
        );
        let refused = scene.end(unsent, 1);
        assert_eq!(refused.outcome, Outcome::OwnerUnavailable);
        let opening = Standing::Opening {
            began_us: refused.decided_us,
        };
        assert_eq!(
            scene.driver.record().standing,
            opening,
            "the refusal opens ahead of the silence deadline"
        );
    });
}

/// A put that ends `NotStarted` shows the session policy nothing, and the refusal behind it opens at once, for a get as for a put. A put is admitted, and before a send call is offered its BEGIN the session's send sequence is set to its end: the next poll's BEGIN finds no sequence, the engine ends the session there and the put `NotStarted`, and no frame of it leaves. No datagram reached the client since the put's admission, yet the record stays up with no silence deadline at the put's end and through the floor past its admission and two opening times more, the generation stays 1 and no HELLO leaves: only a put a send call was offered a frame of is a candidate for silence. The next request, a get or a put, is then refused `NoSession`: it ends `OwnerUnavailable` with no admission, the driver opens in that turn, one HELLO leaves in the next, and a put and its get are served under the second generation.
#[test]
fn a_put_ended_not_started_shows_no_silence_and_the_refusal_behind_it_opens_at_once() {
    let (put, sent) = put_of(20_000, 5);
    for (asked, bytes) in [(Request::Get, Vec::new()), put_of(20_000, 6)] {
        scene_built(0x0F5, slot_zero, &[], 0, |mut scene| {
            scene.open(1);
            let before = arrivals(&scene);
            let admitted_us = scene.now();
            let unsent = scene.submit(key(1), put, &sent, 400_000);
            // This round's turn admits the put, whose BEGIN waits for the next poll.
            scene.round();
            let owner = crate::net::datagram::PeerId(0);
            (scene.driver.client_mut().sessions_mut()).set_send(owner, u64::MAX);
            let now = scene.now();
            scene.round();
            let Taken::Done(ended) = scene.take(unsent) else {
                panic!("the put its session ended ahead of its first frame was left pending")
            };
            assert_eq!(
                (ended.outcome, ended.admitted_us, ended.decided_us),
                (Outcome::NotStarted, Some(admitted_us), now),
                "premise: the engine admitted the put and ended it with no frame offered"
            );
            assert_eq!(
                (scene.begins.len(), arrivals(&scene).0 - before.0),
                (0, 0),
                "premise: no BEGIN left, and no datagram reached the client since the admission"
            );
            assert_eq!(
                reads(&scene),
                FIRST_UP,
                "a put that ended NotStarted showed silence"
            );
            let until_us = admitted_us + POLICY.silence_floor_us + 2 * OPEN_US + ROUND_US;
            while scene.now() <= until_us {
                scene.round();
                assert_eq!(reads(&scene), FIRST_UP, "the unsent put opened a session");
            }
            let refused = scene.submit(key(2), asked, &bytes, 40_000);
            let refusal = scene.end(refused, 1);
            assert_eq!(
                (refusal.outcome, refusal.admitted_us),
                (Outcome::OwnerUnavailable, None),
                "the engine holds no session for {asked:?}"
            );
            let opening = Standing::Opening {
                began_us: refusal.decided_us,
            };
            assert_eq!(
                scene.driver.record().standing,
                opening,
                "the refusal of {asked:?} for no session opens in its turn"
            );
            scene.open(2);
            assert_eq!(
                scene.hellos[1..],
                [refusal.decided_us + ROUND_US],
                "one HELLO opened the session"
            );
            serve(&mut scene, 3, false);
            scene.drain();
        });
    }
}

/// With the send sequence at `u64::MAX`, a second invalidate for the same key and interval stays pending and the session policy stays `Up` until the first invalidate expires. A different interval makes the second invalidate eligible on submission. In both cases, the driver reports `OwnerUnavailable` and enters `Opening` one round after the second invalidate becomes eligible.
#[test]
fn an_invalidate_held_unoffered_shows_the_policy_no_refusal_until_the_turn_that_offers_it() {
    for same in [true, false] {
        scene_built(0x1DE, slot_zero, &[], 0, |mut scene| {
            scene.open(1);
            let rule = Rule::new(Selector::Kind(Kind::Invalidated), Effect::Drop);
            let chain =
                Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
            scene.net.borrow_mut().set_rules(chain);
            let asked = Request::Invalidate { low: 0, high: 9 };
            let deadline_us = scene.now() + 3_000;
            let sent = scene.submit(key(1), asked, &[], 3_000);
            scene.round();
            let sessions = scene.driver.client_mut().sessions_mut();
            sessions.set_send(crate::net::datagram::PeerId(0), u64::MAX);
            let other = Request::Invalidate { low: 10, high: 19 };
            let held = scene.submit(key(1), if same { asked } else { other }, &[], 40_000);
            let offered_us = if same { deadline_us } else { scene.now() };
            while scene.now() < offered_us {
                scene.round();
                assert_eq!(
                    (scene.driver.record().standing, scene.take(held)),
                    (Standing::Up { silence_us: None }, Taken::Pending),
                    "an invalidate that waits unoffered showed the policy a refusal"
                );
            }
            let refused = scene.end(held, 2);
            assert_eq!(
                (refused.outcome, refused.admitted_us, refused.decided_us),
                (Outcome::OwnerUnavailable, None, offered_us + ROUND_US),
                "the turn behind the one that left the invalidate unsent refuses it: {same}"
            );
            let opening = Standing::Opening {
                began_us: offered_us + ROUND_US,
            };
            assert_eq!(scene.driver.record().standing, opening, "{same}");
            let ended = scene.end(sent, 40).outcome;
            let expected = if same {
                Outcome::Expired
            } else {
                Outcome::Failed
            };
            assert_eq!(ended, expected, "the sent one's ending: {same}");
        });
    }
}

/// At the session generation's last value a request shows the session policy nothing: the sessions from there on read one generation, so a request of the session before would read as one of the standing session. A READY replaces the session at the last value while a get is in flight, whose replies the link drops. The engine ends the get by its session, and the record stays up with no opening behind it. One generation below the last, the same get is of the generation before and opens nothing either.
#[test]
fn a_request_admitted_at_the_generations_last_value_shows_the_policy_nothing() {
    let stored = payload(30_000, 3);
    for generation in [u64::MAX - 1, u64::MAX] {
        scene_built(
            0x1A57E,
            slot_zero,
            &[(key(1), 0, &stored)],
            0,
            |mut scene| {
                scene.open(1);
                scene.driver.start_generation_at(generation);
                scene.cut_replies();
                let id = scene.submit(key(1), Request::Get, &[], 40_000);
                scene.round();
                scene.round();
                let now = scene.now();
                scene.driver.lose_session(now);
                let ended = scene.end(id, 100);
                assert_eq!(ended.outcome, Outcome::Failed, "its session ended the get");
                assert_eq!(
                    (
                        scene.driver.record().standing,
                        scene.driver.session_generation(0)
                    ),
                    (Standing::Up { silence_us: None }, u64::MAX),
                    "a get of the session before opened a session from generation {generation}"
                );
            },
        );
    }
}

/// An owner drops every frame of a session it does not hold. An owner relaunched in place receives a get's and a put's frames under the session its predecessor held: its session table refuses each, no handler sees one, and it sends nothing. Both requests end inside the silence floor, so no HELLO has left when the owner's counts are read.
#[test]
fn an_owner_drops_every_frame_of_a_session_it_does_not_hold() {
    scene_built(0x0DD, slot_zero, &[], 1, |mut scene| {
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

/// Bytes that parse as no frame: a datagram the driver's client drops whoever sent it.
const UNPARSEABLE: [u8; 40] = [0xA5; 40];

/// A keyed frame of the standing session that the driver's client has admitted. Each further copy comes from the owner's address and bears the owner's tag, and the client's session table refuses it: as a repeat while its session stands, and as a frame of an earlier session once a later one does.
fn admitted_frame(scene: &mut Scene<'_, '_>, name: u8) -> Vec<u8> {
    let (put, sent) = put_of(20_000, u64::from(name));
    let id = scene.submit(key(name), put, &sent, 400_000);
    assert_eq!(scene.end(id, 4_000).outcome, Outcome::Published);
    let id = scene.submit(key(name), Request::Get, &[], 400_000);
    let mut copied = None;
    for _ in 0..4_000 {
        scene.round();
        // What the owner sent in this round is in flight toward the driver until the next round's turn.
        scene.net.borrow_mut().retain(0, |bytes| {
            let header = Message::decode(0, 0, 0, bytes).header;
            if header.is_some_and(|header| header.kind == Kind::Data) {
                copied = Some(bytes.to_vec());
            }
            true
        });
        if let Taken::Done(terminal) = scene.take(id) {
            assert_eq!(terminal.outcome, Outcome::Complete, "premise: the get ends");
            return copied.expect("a DATA frame of the get was in flight");
        }
    }
    panic!("the get ends within its rounds");
}

/// What reached the driver's client and what its session table refused: the datagrams the link delivered toward the driver, and the frames the table refused as repeated, as old or as another session's.
pub(super) fn arrivals(scene: &Scene<'_, '_>) -> (u64, u64) {
    let refused = scene.driver.client().session_report();
    (
        scene.net.borrow().report(0).delivered,
        refused.stale + refused.duplicate + refused.mismatched,
    )
}

/// How often the link delivered each of the scene's stray datagrams toward the driver behind the first `logged` entries of its delivery log, which must be whole. A stray counts by its bytes, so the entries ahead of `logged` are left out: the owner's own delivery of a reply that a stray copies stands among them.
fn stray_deliveries(scene: &Scene<'_, '_>, logged: usize) -> Vec<u64> {
    let count = |stray: &Vec<u8>| deliveries_of(scene, stray, logged);
    scene.strays.iter().map(count).collect()
}

/// What the driver holds of its session: the policy's standing, the session generation, the engine's state and the count of the HELLOs the scene listed so far, which is no count of sends: the doc of the scene's field `hellos` states what the list leaves out.
fn reads(scene: &Scene<'_, '_>) -> (Standing, u64, SessionState, usize) {
    (
        scene.driver.record().standing,
        scene.driver.session_generation(0),
        scene.driver.client().state(),
        scene.hellos.len(),
    )
}

/// What a driver reads whose first session stands with no silence deadline and no HELLO beside the first.
const FIRST_UP: (Standing, u64, SessionState, usize) = (
    Standing::Up { silence_us: None },
    1,
    SessionState::Active,
    1,
);

/// Datagrams the client drops are no word of the owner's: behind a relaunch in place the driver opens again though such datagrams arrive in every round. The owner is relaunched in place, its successor up at once, while the session reads up at the driver and the route still binds that session's tenure. From the relaunch on every round delivers two datagrams toward the driver: one that does not parse, and a keyed frame from the owner's address that the session table refuses. A get admitted behind the relaunch ends by the engine's wait with its first GET frame taken: it shows silence and sets the deadline one floor past its admission, though two datagrams a round reached the client since that admission. The deadline stands under that traffic until its own turn, which opens with no case code opening, no refusal forced and the route as it was: one HELLO leaves, its READY starts the second generation within the floor and two opening times of the get's end, and a put ends `Published` and its get `Complete` with the put's bytes while the traffic goes on.
#[test]
fn a_driver_behind_a_relaunch_in_place_opens_again_under_datagrams_its_client_drops() {
    let wait_us = 1_000;
    scene_built(0xD20B, slot_zero, &[], 1, |mut scene| {
        scene.open(1);
        let repeated = admitted_frame(&mut scene, 7);
        let first = scene.owner.as_ref().expect("an owner stands");
        let shard = first.tenure().shard();
        let route = scene.routes.route(shard);
        assert!(
            matches!(route, Some(HighWater::Bound(_))),
            "premise: the route binds the session's tenure"
        );
        scene.kill();
        scene.launch();
        scene.strays = vec![UNPARSEABLE.to_vec(), repeated];
        assert_eq!(
            reads(&scene),
            FIRST_UP,
            "premise: the earlier session is still admitted at the driver"
        );
        let timed_out = scene.driver.counters().fetch.outcomes.timed_out;
        let (before, began) = (arrivals(&scene), scene.turn);
        let logged = scene.net.borrow().deliveries().0.len();
        let admitted_us = scene.now();
        let get = scene.submit(key(7), Request::Get, &[], wait_us);
        let ended = scene.end(get, wait_us / ROUND_US + 1);
        let waited = scene.driver.counters().fetch.outcomes.timed_out - timed_out;
        assert_eq!(
            (ended.outcome, ended.decided_us, waited),
            (Outcome::Expired, admitted_us + wait_us, 1),
            "premise: the engine's wait ended the get at its deadline"
        );
        let (since, rounds) = (arrivals(&scene), scene.turn - began);
        assert_eq!(
            (since.0 - before.0, since.1 - before.1),
            (2 * rounds, rounds),
            "premise: two datagrams a round reached the client since the admission, one of them refused by its session table"
        );
        let silence_us = admitted_us + POLICY.silence_floor_us;
        let armed = Standing::Up {
            silence_us: Some(silence_us),
        };
        let set = scene.driver.record().standing;
        let mut stood = true;
        while scene.now() < silence_us {
            scene.round();
            stood &= reads(&scene) == (armed, 1, SessionState::Active, 1);
        }
        let bound = scene.routes.route(shard);
        // The deadline's turn opens, and the HELLO leaves in the next.
        scene.round();
        scene.round();
        let left = scene.hellos[1..].to_vec();
        assert_eq!(
            (set, stood, left),
            (armed, true, vec![silence_us + ROUND_US]),
            "the get's silence sets the deadline, the deadline stands under the dropped datagrams, and its turn sends one HELLO"
        );
        assert_eq!(
            bound, route,
            "premise: the route bound the earlier session's tenure until the opening"
        );
        let heal_us = ended.decided_us + POLICY.silence_floor_us + 2 * OPEN_US;
        while scene.driver.session_generation(0) == 1 && scene.now() <= heal_us {
            scene.round();
        }
        assert_eq!(
            scene.driver.session_generation(0),
            2,
            "the READY starts the next generation within the floor and two opening times of the get's end"
        );
        assert_eq!(
            stray_deliveries(&scene, logged),
            [scene.turn - began; 2],
            "each stray datagram reached the client once in every round through the opening"
        );
        serve(&mut scene, 8, false);
        assert_eq!(
            stray_deliveries(&scene, logged),
            [scene.turn - began; 2],
            "each stray datagram reached the client once in every round through the service"
        );
        scene.drain();
        assert_eq!(
            (scene.driver.session_generation(0), scene.hellos.len()),
            (2, 2),
            "one HELLO opened the one session that healed the client"
        );
    });
}

/// The control on a healthy owner: a deadline set under a slow owner stands through polls of dropped datagrams alone and is cleared by the owner's own datagram. As in [`a_short_wait_ends_under_a_long_put`], a put of 200,000 bytes is in flight when its owner stalls, and a get's wait ends inside the stall with its first GET frame taken and no datagram since: the get sets the deadline one floor past its admission. From there every round delivers a datagram that does not parse and a keyed frame the session table refuses, and the deadline stands as set after each such poll. The owner takes its next turn one round ahead of the deadline, so the poll of the deadline's own turn accepts its datagram beside the two it drops, which clears the deadline ahead of the time's judging. The put ends `Published` under the session it began in, and through the former deadline and the drain no HELLO leaves beside the first and the generation stays 1.
#[test]
fn a_deadline_stands_under_dropped_datagrams_and_the_owners_datagram_clears_it() {
    let (put, sent) = put_of(200_000, 11);
    scene_built(0x10AE, slot_zero, &[], 0, |mut scene| {
        scene.open(1);
        let repeated = admitted_frame(&mut scene, 7);
        let timed_out = scene.driver.counters().fetch.outcomes.timed_out;
        let long = scene.submit(key(2), put, &sent, 5_000_000);
        for _ in 0..4 {
            scene.round();
        }
        scene.silent = true;
        for _ in 0..5 {
            scene.round();
        }
        let deadline_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(1), Request::Get, &[], 3 * ROUND_US);
        let waited = scene.end(short, 4);
        assert_eq!(
            (
                waited.outcome,
                scene.driver.counters().fetch.outcomes.timed_out - timed_out
            ),
            (Outcome::Expired, 1),
            "premise: the engine's wait ended the get"
        );
        let armed = Standing::Up {
            silence_us: Some(deadline_us),
        };
        let set = scene.driver.record().standing;
        scene.strays = vec![UNPARSEABLE.to_vec(), repeated];
        let (before, began) = (arrivals(&scene), scene.turn);
        // Each of these polls receives the two dropped datagrams and nothing else: the owner takes no turn.
        let mut stood = Vec::new();
        while scene.now() < deadline_us - ROUND_US {
            scene.round();
            stood.push(scene.driver.record().standing);
        }
        let (since, rounds) = (arrivals(&scene), scene.turn - began);
        assert_eq!(
            (since.0 - before.0, since.1 - before.1),
            (2 * rounds, rounds),
            "premise: each poll received the two dropped datagrams alone, one of them refused by the session table"
        );
        scene.silent = false;
        scene.round();
        let ahead = scene.driver.record().standing;
        assert_eq!(
            scene.now(),
            deadline_us,
            "premise: the next turn is the deadline's"
        );
        scene.round();
        let cleared = scene.driver.record().standing;
        assert_eq!(
            (set, stood.iter().all(|standing| *standing == armed), ahead),
            (armed, true, armed),
            "the deadline stands as set after each poll of dropped datagrams alone: {stood:?}"
        );
        assert_eq!(
            cleared,
            Standing::Up { silence_us: None },
            "the owner's datagram, accepted in the deadline's own turn, clears the deadline"
        );
        let outcome = scene.end(long, 5_000).outcome;
        assert_eq!(
            outcome,
            Outcome::Published,
            "the long put ended {outcome:?}"
        );
        assert!(
            scene.now() > deadline_us,
            "premise: the former deadline passed"
        );
        scene.drain();
        assert_eq!(
            (scene.driver.session_generation(0), scene.hellos.len()),
            (1, 1),
            "no session opened behind the first"
        );
    });
}

/// The heard side of the witness: a put that ends `Unknown` behind a datagram the client accepted since its admission shows no silence. The link loses the put's BEGIN, the caller cancels the put, and the owner, which holds no record of it, answers the engine's CANCEL with PUT ERROR `UnknownOutcome`. The client accepts that reply, which ends the put `Unknown`. The record stays up with no silence deadline at the put's end and through the floor past its admission and two opening times more, the generation stays 1 and no HELLO leaves.
#[test]
fn a_put_ended_unknown_behind_an_accepted_datagram_shows_no_silence() {
    let (put, sent) = put_of(20_000, 4);
    scene_built(0x0C9, slot_zero, &[], 0, |mut scene| {
        scene.open(1);
        let rule = Rule::new(Selector::Kind(Kind::PutBegin), Effect::Drop);
        let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let before = arrivals(&scene);
        let admitted_us = scene.now();
        let id = scene.submit(key(2), put, &sent, 40_000);
        scene.round();
        scene.round();
        assert!(scene.cancel(id), "a pending put takes its cancel");
        let (terminal, errors) = scene.end_seeing(id, 20, Kind::PutError);
        let since = arrivals(&scene);
        assert_eq!(
            (terminal.outcome, terminal.admitted_us, errors.as_slice()),
            (
                Outcome::Unknown,
                Some(admitted_us),
                &[Status::UnknownOutcome as u16][..]
            ),
            "premise: the owner's own reply ended the put unknown"
        );
        assert_eq!(
            (since.0 - before.0, since.1 - before.1),
            (1, 0),
            "premise: that reply is the one datagram that reached the client since the admission, and its session table refused none"
        );
        assert_eq!(
            reads(&scene),
            FIRST_UP,
            "a put that ended unknown behind an accepted datagram showed silence"
        );
        let until_us = admitted_us + POLICY.silence_floor_us + 2 * OPEN_US + ROUND_US;
        while scene.now() <= until_us {
            scene.round();
            assert_eq!(reads(&scene), FIRST_UP, "the heard put opened a session");
        }
        scene.drain();
    });
}

/// The test submits six GETs for one stored key at once. The first four GETs return the stored bytes. The link withholds each delivered datagram's device reference, keeping the four draining records charged to the peer's four-record share. The owner therefore answers the remaining two GETs with `RequestPressure`. Both reply outcomes preserve the policy state: the record stays up at generation 1, the silence deadline stays unset, and the HELLO count stays unchanged through the final GET and for the floor interval plus two opening intervals afterward.
#[test]
fn a_get_the_owner_refuses_under_pressure_shows_the_policy_nothing() {
    let stored = payload(30_000, 7);
    scene_built(0x4E, slot_zero, &[(key(1), 0, &stored)], 0, |mut scene| {
        scene.open(1);
        scene.net.borrow_mut().set_tx_release(TxRelease::Withheld);
        let deadline_us = scene.now() + 400_000;
        let ids: Vec<_> = (0..super::ENTRIES)
            .map(|_| scene.submit(key(1), Request::Get, &[], 400_000))
            .collect();
        let mut ended = Vec::new();
        for id in ids {
            let terminal = loop {
                match scene.take(id) {
                    Taken::Done(terminal) => break terminal,
                    Taken::Pending => {}
                    Taken::Gone => {
                        panic!("premise: a get's handle names it until its terminal is taken")
                    }
                }
                assert!(
                    scene.now() <= deadline_us,
                    "premise: each get has its terminal by its deadline"
                );
                scene.round();
                assert_eq!(
                    reads(&scene),
                    FIRST_UP,
                    "a get the owner decided showed the policy an ending"
                );
            };
            ended.push((terminal.outcome, terminal.endpoint));
        }
        let by = |outcome| {
            ended
                .iter()
                .filter(|got| **got == (outcome, Some(0)))
                .count()
        };
        let (complete, refused) = (by(Outcome::Complete), by(Outcome::Pressure));
        assert!(
            refused >= 1 && complete >= 1 && complete + refused == ended.len(),
            "premise: the owner's own reply decided each get, some complete and some under pressure: {ended:?}"
        );
        scene.net.borrow_mut().release_tx();
        scene.net.borrow_mut().set_tx_release(TxRelease::AtDelivery);
        let until_us = scene.now() + POLICY.silence_floor_us + 2 * OPEN_US;
        while scene.now() <= until_us {
            scene.round();
            assert_eq!(reads(&scene), FIRST_UP, "a refused get opened a session");
        }
        scene.drain();
    });
}

/// The limit of an idle client under the same traffic: no request, no opening. The owner is relaunched in place, its successor up at once, and from the relaunch on every round delivers a datagram that does not parse and a keyed frame the session table refuses. No get and no put is admitted behind the relaunch, and through the silence floor and two opening times the record stays up with no silence deadline, the generation stays 1 and no HELLO leaves: the dropped datagrams are no probe and no trigger. Each of those turns returns its own time: a poll that received datagrams schedules the next turn also where the client dropped every one of them, since the transport may hold more than one receive returned.
#[test]
fn an_idle_driver_behind_a_relaunch_in_place_opens_nothing_under_datagrams_its_client_drops() {
    scene_built(0x1D1E, slot_zero, &[], 1, |mut scene| {
        scene.open(1);
        let repeated = admitted_frame(&mut scene, 7);
        scene.kill();
        scene.launch();
        scene.strays = vec![UNPARSEABLE.to_vec(), repeated];
        let (before, began) = (arrivals(&scene), scene.turn);
        let until_us = scene.now() + POLICY.silence_floor_us + 2 * OPEN_US + ROUND_US;
        while scene.now() <= until_us {
            let turn_us = scene.now();
            let returned = scene.round();
            assert_eq!(reads(&scene), FIRST_UP, "an idle driver opened a session");
            assert_eq!(
                returned,
                Some(turn_us),
                "a turn whose poll received dropped datagrams alone returns its own time"
            );
        }
        let (since, rounds) = (arrivals(&scene), scene.turn - began);
        assert_eq!(
            (since.0 - before.0, since.1 - before.1),
            (2 * rounds, rounds),
            "premise: two datagrams a round reached the client, one of them refused by its session table"
        );
        scene.drain();
    });
}

/// What an opening over a late link left, read behind the scene's last round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Late {
    /// The driver's session generation.
    generation: u64,
    /// The epoch of the session both ends held before the link turned late.
    first_epoch: Option<u64>,
    /// The epoch of the session the client's engine holds active.
    client_epoch: Option<u64>,
    /// The epoch of the session the owner holds active for the client.
    owner_epoch: Option<u64>,
    /// Sessions the owner activated, the first among them.
    activations: u64,
    /// Sessions the client's session table activated, the first among them.
    client_activations: u64,
    /// Frames the client's session table refused as stale.
    stale: u64,
    /// Frames the client's session table refused as a mismatch.
    mismatched: u64,
}

impl Late {
    /// Whether both ends hold a session and hold the same one. Two ends that hold none do not agree.
    fn one_session(&self) -> bool {
        self.client_epoch.is_some() && self.client_epoch == self.owner_epoch
    }
}

/// Delivers every datagram of the scene `rounds` rounds late, in each direction.
fn deliver_late(scene: &Scene<'_, '_>, rounds: u64) {
    let late = Rule::new(Selector::Any, Effect::Delay(rounds));
    let chain = Chain::new(vec![late], &[], &MANIFEST);
    (scene.net.borrow_mut()).set_rules(chain.expect("a chain within the manifest"));
}

/// The epoch of the session the scene's owner holds active for the driver.
pub(super) fn owner_epoch(scene: &Scene<'_, '_>) -> Option<u64> {
    let owner = scene.owner.as_ref().expect("an owner stands");
    owner.session_epoch(crate::net::datagram::PeerId(0))
}

/// What the scene holds of its sessions, beside the epoch `first_epoch` of its first one.
fn late(scene: &Scene<'_, '_>, first_epoch: Option<u64>) -> Late {
    let owner = scene.owner.as_ref().expect("an owner stands");
    Late {
        generation: scene.driver.session_generation(0),
        first_epoch,
        client_epoch: scene.driver.client().session_epoch(),
        owner_epoch: owner_epoch(scene),
        activations: owner.session_report().activations,
        client_activations: scene.driver.client().session_report().activations,
        stale: scene.driver.client().session_report().stale,
        mismatched: scene.driver.client().session_report().mismatched,
    }
}

/// What the rounds of an opening over a late link showed behind the lost session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Opened {
    /// Whether a round ahead of the second generation read the engine's state `Failed` or the record down.
    failed_first: bool,
    /// HELLOs the scene listed behind the lost session.
    hellos: usize,
}

/// Opens the first session of a scene of `sizes` over a prompt link, then delivers every datagram `rounds` rounds late in each direction and shows the policy a lost session, which opens at once. Returns what the scene holds 20 of the fixtures' opening times on. The owner is healthy throughout and answers every frame in the round that delivers it, so a reply reaches the driver `2 × rounds` rounds behind the frame it answers.
fn an_opening_over_a_late_link(rounds: u64, sizes: Sizes) -> (Late, Opened) {
    let mut left = None;
    scene_sized(0x1A7E, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        let first_epoch = scene.driver.client().session_epoch();
        assert_eq!(
            (owner_epoch(&scene), first_epoch.is_some()),
            (first_epoch, true),
            "premise: both ends hold the first session"
        );
        deliver_late(&scene, rounds);
        let now = scene.now();
        scene.driver.lose_session(now);
        let sent = scene.hellos.len();
        let mut failed_first = false;
        for _ in 0..20 * OPEN_US / ROUND_US {
            scene.round();
            let down = matches!(scene.driver.record().standing, Standing::Down { .. });
            failed_first |= scene.driver.session_generation(0) == 1
                && (down || scene.driver.client().state() == SessionState::Failed);
        }
        let hellos = scene.hellos.len() - sent;
        let opened = Opened {
            failed_first,
            hellos,
        };
        left = Some((late(&scene, first_epoch), opened));
    });
    left.expect("the scene ran")
}

/// The control of the limit of late handshake replies, in two rows. A round trip of 4 ms stands inside the 5 ms between two bootstrap frames, so each reply echoes the last frame sent, and the one opening brings the second session at both ends. At a round trip of 5 ms each reply is read in the poll at which the resend of the frame it answers falls due, and that poll receives ahead of its own resend, so the reply still echoes the last frame sent and the one opening brings the session as well.
#[test]
fn handshake_replies_inside_one_resend_interval_open_the_session() {
    // The rounds the link holds each datagram in the row at the interval's end: a reply is read twice as many rounds behind the frame it answers.
    const TIE: u64 = 25;
    assert_eq!(
        2 * TIE * ROUND_US,
        client_config(0).bootstrap_retry_us,
        "premise: over a link that holds each datagram {TIE} rounds a reply is read one resend interval behind the frame it answers"
    );
    for rounds in [20, TIE] {
        let (left, opened) = an_opening_over_a_late_link(rounds, SIZES);
        assert_eq!(
            (
                left.generation,
                left.one_session(),
                left.client_epoch == left.first_epoch
            ),
            (2, true, false),
            "over a link that holds each datagram {rounds} rounds: {left:?}"
        );
        let first_try = Opened {
            failed_first: false,
            hellos: 1,
        };
        assert_eq!(
            opened, first_try,
            "over a link that holds each datagram {rounds} rounds the one opening behind the loss activates, with no failed opening and no second HELLO of a new bootstrap sequence ahead of it"
        );
    }
}

/// A handshake whose replies come later than one resend interval opens the session behind its spent HELLO train. A round trip of 6 ms passes the 5 ms between two bootstrap frames by one, and stands four times inside the opening time of 25 ms. Each CHALLENGE but the last reaches the client behind its next HELLO, which bears a fresh bootstrap sequence, and the client refuses it as stale, so the train of five HELLOs fails. The CHALLENGE to its last HELLO is then taken, and the READY to the CONFIRM it brings is read behind that CONFIRM's first repeat: it echoes a CONFIRM of the pending handshake and activates. In 20 opening times the second session stands at both ends on one epoch, each end activated one session behind the first, and no HELLO left behind the train's five.
#[test]
fn handshake_replies_later_than_one_resend_interval_open_the_session_behind_the_spent_train() {
    let (left, opened) = an_opening_over_a_late_link(30, SIZES);
    assert_eq!(
        (
            left.generation,
            left.one_session(),
            left.client_epoch == left.first_epoch
        ),
        (2, true, false),
        "{left:?}"
    );
    assert_eq!(
        (left.activations, left.client_activations),
        (2, 2),
        "each end activated one session behind the first: {left:?}"
    );
    let behind_the_train = Opened {
        failed_first: true,
        hellos: 1 + SIZES.bootstrap_attempts as usize,
    };
    assert_eq!(
        opened, behind_the_train,
        "the HELLO train failed first, and the handshake its last CHALLENGE resumed activated with no HELLO behind the train"
    );
    assert_eq!(
        (left.stale, left.mismatched),
        (u64::from(SIZES.bootstrap_attempts), 0),
        "the client refused the CHALLENGE to each HELLO that another HELLO followed, and no READY: {left:?}"
    );
}

/// A handshake whose four flights stand inside the opening time opens one session at both ends. The flights, 3 ms each, take 12 ms against an opening time of 25 ms. The session opens behind the spent HELLO train, in the round that reads the READY to the handshake's first CONFIRM. The train's last HELLO leaves `bootstrap_attempts` resend intervals behind the first, its CHALLENGE is read one reply time later and the READY to the CONFIRM it brings one more, so the session opens `bootstrap_attempts × bootstrap_retry_us + 2 × reply time` behind the opening's first HELLO: 32 ms here, which passes the opening time and stands inside twice the opening time, 50 ms, at which an opening in flight is abandoned. The policy counts one failed opening on the way. In the round that reads that READY both ends hold one session on the owner's new epoch, and each end has activated exactly one session behind the loss.
#[test]
fn a_handshake_whose_four_flights_fit_the_opening_time_opens_one_session_at_both_ends() {
    const LATE: u64 = 30;
    scene_sized(0x1A7E, slot_zero, &[], SIZES, |mut scene| {
        scene.open(1);
        let first_epoch = scene.driver.client().session_epoch();
        deliver_late(&scene, LATE);
        let now = scene.now();
        scene.driver.lose_session(now);
        let sent = scene.hellos.len();
        let failed = std::cell::Cell::new(0);
        rounds_until(&mut scene, 2 * OPEN_US / ROUND_US, |scene| {
            failed.set(failed.get().max(scene.driver.record().failed));
            scene.driver.session_generation(0) == 2
        });
        let left = late(&scene, first_epoch);
        assert_eq!(
            (
                left.one_session(),
                left.client_epoch == first_epoch,
                left.activations,
                left.client_activations
            ),
            (true, false, 2, 2),
            "both ends hold one session on a new epoch, and each activated one session behind the loss: {left:?}"
        );
        let reply_us = 2 * LATE * ROUND_US;
        let retry_us = client_config(0).bootstrap_retry_us;
        let opened_us = scene.now() - ROUND_US - scene.hellos[sent];
        assert_eq!(
            (opened_us, failed.get()),
            (
                u64::from(SIZES.bootstrap_attempts) * retry_us + 2 * reply_us,
                1
            ),
            "the READY that activates is read `bootstrap_attempts` resend intervals and two reply times behind the opening's first HELLO, behind the one failed opening the policy counts"
        );
        assert!(
            OPEN_US < opened_us && opened_us < 2 * OPEN_US,
            "premise: the session opens behind the opening time and inside twice the opening time"
        );
    });
}

/// The limit of a late READY. A READY activates only while its handshake stands pending, and under turns at each returned time, over a link that takes each frame in the turn that draws it, the HELLO behind a CONFIRM's spent repeats drops the handshake `(CONFIRM_REPEATS + 1) × bootstrap_retry_us` behind its first CONFIRM, 15 ms here. A round trip of 16 ms passes that: each READY reaches the client behind that HELLO, names a handshake the client dropped and is refused as a mismatch. No session opens in 20 opening times and the client holds its first session, while the owner, which activates a session on a train's first CONFIRM, has activated more sessions than the client.
#[test]
fn handshake_replies_later_than_the_span_of_a_confirm_and_its_repeats_open_no_session() {
    const LATE: u64 = 80;
    let span_us = (u64::from(CONFIRM_REPEATS) + 1) * client_config(0).bootstrap_retry_us;
    assert!(
        2 * LATE * ROUND_US > span_us,
        "premise: a READY is read later than the span of its first CONFIRM and that CONFIRM's repeats"
    );
    let (left, _) = an_opening_over_a_late_link(LATE, SIZES);
    assert_eq!(
        (left.generation, left.client_epoch, left.client_activations),
        (1, left.first_epoch, 1),
        "the client holds its first session and activated no other: {left:?}"
    );
    assert!(
        left.owner_epoch > left.first_epoch && left.activations > left.client_activations,
        "the owner activated sessions the client never held, and holds one of them: {left:?}"
    );
    assert!(
        left.mismatched > 0,
        "premise: READYs reached the client behind the HELLO that dropped their handshake: {left:?}"
    );
}

/// The other side of the limit of late handshake replies, where a resend train ends in a CONFIRM. With [`CONFIRM_REPEATS`] bootstrap resends the train behind a CHALLENGE is the CONFIRM and its repeats. Over the same round trip of 6 ms each CHALLENGE but the last is read behind the next HELLO and refused as stale, the HELLO train fails, and the CHALLENGE to its last HELLO resumes the handshake. The READY that answers the first CONFIRM of the train behind it is read one repeat in, echoes a CONFIRM of the pending handshake and activates: the one opening brings the second session at both ends, with one activation at the owner behind the first. The client counts one stale reply for each HELLO of the train that another HELLO follows, the CHALLENGE that answers it, which is one for each of the `bootstrap_attempts` resends, and no other refusal: a client that refused the READY to the first CONFIRM, or the READY to its first repeat, would count more.
#[test]
fn a_late_ready_to_the_first_confirm_behind_a_spent_hello_train_opens_the_session() {
    let sizes = Sizes {
        bootstrap_attempts: CONFIRM_REPEATS,
        ..SIZES
    };
    let (left, _) = an_opening_over_a_late_link(30, sizes);
    assert_eq!(
        (
            left.generation,
            left.one_session(),
            left.client_epoch == left.first_epoch,
            left.activations
        ),
        (2, true, false, 2),
        "{left:?}"
    );
    assert_eq!(
        (left.stale, left.mismatched),
        (u64::from(sizes.bootstrap_attempts), 0),
        "the client refused the CHALLENGE to each HELLO that another HELLO followed, and no READY: {left:?}"
    );
}

/// What a scene of [`readys_held`] left, read in the round at which its rounds ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    late: Late,
    /// READYs the client's session table refused since the first session.
    refused: u64,
    /// HELLOs the scene listed since the first session.
    hellos: usize,
    /// The next-open time of the backoff the record read behind the train's failure, in generation one with the engine's state `Failed`; `None` where no round read both.
    backoff_us: Option<u64>,
    /// The time of the round that read the READY at which the scene's rounds ended.
    read_us: u64,
    /// The engine's session state in that round.
    state: SessionState,
}

/// The rounds from the send of a handshake's first CONFIRM to the turn behind its last repeat at which the client draws its next bootstrap frame or fails its train: `CONFIRM_REPEATS + 1` resend intervals.
fn confirm_span_rounds() -> u64 {
    (u64::from(CONFIRM_REPEATS) + 1) * client_config(0).bootstrap_retry_us / ROUND_US
}

/// The bound of a late READY to a CONFIRM of a spent train, in a scene whose client resends a bootstrap frame [`CONFIRM_REPEATS`] times. The link holds every READY `opening_times` of that client's opening times behind the first session and delivers every other datagram as sent. The policy is shown a lost session and opens at once. The CHALLENGE comes in the next round, so the train behind it is the CONFIRM and its two repeats, the last of them two resend intervals into an opening time of three. With no READY taken before, the train fails one opening time in, and the next opening draws its HELLO one backoff later, two opening times in. Rounds until the client has taken a READY of the train as the second generation or refused the train's third, and returns what the scene holds in that round.
fn a_confirm_train_whose_readys_are_held(opening_times: u64) -> Held {
    let sizes = Sizes {
        bootstrap_attempts: CONFIRM_REPEATS,
        ..SIZES
    };
    readys_held(sizes, 0, opening_times * confirm_span_rounds())
}

/// A scene of `sizes` whose link loses the first `lost` READYs behind the first session, holds every later READY `rounds` rounds and delivers every other datagram as sent. The policy is shown a lost session and opens at once, and the CHALLENGE comes in the next round. Rounds until the client has taken a READY as the second generation or refused each READY that the link delivers of the train behind the CHALLENGE, a CONFIRM and as many repeats as `sizes` and [`CONFIRM_REPEATS`] allow, at most `rounds` and one span of a CONFIRM's repeats more, and returns what the scene holds in that round. A loss count that leaves no READY of that train is refused.
fn readys_held(sizes: Sizes, lost: u32, rounds: u64) -> Held {
    let train = 1 + sizes.bootstrap_attempts.min(CONFIRM_REPEATS);
    assert!(
        lost < train,
        "the link delivers at least one READY of the train's {train}"
    );
    let refused = |scene: &Scene<'_, '_>| {
        let report = scene.driver.client().session_report();
        report.stale + report.mismatched
    };
    let mut left = None;
    scene_sized(0x1A80, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        let first_epoch = scene.driver.client().session_epoch();
        assert_eq!(
            (owner_epoch(&scene), first_epoch.is_some()),
            (first_epoch, true),
            "premise: both ends hold the first session"
        );
        let (before, sent) = (refused(&scene), scene.hellos.len());
        let hold = Effect::Delay(rounds);
        let rules = vec![
            Rule::new(Selector::Kind(Kind::Ready), Effect::Drop).window(0, lost),
            Rule::new(Selector::Kind(Kind::Ready), hold),
        ];
        let chain = Chain::new(rules, &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        let now = scene.now();
        scene.driver.lose_session(now);
        let backoff = std::cell::Cell::new(None);
        rounds_until(&mut scene, rounds + confirm_span_rounds(), |scene| {
            let failed = scene.driver.session_generation(0) == 1
                && scene.driver.client().state() == SessionState::Failed;
            if let (true, None, Standing::Down { next_open_us }) =
                (failed, backoff.get(), scene.driver.record().standing)
            {
                backoff.set(Some(next_open_us));
            }
            scene.driver.session_generation(0) == 2
                || refused(scene) - before == u64::from(train - lost)
        });
        left = Some(Held {
            late: late(&scene, first_epoch),
            refused: refused(&scene) - before,
            hellos: scene.hellos.len() - sent,
            backoff_us: backoff.get(),
            read_us: scene.now() - ROUND_US,
            state: scene.driver.client().state(),
        });
    });
    left.expect("the scene ran")
}

/// A READY to a train's first CONFIRM activates behind that CONFIRM's last repeat. Held one opening time, it is read in the turn at which the train's resends are spent, ahead of that turn's tick, and it names the pending handshake and echoes one of its CONFIRMs: the session opens ahead of the train's end, so no round reads a failed opening, the opening's one HELLO stands, no READY is refused, and the second session opens at both ends.
#[test]
fn a_ready_to_a_trains_first_confirm_read_behind_its_last_repeat_opens_the_session() {
    let left = a_confirm_train_whose_readys_are_held(1);
    let late = left.late;
    assert_eq!(
        (
            late.generation,
            late.one_session(),
            late.client_epoch == late.first_epoch,
            left.refused,
            left.hellos
        ),
        (2, true, false, 0, 1),
        "{left:?}"
    );
    assert_eq!(
        (left.backoff_us, left.state),
        (None, SessionState::Active),
        "the session opened ahead of the train's end, so no round read a failed opening: {left:?}"
    );
}

/// A READY to a CONFIRM of a spent train activates while the handshake stands pending, and the train's failure leaves it pending, since it draws no frame. Held two opening times, the READY to the train's first CONFIRM is read behind the train's failure, in the turn at which the backoff ends and the next opening falls due. That turn's poll receives ahead of the opening's draw, so the READY still names the pending handshake and activates: the opening's one HELLO stands, no READY is refused, and the second session opens at both ends.
#[test]
fn a_ready_to_a_spent_trains_first_confirm_read_in_the_turn_of_the_next_opening_opens_the_session()
{
    let left = a_confirm_train_whose_readys_are_held(2);
    let late = left.late;
    assert_eq!(
        (
            late.generation,
            late.one_session(),
            late.client_epoch == late.first_epoch,
            left.refused,
            left.hellos
        ),
        (2, true, false, 0, 1),
        "{left:?}"
    );
    assert_eq!(
        (left.backoff_us, left.state),
        (Some(left.read_us), SessionState::Active),
        "the READY was read behind the train's failure, in the turn at which the next opening falls due, and that turn started no opening: {left:?}"
    );
}

/// The edge of a late READY's limit on a client whose resends outlast a CONFIRM's repeats. Every datagram but a READY arrives as sent, so the CHALLENGE is prompt and the opening does not fail. Held `(CONFIRM_REPEATS + 1) × bootstrap_retry_us`, the READY to the first CONFIRM is read in the turn at which the HELLO behind the CONFIRM's spent repeats falls due, ahead of that draw: it activates, with the opening's one HELLO, no READY refused, no failed opening read, and one activation at each end behind the first.
#[test]
fn a_ready_read_in_the_turn_of_the_hello_behind_its_confirms_repeats_opens_the_session() {
    let left = readys_held(SIZES, 0, confirm_span_rounds());
    let late = left.late;
    assert_eq!(
        (
            late.generation,
            late.one_session(),
            late.client_epoch == late.first_epoch,
            left.refused,
            left.hellos
        ),
        (2, true, false, 0, 1),
        "{left:?}"
    );
    assert_eq!(
        (
            left.backoff_us,
            left.state,
            late.activations,
            late.client_activations
        ),
        (None, SessionState::Active, 2, 2),
        "the session opened with no failed opening read and one activation at each end behind the first: {left:?}"
    );
}

/// One round later the same READY opens no session. Held one round longer, the READY to the first CONFIRM is read behind the HELLO that follows the CONFIRM's spent repeats: it names a handshake that HELLO dropped and is refused, as the READYs to the two repeats are. The client holds its first session, a second HELLO left, and the owner, which activated a session on the first CONFIRM, holds a later one.
#[test]
fn a_ready_read_one_round_behind_the_hello_behind_its_confirms_repeats_is_refused() {
    let left = readys_held(SIZES, 0, confirm_span_rounds() + 1);
    let late = left.late;
    assert_eq!(
        (
            late.generation,
            late.client_epoch,
            left.refused,
            left.hellos
        ),
        (1, late.first_epoch, 3, 2),
        "the client refused each READY of the handshake and holds its first session: {left:?}"
    );
    assert_eq!(
        (late.stale, late.mismatched),
        (0, 3),
        "each of the three names a handshake the client dropped: {left:?}"
    );
    assert!(
        late.owner_epoch > late.first_epoch,
        "the owner holds a session behind the one the client holds: {left:?}"
    );
}

/// A READY to the last CONFIRM of a spent train, read behind the train's end, opens the session. The client resends a bootstrap frame [`CONFIRM_REPEATS`] times, the link loses the READYs to the train's first CONFIRM and to its first repeat, and it holds the READY to the last repeat two resend intervals. The train fails with no READY read, and the READY to its last CONFIRM is read inside the backoff, ahead of the next opening's HELLO: it echoes the client's last bootstrap frame and activates, with the opening's one HELLO and no READY refused.
#[test]
fn a_ready_to_the_last_confirm_of_a_spent_train_read_behind_its_end_opens_the_session() {
    let sizes = Sizes {
        bootstrap_attempts: CONFIRM_REPEATS,
        ..SIZES
    };
    let two_intervals = 2 * client_config(0).bootstrap_retry_us / ROUND_US;
    let left = readys_held(sizes, CONFIRM_REPEATS, two_intervals);
    let late = left.late;
    assert_eq!(
        (
            late.generation,
            late.one_session(),
            late.client_epoch == late.first_epoch,
            left.refused,
            left.hellos
        ),
        (2, true, false, 0, 1),
        "{left:?}"
    );
    assert!(
        left.backoff_us
            .is_some_and(|next_open_us| left.read_us < next_open_us),
        "the READY was read behind the train's failure and inside its backoff, ahead of the next opening: {left:?}"
    );
}

/// A READY to a spent train's last CONFIRM read behind the next opening's HELLO is refused, as each READY of that train is. Held three opening times, it reaches the client behind the HELLO that the policy's next opening drew one backoff behind the train's failure, and names a handshake that HELLO dropped. The client refuses it as it refused the two before it and holds its first session, while the owner, which activated a session on the train's CONFIRM, holds a later one.
#[test]
fn a_ready_to_a_spent_trains_last_confirm_read_behind_the_next_openings_hello_is_refused() {
    let left = a_confirm_train_whose_readys_are_held(3);
    let late = left.late;
    assert_eq!(
        (
            late.generation,
            late.client_epoch,
            left.refused,
            left.hellos
        ),
        (1, late.first_epoch, 3, 2),
        "the client refused each READY of the train and holds its first session: {left:?}"
    );
    assert!(
        late.owner_epoch > late.first_epoch,
        "the owner holds a session behind the one the client holds: {left:?}"
    );
}

/// The served path over the same late link, from the policy's own trigger. Over a round trip of 6 ms the first session serves a get, late. One get whose wait of 300 microseconds ends ahead of any reply then sets the silence deadline, no datagram comes inside the floor, and the policy opens. The opening's HELLO train fails, the CHALLENGE to its last HELLO resumes the handshake, and the READY to its first CONFIRM, read behind that CONFIRM's repeat, activates: the client ends on the owner's newest epoch, each end activated one session behind the first, and the same get as before, with the same wait, is served again.
#[test]
fn one_short_wait_over_a_late_link_opens_a_session_that_serves() {
    let stored = payload(100, 6);
    scene_built(
        0x1A7F,
        slot_zero,
        &[(key(1), 0, &stored)],
        0,
        |mut scene| {
            scene.open(1);
            let first_epoch = scene.driver.client().session_epoch();
            deliver_late(&scene, 30);
            let served = scene.submit(key(1), Request::Get, &[], 60_000);
            assert!(
                scene.end(served, 700).bytes() == stored.as_slice(),
                "premise: the first session serves across the late link"
            );
            // Every resend's reply has arrived before the short get is admitted.
            for _ in 0..300 {
                scene.round();
            }
            let short = scene.submit(key(1), Request::Get, &[], 3 * ROUND_US);
            assert_eq!(scene.end(short, 4).outcome, Outcome::Expired);
            rounds_until(&mut scene, 40, |scene| scene.hellos.len() == 2);
            for _ in 0..2 * OPEN_US / ROUND_US {
                scene.round();
            }
            let left = late(&scene, first_epoch);
            assert_eq!(
                (
                    left.generation,
                    left.one_session(),
                    left.client_epoch == first_epoch
                ),
                (2, true, false),
                "the client holds the owner's newest session: {left:?}"
            );
            assert_eq!(
                (left.activations, left.client_activations),
                (2, 2),
                "each end activated one session behind the first: {left:?}"
            );
            let again = scene.submit(key(1), Request::Get, &[], 60_000);
            let ended = scene.end(again, 700);
            assert_eq!(
                (ended.outcome, scene.driver.session_generation(0)),
                (Outcome::Complete, 2),
                "the get the first session served is served by the second"
            );
            assert!(
                ended.bytes() == stored.as_slice(),
                "the second session serves the stored bytes"
            );
        },
    );
}

/// The sizes of a scene whose owner serves an uploader beside the driver.
const UPLOADING: Sizes = Sizes {
    uploader: true,
    ..SIZES
};

/// The scene's uploader.
fn uploading<'a, 'm>(scene: &'a mut Scene<'_, 'm>) -> &'a mut Client<'m, LinkEnd<'m>> {
    let uploader = scene.uploader.as_mut();
    &mut uploader.expect("the scene holds an uploader").client
}

/// Holds a fill of key [`NAME`] open at the owner, as the parked get's own cases do through their uploading client: the scene's uploader opens its session, begins an upload of a two-fragment object, prepares it once the owner's authority arrived and supplies its first fragment alone, so the fill stays open until the second arrives. Returns the upload and the object.
fn open_fill(scene: &mut Scene<'_, '_>) -> (RequestId, Vec<u8>) {
    let object = payload(2 * FRAGMENT, 61);
    let now = scene.now();
    uploading(scene).session(now);
    for _ in 0..400 {
        if uploading(scene).state() == SessionState::Active {
            break;
        }
        scene.round();
    }
    let now = scene.now();
    let upload = uploading(scene)
        .put(key(NAME), CacheVersion(0), now, 30_000_000)
        .expect("the uploader's session admits its put");
    let mut prepared = Err(PrepareRefused::Phase);
    for _ in 0..400 {
        scene.round();
        prepared = uploading(scene).prepare(upload, 0, object.len() as u32, 60_000);
        if prepared != Err(PrepareRefused::Phase) {
            break;
        }
    }
    assert_eq!(prepared, Ok(()), "the owner's authority reached the upload");
    let supplied = (0..400).any(|_| {
        let first = uploading(scene).supply(upload, 0, &object[..FRAGMENT]);
        if first.is_err() {
            scene.round();
        }
        first.is_ok()
    });
    assert!(supplied, "the upload took its first fragment");
    for _ in 0..10 {
        scene.round();
    }
    let open = uploading(scene).put_outcome(upload);
    assert_eq!(open, None, "the upload is open");
    (upload, object)
}

/// Supplies the open upload's second fragment, behind which its fill publishes.
fn finish_fill(scene: &mut Scene<'_, '_>, upload: RequestId, object: &[u8]) {
    let second = uploading(scene).supply(upload, 1, &object[FRAGMENT..]);
    assert!(second.is_ok(), "the upload takes its second fragment");
}

/// The gets the owner holds parked behind a fill.
fn parked(scene: &Scene<'_, '_>) -> u32 {
    let owner = scene.owner.as_ref().expect("an owner stands");
    owner.parked_view().count
}

/// What the driver's engine counts of its gets: the PARKED answers that restarted a get's count of retries without an answer, the gets the engine's wait ended, and the first GET frames the transport took.
fn fetched(scene: &Scene<'_, '_>) -> (u64, u64, u64) {
    let fetch = scene.driver.counters().fetch;
    (
        fetch.parked_answers,
        fetch.outcomes.timed_out,
        fetch.first_sends.iter().sum(),
    )
}

/// The length of the fixtures' fetch ladder in microseconds: the waits ahead of each of its resends and the wait behind the last, each double the one before it up to the retry interval's cap.
fn ladder_us() -> u64 {
    let fetch = client_config(0).fetch;
    (0..=fetch.attempts)
        .map(|resend| fetch.retry_us << resend.min(RETRY_DOUBLINGS))
        .sum()
}

/// Drops every frame the owner sends toward the driver, so the owner reads as one that stopped answering while the driver's own frames still leave.
fn cut_owner(scene: &Scene<'_, '_>) {
    let cut = Rule::new(Selector::Toward(0), Effect::Drop);
    let chain = Chain::new(vec![cut], &[], &MANIFEST);
    (scene.net.borrow_mut()).set_rules(chain.expect("a chain within the manifest"));
}

/// Delivers every frame of the scene again.
fn join_owner(scene: &Scene<'_, '_>) {
    let open = Chain::new(Vec::new(), &[], &MANIFEST);
    (scene.net.borrow_mut()).set_rules(open.expect("a chain within the manifest"));
}

/// Rounds through the silence floor and two opening times, and requires in each that the first session stands with no silence deadline and no HELLO beside its own, failing with `shown`.
pub(super) fn nothing_opens(scene: &mut Scene<'_, '_>, shown: &str) {
    for _ in 0..(POLICY.silence_floor_us + 2 * OPEN_US) / ROUND_US + 1 {
        scene.round();
        assert_eq!(reads(scene), FIRST_UP, "{shown}");
    }
}

/// A healthy owner whose fill publishes behind the end of the reader's ladder and ahead of the get's deadline, through the request driver under the session policy. The owner parks the driver's get behind the uploader's open fill and answers each of its GET frames with a PARKED frame, so the get sends more resends than its ladder holds and waits on. The fill stays open a ladder and a tenth of one from the get's submit and then publishes: the get ends `Complete` by the owner's reply with the published bytes. In every round, and through the silence floor and two opening times behind the ending, the first session stands with no silence deadline, the generation stays 1 and no HELLO leaves beside the first's, and both ends hold the epoch they held.
fn a_slow_fill_under_the_policy() {
    scene_sized(0x51F1, slot_zero, &[], UPLOADING, |mut scene| {
        scene.open(1);
        let epoch = scene.driver.client().session_epoch();
        let (upload, object) = open_fill(&mut scene);
        let ladder = ladder_us();
        let resends = scene.driver.counters().fetch.get_retries;
        let submitted_us = scene.now();
        let get = scene.submit(key(NAME), Request::Get, &[], 2 * ladder);
        for round in 0..(ladder + ladder / 10) / ROUND_US {
            scene.round();
            assert_eq!(
                reads(&scene),
                FIRST_UP,
                "the policy opened a session under a slow fill"
            );
            if round == 10 {
                assert_eq!(parked(&scene), 1, "premise: the owner parked the get");
            }
        }
        let resends = scene.driver.counters().fetch.get_retries - resends;
        let (answers, waited, _) = fetched(&scene);
        assert!(
            scene.take(get) == Taken::Pending
                && resends > u64::from(client_config(0).fetch.attempts)
                && answers == resends + 1
                && waited == 0,
            "premise: the get outlasted its ladder with each of its frames answered: {resends} resends, {answers} answers"
        );
        finish_fill(&mut scene, upload, &object);
        let ended = scene.end(get, 2_000);
        let lengths = (ended.object).map(|got| (got.metadata_len, got.body_len as usize));
        assert_eq!(
            (ended.outcome, ended.status, ended.endpoint, lengths),
            (Outcome::Complete, None, Some(0), Some((0, object.len()))),
            "a get parked behind a slow fill ends complete by the owner's reply"
        );
        assert!(
            ended.bytes() == object.as_slice() && ended.decided_us > submitted_us + ladder,
            "the get returns the bytes the fill published, behind the end of its ladder"
        );
        rounds_until(&mut scene, 2_000, |scene| {
            let uploader = scene
                .uploader
                .as_ref()
                .expect("the scene holds an uploader");
            uploader.client.put_outcome(upload).is_some()
        });
        let woke = (scene.owner.as_ref())
            .expect("an owner stands")
            .report()
            .parked
            .woke;
        assert_eq!(
            (uploading(&mut scene).put_outcome(upload), woke),
            (Some(UploadOutcome::Published), 1),
            "premise: the owner is healthy, its fill publishes and wakes the one parked get"
        );
        nothing_opens(&mut scene, "the policy opened a session behind a slow fill");
        assert_eq!(
            (scene.driver.client().session_epoch(), owner_epoch(&scene)),
            (epoch, epoch),
            "both ends hold the session they held"
        );
        scene.drain();
    });
}

/// A slow fill opens no session. This holds the rule that a parked get its owner answers is word from the peer and opens no new session, for a healthy owner whose fill publishes behind the reader's ladder and ahead of the get's deadline. The policy's count of the owner's answers bears no weight here, since a get the owner decides shows the policy nothing: the count decides where a get's wait ends behind an accepted answer ([`a_wait_that_ends_behind_a_parked_answer_arms_nothing_and_an_unanswered_get_opens_at_the_floor`]).
#[test]
fn a_get_parked_behind_a_slow_fill_completes_and_opens_no_session() {
    a_slow_fill_under_the_policy();
}

/// The control of the slow fill, as a case over its own result. The planted owner parks the driver's get behind the uploader's open fill and queues no answer for it, so no datagram reaches the client since the get's admission and the get's ladder runs out against the healthy owner. The get ends `Failed` with the status of an owner that does not answer and no endpoint, by the engine's own wait, with its first GET frame taken and no PARKED answer counted. The turn that writes that terminal shows the policy the get's silence, whose deadline one floor past the admission has passed, and opens; the opening's HELLO leaves in the next round, and the owner's READY starts the second generation.
#[test]
fn a_parked_get_its_owner_never_answers_ends_by_its_ladder_and_opens_a_session() {
    crate::net::parked::PLANT.with(|plant| plant.set(crate::net::parked::Plant::NoAnswer));
    scene_sized(0x51F1, slot_zero, &[], UPLOADING, |mut scene| {
        scene.open(1);
        let _fill = open_fill(&mut scene);
        let ladder = ladder_us();
        let before = fetched(&scene);
        let get = scene.submit(key(NAME), Request::Get, &[], 2 * ladder);
        for _ in 0..10 {
            scene.round();
        }
        assert_eq!(
            (parked(&scene), reads(&scene)),
            (1, FIRST_UP),
            "premise: the owner parked the get, and the first session stands"
        );
        let ended = scene.end(get, ladder / ROUND_US + 100);
        let after = fetched(&scene);
        assert_eq!(
            (after.0 - before.0, after.1 - before.1, after.2 - before.2),
            (0, 1, 1),
            "premise: the client counted no PARKED answer, and the engine's wait ended the get behind its first frame"
        );
        assert_eq!(
            (ended.outcome, ended.status, ended.endpoint),
            (Outcome::Failed, Some(Status::OwnerUnavailable), None),
            "a parked get its owner never answers ends failed by the engine's own wait, with no endpoint"
        );
        let opening = Standing::Opening {
            began_us: ended.decided_us,
        };
        assert_eq!(
            (scene.driver.record().standing, scene.hellos.len()),
            (opening, 1),
            "the turn that ends the unanswered get opens a session, and no HELLO left ahead of it"
        );
        scene.round();
        assert_eq!(
            scene.hellos[1..],
            [ended.decided_us + ROUND_US],
            "the opening's HELLO leaves in the next round"
        );
        scene.open(2);
        scene.drain();
    });
}

/// A get that its ladder ends shows the policy silence and no lost session: under a silence floor above the fetch ladder the driver opens one floor past the get's admission, behind the get's ending. The scene's policy holds a floor of 718 ms, 25 ms above the fixtures' ladder of 693 ms, which is worked from the fetch settings: a wait of 3 ms ahead of the first resend, which doubles behind each of the first three resends and stands at 24 ms from there, over the 30 resends and the wait behind the last, 3 ms × (1 + 2 + 4 + 28 × 8). The link drops every frame from the owner while the driver's frames leave, and one get waits two ladders. The engine's wait ends it by its ladder, `Failed` with the status of an owner that does not answer and no endpoint, one ladder behind the round that follows its admission, with its first GET frame taken, no PARKED answer counted and no datagram delivered toward the driver since its admission. In the turn of that ending and behind each round up to the deadline's turn the record stays up with its deadline one floor past the admission, the generation stays 1, the engine's state stays `Active` and no HELLO of a new bootstrap sequence leaves beside the first session's. The turn at the deadline opens, and the opening's HELLO leaves in the next round. The owner is then heard again, the second generation opens and the driver drains. A driver that showed the policy a lost session for a get its ladder ended would open in the turn of the ending, 25 ms early. Under the fixtures' floor of 3 ms, which a ladder's end has long passed, both forms open in that turn.
#[test]
fn a_get_its_ladder_ends_under_a_floor_above_the_ladder_opens_one_floor_past_its_admission() {
    const FLOOR_US: u64 = 718_000;
    let sizes = Sizes {
        policy: SessionPolicy {
            silence_floor_us: FLOOR_US,
            ..POLICY
        },
        ..SIZES
    };
    scene_sized(0x51F5, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        let fetch = client_config(0).fetch;
        assert_eq!(
            (fetch.retry_us, fetch.attempts, ladder_us()),
            (3_000, 30, 693_000),
            "premise: the fixtures' client waits 3 ms ahead of its first resend and resends 30 times, a ladder of 693 ms, below the floor of {FLOOR_US} microseconds"
        );
        cut_owner(&scene);
        let (before, delivered) = (fetched(&scene), arrivals(&scene).0);
        let admitted_us = scene.now();
        let get = scene.submit(key(1), Request::Get, &[], 2 * 693_000);
        // The record is copied behind the turn in which the engine's wait ends the get, ahead of the take that reads the terminal.
        let waited = |scene: &Scene<'_, '_>| fetched(scene).1 > before.1;
        let (ended, shown) = end_shown(&mut scene, get, 693_000 / ROUND_US + 10, waited);
        assert_eq!(
            (
                ended.outcome,
                ended.status,
                ended.endpoint,
                ended.admitted_us,
                ended.decided_us
            ),
            (
                Outcome::Failed,
                Some(Status::OwnerUnavailable),
                None,
                Some(admitted_us),
                admitted_us + ROUND_US + 693_000
            ),
            "the engine's wait ends the get by its ladder, one ladder behind the round that follows its admission, whose poll hands its GET over, with no endpoint"
        );
        let after = fetched(&scene);
        assert_eq!(
            (
                after.0 - before.0,
                after.1 - before.1,
                after.2 - before.2,
                arrivals(&scene).0 - delivered
            ),
            (0, 1, 1, 0),
            "premise: the client counted no PARKED answer, the engine's wait ended the one get behind its first GET frame, and no datagram reached the client since the admission"
        );
        let deadline_us = admitted_us + FLOOR_US;
        let silent = Record {
            generation: 1,
            failed: 0,
            standing: Standing::Up {
                silence_us: Some(deadline_us),
            },
        };
        assert_eq!(
            shown, silent,
            "the turn that ends a get by its ladder leaves the record up with the deadline one floor past the get's admission, ahead of the take that reads the terminal"
        );
        let armed = (
            Standing::Up {
                silence_us: Some(deadline_us),
            },
            1,
            SessionState::Active,
            1,
        );
        assert_eq!(
            reads(&scene),
            armed,
            "the turn that ends a get by its ladder sets the deadline one floor past the get's admission and opens nothing"
        );
        while scene.now() < deadline_us {
            scene.round();
            assert_eq!(
                reads(&scene),
                armed,
                "the deadline stands, and nothing opens, ahead of the deadline's turn"
            );
        }
        scene.round();
        let opening = Standing::Opening {
            began_us: deadline_us,
        };
        assert_eq!(
            reads(&scene),
            (opening, 1, SessionState::Opening, 1),
            "the turn at the deadline opens, and no HELLO of the opening has left"
        );
        scene.round();
        // Read ahead of the owner's return: the cut drops the CHALLENGE to this HELLO as well, so a resend follows it.
        assert_eq!(
            scene.hellos[1..],
            [deadline_us + ROUND_US],
            "one HELLO of a new bootstrap sequence, the opening's, leaves in the round behind the deadline's turn"
        );
        join_owner(&scene);
        scene.open(2);
        scene.drain();
    });
}

/// An owner that stops answering while a get is parked. This holds the rule that a request shows silence only together with no datagram accepted since its admission, read by the get's wait and the traffic since its admission and not by its status. The owner parks the get and answers its first frame and its first four resends; the link then drops every frame from the owner. The get ends `Failed` with the status of an owner that does not answer and no endpoint, by the engine's own wait, one ladder of capped waits behind its last answer. It shows no silence, since the client accepted its answers since its admission: through the silence floor and two opening times behind the ending the record stays up with no deadline, the generation and the epoch stay and no HELLO leaves. The control, in the same scene: a get admitted behind the owner's stop, whose first frame the transport took, ends by its wait with no datagram accepted since its admission, sets the deadline one floor past its admission, and the turn at that deadline opens one session, whose first HELLO leaves in the next round.
#[test]
fn a_parked_get_its_owner_answered_and_left_shows_no_silence_and_a_get_admitted_behind_it_opens_a_session()
 {
    scene_sized(0x51F2, slot_zero, &[], UPLOADING, |mut scene| {
        scene.open(1);
        let epoch = scene.driver.client().session_epoch();
        let _fill = open_fill(&mut scene);
        let fetch = client_config(0).fetch;
        let capped = fetch.retry_us << RETRY_DOUBLINGS;
        let ladder = capped * (u64::from(fetch.attempts) + 1);
        let before = fetched(&scene);
        let answered = scene.submit(key(NAME), Request::Get, &[], 2 * ladder);
        rounds_until(&mut scene, 1_000, |scene| fetched(scene).0 == before.0 + 5);
        let answered_us = scene.now() - ROUND_US;
        assert_eq!(parked(&scene), 1, "premise: the owner holds the get parked");
        cut_owner(&scene);
        let ended = scene.end(answered, ladder / ROUND_US + 10);
        let after = fetched(&scene);
        assert_eq!(
            (
                ended.outcome,
                ended.status,
                ended.endpoint,
                after.0 - before.0,
                after.1 - before.1
            ),
            (Outcome::Failed, Some(Status::OwnerUnavailable), None, 5, 1),
            "a get whose owner stopped answering ends failed by the engine's own wait, with no endpoint and no answer behind the owner's stop"
        );
        let behind = ended.decided_us - answered_us;
        assert!(
            behind > ladder - capped && behind <= ladder,
            "the get ends one ladder behind its last answer: {behind} against a ladder of {ladder}"
        );
        assert_eq!(
            reads(&scene),
            FIRST_UP,
            "a get its owner answered while parked showed silence"
        );
        nothing_opens(
            &mut scene,
            "a get its owner answered while parked opened a session",
        );
        assert_eq!(
            scene.driver.client().session_epoch(),
            epoch,
            "the client holds the session it held"
        );
        let before = fetched(&scene);
        let admitted_us = scene.now();
        let silent = scene.submit(key(NAME), Request::Get, &[], 3 * ROUND_US);
        let waited = scene.end(silent, 4);
        let after = fetched(&scene);
        assert_eq!(
            (
                waited.outcome,
                after.0 - before.0,
                after.1 - before.1,
                after.2 - before.2
            ),
            (Outcome::Expired, 0, 1, 1),
            "the control's get ends by the engine's wait with its first GET frame taken and no answer accepted"
        );
        let deadline_us = admitted_us + POLICY.silence_floor_us;
        let set = scene.driver.record().standing;
        rounds_until(&mut scene, 40, |scene| scene.hellos.len() == 2);
        assert_eq!(
            (set, scene.driver.record().standing, scene.hellos[1]),
            (
                Standing::Up {
                    silence_us: Some(deadline_us)
                },
                Standing::Opening {
                    began_us: deadline_us
                },
                deadline_us + ROUND_US
            ),
            "the control's get sets the deadline one floor past its admission, and the turn at the deadline opens"
        );
        join_owner(&scene);
        scene.open(2);
        assert_eq!(
            trains(&scene.hellos).len(),
            2,
            "one HELLO train left behind the first session's"
        );
        scene.drain();
    });
}

/// A get whose wait ends behind an accepted PARKED answer, then a get left unanswered until its wait ends, with the first session up and its route unchanged throughout. The owner parks the first get and the client accepts its PARKED answer; the get's wait ends a millisecond behind its admission, by the engine's own wait and behind its first frame. It arms no silence deadline and sends no HELLO: through the silence floor and two opening times the first session stands as it stood, and the route binds the tenure it bound. The link then drops every frame from the owner. A second get of the same slot, whose first frame the transport took, ends by its wait with no datagram delivered toward the driver since the first half: it sets the deadline one floor past its admission, the turn at the deadline opens one session, and its first HELLO leaves in the next round.
fn a_parked_answer_then_an_unanswered_get() {
    scene_sized(0x51F3, slot_zero, &[], UPLOADING, |mut scene| {
        scene.open(1);
        let owner = scene.owner.as_ref().expect("an owner stands");
        let shard = owner.tenure().shard();
        let route = scene.routes.route(shard);
        assert!(
            matches!(route, Some(HighWater::Bound(_))),
            "premise: the route binds the session's tenure"
        );
        let _fill = open_fill(&mut scene);
        assert_eq!(
            reads(&scene),
            FIRST_UP,
            "premise: the first session is up and no trigger stands"
        );
        let before = fetched(&scene);
        let answered = scene.submit(key(NAME), Request::Get, &[], 10 * ROUND_US);
        let ended = scene.end(answered, 11);
        let after = fetched(&scene);
        assert_eq!(
            (
                ended.outcome,
                ended.endpoint,
                after.0 - before.0,
                after.1 - before.1,
                after.2 - before.2
            ),
            (Outcome::Expired, None, 1, 1, 1),
            "premise: the client accepted one PARKED answer, and the engine's wait then ended the get behind its first frame"
        );
        assert_eq!(
            reads(&scene),
            FIRST_UP,
            "a get whose wait ended behind an accepted PARKED answer showed silence"
        );
        nothing_opens(
            &mut scene,
            "a get whose wait ended behind an accepted PARKED answer opened a session",
        );
        assert_eq!(
            scene.routes.route(shard),
            route,
            "the route binds the tenure it bound"
        );
        cut_owner(&scene);
        let delivered = arrivals(&scene).0;
        let before = fetched(&scene);
        let admitted_us = scene.now();
        let unanswered = scene.submit(key(NAME), Request::Get, &[], 10 * ROUND_US);
        let waited = scene.end(unanswered, 11);
        let after = fetched(&scene);
        assert_eq!(
            (
                waited.outcome,
                waited.endpoint,
                after.0 - before.0,
                after.1 - before.1,
                after.2 - before.2
            ),
            (Outcome::Expired, None, 0, 1, 1),
            "the second get ends by the engine's wait with its first GET frame taken and no answer accepted"
        );
        let deadline_us = admitted_us + POLICY.silence_floor_us;
        let set = scene.driver.record().standing;
        rounds_until(&mut scene, 40, |scene| scene.hellos.len() == 2);
        assert_eq!(
            (
                set,
                scene.driver.record().standing,
                scene.hellos[1],
                arrivals(&scene).0 - delivered,
                scene.routes.route(shard)
            ),
            (
                Standing::Up {
                    silence_us: Some(deadline_us)
                },
                Standing::Opening {
                    began_us: deadline_us
                },
                deadline_us + ROUND_US,
                0,
                route
            ),
            "the unanswered get sets the deadline one floor past its admission, and the turn at the deadline opens, with no datagram delivered between and the route unchanged"
        );
        join_owner(&scene);
        scene.open(2);
        assert_eq!(
            trains(&scene.hellos).len(),
            2,
            "one HELLO train left behind the first session's"
        );
        scene.drain();
    });
}

/// A wait that ends behind an accepted PARKED answer arms nothing, and an unanswered get opens at the floor ([`a_parked_answer_then_an_unanswered_get`]): with the first session up and its route unchanged, an accepted PARKED answer followed by the end of the get's wait arms no silence deadline and sends no HELLO by itself; a get of the same slot whose first frame the transport took, left unanswered until its wait ends, with turns that advance and no datagram delivered toward the driver between, starts one opening at the floor. The control of a get the caller cancels ahead of its engine wait stands as [`a_get_cancelled_short_of_the_floor_behind_its_first_frame_opens_no_session_and_a_get_its_wait_ends_opens_one`].
#[test]
fn a_wait_that_ends_behind_a_parked_answer_arms_nothing_and_an_unanswered_get_opens_at_the_floor() {
    a_parked_answer_then_an_unanswered_get();
}

/// The request field of each get whose DATA frame of index 0 stands on the link toward the driver, in ascending order and each once. The list names no round that sent a frame and no turn that receives it. It reads the frames on the link and no grant: that the next poll then restarts the get's retry clock is what a case reads from the get's ending, one round behind a ladder.
fn requests_of_first_fragments(scene: &Scene<'_, '_>) -> Vec<u64> {
    let mut standing = Vec::new();
    sent_by_the_owner(scene, &mut standing);
    let first = (standing.iter()).filter(|frame| frame.kind == Kind::Data && frame.index == 0);
    let mut requests: Vec<u64> = first.map(|frame| frame.request).collect();
    requests.sort_unstable();
    requests.dedup();
    requests
}

/// How many DATA frames of index 0 stand on the link toward the driver, a second frame of one request counted beside its first.
fn first_fragments(scene: &Scene<'_, '_>) -> usize {
    let mut standing = Vec::new();
    sent_by_the_owner(scene, &mut standing);
    let first = (standing.iter()).filter(|frame| frame.kind == Kind::Data && frame.index == 0);
    first.count()
}

/// The request field of each ACK frame that stands on the link toward the owner under a send sequence above `sequence`, which is raised to the highest such sequence. The driver's session gives each frame it stages the next send sequence, so a call behind each round of a silent owner, which takes no frame off the link, gives the ACK frames that round's turn sent and none an earlier turn sent.
fn acks_sent(scene: &Scene<'_, '_>, sequence: &mut u64) -> Vec<u64> {
    let (above, mut acks) = (*sequence, Vec::new());
    scene.net.borrow_mut().retain(1, |bytes| {
        let header = Message::decode(0, 1, 0, bytes).header;
        if let Some(ack) = header.filter(|ack| ack.kind == Kind::Ack && ack.sequence > above) {
            acks.push(ack.request);
            *sequence = (*sequence).max(ack.sequence);
        }
        true
    });
    acks
}

/// What [`a_get_behind_two_the_owner_left_in_flight`] reads of its third get and of the opening.
#[derive(Debug)]
struct Dark {
    /// Whether the turn of the third get's submit admitted it.
    admitted: bool,
    /// The gets the driver counted as refused in that turn: for a request slot, then for receive room.
    refused: (u64, u64),
    /// Rounds from the round whose turn took the owner's last datagram to the round whose turn sent the opening's HELLO; `None` where no HELLO left in the rounds the scene waited.
    rounds_behind: Option<u64>,
    /// Behind an opening, the turns the three gets' terminals record; `None` where no HELLO left.
    steps: Option<Steps>,
}

/// The turns that the terminals of the three gets of [`a_get_behind_two_the_owner_left_in_flight`] record, each in rounds behind the round whose turn took the owner's last datagram.
#[derive(Debug, Clone, Copy)]
struct Steps {
    /// The ending of each of the two gets in flight.
    held: [u64; 2],
    /// The admission of each of the two gets in flight, in rounds behind the turn of its submit.
    flight_admitted: [Option<u64>; 2],
    /// The third get's admission.
    admitted: Option<u64>,
    /// The third get's ending.
    ended: u64,
    /// The third get's outcome, its status and the endpoint its terminal names.
    third: (Outcome, Option<Status>, Option<u32>),
    /// The gets the engine's wait ended from the cut to the round whose turn sent the opening's HELLO.
    waits: u64,
}

/// What both cases assert of a reading behind its band, from the three gets' terminals: each of the two gets in flight was admitted in the turn of its submit and ends one ladder of `ladder` rounds behind the round that follows the owner's last datagram, the third get ends one ladder behind the round that follows its admission, whose poll hands its GET over, and the opening's HELLO leaves one round behind that ending. A band alone passes an opening that comes late inside it, and a get that ends later than its ladder. Behind the times stands how the third get ended: the engine's wait ended it, the third wait to end a get behind the cut, `Failed` with the status of an owner that does not answer and no endpoint. The times alone pass an engine that ends the third get by its session in that turn, since a get its session ended shows the policy a lost session, which opens at once. Returns the turns the reading holds.
fn third_get_by_its_ladder(dark: &Dark, ladder: u64) -> Steps {
    let steps = (dark.steps).expect("a reading with an opening holds the three gets' turns");
    assert_eq!(
        steps.held,
        [ladder + 1; 2],
        "each of the two gets in flight ends one ladder behind the round that follows the owner's last datagram, whose poll folds the fragment that datagram brought: {dark:?}"
    );
    assert_eq!(
        steps.flight_admitted,
        [Some(0); 2],
        "each of the two gets in flight was admitted in the turn of its submit: {dark:?}"
    );
    assert_eq!(
        steps.admitted.map(|admitted| steps.ended - admitted),
        Some(ladder + 1),
        "the third get ends one ladder behind the round that follows its admission, whose poll hands its GET over: {dark:?}"
    );
    assert_eq!(
        dark.rounds_behind,
        Some(steps.ended + 1),
        "the opening's HELLO leaves one round behind the third get's ending: {dark:?}"
    );
    assert_eq!(
        (steps.third, steps.waits),
        ((Outcome::Failed, Some(Status::OwnerUnavailable), None), 3),
        "the engine's wait ends the third get as it ended the two gets in flight, three waits from the cut to the opening, and the third get ends `Failed` with the status of an owner that does not answer and no endpoint: {dark:?}"
    );
    steps
}

/// Two gets of a four-fragment object in flight when the owner falls silent, and a third get submitted behind the owner's last datagram, under a client of `request_slots` request slots, or of the owner's session slot cap of four where the scene names none; the session's slot cap stays four at both ends. Premises, each asserted here: the fixtures' client runs the shipped ladder of 693 ms, and the fixtures' silence floor is no longer than that ladder, so the ending that shows silence is past its floor; the DATA frames of index 0 that stand on the link toward the driver ahead of the cut name two requests, one frame each, in the first round that leaves any such frame there, so the turn that takes the owner's last datagram takes the fragment of index 0 of each get, and that each get's ladder then runs from the next round's poll, which folds that fragment's release, and not from the owner's last datagram is what the two gets' endings show, one round behind a ladder; both gets are pending when the link goes dark, with no HELLO sent beside the first session's, and the first retry of each in the dark is an ACK: the fetch report counts the two in one turn, one retry interval behind the round that follows the owner's last datagram, and that turn sends one ACK frame of each get toward the owner, which the scene reads from the link while the owner takes no turn and tells from an earlier ACK by its send sequence; and the link delivers no datagram toward the driver from the cut to the scene's read of the three gets' terminals, behind the round whose turn sends the opening's HELLO. The two gets heard the owner behind their admission, so their endings show no silence. The third get accepts no datagram, and its ending by its ladder is the first to show silence: the driver opens in that turn, and the HELLO leaves in the next round, in which the driver's record reads an opening that began one round earlier. Returns what the scene read of the third get's admission and of the opening, which it awaits for three ladders of rounds behind the two gets' first retry; behind an opening, and while the cut still stands, the scene reads the three gets' terminals for the turns of their admission and of their endings, the third's for how it ended, and the fetch report for the gets the engine's wait ended from the cut to the opening. In a second part, which no reading rests on, the cut is lifted, the owner is heard again, the second session opens and the driver drains.
fn a_get_behind_two_the_owner_left_in_flight(request_slots: Option<u32>) -> Dark {
    let stored = payload(4 * FRAGMENT, 62);
    let sizes = Sizes {
        request_slots,
        ..SIZES
    };
    let mut read = None;
    scene_sized(
        0x51F4,
        slot_zero,
        &[(key(1), 0, &stored)],
        sizes,
        |mut scene| {
            scene.open(1);
            let fetch = client_config(0).fetch;
            let ladder = ladder_us();
            assert_eq!(
                (fetch.retry_us, fetch.attempts, ladder),
                (
                    FetchConfig::DEFAULT_RETRY_US,
                    FetchConfig::DEFAULT_ATTEMPTS,
                    693_000
                ),
                "premise: the fixtures' client runs the shipped ladder of 693 ms"
            );
            assert!(
                POLICY.silence_floor_us <= ladder,
                "premise: the fixtures' silence floor of {} microseconds is no longer than one ladder, so the ending that shows silence is past its floor and the driver opens in that turn",
                POLICY.silence_floor_us
            );
            let ack_retries = scene.driver.counters().fetch.ack_retries;
            let flight_us = scene.now();
            let in_flight = [(); 2].map(|()| scene.submit(key(1), Request::Get, &[], 3 * ladder));
            rounds_until(&mut scene, 20, |scene| first_fragments(scene) > 0);
            let started = requests_of_first_fragments(&scene);
            assert_eq!(
                (first_fragments(&scene), started.len()),
                (2, 2),
                "premise: the first round that leaves a DATA frame of index 0 on the link toward the driver leaves one of each of the two gets and no second one of either, so one turn takes both"
            );
            scene.round();
            let last_us = scene.now() - ROUND_US;
            cut_owner(&scene);
            let (delivered, waited) = (arrivals(&scene).0, fetched(&scene).1);
            let (census, _) = scene.driver.client().admission_state();
            assert_eq!(
                (
                    in_flight.map(|get| scene.take(get)),
                    census.active,
                    census.draining,
                    scene.hellos.len()
                ),
                ([Taken::Pending, Taken::Pending], 2, 0, 1),
                "premise: both gets are in flight when the link goes dark, and no HELLO left beside the first session's"
            );
            let refusals = scene.driver.counters().refusals;
            let submitted_us = scene.now();
            let third = scene.submit(key(1), Request::Get, &[], 3 * ladder);
            scene.round();
            let admission = scene.driver.admitted_us(third);
            assert!(
                admission.is_none_or(|admitted_us| admitted_us == submitted_us),
                "premise: behind the turn of its submit the third get reads no admission or that turn's time, and it read {admission:?} behind a submit at {submitted_us}"
            );
            let admitted = admission.is_some();
            let refused = scene.driver.counters().refusals;
            // The owner takes no turn in these rounds, so each frame the driver sends in them stands on the link toward the owner behind its round.
            scene.silent = true;
            let (mut sequence, mut retried, mut rose) = (0, Vec::new(), Vec::new());
            for _ in 0..=fetch.retry_us / ROUND_US {
                let counted = scene.driver.counters().fetch.ack_retries;
                scene.round();
                let mut sent = acks_sent(&scene, &mut sequence);
                let rise = scene.driver.counters().fetch.ack_retries - counted;
                if rise > 0 {
                    sent.sort_unstable();
                    retried.push((rise, sent));
                    rose.push((scene.now() - ROUND_US - last_us) / ROUND_US);
                }
            }
            scene.silent = false;
            assert_eq!(
                scene.driver.counters().fetch.ack_retries - ack_retries,
                2,
                "premise: each of the two gets stands behind its first fragment, so its first retry in the dark is an ACK"
            );
            assert_eq!(
                retried,
                [(2, started)],
                "premise: one turn counts the two ACK retries, and that turn sends one ACK frame of each of the two gets toward the owner"
            );
            assert_eq!(
                rose,
                [1 + fetch.retry_us / ROUND_US],
                "premise: the count of ACK retries rises one retry interval behind the round that follows the owner's last datagram, the first round behind the cut, whose poll folds the release of the fragments"
            );
            let opened_us = (0..3 * ladder / ROUND_US).find_map(|_| {
                scene.round();
                scene.hellos.get(1).copied()
            });
            let waits = fetched(&scene).1 - waited;
            assert_eq!(
                arrivals(&scene).0,
                delivered,
                "premise: the link delivered no datagram toward the driver behind the owner's last"
            );
            let rounds = |us: u64| (us - last_us) / ROUND_US;
            // With no opening the case fails on the reading, and no READY comes for the scene to end by.
            let steps = opened_us.map(|hello_us| {
                assert_eq!(
                    scene.driver.record().standing,
                    Standing::Opening {
                        began_us: hello_us - ROUND_US
                    },
                    "the driver's record reads an opening that began one round ahead of the round whose turn sent its HELLO"
                );
                // The three terminals are read while the cut stands: each get ended ahead of the round whose turn sent the HELLO.
                let mut ended = |get| match scene.take(get) {
                    Taken::Done(terminal) => terminal,
                    taken => panic!(
                        "each get's terminal stands by the round whose turn sent the opening's HELLO, and a take read {taken:?}"
                    ),
                };
                let held = in_flight.map(&mut ended);
                let third = ended(third);
                assert_eq!(
                    arrivals(&scene).0,
                    delivered,
                    "the link delivered no datagram toward the driver from the cut to the read of the three gets' terminals"
                );
                Steps {
                    held: held.each_ref().map(|get| rounds(get.decided_us)),
                    flight_admitted: (held.each_ref())
                        .map(|get| get.admitted_us.map(|admitted_us| (admitted_us - flight_us) / ROUND_US)),
                    admitted: third.admitted_us.map(rounds),
                    ended: rounds(third.decided_us),
                    third: (third.outcome, third.status, third.endpoint),
                    waits,
                }
            });
            // The second part, which no reading above rests on: the cut is lifted, the owner is heard again, the second session opens and the driver drains.
            if steps.is_some() {
                join_owner(&scene);
                scene.open(2);
                scene.drain();
            }
            read = Some(Dark {
                admitted,
                refused: (
                    refused.request_pressure - refusals.request_pressure,
                    refused.receive_pressure - refusals.receive_pressure,
                ),
                rounds_behind: opened_us.map(rounds),
                steps,
            });
        },
    );
    read.expect("the scene ran")
}

/// With a request slot free when the owner falls silent, the driver opens one fetch ladder and two rounds behind the owner's last datagram ([`a_get_behind_two_the_owner_left_in_flight`]): the turn of the round that follows that datagram admits the third get, the next round's poll hands its GET over, and the get's ladder runs from that hand-over. Two gets in flight hold two of the client's four request slots, so the turn of the third get's submit admits it, refused neither for a slot nor for receive room. It is admitted behind the owner's last datagram and accepts none, so it ends in silence one ladder behind the round that follows its admission, whose poll hands its GET over, and the opening's HELLO leaves at least one ladder and less than two behind the owner's last datagram. Behind that band the terminals give the steps: each of the two gets ends one ladder behind the round that follows the owner's last datagram, the third get ends one ladder behind the round that follows its admission, and the HELLO leaves one round behind that ending.
#[test]
fn with_a_slot_free_the_driver_opens_one_ladder_behind_the_owners_last_datagram() {
    let dark = a_get_behind_two_the_owner_left_in_flight(SIZES.request_slots);
    assert_eq!(
        (dark.admitted, dark.refused),
        (true, (0, 0)),
        "premise: a request slot is free, so the turn of the third get's submit admits it, refused neither for a slot nor for receive room: {dark:?}"
    );
    let ladder = ladder_us() / ROUND_US;
    assert!(
        (dark.rounds_behind).is_some_and(|rounds| (ladder..2 * ladder).contains(&rounds)),
        "with a slot free the scene read {:?} rounds from the owner's last datagram to the opening's HELLO, against a ladder of {ladder} rounds",
        dark.rounds_behind
    );
    third_get_by_its_ladder(&dark, ladder);
}

/// The control of the case with a slot free: with no silent request reported to the policy, no HELLO leaves behind the owner's last datagram in the rounds the scene waits, and the case fails at its assertion on the time.
#[test]
#[should_panic(expected = "with a slot free the scene read None rounds")]
fn negative_control_with_the_silence_trigger_off_no_session_opens_behind_the_owners_last_datagram()
{
    let _planted = plant(Plant::SilenceOff);
    with_a_slot_free_the_driver_opens_one_ladder_behind_the_owners_last_datagram();
}

/// At the slot cap the driver opens two fetch ladders and two rounds behind the owner's last datagram ([`a_get_behind_two_the_owner_left_in_flight`]): the ladder of each of the two gets in flight runs from the round that follows that datagram, whose poll folds the release of the fragment it brought, and the third get's from the round that follows its admission, whose poll hands its GET over. The client holds two request slots, and each holds a get that is unfinished when the link goes dark, so the third get waits unadmitted, refused for a slot. Each of the two gets ends one ladder behind its last progress and shows no silence, since the client accepted the owner's datagrams behind its admission. The third get takes the first slot that retires, runs a ladder of its own and is the first request to end in silence: the opening's HELLO leaves at least two ladders and less than three behind the owner's last datagram. Behind that band the terminals give the steps: each of the two gets ends one ladder behind the round that follows the owner's last datagram, the third get is admitted in the turn that ends them, it ends one ladder behind the round that follows that admission, and the HELLO leaves one round behind that ending.
#[test]
fn at_the_slot_cap_the_driver_opens_two_ladders_behind_the_owners_last_datagram() {
    let dark = a_get_behind_two_the_owner_left_in_flight(Some(2));
    assert_eq!(
        (dark.admitted, dark.refused),
        (false, (1, 0)),
        "premise: the two gets hold both request slots, so the third get waits unadmitted, refused for a slot: {dark:?}"
    );
    let ladder = ladder_us() / ROUND_US;
    assert!(
        (dark.rounds_behind).is_some_and(|rounds| (2 * ladder..3 * ladder).contains(&rounds)),
        "at the slot cap the scene read {:?} rounds from the owner's last datagram to the opening's HELLO, against a ladder of {ladder} rounds",
        dark.rounds_behind
    );
    let steps = third_get_by_its_ladder(&dark, ladder);
    assert_eq!(
        [steps.admitted; 2],
        steps.held.map(Some),
        "the third get is admitted in the turn that ends the two gets: {dark:?}"
    );
}

#[test]
fn a_row_names_the_other_version_of_an_owner_datagram_until_a_poll_accepts_one() {
    use crate::net::frame::OtherVersion;
    scene_built(0x0F9, slot_zero, &[], 0, |mut scene| {
        scene.open(1);
        let named = |scene: &Scene<'_, '_>| {
            let row = scene.driver.peers().next();
            row.expect("the one endpoint's row").other_version
        };
        assert_eq!(named(&scene), None);
        let mut frame = [0; 192];
        frame[..8].copy_from_slice(b"IMGNET01");
        frame[8..10].copy_from_slice(&3u16.to_be_bytes());
        frame[12..14].copy_from_slice(&192u16.to_be_bytes());
        scene.silent = true;
        scene.net.borrow_mut().inject(0, &frame);
        scene.round();
        let other = Some(OtherVersion {
            found: 3,
            spoken: 5,
        });
        assert_eq!(named(&scene), other, "the poll dropped the frame");
        scene.round();
        assert_eq!(named(&scene), other, "a poll that hears nothing keeps it");
        scene.silent = false;
        let id = scene.submit(key(1), Request::Get, &[], 40_000);
        let answered = scene.end(id, 40);
        assert_eq!(answered.outcome, Outcome::Missing);
        assert_eq!(named(&scene), None, "a poll accepted the owner's answer");
        scene.drain();
    });
}

/// A put that takes the only freed request slot and expires unsent holds the get that waits behind it back one turn and shows no silence, so the opening comes one turn later than with no put ahead of that get: two ladders and two turns behind the poll that last set the first get's count of retries back, the put's turn and the turn from the second get's admission to the hand-over of its GET. The client holds one request slot. A get of a four-fragment object holds it: the link carries its first fragment toward the driver, the next round's turn takes it, and the link then drops every frame from the owner. Behind the cut a put is submitted whose deadline lies one ladder and one round out, and behind the put a second get. Premises, each asserted here: the fixtures' ladder is 693 ms and the silence floor no longer; the first get's DATA frame of index 0 stands on the link toward the driver ahead of the cut; the first get is pending when the link goes dark, with no HELLO sent beside the first session's; and the link delivers no datagram toward the driver behind the cut. The turns are worked from the ladder of 6,930 rounds, each in rounds behind the round whose turn took the owner's last datagram. The first get ends by its ladder at round 6,931, one ladder behind the poll that folded its fragment, and its slot retires in that turn, whose offers go in submit order: the put takes the slot, and the second get waits on. The poll of round 6,932 runs the upload's timers ahead of its sends and finds the put at its deadline, so no frame of the put is offered to a send call: the put ends `Expired` in that turn by no endpoint, the link queues neither a PUT BEGIN nor a PUT CANCEL toward the owner up to the drain, its ending shows the policy no silence, and its request retires there, so that turn's offers admit the second get. The poll of round 6,933 hands that get's GET over. The get accepts no datagram, and the engine's wait ends it by a ladder of its own at round 13,863, one ladder behind that hand-over, the second wait to end a get behind the cut, `Failed` with the status of an owner that does not answer and no endpoint. It is the first request to show silence: the driver's record reads an opening that began in that round, and its HELLO, the second the scene lists, leaves in round 13,864. A driver that weighed the unsent put as silent would open one silence floor behind the put's admission, about one ladder early, and one that freed the put's slot a turn late would admit the second get in round 6,933.
#[test]
fn a_put_that_expires_unsent_in_the_only_freed_slot_admits_the_waiting_get_one_turn_later() {
    const LADDER: u64 = 6_930;
    let stored = payload(4 * FRAGMENT, 62);
    let sizes = Sizes {
        request_slots: Some(1),
        ..SIZES
    };
    let published = [(key(1), 0, stored.as_slice())];
    scene_sized(0x51F6, slot_zero, &published, sizes, |mut scene| {
        scene.open(1);
        assert!(
            ladder_us() == LADDER * ROUND_US && POLICY.silence_floor_us <= ladder_us(),
            "premise: the fixtures' client runs the ladder of 693 ms, and the fixtures' silence floor is no longer than it"
        );
        let submitted_us = scene.now();
        let first = scene.submit(key(1), Request::Get, &[], 3 * LADDER * ROUND_US);
        rounds_until(&mut scene, 20, |scene| {
            requests_of_first_fragments(scene).len() == 1
        });
        scene.round();
        let last_us = scene.now() - ROUND_US;
        cut_owner(&scene);
        let (delivered, waited) = (arrivals(&scene).0, fetched(&scene).1);
        let (census, _) = scene.driver.client().admission_state();
        assert_eq!(
            (
                scene.take(first),
                census.active,
                census.draining,
                scene.hellos.len()
            ),
            (Taken::Pending, 1, 0, 1),
            "premise: the first get is in flight when the link goes dark, and no HELLO left beside the first session's"
        );
        let (put, sent) = put_of(20_000, 4);
        let put = scene.submit(key(2), put, &sent, (LADDER + 1) * ROUND_US);
        let second = scene.submit(key(1), Request::Get, &[], 3 * LADDER * ROUND_US);
        let opened_us = (0..3 * LADDER).find_map(|_| {
            scene.round();
            scene.hellos.get(1).copied()
        });
        assert_eq!(
            arrivals(&scene).0,
            delivered,
            "premise: the link delivered no datagram toward the driver behind the owner's last"
        );
        let rounds = |us: u64| (us - last_us) / ROUND_US;
        assert!(
            opened_us.is_some(),
            "the scene read no HELLO behind the owner's last datagram in the rounds it waited, and the driver's record reads {:?}",
            scene.driver.record().standing
        );
        assert_eq!(
            opened_us.map(rounds),
            Some(2 * LADDER + 4),
            "the opening's HELLO leaves two ladders and four rounds behind the owner's last datagram, with none ahead of it beside the first session's"
        );
        assert_eq!(
            scene.driver.record().standing,
            Standing::Opening {
                began_us: last_us + (2 * LADDER + 3) * ROUND_US
            },
            "the driver opens two ladders and two turns behind the poll that folded the first get's fragment, one round ahead of its HELLO"
        );
        assert_eq!(
            fetched(&scene).1 - waited,
            2,
            "the engine's wait ended each of the two gets, two waits from the cut to the opening"
        );
        join_owner(&scene);
        scene.open(2);
        let [first, put, second] = [first, put, second].map(|id| scene.end(id, 2_000));
        scene.drain();
        assert_eq!(
            (first.outcome, first.status, rounds(first.decided_us)),
            (Outcome::Failed, Some(Status::OwnerUnavailable), LADDER + 1),
            "the first get ends by its ladder, one ladder behind the round that follows the owner's last datagram, whose poll folds the fragment that datagram brought"
        );
        assert_eq!(
            first.admitted_us,
            Some(submitted_us),
            "the first get was admitted in the turn of its submit"
        );
        assert_eq!(
            (
                put.outcome,
                put.endpoint,
                put.admitted_us.map(rounds),
                rounds(put.decided_us),
                scene.put_frames.len()
            ),
            (Outcome::Expired, None, Some(LADDER + 1), LADDER + 2, 0),
            "the put takes the slot in the turn that retires the first get and expires in the next turn, and neither a PUT BEGIN nor a PUT CANCEL stood on the link by the drain"
        );
        assert_eq!(
            (
                second.outcome,
                second.status,
                second.endpoint,
                second.admitted_us.map(rounds),
                rounds(second.decided_us)
            ),
            (
                Outcome::Failed,
                Some(Status::OwnerUnavailable),
                None,
                Some(LADDER + 2),
                2 * LADDER + 3
            ),
            "the second get is admitted in the turn that ends the put, one turn behind the turn that retired the first get, and the engine's wait ends it one ladder behind the round that follows that admission, whose poll hands its GET over"
        );
    });
}

/// The control of the put's case: with no silent request reported to the policy, no HELLO leaves behind the owner's last datagram in the rounds the case waits, and the case fails at its assertion that a HELLO left, which reads the driver's record up with no silence deadline.
#[test]
#[should_panic(
    expected = "the scene read no HELLO behind the owner's last datagram in the rounds it waited, and the driver's record reads Up { silence_us: None }"
)]
fn negative_control_with_the_silence_trigger_off_no_session_opens_behind_the_put_that_expired_unsent()
 {
    let _planted = plant(Plant::SilenceOff);
    a_put_that_expires_unsent_in_the_only_freed_slot_admits_the_waiting_get_one_turn_later();
}

/// A get submitted ahead of a put takes the only freed request slot ahead of it, so the opening comes one turn sooner than in [`a_put_that_expires_unsent_in_the_only_freed_slot_admits_the_waiting_get_one_turn_later`], whose history this case repeats with the two submits in the other order: two ladders and one turn behind the poll that folded the first get's fragment. The client holds one request slot. A get of a four-fragment object holds it: the link carries its fragment of index 0 toward the driver, the next round's turn takes it, and the link then drops every frame from the owner. Behind the cut a second get is submitted, and behind that get a put whose deadline lies one ladder and one round out. Premises, each asserted here: the fixtures' ladder is 693 ms and the silence floor no longer; the first get's DATA frame of index 0 stands on the link toward the driver ahead of the cut; the first get is pending when the link goes dark, with no HELLO sent beside the first session's; and the link delivers no datagram toward the driver from the cut through the round whose turn sends the opening's HELLO. The turns are worked from the ladder of 6,930 rounds, each in rounds behind the round whose turn took the owner's last datagram. The first get ends by its ladder at round 6,931, one ladder behind the poll that folded its fragment, and its slot retires in that turn, whose offers go in submit order: the second get takes the slot, and the put waits on. The turn of round 6,932 finds the put at its deadline with no admission: the put ends `NotStarted` by no endpoint, and the link queues neither a PUT BEGIN nor a PUT CANCEL toward the owner up to the drain. The poll of that round hands the second get's GET over. The get accepts no datagram, and the engine's wait ends it by a ladder of its own at round 13,862, the second wait to end a get behind the cut, `Failed` with the status of an owner that does not answer and no endpoint. It is the first request to show silence: the driver's record reads an opening that began in that round, and its HELLO, the second the scene lists, leaves in round 13,863. A driver that offered a waiting put ahead of an older waiting get, or the waiting operation of the earlier deadline first, would give the put the slot, admit the second get in round 6,932 and send the HELLO in round 13,864, as the other history does.
#[test]
fn a_get_submitted_ahead_of_a_put_takes_the_only_freed_slot_and_the_put_ends_unadmitted() {
    const LADDER: u64 = 6_930;
    let stored = payload(4 * FRAGMENT, 62);
    let sizes = Sizes {
        request_slots: Some(1),
        ..SIZES
    };
    let published = [(key(1), 0, stored.as_slice())];
    scene_sized(0x51F7, slot_zero, &published, sizes, |mut scene| {
        scene.open(1);
        assert!(
            ladder_us() == LADDER * ROUND_US && POLICY.silence_floor_us <= ladder_us(),
            "premise: the fixtures' client runs the ladder of 693 ms, and the fixtures' silence floor is no longer than it"
        );
        let submitted_us = scene.now();
        let first = scene.submit(key(1), Request::Get, &[], 3 * LADDER * ROUND_US);
        rounds_until(&mut scene, 20, |scene| {
            requests_of_first_fragments(scene).len() == 1
        });
        scene.round();
        let last_us = scene.now() - ROUND_US;
        cut_owner(&scene);
        let (delivered, waited) = (arrivals(&scene).0, fetched(&scene).1);
        let (census, _) = scene.driver.client().admission_state();
        assert_eq!(
            (
                scene.take(first),
                census.active,
                census.draining,
                scene.hellos.len()
            ),
            (Taken::Pending, 1, 0, 1),
            "premise: the first get is in flight when the link goes dark, and no HELLO left beside the first session's"
        );
        let second = scene.submit(key(1), Request::Get, &[], 3 * LADDER * ROUND_US);
        let (put, sent) = put_of(20_000, 4);
        let put = scene.submit(key(2), put, &sent, (LADDER + 1) * ROUND_US);
        let opened_us = (0..3 * LADDER).find_map(|_| {
            scene.round();
            scene.hellos.get(1).copied()
        });
        assert_eq!(
            arrivals(&scene).0,
            delivered,
            "premise: the link delivered no datagram toward the driver behind the owner's last"
        );
        let rounds = |us: u64| (us - last_us) / ROUND_US;
        assert!(
            opened_us.is_some(),
            "the scene read no HELLO behind the owner's last datagram in the rounds it waited, and the driver's record reads {:?}",
            scene.driver.record().standing
        );
        assert_eq!(
            opened_us.map(rounds),
            Some(2 * LADDER + 3),
            "the opening's HELLO leaves two ladders and three rounds behind the owner's last datagram, with none ahead of it beside the first session's"
        );
        assert_eq!(
            scene.driver.record().standing,
            Standing::Opening {
                began_us: last_us + (2 * LADDER + 2) * ROUND_US
            },
            "the driver opens two ladders and one turn behind the poll that folded the first get's fragment, one round ahead of its HELLO"
        );
        assert_eq!(
            fetched(&scene).1 - waited,
            2,
            "the engine's wait ended each of the two gets, two waits from the cut to the opening"
        );
        join_owner(&scene);
        scene.open(2);
        let [first, second, put] = [first, second, put].map(|id| scene.end(id, 2_000));
        scene.drain();
        assert_eq!(
            (first.outcome, first.status, rounds(first.decided_us)),
            (Outcome::Failed, Some(Status::OwnerUnavailable), LADDER + 1),
            "the first get ends by its ladder, one ladder behind the round that follows the owner's last datagram, whose poll folds the fragment that datagram brought"
        );
        assert_eq!(
            first.admitted_us,
            Some(submitted_us),
            "the first get was admitted in the turn of its submit"
        );
        assert_eq!(
            (
                second.outcome,
                second.status,
                second.endpoint,
                second.admitted_us.map(rounds),
                rounds(second.decided_us)
            ),
            (
                Outcome::Failed,
                Some(Status::OwnerUnavailable),
                None,
                Some(LADDER + 1),
                2 * LADDER + 2
            ),
            "the second get, submitted ahead of the put, is admitted in the turn that retires the first get, and the engine's wait ends it one ladder behind the round that follows that admission, whose poll hands its GET over"
        );
        assert_eq!(
            (
                put.outcome,
                put.endpoint,
                put.admitted_us,
                rounds(put.decided_us),
                scene.put_frames.len()
            ),
            (Outcome::NotStarted, None, None, LADDER + 2, 0),
            "the put waits behind the second get and ends at its deadline with no admission, and neither a PUT BEGIN nor a PUT CANCEL stood on the link by the drain"
        );
    });
}

/// The progress of a get in flight that last restarted its retry clock and its count of retries together, ahead of the owner's silence: the three events of the fetch engine that set the count back. Each row of [`a_get_behind_one_whose_last_progress_was`] leaves one of them, or the advance with the fold that follows it, as the setting back that decides when the get ends; one row more leaves a fragment that restarts the clock and sets no count back.
#[derive(Debug, Clone, Copy)]
enum Progress {
    /// A fragment that binds the manifest and is held above a gap. The link drops every frame from the owner but its first DATA frame of index 1, which it delivers 45 link turns late, behind the get's first GET retry and ahead of its second. The base's fragment never comes, so the base never advances and no grant is folded.
    Binding,
    /// An advance of the receipt base and, in the next turn, the fold of the release of the fragments it handed out. The link delivers the owner's first DATA frame of index 1 at once, which binds the manifest above a gap, and its first DATA frame of index 0 45 link turns late, behind the get's first ACK retry and ahead of its second; it drops every other frame from the owner. The driver's step drops each lease in the turn that takes it, and the get stays undecided behind this advance, so the poll of the next turn folds the release: the two events stand one turn apart, and no retry falls due between them.
    AdvanceThenFold,
    /// An advance of the receipt base. The link delivers the owner's first DATA frame of index 1 at once, which binds the manifest above a gap, and its first DATA frame of index 0 6,800 link turns late, when the get's thirty ACK retries behind the binding are spent and the wait behind the last of them runs; it drops every other frame from the owner. The turn behind the advance comes one capped retry interval late, so its poll finds the end of that wait ahead of its fold of the fragments' release.
    Advance,
    /// The fold of a grant. The fragment of index 0 binds the manifest and advances the base, and the link then drops every frame from the owner. The turn behind that fragment comes one retry interval late, so its poll counts an ACK retry ahead of its fold of the fragment's release.
    Fold,
    /// No such progress: a later fragment that the get holds above a gap, which moves neither the binding nor the base. The link delivers the owner's first DATA frame of index 1 at once, which binds the manifest above a gap, and its first DATA frame of index 2 80 link turns late, behind the get's first ACK retry and ahead of its second; it drops every other frame from the owner. The fragment restarts the retry clock and leaves the count of retries at one, so the waits that the get has left run from its poll.
    LaterFragment,
}

/// What [`a_get_behind_one_whose_last_progress_was`] reads. Each turn stands in rounds behind the round whose poll made the first get's last progress.
#[derive(Debug)]
struct Behind {
    /// The GET retries and the ACK retries the fetch report counted from the first get's submit to the cut.
    spent: (u64, u64),
    /// The same two counts ahead of the turn the scene holds back, where it holds one back.
    late: Option<(u64, u64)>,
    /// The datagrams the link delivered toward the driver from the first get's submit to the cut.
    delivered: u64,
    /// The gap ACKs the fetch report counted from the first get's submit to the round whose turn sent the opening's HELLO, or through the rounds the scene waited where none left.
    gap_acks: u64,
    /// The standing of the driver's record behind the last round the scene waited.
    standing: Standing,
    /// The round whose turn sent the opening's HELLO; `None` where no HELLO left in the rounds the scene waited.
    hello: Option<u64>,
    /// Behind an opening, what the two gets' terminals record.
    ends: Option<BehindEnds>,
}

/// What the terminals of the two gets of [`a_get_behind_one_whose_last_progress_was`] record, and the gets the engine's wait ended from the cut to the round whose turn sent the opening's HELLO.
#[derive(Debug, Clone, Copy)]
struct BehindEnds {
    /// The first get's outcome, its status, its admission in rounds behind the turn of its submit, and its ending.
    first: (Outcome, Option<Status>, Option<u64>, u64),
    /// The second get's outcome, its status, the endpoint its terminal names, its admission and its ending.
    second: (Outcome, Option<Status>, Option<u32>, Option<u64>, u64),
    waits: u64,
}

/// A get of a four-fragment object in flight under a client of one request slot, whose last progress ahead of the owner's silence is `progress`, and a second get submitted behind that silence, which waits for the slot. Premises, each asserted here: the fixtures' client runs the ladder of 693 ms on a first retry interval of 3 ms, and the fixtures' silence floor is no longer than that ladder; the first get is pending when the link goes dark, with no HELLO sent beside the first session's; the turn of the second get's submit leaves it unadmitted, refused once for a request slot; and the link delivers no datagram toward the driver from the cut through the round whose turn sends the opening's HELLO. The first get heard the owner behind its admission, so its ending shows no silence. The second get takes the slot in the turn that retires the first, accepts no datagram and is the first request to end in silence: the driver opens in that turn, and the HELLO leaves in the next round, in which the driver's record reads an opening that began one round earlier. Returns what the scene read of the retries ahead of the cut, of the datagrams the link delivered, of the opening, which it awaits for three ladders of rounds, and of the driver's record behind the last of them; behind an opening the owner is heard again, the second session opens, the scene reads the two gets' terminals and the driver drains.
fn a_get_behind_one_whose_last_progress_was(progress: Progress) -> Behind {
    const LADDER: u64 = 6_930;
    let stored = payload(4 * FRAGMENT, 62);
    let sizes = Sizes {
        request_slots: Some(1),
        ..SIZES
    };
    let published = [(key(1), 0, stored.as_slice())];
    let mut read = None;
    scene_sized(0x51F9, slot_zero, &published, sizes, |mut scene| {
        scene.open(1);
        let fetch = client_config(0).fetch;
        assert!(
            ladder_us() == LADDER * ROUND_US
                && fetch.retry_us == 3_000
                && POLICY.silence_floor_us <= ladder_us(),
            "premise: the fixtures' client runs the ladder of 693 ms on a first retry interval of 3 ms, and the fixtures' silence floor is no longer than that ladder"
        );
        let before = scene.driver.counters().fetch;
        let retries = |scene: &Scene<'_, '_>| {
            let fetch = scene.driver.counters().fetch;
            (
                fetch.get_retries - before.get_retries,
                fetch.ack_retries - before.ack_retries,
            )
        };
        let delivered = arrivals(&scene).0;
        let frame = |index: u32| {
            Selector::All(vec![
                Selector::Toward(0),
                Selector::Kind(Kind::Data),
                Selector::Fragments {
                    first: index,
                    last: index,
                },
            ])
        };
        let first_of = |index: u32, effect: Effect| Rule::new(frame(index), effect).window(0, 1);
        let dark = Rule::new(Selector::Toward(0), Effect::Drop);
        let rules = match progress {
            Progress::Binding => vec![
                dark,
                first_of(1, Effect::Deliver),
                first_of(1, Effect::Delay(45)),
            ],
            Progress::AdvanceThenFold => vec![
                dark,
                first_of(1, Effect::Deliver),
                first_of(0, Effect::Deliver),
                first_of(0, Effect::Delay(45)),
            ],
            Progress::Advance => vec![
                dark,
                first_of(1, Effect::Deliver),
                first_of(0, Effect::Deliver),
                first_of(0, Effect::Delay(6_800)),
            ],
            Progress::Fold => Vec::new(),
            Progress::LaterFragment => vec![
                dark,
                first_of(1, Effect::Deliver),
                first_of(2, Effect::Deliver),
                first_of(2, Effect::Delay(80)),
            ],
        };
        let chain = Chain::new(rules, &[], &MANIFEST);
        (scene.net.borrow_mut()).set_rules(chain.expect("a chain within the manifest"));
        let submitted_us = scene.now();
        let first = scene.submit(key(1), Request::Get, &[], 4 * LADDER * ROUND_US);
        let mut late = None;
        match progress {
            Progress::Binding => {
                rounds_until(&mut scene, 200, |scene| arrivals(scene).0 > delivered);
            }
            Progress::LaterFragment => {
                rounds_until(&mut scene, 200, |scene| arrivals(scene).0 > delivered);
                rounds_until(&mut scene, 200, |scene| arrivals(scene).0 > delivered + 1);
            }
            Progress::AdvanceThenFold => {
                rounds_until(&mut scene, 200, |scene| arrivals(scene).0 > delivered);
                rounds_until(&mut scene, 200, |scene| arrivals(scene).0 > delivered + 1);
                // The turn behind the advance folds the release of the fragments it handed out.
                scene.round();
            }
            Progress::Advance => {
                rounds_until(&mut scene, 200, |scene| arrivals(scene).0 > delivered);
                rounds_until(&mut scene, 7_000, |scene| arrivals(scene).0 > delivered + 1);
                late = Some(retries(&scene));
                // The turn behind the advance comes at the end of the wait a get of thirty spent retries stands in.
                let capped_us = fetch.retry_us << RETRY_DOUBLINGS;
                scene.turn_at(scene.now() - ROUND_US + capped_us);
                scene.round();
                assert_eq!(
                    scene.take(first),
                    Taken::Pending,
                    "the advance set the first get's count of retries back, so the poll that finds the end of the wait behind its thirtieth retry counts a first retry and ends no get"
                );
            }
            Progress::Fold => {
                rounds_until(&mut scene, 20, |scene| {
                    requests_of_first_fragments(scene).len() == 1
                });
                scene.round();
                cut_owner(&scene);
                late = Some(retries(&scene));
                // The turn behind the fragment comes at the get's first retry time.
                scene.turn_at(scene.now() - ROUND_US + fetch.retry_us);
                scene.round();
            }
        }
        let last_us = scene.now() - ROUND_US;
        cut_owner(&scene);
        let spent = retries(&scene);
        let (at_the_cut, waited) = (arrivals(&scene).0, fetched(&scene).1);
        let (census, _) = scene.driver.client().admission_state();
        assert_eq!(
            (
                scene.take(first),
                census.active,
                census.draining,
                scene.hellos.len()
            ),
            (Taken::Pending, 1, 0, 1),
            "premise: the first get is in flight when the link goes dark, and no HELLO left beside the first session's"
        );
        let refusals = scene.driver.counters().refusals.request_pressure;
        let second = scene.submit(key(1), Request::Get, &[], 3 * LADDER * ROUND_US);
        scene.round();
        assert_eq!(
            (
                scene.driver.admitted_us(second),
                scene.driver.counters().refusals.request_pressure - refusals
            ),
            (None, 1),
            "premise: the first get holds the only request slot, so the turn of the second get's submit leaves it unadmitted, refused once for a request slot"
        );
        let opened_us = (0..3 * LADDER).find_map(|_| {
            scene.round();
            scene.hellos.get(1).copied()
        });
        assert_eq!(
            arrivals(&scene).0,
            at_the_cut,
            "premise: the link delivered no datagram toward the driver behind the owner's last"
        );
        let rounds = |us: u64| (us - last_us) / ROUND_US;
        let gap_acks = scene.driver.counters().fetch.gap_acks - before.gap_acks;
        let waits = fetched(&scene).1 - waited;
        let standing = scene.driver.record().standing;
        // With no opening the case fails on the reading, and no READY comes for the scene to end by.
        let ends = opened_us.map(|hello_us| {
            assert_eq!(
                scene.driver.record().standing,
                Standing::Opening {
                    began_us: hello_us - ROUND_US
                },
                "the driver's record reads an opening that began one round ahead of the round whose turn sent its HELLO"
            );
            join_owner(&scene);
            scene.open(2);
            let [first, second] = [first, second].map(|id| scene.end(id, 2_000));
            scene.drain();
            BehindEnds {
                first: (
                    first.outcome,
                    first.status,
                    (first.admitted_us).map(|admitted_us| (admitted_us - submitted_us) / ROUND_US),
                    rounds(first.decided_us),
                ),
                second: (
                    second.outcome,
                    second.status,
                    second.endpoint,
                    second.admitted_us.map(rounds),
                    rounds(second.decided_us),
                ),
                waits,
            }
        });
        read = Some(Behind {
            spent,
            late,
            delivered: at_the_cut - delivered,
            gap_acks,
            standing,
            hello: opened_us.map(rounds),
            ends,
        });
    });
    read.expect("the scene ran")
}

/// What the five cases assert of a reading whose first get has `left` rounds of waits behind the poll of its last progress, with the turns worked from the ladder of 6,930 rounds: a HELLO left in the rounds the scene waited; it leaves `left` rounds, one ladder and two rounds behind that poll; the first get was admitted in the turn of its submit, and the engine's wait ends it `left` rounds behind that poll, `Failed` with the status of an owner that does not answer; the second get is admitted in the turn of that ending and ends one ladder behind the round that follows, whose poll hands its GET over, `Failed` with that status and no endpoint, the second wait to end a get behind the cut; and the HELLO leaves one round behind that ending. `left` is one ladder where the first get's last progress set its count of retries back, and less by the waits of the retries it had spent where it did not. An engine that left the count as it stood at a row's event, or set it back where the row's fragment leaves it, ends the first get at another round, and every later turn with it.
fn the_opening_behind_the_first_gets_waits(behind: &Behind, left: u64) {
    const LADDER: u64 = 6_930;
    assert!(
        behind.hello.is_some(),
        "the scene read no HELLO behind the first get's last progress in the rounds it waited, and the driver's record reads {:?}",
        behind.standing
    );
    assert_eq!(
        behind.hello,
        Some(left + LADDER + 2),
        "the opening's HELLO leaves the first get's {left} rounds of waits, one ladder and two rounds behind the poll of the first get's last progress: {behind:?}"
    );
    let ends = (behind.ends).expect("a reading with an opening holds the two gets' turns");
    assert_eq!(
        ends.first,
        (
            Outcome::Failed,
            Some(Status::OwnerUnavailable),
            Some(0),
            left
        ),
        "the first get was admitted in the turn of its submit, and the engine's wait ends it {left} rounds behind the poll of its last progress: {behind:?}"
    );
    assert_eq!(
        (ends.second, ends.waits),
        (
            (
                Outcome::Failed,
                Some(Status::OwnerUnavailable),
                None,
                Some(left),
                left + 1 + LADDER
            ),
            2
        ),
        "the second get is admitted in the turn that ends the first, and the engine's wait ends it one ladder behind the round that follows that admission, whose poll hands its GET over, the second wait to end a get behind the cut: {behind:?}"
    );
}

/// A get whose last progress is the fragment that binds its manifest ends one ladder behind the poll that took that fragment ([`a_get_behind_one_whose_last_progress_was`], [`Progress::Binding`]). One GET retry fell due ahead of the fragment, which is the one datagram the link delivers toward the driver behind the get's submit; the fragment is held above a gap, which the gap ACKs behind it show, so no advance of the base and no fold of a grant follows it. The binding sets the count of retries back: the get ends a whole ladder behind that poll, and the opening comes two ladders and one round behind it, the round from the second get's admission to the hand-over of its GET. An engine that sets the count back at an advance of the base or at the fold of a grant and not at the binding ends the get one retry interval sooner.
#[test]
fn a_get_whose_last_progress_bound_its_manifest_ends_one_ladder_behind_that_fragment() {
    let behind = a_get_behind_one_whose_last_progress_was(Progress::Binding);
    assert_eq!(
        (behind.spent, behind.late, behind.delivered),
        ((1, 0), None, 1),
        "premise: one GET retry fell due ahead of the binding fragment and no ACK retry, and that fragment is the one datagram the link delivered toward the driver behind the get's submit: {behind:?}"
    );
    assert!(
        behind.gap_acks > 0,
        "premise: the binding fragment is held above a gap, which the gap ACKs behind it show: {behind:?}"
    );
    the_opening_behind_the_first_gets_waits(&behind, 6_930);
}

/// The control of the case of the binding fragment: with no silent request reported to the policy, no HELLO leaves in the rounds the scene waits, and the case fails at its assertion that a HELLO left, which reads the driver's record up with no silence deadline.
#[test]
#[should_panic(
    expected = "the scene read no HELLO behind the first get's last progress in the rounds it waited, and the driver's record reads Up { silence_us: None }"
)]
fn negative_control_with_the_silence_trigger_off_no_session_opens_behind_a_get_that_bound_its_manifest_last()
 {
    let _planted = plant(Plant::SilenceOff);
    a_get_whose_last_progress_bound_its_manifest_ends_one_ladder_behind_that_fragment();
}

/// A get whose base advances behind a retry ends one ladder behind the fold that follows the advance ([`a_get_behind_one_whose_last_progress_was`], [`Progress::AdvanceThenFold`]). One ACK retry fell due between the fragment that bound the manifest above a gap and the base's fragment, the two datagrams the link delivers toward the driver behind the get's submit. The turn behind the advance folds the release of the two fragments the advance handed out, and the get's ladder runs whole from that poll. The advance and the fold each set the count of retries back, one turn apart, so an engine that sets it back at one of the two alone gives the same turns here; one that sets it back at neither ends the get one retry interval sooner.
#[test]
fn a_get_whose_base_advanced_behind_a_retry_ends_one_ladder_behind_the_fold_that_follows() {
    let behind = a_get_behind_one_whose_last_progress_was(Progress::AdvanceThenFold);
    assert_eq!(
        (behind.spent, behind.late, behind.delivered),
        ((0, 1), None, 2),
        "premise: one ACK retry and no GET retry fell due ahead of the base's fragment, the second of the two datagrams the link delivered toward the driver behind the get's submit: {behind:?}"
    );
    assert!(
        behind.gap_acks > 0,
        "premise: the fragment that bound the manifest was held above a gap, which the gap ACKs behind it show: {behind:?}"
    );
    the_opening_behind_the_first_gets_waits(&behind, 6_930);
}

/// A get whose base advances in its last wait ends one ladder behind the late turn that follows the advance ([`a_get_behind_one_whose_last_progress_was`], [`Progress::Advance`]). The get's thirty ACK retries behind its binding were spent when the base's fragment came, the second datagram the link delivers toward the driver behind the get's submit. The advance sets the count of retries back, so the turn that comes one capped retry interval later finds a first retry due and no spent ladder: its poll counts that retry and folds the fragments' release, and the get's ladder runs from that poll. An engine that sets the count back at the binding and at the fold of a grant and not at an advance of the base finds the thirty retries spent and the last wait over in that poll and ends the get there, a ladder sooner.
#[test]
fn a_get_whose_base_advanced_in_its_last_wait_ends_one_ladder_behind_the_late_turn_that_follows() {
    let behind = a_get_behind_one_whose_last_progress_was(Progress::Advance);
    assert_eq!(
        (behind.late, behind.spent, behind.delivered),
        (Some((0, 30)), (0, 31), 2),
        "premise: the thirty ACK retries behind the binding were spent when the base's fragment came, the second datagram the link delivered toward the driver behind the get's submit, and the late turn's poll counted one ACK retry more, the first behind the advance: {behind:?}"
    );
    the_opening_behind_the_first_gets_waits(&behind, 6_930);
}

/// A get whose later fragment stands above a gap ends by the waits it had left behind that fragment ([`a_get_behind_one_whose_last_progress_was`], [`Progress::LaterFragment`]). One ACK retry fell due between the fragment that bound the manifest and the fragment of index 2, the two datagrams the link delivers toward the driver behind the get's submit; the base's fragment never comes, so both stand above a gap, which the gap ACKs show. The later fragment binds nothing and moves no base: it restarts the retry clock and leaves the count of retries at one. The get's waits that are left, a ladder less the first retry interval, 6,900 rounds, run from the poll that took that fragment, and the opening comes one ladder and one round behind the get's ending. An engine that set the count back at each fragment it newly holds would give the get a whole ladder behind that poll and send the HELLO 30 rounds later.
#[test]
fn a_get_whose_later_fragment_stands_above_a_gap_ends_by_the_waits_it_had_left_behind_that_fragment()
 {
    let behind = a_get_behind_one_whose_last_progress_was(Progress::LaterFragment);
    assert_eq!(
        (behind.spent, behind.late, behind.delivered),
        ((0, 1), None, 2),
        "premise: one ACK retry and no GET retry fell due ahead of the fragment of index 2, the second of the two datagrams the link delivered toward the driver behind the get's submit: {behind:?}"
    );
    assert!(
        behind.gap_acks > 0,
        "premise: both fragments are held above a gap, which the gap ACKs show: {behind:?}"
    );
    the_opening_behind_the_first_gets_waits(&behind, 6_900);
}

/// A get whose grant a late turn folds behind a due retry ends one ladder behind that turn ([`a_get_behind_one_whose_last_progress_was`], [`Progress::Fold`]). No retry fell due ahead of the late turn, and that turn's poll counts one ACK retry, the get's first, ahead of its fold of the release of the fragment of index 0, the one datagram the link delivers toward the driver behind the get's submit. The fold sets the count of retries back, so the get's ladder runs whole from that poll. An engine that sets the count back at the binding and at an advance of the base and not at the fold leaves the count at one and ends the get one retry interval sooner.
#[test]
fn a_get_whose_grant_a_late_turn_folds_behind_a_due_retry_ends_one_ladder_behind_that_turn() {
    let behind = a_get_behind_one_whose_last_progress_was(Progress::Fold);
    assert_eq!(
        (behind.late, behind.spent, behind.delivered, behind.gap_acks),
        (Some((0, 0)), (0, 1), 1, 0),
        "premise: no retry fell due ahead of the late turn, whose poll counted one ACK retry, the fragment of index 0 is the one datagram the link delivered toward the driver behind the get's submit, and the get stood in no gap: {behind:?}"
    );
    the_opening_behind_the_first_gets_waits(&behind, 6_930);
}

/// What [`a_later_get_behind_two_under_a_floor_above_the_ladder`] reads, each turn in rounds behind the round whose turn took the owner's last datagram.
#[derive(Debug)]
struct Later {
    /// The round of the third get's submit.
    submitted: u64,
    /// The silence deadline the policy's record held behind the turn in which the engine's wait ended the third get; `None` where that record read up with no deadline or did not read up.
    silence: Option<u64>,
    /// The standing of the driver's record behind the last round the scene waited.
    standing: Standing,
    /// The round whose turn sent the opening's HELLO; `None` where no HELLO left in the rounds the scene waited.
    hello: Option<u64>,
    /// Behind an opening: the ending of each of the two gets in flight; the third get's outcome, its status, the endpoint its terminal names, its admission and its ending; and the gets the engine's wait ended from the cut to the round whose turn sent the opening's HELLO.
    ends: Option<LaterEnds>,
}

/// The endings of the two gets in flight, the third get's terminal and the count of waits of [`Later::ends`], in that order.
type LaterEnds = (
    [u64; 2],
    (Outcome, Option<Status>, Option<u32>, Option<u64>, u64),
    u64,
);

/// The history of [`a_get_behind_two_the_owner_left_in_flight`] under a silence floor above the ladder and with the third get submitted later: two gets of a four-fragment object in flight when the owner falls silent, under a client of `request_slots` request slots, or of the owner's session slot cap of four where the scene names none, and a third get submitted 100 rounds behind the round that follows the owner's last datagram. The scene's policy holds a floor of 718 ms, 7,180 rounds, 25 ms above the fixtures' ladder of 693 ms, so the third get's ending by its ladder lies ahead of the floor behind its admission, and the turn that opens is the turn at the silence deadline: the round of the opening tells the admission from which the floor counts, which under the fixtures' floor of 3 ms a ladder's end has long passed whichever admission set it. Premises, each asserted here: the fixtures' client runs the ladder of 693 ms, below the floor by more than one round; the first round that leaves a DATA frame of index 0 on the link toward the driver leaves one of each of the two gets, so one turn takes both; both gets are pending when the link goes dark, with no HELLO sent beside the first session's; and the link delivers no datagram toward the driver from the cut through the round whose turn sends the opening's HELLO. Returns what the scene read of the third get's submit, of the deadline the record held behind the turn that ended the third get, and of the opening, which it awaits for five ladders of rounds; behind an opening the owner is heard again, the second session opens, the scene reads the three gets' terminals and the driver drains.
fn a_later_get_behind_two_under_a_floor_above_the_ladder(request_slots: Option<u32>) -> Later {
    const FLOOR_US: u64 = 718_000;
    const LATER: u64 = 100;
    let stored = payload(4 * FRAGMENT, 62);
    let sizes = Sizes {
        request_slots,
        policy: SessionPolicy {
            silence_floor_us: FLOOR_US,
            ..POLICY
        },
        ..SIZES
    };
    let mut read = None;
    scene_sized(
        0x51F8,
        slot_zero,
        &[(key(1), 0, &stored)],
        sizes,
        |mut scene| {
            scene.open(1);
            let ladder = ladder_us();
            assert!(
                ladder == 693_000 && FLOOR_US > ladder + ROUND_US,
                "premise: the fixtures' client runs the ladder of 693 ms, below the scene's floor of {FLOOR_US} microseconds by more than one round"
            );
            let in_flight = [(); 2].map(|()| scene.submit(key(1), Request::Get, &[], 3 * ladder));
            rounds_until(&mut scene, 20, |scene| first_fragments(scene) > 0);
            assert_eq!(
                (
                    first_fragments(&scene),
                    requests_of_first_fragments(&scene).len()
                ),
                (2, 2),
                "premise: the first round that leaves a DATA frame of index 0 on the link toward the driver leaves one of each of the two gets and no second one of either, so one turn takes both"
            );
            scene.round();
            let last_us = scene.now() - ROUND_US;
            cut_owner(&scene);
            let (delivered, waited) = (arrivals(&scene).0, fetched(&scene).1);
            assert_eq!(
                (in_flight.map(|get| scene.take(get)), scene.hellos.len()),
                ([Taken::Pending, Taken::Pending], 1),
                "premise: both gets are in flight when the link goes dark, and no HELLO left beside the first session's"
            );
            for _ in 0..LATER {
                scene.round();
            }
            let rounds = |us: u64| (us - last_us) / ROUND_US;
            let submitted = rounds(scene.now());
            let third = scene.submit(key(1), Request::Get, &[], 4 * ladder);
            // The record is copied behind the turn in which the engine's wait ends the third get, the third wait behind the cut.
            let mut shown = None;
            let opened_us = (0..5 * ladder / ROUND_US).find_map(|_| {
                scene.round();
                if shown.is_none() && fetched(&scene).1 - waited == 3 {
                    shown = Some(scene.driver.record().standing);
                }
                scene.hellos.get(1).copied()
            });
            assert_eq!(
                arrivals(&scene).0,
                delivered,
                "premise: the link delivered no datagram toward the driver behind the owner's last"
            );
            let waits = fetched(&scene).1 - waited;
            let standing = scene.driver.record().standing;
            let silence = match shown {
                Some(Standing::Up {
                    silence_us: Some(silence_us),
                }) => Some(rounds(silence_us)),
                _ => None,
            };
            // With no opening the case fails on the reading, and no READY comes for the scene to end by.
            let ends = opened_us.map(|hello_us| {
                assert_eq!(
                    scene.driver.record().standing,
                    Standing::Opening {
                        began_us: hello_us - ROUND_US
                    },
                    "the driver's record reads an opening that began one round ahead of the round whose turn sent its HELLO"
                );
                join_owner(&scene);
                scene.open(2);
                let held = in_flight.map(|get| rounds(scene.end(get, 2_000).decided_us));
                let third = scene.end(third, 2_000);
                scene.drain();
                let third = (
                    third.outcome,
                    third.status,
                    third.endpoint,
                    third.admitted_us.map(rounds),
                    rounds(third.decided_us),
                );
                (held, third, waits)
            });
            read = Some(Later {
                submitted,
                silence,
                standing,
                hello: opened_us.map(rounds),
                ends,
            });
        },
    );
    read.expect("the scene ran")
}

/// What both cases assert of a reading whose third get the turn of round `admitted` admitted, with the turns worked from the ladder of 6,930 rounds and the floor of 7,180: a HELLO left in the rounds the scene waited; it leaves one floor and one round behind that admission; each of the two gets in flight ends one ladder behind the round that follows the owner's last datagram; the engine's wait ends the third get one ladder behind the round that follows its admission, whose poll hands its GET over, `Failed` with the status of an owner that does not answer and no endpoint, the third wait to end a get behind the cut; and the turn of that ending leaves the record up with its deadline one floor behind that admission. A driver that counted the floor from an earlier event, the admission of a get in flight, the owner's last datagram or, at the slot cap, the third get's submit, would open as many rounds sooner as that event lies ahead of the third get's admission, and no sooner than in the turn of the third get's ending; one that counted it from the hand-over of the third get's GET would open one round later.
fn one_floor_behind_the_admission(later: &Later, admitted: u64) {
    const LADDER: u64 = 6_930;
    const FLOOR: u64 = 7_180;
    assert!(
        later.hello.is_some(),
        "the scene read no HELLO behind the third get's submit in the rounds it waited, and the driver's record reads {:?}",
        later.standing
    );
    assert_eq!(
        later.hello,
        Some(admitted + FLOOR + 1),
        "the opening's HELLO leaves one floor and one round behind the third get's admission: {later:?}"
    );
    let (held, third, waits) =
        (later.ends).expect("a reading with an opening holds the gets' turns");
    assert_eq!(
        (held, third, waits),
        (
            [LADDER + 1; 2],
            (
                Outcome::Failed,
                Some(Status::OwnerUnavailable),
                None,
                Some(admitted),
                admitted + 1 + LADDER
            ),
            3
        ),
        "each of the two gets in flight ends one ladder behind the round that follows the owner's last datagram, and the engine's wait ends the third get one ladder behind the round that follows its admission, the third wait behind the cut: {later:?}"
    );
    assert_eq!(
        later.silence,
        Some(admitted + FLOOR),
        "the turn that ends the third get leaves the record up with its deadline one floor behind that get's admission, ahead of which no turn opens: {later:?}"
    );
}

/// With a request slot free under a floor above the ladder, the driver opens one floor behind the admission of the third get, which is submitted 100 rounds behind the round that follows the owner's last datagram ([`a_later_get_behind_two_under_a_floor_above_the_ladder`]). The turn of the third get's submit admits it, at round 101, so its admission lies behind that of each get in flight and behind the owner's last datagram. It ends by its ladder at round 7,032, the driver's record then holds the deadline of round 7,281, one floor behind round 101, the turn of that round opens, and the HELLO leaves in round 7,282.
#[test]
fn under_a_floor_above_the_ladder_the_driver_opens_one_floor_behind_the_admission_of_a_get_submitted_later()
 {
    let later = a_later_get_behind_two_under_a_floor_above_the_ladder(SIZES.request_slots);
    assert_eq!(
        later.submitted, 101,
        "premise: the third get is submitted 100 rounds behind the round that follows the owner's last datagram: {later:?}"
    );
    one_floor_behind_the_admission(&later, 101);
}

/// The control of the case under a floor above the ladder: with no silent request reported to the policy, no HELLO leaves in the rounds the scene waits, and the case fails at its assertion that a HELLO left, which reads the driver's record up with no silence deadline.
#[test]
#[should_panic(
    expected = "the scene read no HELLO behind the third get's submit in the rounds it waited, and the driver's record reads Up { silence_us: None }"
)]
fn negative_control_with_the_silence_trigger_off_no_session_opens_under_a_floor_above_the_ladder() {
    let _planted = plant(Plant::SilenceOff);
    under_a_floor_above_the_ladder_the_driver_opens_one_floor_behind_the_admission_of_a_get_submitted_later();
}

/// At the slot cap under a floor above the ladder, the driver opens one floor behind the third get's admission and not behind its submit ([`a_later_get_behind_two_under_a_floor_above_the_ladder`]). The client holds two request slots, and the two gets in flight hold both, so the third get, submitted at round 101, waits for the slot that the first ending frees and is admitted in the turn of round 6,931, 6,830 rounds behind its submit. It ends by its ladder at round 13,862, the driver's record then holds the deadline of round 14,111, one floor behind round 6,931, the turn of that round opens, and the HELLO leaves in round 14,112. A driver that counted the floor from the submit would hold a deadline of round 7,281, due long before the third get ends, and open in the turn of that ending.
#[test]
fn at_the_slot_cap_under_a_floor_above_the_ladder_the_driver_opens_one_floor_behind_the_late_admission()
 {
    let later = a_later_get_behind_two_under_a_floor_above_the_ladder(Some(2));
    assert_eq!(
        later.submitted, 101,
        "premise: the third get is submitted 100 rounds behind the round that follows the owner's last datagram: {later:?}"
    );
    one_floor_behind_the_admission(&later, 6_931);
}
