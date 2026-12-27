//! A sent invalidate asks WHO HOLDS while it waits unheard, and ends `Failed` in the turn that reads the shard route as no longer admitting its session.
//!
//! Every case turns one driver beside one owner, as the scenes of the parent module do, in rounds of 100 microseconds under the hosted program's silence floor. The client submits invalidates alone: it admits no get and no put, so no request of the engine asks for it and none shows the session policy silence. The cases hold the time to the first acknowledgment behind an owner's relaunch in place, the ending of a sent invalidate at a withdrawn route with the offer of the one that waited behind it, the order of that ending behind the turn's acknowledgments, and what a healthy owner whose page write outlasts the question's delay keeps. Three controls plant the driver without its question, with an ending at any HOLDER and with an ending that reads `Acknowledged`.

use crate::failover::route::HighWater;
use crate::net::RETRY_DOUBLINGS;
use crate::net::driver::{Outcome, Request, SessionPolicy, Standing, Taken};
use crate::net::frame::Kind;
use crate::net::owner_tests::{client_config, key};
use crate::net::ownership::{ActivatedEpoch, Tenure};
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};

use super::{
    POLICY, Plant, ROUND_US, SIZES, Scene, Sizes, plant, scene_of, sealed_holder_of, slot_zero,
};

/// The interval every invalidate of these cases asks for.
const ASKED: Request = Request::Invalidate { low: 0, high: 9 };

/// Rounds from a successor's first turn to its first read of its own records.
const VIEW: u64 = 10;

/// The fixtures' sizes under the hosted program's silence floor.
const HOSTED: Sizes = Sizes {
    policy: SessionPolicy {
        silence_floor_us: crate::native::hosted::SILENCE_FLOOR_US,
        ..POLICY
    },
    ..SIZES
};

/// Rounds between two questions of one endpoint: the capped retry wait of the fixtures' fetch ladder.
fn ask_every() -> u64 {
    (client_config(0).fetch.retry_us << RETRY_DOUBLINGS) / ROUND_US
}

/// Applies `effect` to every INVALIDATED on the scene's link.
fn invalidated(scene: &Scene<'_, '_>, effect: Effect) {
    let rule = Rule::new(Selector::Kind(Kind::Invalidated), effect);
    let chain = Chain::new(vec![rule], &[], &MANIFEST).expect("a chain within the manifest");
    scene.net.borrow_mut().set_rules(chain);
}

/// What a client that only invalidates met across an owner's relaunch in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Crossed {
    /// Rounds from the owner's end to the turn that wrote the first `Acknowledged` of the successor.
    answered: u64,
    /// How the invalidate that was sent at the owner's end ended, and whether that came ahead of its deadline.
    out_at_the_end: (Outcome, bool),
    generation: u64,
}

/// One relaunch in place under a client that keeps one invalidate of `key(2)` out, each with a deadline of two seconds and a fresh one in the round behind each ending. The owner ends by power loss where `cut` and as a process that stops otherwise, its successor starts `bring_up` rounds later over a storage and a fenced coverage of its own at a later tenure, and reads its own records [`VIEW`] rounds behind its start.
fn crossing(cut: bool, bring_up: u64) -> Crossed {
    let mut crossed = None;
    scene_of(0x0A70, slot_zero, &[], HOSTED, 1, |mut scene| {
        scene.open(1);
        let answered = scene.submit(key(1), ASKED, &[], 2_000_000);
        assert_eq!(scene.end(answered, 400).outcome, Outcome::Acknowledged);
        assert_eq!(scene.driver.questions(), 0, "an answered invalidate asked");
        if cut {
            scene.cut();
        } else {
            scene.kill();
        }
        let ended = scene.turn;
        let mut deadline_us = scene.now() + 2_000_000;
        let mut out = scene.submit(key(2), ASKED, &[], 2_000_000);
        let mut first = None;
        for _ in 0..20_000 {
            let behind = scene.turn - ended;
            if behind == bring_up {
                scene.launch();
                scene.fence();
            }
            if behind == bring_up + VIEW {
                scene.observe();
            }
            scene.round();
            let Taken::Done(terminal) = scene.take(out) else {
                continue;
            };
            let early = terminal.decided_us < deadline_us;
            if terminal.outcome == Outcome::Acknowledged {
                crossed = Some(Crossed {
                    answered: scene.turn - 1 - ended,
                    out_at_the_end: first.unwrap_or((terminal.outcome, early)),
                    generation: scene.driver.session_generation(0),
                });
                return;
            }
            first.get_or_insert((terminal.outcome, early));
            deadline_us = scene.now() + 2_000_000;
            out = scene.submit(key(2), ASKED, &[], 2_000_000);
        }
    });
    crossed.expect("the successor acknowledges an invalidate within two seconds of the owner's end")
}

