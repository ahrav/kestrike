//! The service sends INVALIDATE requests to one owner over a simulated link.
//!
//! The service tracks `Service::saves` saves. Each save purges one key and interval. The service retries the same key and interval after `Failed` or `Expired` and waits `PAUSE` rounds before retrying after `OwnerUnavailable`. After `Acknowledged`, the service advances the save to its next interval. The owner's page job runs every `Service::page_rounds` rounds.

use crate::failover::route::HighWater;
use crate::net::driver::{OperationId, Outcome, Request, Taken};
use crate::net::frame::Kind;
use crate::net::owner_tests::{OWNER, key};
use crate::net::ownership::{ActivatedEpoch, Tenure};
use crate::storage::page_coverage::Cover;
use crate::storage::store::Client as StoreClient;
use crate::storage::store::sim::{MemLog, Shared};

use super::questions::{CUT, End, History, ROLL, SHIPPED, VIEW, ask_after, ask_every, rounds};
use super::{
    Plant, ROUND_US, Scene, Sizes, plant, scene_of, sealed_holder_of, sent_by_the_owner, slot_zero,
};

const PAUSE: u64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Service {
    saves: u8,
    deadline_us: u64,
    page_rounds: u64,
}

const ONE: Service = Service {
    saves: 1,
    deadline_us: 250_000,
    page_rounds: 100,
};

const EIGHT: Service = Service { saves: 8, ..ONE };

