//! When a get or put has waited three retry intervals without an accepted datagram for its session, the session asks its owner WHO HOLDS. It repeats WHO HOLDS once per capped retry wait until a higher-tenure HOLDER ends the wait.
//!
//! The client keeps its session across [`Scene::kill`] (process shutdown) or [`Scene::cut`] (power loss). It submits one get at a time for `key(9)`, each with a two-second deadline. Each round lasts 100 microseconds.

use crate::failover::route::HighWater;
use crate::net::RETRY_DOUBLINGS;
use crate::net::driver::{Outcome, Request, SessionPolicy, Taken};
use crate::net::frame::{Kind, Status};
use crate::net::owner_tests::{client_config, key, payload};
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};

use super::sessions::{LATE_READ, pending_reads, put_of, serve};
use super::{
    POLICY, Plant, ROUND_US, SIZES, Scene, Sizes, plant, scene_of, scene_sized, sealed_holder_of,
    slot_zero,
};

/// Rounds from the successor's first turn to its first read of its own records.
pub(super) const VIEW: u64 = 10;

pub(super) const SHIPPED: Sizes = Sizes {
    policy: SessionPolicy {
        silence_floor_us: crate::native::hosted::SILENCE_FLOOR_US,
        ..POLICY
    },
    ..SIZES
};

/// With a get or put pending, the driver sends its first WHO HOLDS after this many rounds without an accepted datagram for the session.
pub(super) fn ask_after() -> u64 {
    let client = client_config(0);
    3 * client.fetch.retry_us.max(client.upload.retry_us) / ROUND_US
}