/// The first acknowledgment behind a relaunch comes within one question interval of the successor's first read of its records, with twenty rounds for the HOLDER, the opening's handshake and the invalidate's own answer; the invalidate that was sent at the owner's end ends `Failed` ahead of its deadline, and the session is the second.
fn within_the_bound(cut: bool, bring_up: u64) {
    let crossed = crossing(cut, bring_up);
    let bound = bring_up + VIEW + ask_every() + 20;
    assert!(
        crossed.answered <= bound,
        "the first acknowledgment came {} rounds behind the end, later than {bound}",
        crossed.answered
    );
    assert_eq!(
        (crossed.out_at_the_end, crossed.generation),
        ((Outcome::Failed, true), 2),
        "the invalidate sent at the owner's end, and the session that acknowledged"
    );
}

#[test]
fn a_client_that_only_invalidates_is_acknowledged_within_one_question_interval_of_a_successor_s_first_read()
 {
    within_the_bound(false, 138);
    within_the_bound(true, 166);
}

/// The control: a driver that sends no question leaves the client on the session of the owner that left, and no invalidate is acknowledged in the two seconds behind the end.
#[test]
#[should_panic(expected = "the successor acknowledges an invalidate within two seconds")]
fn negative_control_with_no_question_a_client_that_only_invalidates_is_acknowledged_nothing() {
    let _planted = plant(Plant::NoQuestion);
    within_the_bound(false, 138);
}

/// A sent invalidate and one of its key and interval that waits behind it, at a route that rises above their session's tenure. The link drops every INVALIDATED, so the sent one is pending when the route rises. The turn behind the rise ends the sent one `Failed`, with no status and no endpoint, ahead of its deadline, and the policy's record reads an opening from that turn; the same turn offers the one that waited, which the client refuses for the route with nothing sent.
fn at_a_withdrawn_route() {
    scene_of(0x0A71, slot_zero, &[], HOSTED, 0, |mut scene| {
        scene.open(1);
        invalidated(&scene, Effect::Drop);
        let sent = scene.submit(key(1), ASKED, &[], 40_000);
        scene.round();
        let waiting = scene.submit(key(1), ASKED, &[], 40_000);
        scene.round();
        assert!(
            matches!(scene.take(sent), Taken::Pending)
                && scene.driver.admitted_us(waiting).is_none(),
            "premise: one invalidate is sent and pending, and the other waits unsent behind it"
        );
        scene.withdraw_route();
        let turn_us = scene.now();
        scene.round();
        let Taken::Done(ended) = scene.take(sent) else {
            panic!("the sent invalidate stayed pending behind the route's rise");
        };
        assert_eq!(
            (
                ended.outcome,
                ended.status,
                ended.endpoint,
                ended.decided_us
            ),
            (Outcome::Failed, None, None, turn_us),
            "the sent invalidate, in the turn behind the route's rise"
        );
        let opening = Standing::Opening { began_us: turn_us };
        assert_eq!(scene.driver.record().standing, opening);
        let Taken::Done(refused) = scene.take(waiting) else {
            panic!("the waiting invalidate was not offered in the turn that ended the sent one");
        };
        assert_eq!(
            (refused.outcome, refused.admitted_us, refused.decided_us),
            (Outcome::OwnerUnavailable, None, turn_us),
            "the invalidate that waited, offered in that turn"
        );
    });
}