#[derive(Debug, Clone, Copy)]
struct Save {
    name: u8,
    interval: u64,
    out: Option<OperationId>,
    next: u64,
    began: Option<u64>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Read {
    /// Rounds from the owner's end to the first round under session generation 2.
    opened: Option<u64>,
    /// Rounds from the owner's end to the first `Acknowledged` after it.
    acknowledged: Option<u64>,
    /// The most rounds from a save's first submit to its `Acknowledged`, over saves submitted before the owner's end.
    longest: u64,
    /// Counts of `Acknowledged`, `Failed`, `OwnerUnavailable` and `Expired` terminals, in that order.
    endings: [u64; 4],
    questions: u64,
    generation: u64,
    hellos: usize,
    /// Terminals that carry an admission time.
    admitted: u64,
    /// Distinct INVALIDATE frames queued toward an owner.
    frames: usize,
    page_calls: u64,
    /// `Acknowledged` terminals with no INVALIDATED of their key and interval on the link between admission and terminal.
    unanswered: u64,
}

/// `page_job` returns the number of store calls across the pages `cover_begin` selects, counting each `Cover::Next` follow-up separately.
fn page_job(scene: &mut Scene<'_, '_>, coverage: &mut StoreClient<Shared, MemLog>) -> u64 {
    let now = scene.now();
    let owner = scene.owner.as_mut().expect("an owner stands");
    let (mut after, mut calls) = (None, 0);
    let fenced = "the owner keeps its fencing";
    while let Some(mut request) = owner.cover_begin(after, now).expect(fenced) {
        after = Some(request.page());
        loop {
            calls += 1;
            let reply = request.run(coverage);
            match owner.cover_end(reply, &mut Vec::new(), now).expect(fenced) {
                Cover::Next(next) => request = next,
                _ => break,
            }
        }
    }
    calls
}

const WARM: u64 = 350;

fn at(outcome: Outcome) -> usize {
    match outcome {
        Outcome::Acknowledged => 0,
        Outcome::Failed => 1,
        Outcome::OwnerUnavailable => 2,
        Outcome::Expired => 3,
        other => panic!("a purge ended {other:?}"),
    }
}

/// With `end: None`, `window` counts rounds from `start`. With `end: Some(_)`, `window` counts rounds from the owner's end, after the `WARM` warm-up rounds.
fn run(service: Service, end: Option<History>, window: u64) -> Read {
    let sizes = Sizes {
        entries: 16,
        ..SHIPPED
    };
    let mut read = Read::default();
    scene_of(0x0B01, slot_zero, &[], sizes, 1, |mut scene| {
        scene.open(1);
        scene.observe();
        let mut coverage = scene.coverage.take();
        let start = scene.turn;
        let mut saves: Vec<Save> = (0..service.saves)
            .map(|at| Save {
                name: 10 + at,
                interval: 1,
                out: None,
                next: start,
                began: None,
            })
            .collect();
        let mut answers: Vec<([u8; 32], u64, u64, u64)> = Vec::new();
        let (mut ended, mut seen) = (None, Vec::new());
        let mut stop = if end.is_some() {
            u64::MAX
        } else {
            start + window
        };
        while scene.turn < stop {
            if let (Some(history), None) = (end, ended)
                && scene.turn >= start + WARM
            {
                match history.end {
                    End::Roll => scene.kill(),
                    End::Cut => scene.cut(),
                }
                (coverage, ended, stop) = (None, Some(scene.turn), scene.turn + window);
            }
            if let (Some(history), Some(ended)) = (end, ended) {
                let behind = scene.turn - ended;
                if behind == history.bring_up_rounds {
                    scene.launch();
                    scene.fence();
                    coverage = scene.coverage.take();
                }
                if behind == history.bring_up_rounds + VIEW {
                    scene.observe();
                }
            }
            for save in &mut saves {
                if save.out.is_none() && scene.turn >= save.next {
                    let asked = Request::Invalidate {
                        low: save.interval,
                        high: save.interval,
                    };
                    save.out = Some(scene.submit(key(save.name), asked, &[], service.deadline_us));
                    save.began.get_or_insert(scene.turn);
                }
            }
            if scene.turn.is_multiple_of(service.page_rounds)
                && scene.owner.is_some()
                && let Some(coverage) = coverage.as_mut()
            {
                read.page_calls += page_job(&mut scene, coverage);
            }
            scene.round();
            seen.clear();
            sent_by_the_owner(&scene, &mut seen);
            let invalidated = seen.iter().filter(|frame| frame.kind == Kind::Invalidated);
            answers.extend(invalidated.map(|f| (f.key, f.allocation, f.offset, scene.turn)));
            if read.opened.is_none() && scene.driver.session_generation(0) == 2 {
                read.opened = ended.map(|ended| scene.turn - 1 - ended);
            }
            for save in &mut saves {
                let Some(Taken::Done(terminal)) = save.out.map(|id| scene.take(id)) else {
                    continue;
                };
                read.endings[at(terminal.outcome)] += 1;
                read.admitted += u64::from(terminal.admitted_us.is_some());
                (save.out, save.next) = (None, scene.turn);
                if terminal.outcome == Outcome::OwnerUnavailable {
                    save.next += PAUSE;
                }
                if terminal.outcome != Outcome::Acknowledged {
                    continue;
                }
                let admitted = terminal.admitted_us.expect("admitted") / ROUND_US;
                let decided = terminal.decided_us / ROUND_US;
                let named = (key(save.name), save.interval, save.interval);
                let answered = answers.iter().any(|&(key, low, high, round)| {
                    (key, low, high) == named && (admitted..=decided + 1).contains(&round)
                });
                read.unanswered += u64::from(!answered);
                let began = save.began.take().expect("a save began");
                if let Some(ended) = ended.filter(|ended| decided >= *ended) {
                    if began < ended {
                        read.longest = read.longest.max(decided - began);
                    }
                    read.acknowledged.get_or_insert(decided - ended);
                }
                save.interval += 1;
            }
        }
        read.questions = scene.driver.questions();
        let out = saves.iter().filter_map(|save| save.out);
        read.admitted += out
            .filter(|id| scene.driver.admitted_us(*id).is_some())
            .count() as u64;
        read.generation = scene.driver.session_generation(0);
        read.hellos = scene.hellos.len();
        read.frames = scene.invalidates.len();
    });
    read
}

fn bound(history: History) -> u64 {
    history.bring_up_rounds + VIEW + ask_every() + 10
}

/// Across the owner's end, the run expects `service.saves` endings in each of the `Failed` and `OwnerUnavailable` buckets. Each `Acknowledged` purge requires a matching INVALIDATED on the link; the total INVALIDATE count must equal the admitted purge count.
fn crossed(service: Service, history: History) -> Read {
    let read = run(service, Some(history), 4_000);
    assert_eq!(
        read.unanswered, 0,
        "an `Acknowledged` terminal had no INVALIDATED of its key and interval on the link"
    );
    assert_eq!(
        read.frames as u64, read.admitted,
        "the driver sent a purge's INVALIDATE again"
    );
    let opened = read
        .opened
        .expect("no session opened behind the owner's end");
    assert!(
        opened <= bound(history),
        "the session opened {opened} rounds behind the end, later than {}",
        bound(history)
    );
    let acknowledged = read.acknowledged.expect("a purge is acknowledged");
    let served = bound(history) + PAUSE + service.page_rounds + 10;
    assert!(
        acknowledged <= served,
        "the first acknowledgment came {acknowledged} rounds behind the end, later than {served}"
    );
    let saves = u64::from(service.saves);
    assert_eq!(
        (&read.endings[1..], read.generation, read.hellos),
        (&[saves, saves, 0][..], 2, 2),
        "{service:?} {history:?}"
    );
    read
}

const LONG: Service = Service {
    deadline_us: 1_000_000,
    ..ONE
};

#[test]
fn a_service_that_only_purges_is_acknowledged_again_behind_a_roll_and_behind_a_power_cut() {
    let eight_long = Service { saves: 8, ..LONG };
    for service in [ONE, EIGHT, LONG, eight_long] {
        for history in [ROLL, CUT] {
            let read = crossed(service, history);
            assert_eq!(
                (read.opened, read.acknowledged, read.longest),
                (Some(282), Some(347), 399),
                "{service:?} {history:?}"
            );
        }
    }
}

#[test]
#[should_panic(expected = "no session opened behind the owner's end")]
fn negative_control_with_no_question_a_service_that_only_purges_opens_no_session_behind_a_roll() {
    let _planted = plant(Plant::NoQuestion);
    crossed(ONE, ROLL);
}

#[test]
#[should_panic(expected = "rounds behind the end, later than")]
fn negative_control_a_purge_kept_at_the_route_holds_its_service_one_deadline() {
    let _planted = plant(Plant::PurgeKeptAtTheRoute);
    crossed(ONE, ROLL);
}

#[test]
#[should_panic(expected = "rounds behind the end, later than")]
fn negative_control_a_route_ending_shown_as_silence_opens_one_opening_time_later() {
    let _planted = plant(Plant::RouteEndSilent);
    crossed(ONE, ROLL);
}

#[test]
#[should_panic(expected = "had no INVALIDATED of its key and interval on the link")]
fn negative_control_a_route_ending_written_acknowledged_fails_the_wire_oracle() {
    let _planted = plant(Plant::RouteEndAcknowledged);
    crossed(ONE, ROLL);
}

const ASKED: Request = Request::Invalidate { low: 1, high: 1 };

fn a_purge_out_at_a_power_cut() {
    scene_of(0x0B02, slot_zero, &[], SHIPPED, 1, |mut scene| {
        scene.open(1);
        let _withheld = scene.coverage.take();
        let out = scene.submit(key(1), ASKED, &[], 2_000_000);
        rounds(&mut scene, 2);
        scene.cut();
        let hellos = scene.hellos.len();
        rounds(&mut scene, CUT.bring_up_rounds);
        scene.launch();
        scene.fence();
        rounds(&mut scene, VIEW);
        scene.observe();
        let failed = scene.end(out, 2 * ask_every());
        assert_eq!(
            (
                failed.outcome,
                failed.status,
                failed.endpoint,
                scene.driver.questions()
            ),
            (Outcome::Failed, None, None, 2),
            "the purge ends at the HOLDER of the later tenure"
        );
        scene.round();
        assert_eq!(
            (scene.hellos.len(), scene.hellos.last()),
            (hellos + 1, Some(&(failed.decided_us + ROUND_US))),
            "the policy opens in the turn that ends the purge"
        );
        scene.open(2);
        let again = scene.submit(key(1), ASKED, &[], 2_000_000);
        let ended = scene.end(again, 400);
        assert_eq!(
            (ended.outcome, ended.endpoint, scene.invalidates.len()),
            (Outcome::Acknowledged, Some(0), 2),
            "the service's fresh purge is acknowledged under the next session, one INVALIDATE a submit"
        );
        assert_eq!(
            scene.driver.questions(),
            2,
            "the HOLDER ended the questions"
        );
        scene.drain();
    });
}

#[test]
fn a_sent_purge_whose_session_the_route_left_ends_failed_and_the_policy_opens_in_that_turn() {
    a_purge_out_at_a_power_cut();
}

fn an_invalidated_and_a_later_tenure_s_holder_in_one_poll() {
    scene_of(0x0B06, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        let id = scene.submit(key(1), ASKED, &[], 40_000);
        scene.round();
        scene.held = true;
        scene.round();
        scene.held = false;
        let standing = scene.net.borrow().pending(0);
        assert_eq!(standing, 1, "premise: the INVALIDATED stands on the link");
        let owner = scene.owner.as_ref().expect("an owner stands");
        let shard = owner.tenure().shard();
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
        assert!(
            !scene.routes.binds(shard, tenure),
            "premise: the HOLDER raised the route above the session's tenure"
        );
        let Taken::Done(ended) = scene.take(id) else {
            panic!("the invalidate ends in the turn that received its INVALIDATED");
        };
        assert_eq!(
            (
                ended.outcome,
                ended.endpoint,
                scene.driver.counters().late_results
            ),
            (Outcome::Acknowledged, Some(0), 0),
            "the INVALIDATED that the poll admitted ahead of the HOLDER acknowledges"
        );
    });
}