/// Rounds between two questions: the capped retry wait of the fixtures' fetch ladder.
pub(super) fn ask_every() -> u64 {
    (client_config(0).fetch.retry_us << RETRY_DOUBLINGS) / ROUND_US
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    Roll,
    Cut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    GetRoundsBehindTheEnd(u64),
    PutRoundsAheadOfTheEnd(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct History {
    pub(super) end: End,
    pub(super) bring_up_rounds: u64,
    first: First,
    pause_rounds: u64,
    lost_once: Option<Kind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Crossed {
    /// Elapsed rounds from the owner's end until the successor answers a get.
    answered: u64,
    questions_to_the_answer: u64,
    questions_in_two_intervals_behind_it: u64,
}

fn drop_kind(scene: &Scene<'_, '_>, kind: Option<Kind>) {
    let rules = (kind.into_iter())
        .map(|kind| Rule::new(Selector::Kind(kind), Effect::Drop))
        .collect();
    let chain = Chain::new(rules, &[], &MANIFEST).expect("a chain within the manifest");
    scene.net.borrow_mut().set_rules(chain);
}

fn get(scene: &mut Scene<'_, '_>) -> crate::net::driver::OperationId {
    scene.submit(key(9), Request::Get, &[], 2_000_000)
}

pub(super) fn rounds(scene: &mut Scene<'_, '_>, count: u64) {
    for _ in 0..count {
        scene.round();
    }
}

fn crossing(history: History) -> Crossed {
    let mut crossed = None;
    scene_of(0x0A5C, slot_zero, &[], SHIPPED, 1, |mut scene| {
        scene.open(1);
        serve(&mut scene, 1, false);
        rounds(&mut scene, crate::net::owner_tests::RECEIPT_TURNS);
        assert_eq!(scene.driver.questions(), 0, "answered requests ask nothing");
        let mut out = None;
        if let First::PutRoundsAheadOfTheEnd(ahead) = history.first {
            let (put, bytes) = put_of(200_000, 7);
            out = Some(scene.submit(key(8), put, &bytes, 2_000_000));
            rounds(&mut scene, ahead);
        }
        match history.end {
            End::Roll => scene.kill(),
            End::Cut => scene.cut(),
        }
        let (ended, asked_ahead) = (scene.turn, scene.driver.questions());
        let serving = history.bring_up_rounds + VIEW;
        let mut next = match history.first {
            First::GetRoundsBehindTheEnd(late) => ended + late,
            First::PutRoundsAheadOfTheEnd(_) => ended,
        };
        let mut delivered_from = None;
        for _ in 0..20_000 {
            let behind = scene.turn - ended;
            if behind == history.bring_up_rounds {
                scene.launch();
            }
            if behind == serving {
                scene.observe();
                drop_kind(&scene, history.lost_once);
            }
            if out.is_none() && scene.turn >= next {
                out = Some(get(&mut scene));
            }
            let asked = scene.driver.questions();
            scene.round();
            let lost = history.lost_once.is_some() && behind >= serving;
            if lost && delivered_from.is_none() && scene.driver.questions() > asked {
                delivered_from = Some(scene.turn + 20);
            }
            if delivered_from == Some(scene.turn) {
                drop_kind(&scene, None);
            }
            let Some(Taken::Done(terminal)) = out.map(|id| scene.take(id)) else {
                continue;
            };
            if (terminal.outcome, terminal.endpoint) != (Outcome::Missing, Some(0)) {
                (out, next) = (None, scene.turn + history.pause_rounds);
                continue;
            }
            let answered = scene.turn - 1 - ended;
            let to_the_answer = scene.driver.questions() - asked_ahead;
            let mut reading = None;
            for _ in 0..2 * ask_every() {
                let id = *reading.get_or_insert_with(|| get(&mut scene));
                scene.round();
                if let Taken::Done(read) = scene.take(id) {
                    assert_eq!((read.outcome, read.endpoint), (Outcome::Missing, Some(0)));
                    reading = None;
                }
            }
            crossed = Some(Crossed {
                answered,
                questions_to_the_answer: to_the_answer,
                questions_in_two_intervals_behind_it: scene.driver.questions()
                    - asked_ahead
                    - to_the_answer,
            });
            assert_eq!(scene.allocated, 0, "no driver call allocated");
            return;
        }
    });
    crossed.expect("an owner answers a get within two seconds of the end")
}

pub(super) const ROLL: History = History {
    end: End::Roll,
    bring_up_rounds: 138,
    first: First::GetRoundsBehindTheEnd(0),
    pause_rounds: 0,
    lost_once: None,
};

pub(super) const CUT: History = History {
    end: End::Cut,
    bring_up_rounds: 166,
    ..ROLL
};

const READER: First = First::GetRoundsBehindTheEnd(46);

/// `bound` gives the first-answer deadline in rounds for a request spanning a roll or power cut.
fn bound(history: History) -> u64 {
    history.bring_up_rounds + VIEW + ask_every() + history.pause_rounds + 10
}

fn within_the_bound(history: History) {
    let crossed = crossing(history);
    assert!(
        crossed.answered <= bound(history),
        "the first answer came {} rounds behind the end, later than {}",
        crossed.answered,
        bound(history)
    );
    assert_eq!(
        crossed.questions_in_two_intervals_behind_it, 0,
        "the questions end at the HOLDER of the higher tenure"
    );
}

#[test]
fn a_get_out_at_a_roll_is_answered_within_one_question_interval_of_the_successor_s_first_turn() {
    within_the_bound(ROLL);
}

#[test]
#[should_panic(expected = "rounds behind the end, later than")]
fn negative_control_with_no_question_a_get_out_at_a_roll_waits_out_its_ladder() {
    let _planted = plant(Plant::NoQuestion);
    within_the_bound(ROLL);
}

#[test]
fn a_client_that_only_reads_is_answered_within_one_question_interval_of_the_successor_s_first_turn()
{
    within_the_bound(History {
        first: READER,
        pause_rounds: 50,
        ..ROLL
    });
}

#[test]
fn a_get_out_at_a_power_cut_is_answered_within_one_question_interval_of_the_successor_s_first_turn()
{
    within_the_bound(CUT);
}

#[test]
fn a_lost_question_and_a_lost_holder_each_cost_one_question_interval() {
    for kind in [Kind::WhoHolds, Kind::Holder] {
        let lost = History {
            lost_once: Some(kind),
            ..ROLL
        };
        let (whole, crossed) = (crossing(ROLL), crossing(lost));
        assert_eq!(
            (
                crossed.answered - whole.answered,
                crossed.questions_to_the_answer - whole.questions_to_the_answer
            ),
            (ask_every(), 1),
            "{kind:?}"
        );
    }
}

#[test]
fn each_end_s_first_answer_comes_at_the_ladder_s_end_with_the_question_off_and_inside_its_bound_with_it()
 {
    let reader = History {
        first: READER,
        pause_rounds: 50,
        ..ROLL
    };
    let begin = History {
        first: First::PutRoundsAheadOfTheEnd(0),
        ..ROLL
    };
    let cut = |history| History {
        end: CUT.end,
        bring_up_rounds: CUT.bring_up_rounds,
        ..history
    };
    let rows = [
        ROLL,
        reader,
        begin,
        CUT,
        cut(reader),
        cut(begin),
        History {
            first: First::PutRoundsAheadOfTheEnd(3),
            ..CUT
        },
    ];
    let measured = rows.map(|history| {
        let asking = crossing(history);
        let _planted = plant(Plant::NoQuestion);
        let silent = crossing(history);
        (
            silent.answered,
            asking.answered,
            asking.questions_to_the_answer,
        )
    });
    assert_eq!(
        measured,
        [
            (6937, 336, 2),
            (7030, 430, 2),
            (1506, 587, 2),
            (6937, 336, 2),
            (7030, 430, 2),
            (1506, 587, 2),
            (7568, 727, 1),
        ],
        "rounds to the first answer with the question off and with it, and the questions sent, for a get, a reader's get and a put's BEGIN out at a roll and at a power cut and for an answered put out at a power cut"
    );
}

#[test]
fn the_questions_end_with_the_request_that_waits() {
    scene_of(0x0A5D, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        scene.cut();
        let waits = scene.submit(key(9), Request::Get, &[], 40_000);
        let ended = scene.end(waits, 401);
        assert_eq!(ended.outcome, Outcome::Expired);
        assert_eq!(scene.driver.questions(), 2, "one at 9 ms and one at 33 ms");
        rounds(&mut scene, 600);
        assert_eq!(scene.driver.questions(), 2, "an ended request asks nothing");
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

#[test]
fn the_questions_end_at_the_caller_s_cancel_and_no_driver_call_allocates() {
    scene_of(0x0A5E, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        scene.cut();
        let waits = get(&mut scene);
        rounds(&mut scene, ask_after() + 2);
        assert_eq!(scene.driver.questions(), 1);
        assert!(scene.cancel(waits));
        assert_eq!(scene.end(waits, 2).outcome, Outcome::Cancelled);
        rounds(&mut scene, 600);
        assert_eq!(
            scene.driver.questions(),
            1,
            "a cancelled request asks nothing"
        );
        scene.drain();
    });
}

#[test]
fn a_client_with_answered_requests_and_an_idle_client_across_a_roll_ask_nothing() {
    scene_of(0x0A5F, slot_zero, &[], SHIPPED, 1, |mut scene| {
        scene.open(1);
        (1..=3).for_each(|name| serve(&mut scene, name, false));
        scene.kill();
        scene.launch();
        scene.observe();
        rounds(&mut scene, 3_000);
        assert_eq!(
            (scene.driver.questions(), scene.hellos.len()),
            (0, 1),
            "an idle client sends no question and no HELLO"
        );
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

fn a_session_dropped_by_its_live_owner() -> (u64, u64) {
    let mut asked = None;
    scene_of(0x0A60, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        scene.observe();
        serve(&mut scene, 1, false);
        scene.drop_session();
        let waits = get(&mut scene);
        let ended = scene.end(waits, 7_000);
        assert_eq!((ended.outcome, ended.endpoint), (Outcome::Failed, None));
        let waited = (ended.decided_us - ended.admitted_us.expect("admitted")) / ROUND_US;
        asked = Some((scene.driver.questions(), waited));
        super::sessions::rounds_until(&mut scene, 600, |scene| {
            scene.driver.session_generation(0) == 2
        });
        serve(&mut scene, 2, false);
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
    asked.expect("the scene ran")
}

#[test]
fn a_client_whose_session_a_live_owner_dropped_at_one_tenure_opens_by_silence_while_it_asks() {
    let (questions, waited) = a_session_dropped_by_its_live_owner();
    assert_eq!(
        questions,
        1 + (waited - ask_after()) / ask_every(),
        "the get asked once an interval through its whole ladder"
    );
}

#[test]
#[should_panic(expected = "the scene reaches its mark within 600 rounds")]
fn negative_control_a_holder_counted_as_the_owner_s_voice_hides_a_dropped_session_s_silence() {
    let _planted = plant(Plant::HolderHeard);
    let _asked = a_session_dropped_by_its_live_owner();
}

#[test]
fn a_holder_of_an_earlier_tenure_and_a_copy_of_the_standing_one_move_no_route_and_end_no_session() {
    scene_of(0x0A61, slot_zero, &[], SHIPPED, 1, |mut scene| {
        let session = |scene: &Scene<'_, '_>| {
            let row = scene.driver.peers().next().expect("one endpoint");
            row.session.active.expect("an active session")
        };
        scene.open(1);
        let first = session(&scene);
        scene.kill();
        scene.launch();
        scene.observe();
        let waits = get(&mut scene);
        assert_eq!(scene.end(waits, ask_after() + 4).outcome, Outcome::Failed);
        scene.open(2);
        let second = session(&scene);
        let order = |tenure: crate::net::ownership::Tenure| (tenure.generation, tenure.epoch);
        assert!(order(second.tenure) > order(first.tenure), "a later tenure");
        let (hellos, asked) = (scene.hellos.len(), scene.driver.questions());
        for tenure in [first.tenure, second.tenure, second.tenure] {
            let holder = sealed_holder_of(second.shard, tenure);
            scene.net.borrow_mut().inject(0, &holder);
            scene.round();
            assert_eq!(
                scene.routes.route(second.shard),
                Some(HighWater::Bound(second.tenure))
            );
        }
        serve(&mut scene, 2, false);
        assert_eq!(
            (
                scene.driver.session_generation(0),
                scene.hellos.len(),
                scene.driver.questions()
            ),
            (2, hellos, asked),
            "the session of the later tenure serves on"
        );
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

#[test]
fn a_put_the_owner_answered_asks_nothing_and_the_get_behind_it_asks() {
    scene_of(0x0A62, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        let (put, bytes) = put_of(200_000, 7);
        let answered = scene.submit(key(8), put, &bytes, 2_000_000);
        rounds(&mut scene, 3);
        scene.cut();
        let ended = scene.end(answered, 1_000);
        assert_eq!((ended.outcome, ended.endpoint), (Outcome::Unknown, None));
        let waited = (ended.decided_us - ended.admitted_us.expect("admitted")) / ROUND_US;
        assert!(
            waited > ask_after() + ask_every(),
            "the put waited {waited} rounds"
        );
        assert_eq!(
            scene.driver.questions(),
            0,
            "a request the owner answered asks nothing"
        );
        let _unheard = get(&mut scene);
        rounds(&mut scene, ask_after() + 2);
        assert_eq!(scene.driver.questions(), 1);
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

#[test]
fn a_client_whose_owner_stays_away_asks_once_an_interval_through_one_ladder_and_then_no_more() {
    scene_of(0x0A63, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        scene.cut();
        let admitted = scene.turn;
        let mut waits = get(&mut scene);
        let (mut asked_at, mut ended_at) = (Vec::new(), None);
        let (mut named, mut returned, mut own_time_at) = (Vec::new(), None, Vec::new());
        let mut ends = Vec::new();
        for _ in 0..20_000 {
            let (asked, now) = (scene.driver.questions(), scene.now());
            let next = scene.round();
            if scene.driver.questions() > asked {
                asked_at.push(scene.turn - 1 - admitted);
                named.push(returned == Some(now));
            }
            if ended_at.is_some() && next.is_some_and(|next| next <= now) {
                own_time_at.push(now);
            }
            returned = next;
            if let Taken::Done(terminal) = scene.take(waits) {
                assert_eq!(terminal.endpoint, None);
                ended_at.get_or_insert(scene.turn - 1 - admitted);
                ends.push(now);
                waits = get(&mut scene);
            }
        }
        let ladder = ended_at.expect("the first get ends by its ladder");
        let spaced: Vec<u64> = (0..)
            .map(|question| ask_after() + question * ask_every())
            .take_while(|at| *at < ladder)
            .collect();
        assert_eq!(
            (asked_at.len(), asked_at),
            (29, spaced),
            "one question an interval while the first get waits, and none behind its silence"
        );
        assert_eq!(
            named, [true; 29],
            "the turn ahead of each question returns that question's time"
        );
        let worked = |at: &u64| {
            let opened = scene.hellos.contains(at) || scene.hellos.contains(&(at + ROUND_US));
            opened || ends.contains(&(at - ROUND_US))
        };
        assert!(
            !own_time_at.is_empty() && own_time_at.iter().all(worked),
            "behind the silence a turn returns its own time only where it opens or admits the next get: {own_time_at:?} beside the HELLOs at {:?} and the endings at {ends:?}",
            scene.hellos
        );
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

#[test]
fn a_get_that_waits_on_a_read_held_300_ms_asks_until_the_owner_s_first_answer_and_keeps_its_session()
 {
    let object = payload(1_000, 1);
    let published = [(key(1), 0, &object[..])];
    scene_sized(0x1A7F, slot_zero, &published, LATE_READ, |mut scene| {
        scene.open(1);
        scene.observe();
        let admitted = scene.turn;
        let waits = scene.submit(key(1), Request::Get, &[], 1_000_000);
        let mut ended = None;
        while ended.is_none() && scene.turn < admitted + 5_000 {
            scene.round();
            let held = scene.turn < admitted + 3_000;
            for token in pending_reads(&scene) {
                match held {
                    true => drop(scene.control.try_hold(token)),
                    false => scene.control.release(token),
                }
            }
            ended = match scene.take(waits) {
                Taken::Done(terminal) => Some(terminal),
                _ => None,
            };
        }
        let read = ended.expect("the get ends behind its read");
        assert_eq!(
            (
                read.outcome,
                read.bytes() == object,
                scene.driver.questions(),
                scene.driver.session_generation(0),
                scene.hellos.len(),
            ),
            (Outcome::Complete, true, 5, 1, 1),
            "the get completes under the one session behind its five questions, at 9, 33, 57, 81 and 105 ms"
        );
        scene.drain();
    });
}

fn a_get_at_an_owner_that_read_its_volume_retired() {
    scene_of(0x0A64, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        scene.observe();
        serve(&mut scene, 1, false);
        let row = scene.driver.peers().next().expect("one endpoint");
        let session = row.session.active.expect("an active session");
        scene.retire();
        let hellos = scene.hellos.len();
        let waits = get(&mut scene);
        let ended = scene.end(waits, ask_after() + 2);
        let waited = (ended.decided_us - ended.admitted_us.expect("admitted")) / ROUND_US;
        let dark = HighWater::Dark {
            generation: session.tenure.generation,
            epoch: session.tenure.epoch,
        };
        assert_eq!(
            (
                ended.outcome,
                ended.status,
                ended.endpoint,
                waited,
                scene.driver.questions(),
                scene.routes.route(session.shard),
            ),
            (
                Outcome::Failed,
                Some(Status::SessionMismatch),
                None,
                ask_after() + 1,
                1,
                Some(dark),
            ),
            "the first question's HOLDER names the volume retired, the route's generation darkens and the get ends by its session"
        );
        scene.round();
        assert_eq!(
            (scene.hellos.len(), scene.hellos.last()),
            (hellos + 1, Some(&(ended.decided_us + ROUND_US))),
            "the policy opens in the turn that ends the get"
        );
        rounds(&mut scene, 3_000);
        assert_eq!(
            (
                scene.driver.session_generation(0),
                scene.driver.questions(),
                scene.routes.route(session.shard),
            ),
            (1, 1, Some(dark)),
            "the deposed owner's READY binds no session under the dark route, and no request waits to ask"
        );
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

#[test]
fn a_holder_that_names_its_volume_retired_ends_the_session_s_get_and_the_policy_opens() {
    a_get_at_an_owner_that_read_its_volume_retired();
}

#[test]
#[should_panic(expected = "the operation ends within")]
fn negative_control_with_no_question_a_get_at_an_owner_that_read_its_volume_retired_waits_on() {
    let _planted = plant(Plant::NoQuestion);
    a_get_at_an_owner_that_read_its_volume_retired();
}

#[test]
fn gets_given_up_at_5_ms_one_behind_the_other_behind_a_power_cut_ask_nothing() {
    scene_of(0x0A66, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        scene.cut();
        let hellos = scene.hellos.len();
        for _ in 0..28 {
            let waits = scene.submit(key(9), Request::Get, &[], 5_000);
            assert_eq!(scene.end(waits, 52).outcome, Outcome::Expired);
        }
        assert_eq!(
            (scene.driver.questions(), scene.hellos.len() - hellos),
            (0, 0),
            "28 gets of 5 ms each, 140 ms inside the silence floor, send no question and no HELLO"
        );
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

/// The observation window ends 10 ms before the silence floor. The tuple gives the elapsed rounds from the cut to the driver's second session (`None` if unobserved), the driver's total question count, and the number of HELLOs sent after the cut.
fn gets_cancelled_at_12_ms_one_behind_the_other_behind_a_power_cut() -> (Option<u64>, u64, usize) {
    let mut read = None;
    scene_of(0x0A67, slot_zero, &[], SHIPPED, 1, |mut scene| {
        scene.open(1);
        scene.cut();
        let (cut, hellos) = (scene.turn, scene.hellos.len());
        let inside = SHIPPED.policy.silence_floor_us / ROUND_US - 100;
        let (mut out, mut second) = (None, None);
        while scene.turn < cut + inside {
            let behind = scene.turn - cut;
            if behind == CUT.bring_up_rounds {
                scene.launch();
            }
            if behind == CUT.bring_up_rounds + VIEW {
                scene.observe();
            }
            let (id, from) = *out.get_or_insert_with(|| (get(&mut scene), scene.turn));
            if scene.turn == from + 120 {
                scene.cancel(id);
            }
            scene.round();
            if let Taken::Done(_) = scene.take(id) {
                out = None;
            }
            if second.is_none() && scene.driver.session_generation(0) == 2 {
                second = Some(scene.turn - cut);
            }
        }
        let hellos = scene.hellos.len() - hellos;
        read = Some((second, scene.driver.questions(), hellos));
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
    read.expect("the scene ran")
}

#[test]
fn gets_cancelled_at_12_ms_behind_a_power_cut_open_a_session_ahead_of_the_floor_by_a_later_tenure_s_holder()
 {
    let (second, questions, hellos) =
        gets_cancelled_at_12_ms_one_behind_the_other_behind_a_power_cut();
    assert_eq!(
        (second, questions, hellos),
        (Some(337), 2, 1),
        "the first get's question finds no owner, the question interval of 24 ms holds the second get's, and the third get's question draws the successor's HOLDER of a later tenure: the second session stands 33.7 ms behind the cut, inside the floor of 150 ms"
    );
}

#[test]
fn negative_control_with_no_question_gets_cancelled_at_12_ms_behind_a_power_cut_open_no_session_inside_the_floor()
 {
    let _planted = plant(Plant::NoQuestion);
    assert_eq!(
        gets_cancelled_at_12_ms_one_behind_the_other_behind_a_power_cut(),
        (None, 0, 0),
        "a cancel sooner than the floor shows no silence, so no HELLO leaves through 140 ms"
    );
}

#[test]
fn a_put_alone_at_the_holder_opens_one_silence_floor_behind_its_admission() {
    scene_of(0x0A65, slot_zero, &[], SHIPPED, 1, |mut scene| {
        scene.open(1);
        serve(&mut scene, 1, false);
        let (put, bytes) = put_of(200_000, 7);
        let out = scene.submit(key(8), put, &bytes, 2_000_000);
        scene.cut();
        let hellos = scene.hellos.len();
        rounds(&mut scene, CUT.bring_up_rounds);
        scene.launch();
        rounds(&mut scene, VIEW);
        scene.observe();
        let unknown = scene.end(out, 2 * ask_every());
        assert_eq!(
            (unknown.outcome, unknown.endpoint, scene.driver.questions()),
            (Outcome::Unknown, None, 2),
            "the put ends at the HOLDER of the higher tenure"
        );
        let opens = unknown.admitted_us.expect("admitted") + SHIPPED.policy.silence_floor_us;
        assert!(unknown.decided_us < opens, "the put ends inside the floor");
        super::sessions::rounds_until(&mut scene, 2_000, |scene| scene.hellos.len() > hellos);
        assert_eq!(
            scene.hellos.last(),
            Some(&(opens + ROUND_US)),
            "with no further request the policy opens one silence floor behind the put's admission"
        );
        scene.open(2);
        serve(&mut scene, 2, false);
        assert_eq!(
            scene.driver.questions(),
            2,
            "the HOLDER ended the questions"
        );
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

fn a_get_cancelled_past_the_floor_at_a_session_dropped_by_its_live_owner() {
    scene_of(0x0A67, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        scene.observe();
        serve(&mut scene, 1, false);
        scene.drop_session();
        let waits = get(&mut scene);
        let floor = SHIPPED.policy.silence_floor_us / ROUND_US;
        rounds(&mut scene, floor + 1);
        let asked = scene.driver.questions();
        assert!(scene.cancel(waits));
        assert_eq!(scene.end(waits, 2).outcome, Outcome::Cancelled);
        super::sessions::rounds_until(&mut scene, 20, |scene| {
            scene.driver.session_generation(0) == 2
        });
        assert_eq!(
            asked,
            1 + (floor - ask_after()) / ask_every(),
            "the get asked once an interval up to the floor"
        );
        serve(&mut scene, 2, false);
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

#[test]
fn a_get_cancelled_past_the_floor_behind_the_holders_of_its_questions_shows_silence_and_opens() {
    a_get_cancelled_past_the_floor_at_a_session_dropped_by_its_live_owner();
}

#[test]
#[should_panic(expected = "the scene reaches its mark within 20 rounds")]
fn negative_control_a_holder_counted_as_the_owner_s_voice_hides_the_silence_of_a_cancelled_get() {
    let _planted = plant(Plant::HolderHeard);
    a_get_cancelled_past_the_floor_at_a_session_dropped_by_its_live_owner();
}