#[test]
fn a_sent_invalidate_whose_session_the_route_left_ends_failed_in_that_turn_and_frees_the_one_behind_it()
 {
    at_a_withdrawn_route();
}

/// The control: an ending at the route that reads `Acknowledged` claims a fence that no INVALIDATED confirmed.
#[test]
#[should_panic(expected = "the sent invalidate, in the turn behind the route's rise")]
fn negative_control_an_ending_at_the_route_that_reads_acknowledged() {
    let _planted = plant(Plant::RouteLeftAcknowledges);
    at_a_withdrawn_route();
}

/// The ending at the route stands behind the turn's acknowledgments. An INVALIDATED stands on the link, and a HOLDER of a later tenure is queued behind it, so one poll admits the INVALIDATED under the route that still binds the session and then takes the HOLDER, which raises the route. That turn ends the invalidate `Acknowledged` by its endpoint.
#[test]
fn an_invalidated_admitted_in_the_poll_that_raises_the_route_still_acknowledges() {
    scene_of(0x0A72, slot_zero, &[], HOSTED, 0, |mut scene| {
        scene.open(1);
        let id = scene.submit(key(1), ASKED, &[], 40_000);
        scene.round();
        scene.held = true;
        scene.round();
        scene.held = false;
        let standing = scene.net.borrow().pending(0);
        assert_eq!(standing, 1, "premise: the INVALIDATED stands on the link");
        let shard = (scene.owner.as_ref())
            .expect("an owner stands")
            .tenure()
            .shard();
        let Some(HighWater::Bound(tenure)) = scene.routes.route(shard) else {
            panic!("premise: the route binds the session's tenure");
        };
        let later = Tenure {
            epoch: ActivatedEpoch::new(tenure.epoch.get() + 2).expect("an even epoch"),
            ..tenure
        };
        let holder = sealed_holder_of(shard, later);
        scene.net.borrow_mut().inject(0, &holder);
        scene.round();
        let Taken::Done(ended) = scene.take(id) else {
            panic!("the invalidate ends in the turn that received its INVALIDATED");
        };
        assert_eq!(
            (ended.outcome, ended.endpoint),
            (Outcome::Acknowledged, Some(0)),
            "the INVALIDATED was admitted ahead of the HOLDER that raised the route"
        );
        assert!(
            !scene.routes.binds(shard, tenure),
            "premise: the HOLDER raised the route above the session's tenure"
        );
    });
}

/// A healthy owner whose INVALIDATED the link holds 30 ms: the invalidate asks once, the owner's HOLDER names the standing tenure, and the invalidate ends `Acknowledged` under the first session with no HELLO sent and the record up.
fn at_a_healthy_owner_with_a_late_answer() {
    scene_of(0x0A73, slot_zero, &[], HOSTED, 0, |mut scene| {
        scene.open(1);
        invalidated(&scene, Effect::Delay(300));
        let hellos = scene.hellos.len();
        let id = scene.submit(key(1), ASKED, &[], 400_000);
        let ended = scene.end(id, 400);
        assert_eq!(
            (ended.outcome, ended.endpoint),
            (Outcome::Acknowledged, Some(0)),
            "the invalidate whose answer came behind its question"
        );
        assert_eq!(
            (
                scene.driver.questions(),
                scene.driver.session_generation(0),
                scene.hellos.len(),
                scene.driver.record().standing
            ),
            (1, 1, hellos, Standing::Up { silence_us: None }),
            "one question, and the session it asked under stands"
        );
    });
}

#[test]
fn an_invalidate_that_asks_a_healthy_owner_keeps_its_session_and_its_acknowledgment() {
    at_a_healthy_owner_with_a_late_answer();
}

/// The control: an ending at any HOLDER fails the invalidate of a healthy owner at its first answered question.
#[test]
#[should_panic(expected = "the invalidate whose answer came behind its question")]
fn negative_control_an_invalidate_ended_at_any_holder_fails_at_a_healthy_owner() {
    let _planted = plant(Plant::AnyHolderEndsPurge);
    at_a_healthy_owner_with_a_late_answer();
}