#[test]
fn an_invalidated_admitted_in_the_poll_whose_later_holder_raises_the_route_still_acknowledges() {
    an_invalidated_and_a_later_tenure_s_holder_in_one_poll();
}

#[test]
#[should_panic(
    expected = "the INVALIDATED that the poll admitted ahead of the HOLDER acknowledges"
)]
fn negative_control_a_route_ending_in_the_turn_s_step_loses_the_poll_s_acknowledgment() {
    let _planted = plant(Plant::RouteEndInTheStep);
    an_invalidated_and_a_later_tenure_s_holder_in_one_poll();
}

#[test]
#[should_panic(expected = "the policy opens in the turn that ends the purge")]
fn negative_control_a_route_ending_shown_as_silence_opens_no_session_in_its_turn() {
    let _planted = plant(Plant::RouteEndSilent);
    a_purge_out_at_a_power_cut();
}

#[test]
#[should_panic(expected = "the purge ends at the HOLDER of the later tenure")]
fn negative_control_a_route_ending_written_acknowledged_names_no_failed_purge() {
    let _planted = plant(Plant::RouteEndAcknowledged);
    a_purge_out_at_a_power_cut();
}

#[test]
#[should_panic(expected = "the operation ends within")]
fn negative_control_a_purge_kept_at_the_route_stays_pending_behind_the_later_tenure_s_holder() {
    let _planted = plant(Plant::PurgeKeptAtTheRoute);
    a_purge_out_at_a_power_cut();
}

fn a_purge_held_100_ms_at_a_live_owner() {
    scene_of(0x0B03, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        scene.observe();
        let coverage = scene.coverage.take();
        let held = scene.submit(key(1), ASKED, &[], 2_000_000);
        rounds(&mut scene, 1_000);
        assert!(
            matches!(scene.take(held), Taken::Pending),
            "a HOLDER of the standing tenure ended the purge"
        );
        assert_eq!(
            scene.invalidates.len(),
            1,
            "the driver sent the purge's INVALIDATE again"
        );
        scene.coverage = coverage;
        let ended = scene.end(held, 20);
        assert_eq!(
            (
                ended.outcome,
                scene.driver.questions(),
                scene.driver.session_generation(0),
                scene.hellos.len()
            ),
            (Outcome::Acknowledged, 4, 1, 1),
            "four questions, at 9, 33, 57 and 81 ms, and the one session"
        );
        scene.drain();
    });
}

#[test]
fn a_purge_that_waits_100_ms_at_a_live_owner_asks_four_times_is_sent_once_and_keeps_its_session() {
    a_purge_held_100_ms_at_a_live_owner();
}

#[test]
#[should_panic(expected = "a HOLDER of the standing tenure ended the purge")]
fn negative_control_a_purge_ended_at_any_holder_fails_at_a_live_owner_s_slow_page_write() {
    let _planted = plant(Plant::PurgeEndedAtAnyHolder);
    a_purge_held_100_ms_at_a_live_owner();
}

#[test]
#[should_panic(expected = "the driver sent the purge's INVALIDATE again")]
fn negative_control_a_waiting_purge_that_the_driver_sends_again_leaves_a_second_frame() {
    let _planted = plant(Plant::PurgeSentAgain);
    a_purge_held_100_ms_at_a_live_owner();
}

#[test]
fn a_purge_admitted_ahead_of_an_accepted_datagram_asks_nothing_and_the_purge_behind_it_asks() {
    scene_of(0x0B07, slot_zero, &[], SHIPPED, 0, |mut scene| {
        scene.open(1);
        let mut coverage = scene.coverage.take().expect("a fenced coverage");
        let answered = scene.submit(key(1), ASKED, &[], 2_000_000);
        scene.round();
        let heard = scene.submit(key(2), ASKED, &[], 2_000_000);
        assert_eq!(page_job(&mut scene, &mut coverage), 1);
        rounds(&mut scene, 2);
        let Taken::Done(first) = scene.take(answered) else {
            panic!("the page job's INVALIDATED acknowledges the first purge");
        };
        let admitted = scene.driver.admitted_us(heard).expect("the second is sent");
        assert!(
            first.outcome == Outcome::Acknowledged && admitted < first.decided_us,
            "premise: the client accepted an INVALIDATED behind the second purge's admission"
        );
        scene.cut();
        rounds(&mut scene, 2_000);
        assert!(
            matches!(scene.take(heard), Taken::Pending) && scene.driver.questions() == 0,
            "a purge that drew a datagram since its admission asks nothing in 200 ms"
        );
        let _behind = scene.submit(key(3), ASKED, &[], 2_000_000);
        rounds(&mut scene, ask_after() + 2);
        assert_eq!(scene.driver.questions(), 1, "the purge behind it asks");
    });
}

const SLOW: [u64; 4] = [10, 100, 1_000, 10_000];

/// `beside_a_live_owner` returns one run of 3 s with the question and one with `Plant::NoQuestion`.
fn beside_a_live_owner(saves: u8, page_rounds: u64) -> (Read, Read) {
    let service = Service {
        saves,
        deadline_us: 2_500_000,
        page_rounds,
    };
    let asking = run(service, None, 30_000);
    let _planted = plant(Plant::NoQuestion);
    (asking, run(service, None, 30_000))
}

fn the_rule_beside_a_live_owner(saves: u8, page_rounds: u64) -> (u64, u64) {
    let (asking, silent) = beside_a_live_owner(saves, page_rounds);
    assert_eq!(
        (asking.generation, asking.hellos),
        (1, 1),
        "a HOLDER of the standing tenure ended a session"
    );
    assert_eq!(
        (asking.endings, asking.page_calls, asking.frames),
        (silent.endings, silent.page_calls, silent.frames),
        "the endings, the page jobs' store calls and the INVALIDATE frames with the question and with it off, {saves} saves at {page_rounds} rounds"
    );
    assert_eq!(
        (&asking.endings[1..], asking.unanswered, silent.questions),
        (&[0, 0, 0][..], 0, 0)
    );
    assert!(
        asking.questions <= 30_000 / ask_every() + 1,
        "more than one question an interval"
    );
    (asking.endings[0], asking.questions)
}

#[test]
fn beside_a_live_owner_the_rule_changes_no_ending_no_page_write_and_no_session() {
    let measured = SLOW
        .map(|page_rounds| [1, 8].map(|saves| the_rule_beside_a_live_owner(saves, page_rounds)));
    assert_eq!(
        measured,
        [
            [(3_000, 0), (24_000, 0)],
            [(300, 100), (2_400, 100)],
            [(30, 120), (240, 120)],
            [(3, 125), (24, 125)]
        ],
        "the purges acknowledged in 3 s and the questions sent, for 1 and 8 saves in flight at page jobs each 1 ms, 10 ms, 100 ms and 1 s"
    );
}

#[test]
#[should_panic(expected = "a HOLDER of the standing tenure ended a session")]
fn negative_control_a_purge_ended_at_any_holder_opens_sessions_beside_a_live_owner() {
    let _planted = plant(Plant::PurgeEndedAtAnyHolder);
    the_rule_beside_a_live_owner(1, 1_000);
}

/// `questions_of` withholds coverage for 1 s while a live owner holds `purges` invalidations for one key. It returns the question count, owner-held purge count, pending purge count, and session generation, in that order.
fn questions_of(purges: u32) -> ([u64; 2], usize, usize, u64) {
    let sizes = Sizes {
        entries: purges,
        ..SHIPPED
    };
    let mut read = None;
    scene_of(0x0B04, slot_zero, &[], sizes, 0, |mut scene| {
        scene.open(1);
        scene.observe();
        let _withheld = scene.coverage.take();
        let ids: Vec<OperationId> = (0..u64::from(purges))
            .map(|high| {
                let asked = Request::Invalidate { low: high, high };
                scene.submit(key(1), asked, &[], 3_000_000)
            })
            .collect();
        rounds(&mut scene, 10_000);
        let first = scene.driver.questions();
        rounds(&mut scene, 10_000);
        let asked = [first, scene.driver.questions() - first];
        let held = scene.owner.as_ref().expect("an owner stands");
        let held = held.held_invalidations();
        let pending = |id: &&OperationId| matches!(scene.driver.take(**id), Taken::Pending);
        let pending = ids.iter().filter(pending).count();
        let generation = scene.driver.session_generation(0);
        read = Some((asked, held, pending, generation));
    });
    read.expect("the scene ran")
}

fn the_questions_of_8_and_of_4_096_purges() {
    let asked = 1 + (10_000 - ask_after() - 2) / ask_every();
    assert_eq!(asked, 42, "one question each 24 ms from 9 ms on");
    assert_eq!(
        questions_of(8),
        ([asked, 41], 8, 8, 1),
        "8 purges that wait draw one question an interval"
    );
    assert_eq!(
        questions_of(4_096),
        ([asked - 2, 41], 4_096, 4_096, 1),
        "the link, full of INVALIDATEs for the first 51 ms, took neither of the first two questions"
    );
}

#[test]
fn eight_and_4_096_purges_that_wait_draw_one_question_each_interval() {
    the_questions_of_8_and_of_4_096_purges();
}

#[test]
#[should_panic(expected = "8 purges that wait draw one question an interval")]
fn negative_control_a_question_for_each_purge_that_waits_grows_with_the_purges() {
    let _planted = plant(Plant::QuestionEachPurge);
    the_questions_of_8_and_of_4_096_purges();
}

fn a_question_that_meets_a_full_reply_ring() {
    assert_eq!(OWNER.serve.replies, 8, "the fixture's reply ring");
    let sizes = Sizes {
        entries: 9,
        ..SHIPPED
    };
    scene_of(0x0B05, slot_zero, &[], sizes, 0, |mut scene| {
        scene.open(1);
        scene.observe();
        let mut coverage = scene.coverage.take().expect("a fenced coverage");
        let ids: Vec<OperationId> = (0..9)
            .map(|high| {
                let asked = Request::Invalidate { low: 0, high };
                scene.submit(key(1), asked, &[], 2_000_000)
            })
            .collect();
        super::sessions::rounds_until(&mut scene, 200, |scene| scene.driver.questions() == 1);
        rounds(&mut scene, ask_every() - 1);
        assert_eq!(scene.driver.questions(), 1);
        let calls = page_job(&mut scene, &mut coverage);
        scene.round();
        let mut sent = Vec::new();
        sent_by_the_owner(&scene, &mut sent);
        let of = |kind| sent.iter().filter(|frame| frame.kind == kind).count();
        assert_eq!(
            (
                calls,
                scene.driver.questions(),
                of(Kind::Holder),
                of(Kind::Invalidated)
            ),
            (1, 2, 1, 7),
            "the owner's batch of eight in the round of the second question carries its HOLDER beside seven of the ring's eight INVALIDATEDs"
        );
        for id in ids {
            let ended = scene.end(id, 40);
            assert_eq!(
                (ended.outcome, ended.endpoint),
                (Outcome::Acknowledged, Some(0))
            );
        }
        let owner = scene.owner.as_ref().expect("an owner stands");
        let dropped = owner.serve_report().dropped_replies;
        assert_eq!(
            (dropped, scene.driver.session_generation(0)),
            (0, 1),
            "the owner dropped no reply and the session stands"
        );
        scene.drain();
    });
}

#[test]
fn the_owner_s_holder_leaves_beside_a_full_reply_ring_of_invalidated() {
    a_question_that_meets_a_full_reply_ring();
}

#[test]
#[should_panic(expected = "carries its HOLDER beside seven of the ring's eight INVALIDATEDs")]
fn negative_control_a_holder_that_needs_room_in_the_reply_ring_leaves_no_holder_beside_a_full_ring()
{
    let _planted = plant(Plant::HolderInTheRing);
    a_question_that_meets_a_full_reply_ring();
}

/// The turn that sends an INVALIDATE returns the time of its first WHO HOLDS question. The owner takes no turn and nothing else waits, so beside that question only the deadline, 40,000 microseconds out, is left. The question's first wait is three times the larger retry interval of the client's fetch and upload: 9,000 microseconds at the fixtures' 3,000 each, and 3 at the 1 of each that is the least a client's build takes. At either wait the sending turn asks nothing itself. Two turns of the driver alone, apart from the rounds' grid of 100 microseconds, follow: the one a microsecond ahead of the returned time asks nothing, and the one at it asks once. A turn behind the owner's answer returns nothing.
///
/// A driver that counts a sent invalidate from its next turn on returns the deadline. One that asks for each next turn at once returns its own time. One that counts the purge from time 0 returns an earlier time and, at the least wait, asks in the sending turn. One that returns the right time and asks at the next time of the grid asks nothing at the returned time of the least wait. One that keeps the admission past the invalidate's end returns a time to the idle driver.
#[test]
fn the_turn_that_sends_an_invalidate_returns_the_time_of_its_first_question() {
    for (retries, first_wait_us) in [(None, 9_000), (Some((1, 1)), 3)] {
        let sizes = Sizes { retries, ..SHIPPED };
        scene_of(0x0B08, slot_zero, &[], sizes, 0, |mut scene| {
            scene.open(1);
            scene.silent = true;
            scene.round();
            assert_eq!(scene.round(), None, "premise: an idle driver names no turn");
            let id = scene.submit(key(1), ASKED, &[], 40_000);
            let now = scene.now();
            let asks_us = now + first_wait_us;
            let next = scene.round();
            assert_eq!(
                scene.driver.admitted_us(id),
                Some(now),
                "premise: the transport took the INVALIDATE in this turn"
            );
            assert_eq!(
                (next, scene.driver.questions()),
                (Some(asks_us), 0),
                "the sending turn's returned time and questions, at a first wait of {first_wait_us}"
            );
            let asked = [asks_us - 1, asks_us].map(|at_us| {
                scene.driver.turn(at_us);
                scene.driver.questions()
            });
            assert_eq!(
                asked,
                [0, 1],
                "the questions behind a turn a microsecond ahead of that time and behind the turn at it, at a first wait of {first_wait_us}"
            );
            scene.turn_at(asks_us);
            scene.silent = false;
            assert_eq!(scene.end(id, 100).outcome, Outcome::Acknowledged);
            scene.drain();
            scene.round();
            assert_eq!(scene.round(), None, "an idle driver");
        });
    }
}
