//! When the reader receives DATA for a GET it ended, it sends another CANCEL for that wire ID so the owner can release the slot. For a PUT that ended `Unknown` after exhausting its resends, the client sends one PUT CANCEL when it next accepts a datagram and one for each later PUT the owner refuses with `RequestPressure`.

use crate::net::OwnerConfig;
use crate::net::driver::{OperationId, Outcome, Request, Standing, Taken, Terminal};
use crate::net::frame::{Kind, Status};
use crate::net::link::Faults;
use crate::net::owner_tests::{FOUR_SLOTS, key, payload};
use crate::net::requests::RequestId;
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::storage::CacheVersion;

use super::{Plant, SIZES, Scene, Sizes, plant, scene_sized, scene_with, slot_zero};

const WAIT_US: u64 = 1_000_000;

/// The tap follows `rules` so each capture includes the chain's decision for that datagram.
fn install(scene: &Scene<'_, '_>, rules: Vec<Rule>) {
    let taps = [rules.len()];
    let chain = Chain::new(rules, &taps, &MANIFEST).expect("a chain within the manifest");
    scene.net.borrow_mut().set_rules(chain);
}

fn first_lost(kind: Kind) -> Rule {
    let selector = Selector::All(vec![Selector::Kind(kind), Selector::Toward(1)]);
    Rule::new(selector, Effect::Drop).window(0, 1)
}

fn sent(scene: &Scene<'_, '_>, kind: Kind) -> usize {
    let net = scene.net.borrow();
    let captures = net.rules().captures().iter();
    assert_eq!(net.rules().overflow(), None, "the tap held every datagram");
    captures
        .filter(|capture| capture.kind == Some(kind) && capture.toward == 1)
        .count()
}

fn put_of(version: u64, bytes: &[u8]) -> Request {
    Request::Put {
        version: CacheVersion(version),
        metadata_len: 40,
        body_len: (bytes.len() - 40) as u32,
        ttl_ms: 60_000,
    }
}

fn ends(scene: &mut Scene<'_, '_>, ids: &[OperationId], rounds: u64) -> Vec<Terminal> {
    let mut terminals: Vec<Option<Terminal>> = ids.iter().map(|_| None).collect();
    for _ in 0..rounds {
        scene.round();
        for (at, id) in ids.iter().enumerate() {
            if let Taken::Done(terminal) = scene.take(*id) {
                terminals[at] = Some(terminal);
            }
        }
        if terminals.iter().all(Option::is_some) {
            break;
        }
    }
    let ended = terminals.into_iter().flatten().collect::<Vec<_>>();
    assert_eq!(
        ended.len(),
        ids.len(),
        "each request ends in {rounds} rounds"
    );
    ended
}

/// When the link drops the first CANCEL, the reader answers later DATA with a second CANCEL so the owner can release the GET's wire slot. The owner accepts both subsequent GETs, and each returns the object with `Complete` within 10 ms.
#[test]
fn two_gets_behind_a_get_whose_cancel_the_link_lost_are_complete_within_ten_milliseconds() {
    let object = payload(200_000, 0xB0B);
    let name = key(1);
    scene_with(
        0x1055,
        slot_zero,
        &[(name, 40, &object[..])],
        |mut scene| {
            scene.open(1);
            install(&scene, vec![first_lost(Kind::Cancel)]);
            let cancelled = scene.submit(name, Request::Get, &[], WAIT_US);
            for _ in 0..5 {
                scene.round();
            }
            assert!(scene.cancel(cancelled), "a get in flight takes a cancel");
            assert_eq!(scene.end(cancelled, 10).outcome, Outcome::Cancelled);
            for _ in 0..5 {
                scene.round();
            }
            let next = [(); 2].map(|()| scene.submit(name, Request::Get, &[], WAIT_US));
            let terminals = ends(&mut scene, &next, 100);
            let outcomes: Vec<_> = (terminals.iter())
                .map(|terminal| (terminal.outcome, terminal.status))
                .collect();
            assert_eq!(
                outcomes,
                [(Outcome::Complete, None); 2],
                "each get behind the lost CANCEL is a hit"
            );
            for terminal in &terminals {
                assert!(
                    terminal.bytes() == object.as_slice(),
                    "the get returns the object"
                );
            }
            let report = scene
                .owner
                .as_ref()
                .expect("an owner stands")
                .serve_report();
            assert_eq!(
                report.refused_pressure,
                Default::default(),
                "the owner refused no get"
            );
            assert!(
                sent(&scene, Kind::Cancel) >= 2,
                "a second CANCEL followed the lost one"
            );
            assert_eq!(scene.allocated, 0, "no driver call allocated");
        },
    );
}

#[test]
fn a_late_fragment_of_a_cancelled_get_draws_its_cancel_and_the_next_get_of_the_wire_slot_completes()
{
    let object = payload(200_000, 0xB0B);
    let name = key(1);
    scene_with(
        0x1055,
        slot_zero,
        &[(name, 40, &object[..])],
        |mut scene| {
            scene.open(1);
            let late = Selector::All(vec![Selector::Kind(Kind::Data), Selector::Toward(0)]);
            install(
                &scene,
                vec![Rule::new(late, Effect::Delay(12)).window(0, 1)],
            );
            let cancelled = scene.submit(name, Request::Get, &[], WAIT_US);
            for _ in 0..2 {
                scene.round();
            }
            assert!(scene.cancel(cancelled), "a get in flight takes a cancel");
            assert_eq!(scene.end(cancelled, 10).outcome, Outcome::Cancelled);
            let next = scene.submit(name, Request::Get, &[], WAIT_US);
            let terminal = scene.end(next, 200);
            assert_eq!(
                (terminal.outcome, terminal.status),
                (Outcome::Complete, None)
            );
            assert!(
                terminal.bytes() == object.as_slice(),
                "the get returns the object"
            );
            let owner = scene.owner.as_ref().expect("an owner stands");
            let slots =
                [0, 1].map(|slot| owner.request_slot(crate::net::datagram::PeerId(0), slot));
            assert_eq!(
                slots.map(|slot| slot.and_then(|slot| slot.watermark)),
                [Some(1), None],
                "both gets took wire slot 0"
            );
            assert_eq!(
                sent(&scene, Kind::Cancel),
                2,
                "the late DATA frame drew one CANCEL"
            );
            for _ in 0..crate::net::owner_tests::RECEIPT_TURNS {
                scene.round();
            }
            let owner = scene.owner.as_ref().expect("an owner stands");
            assert_eq!(
                owner.serve_report().completed,
                1,
                "the owner completed the later get"
            );
            assert_eq!(scene.allocated, 0, "no driver call allocated");
        },
    );
}

fn upload_ended_by_an_outage(scene: &mut Scene<'_, '_>) -> u64 {
    let fresh = payload(200_000, 0xB0C);
    let put = scene.submit(key(3), put_of(7, &fresh), &fresh, WAIT_US);
    for _ in 0..5 {
        scene.round();
    }
    scene.lost = true;
    let dark_from = scene.turn;
    let ended = scene.end(put, 700);
    assert_eq!(
        ended.outcome,
        Outcome::Unknown,
        "the outage outlasts the upload's resends"
    );
    while scene.turn < dark_from + 700 {
        scene.round();
    }
    scene.lost = false;
    scene.turn
}

fn puts_until_published(
    scene: &mut Scene<'_, '_>,
    bytes: &[u8],
    lit: u64,
) -> (Vec<Option<Status>>, u64) {
    let mut refused = Vec::new();
    for attempt in 0..8 {
        let put = scene.submit(key(4), put_of(8 + attempt, bytes), bytes, WAIT_US);
        let terminal = scene.end(put, 2_000);
        if terminal.outcome == Outcome::Published {
            return (refused, (scene.turn - lit) * 100);
        }
        assert_eq!(
            terminal.outcome,
            Outcome::Failed,
            "a put behind the outage is published or refused"
        );
        refused.push(terminal.status);
    }
    panic!("eight puts behind the outage were refused: {refused:?}");
}

fn put_cancels(scene: &Scene<'_, '_>) -> usize {
    let cancel = |frame: &&(u8, u64, u64, u64)| frame.0 == Kind::PutCancel as u8;
    scene.put_frames.iter().filter(cancel).count()
}

#[test]
fn a_put_behind_an_upload_that_an_outage_ended_is_published_within_100_ms_of_the_link_s_return() {
    for lost_cancels in [0, 1] {
        let other = payload(1_000, 0xB0D);
        scene_with(0x1055, slot_zero, &[], |mut scene| {
            scene.open(1);
            install(
                &scene,
                vec![first_lost(Kind::PutCancel).window(0, lost_cancels)],
            );
            let lit = upload_ended_by_an_outage(&mut scene);
            let (refused, published_us) = puts_until_published(&mut scene, &other, lit);
            assert_eq!(
                refused,
                vec![Some(Status::RequestPressure); 1 + lost_cancels as usize],
                "each put the owner refused drew one PUT CANCEL of the ended upload"
            );
            assert!(
                published_us <= 100_000,
                "the put is published {published_us} us behind the link's return"
            );
            assert_eq!(put_cancels(&scene), 1, "one PUT CANCEL reached the owner");
            let puts = scene.owner.as_ref().expect("an owner stands").put_report();
            assert_eq!(
                (puts.cancelled, puts.failed_timed_out, puts.published),
                (1, 0, 1)
            );
            assert_eq!(scene.allocated, 0, "no driver call allocated");
        });
    }
}

#[test]
fn a_get_that_outlasts_the_outage_draws_the_ended_upload_s_put_cancel_and_the_owner_refuses_no_put()
{
    let stored = payload(200_000, 0xB0B);
    let other = payload(1_000, 0xB0D);
    scene_with(
        0x1055,
        slot_zero,
        &[(key(1), 40, &stored[..])],
        |mut scene| {
            scene.open(1);
            let get = scene.submit(key(1), Request::Get, &[], WAIT_US);
            let lit = upload_ended_by_an_outage(&mut scene);
            let terminal = scene.end(get, 500);
            assert_eq!(
                (terminal.outcome, terminal.status),
                (Outcome::Complete, None)
            );
            assert!(
                terminal.bytes() == stored.as_slice(),
                "the get returns the object"
            );
            let (refused, published_us) = puts_until_published(&mut scene, &other, lit);
            assert_eq!(refused, Vec::new(), "the owner refused no put");
            assert!(
                published_us <= 100_000,
                "the put is published {published_us} us behind the link's return"
            );
            assert_eq!(
                put_cancels(&scene),
                1,
                "the get's frames drew one PUT CANCEL"
            );
            assert_eq!(scene.allocated, 0, "no driver call allocated");
        },
    );
}

#[test]
fn a_put_cancel_for_an_upload_the_owner_published_leaves_the_object_published() {
    let fresh = payload(1_000, 0xB0C);
    scene_with(0x1055, slot_zero, &[], |mut scene| {
        scene.open(1);
        let result = Selector::All(vec![Selector::Kind(Kind::PutResult), Selector::Toward(0)]);
        install(&scene, vec![Rule::new(result, Effect::Drop)]);
        let put = scene.submit(key(3), put_of(7, &fresh), &fresh, WAIT_US);
        let published = |scene: &Scene<'_, '_>| {
            let puts = scene.owner.as_ref().expect("an owner stands").put_report();
            (puts.published, puts.cancelled)
        };
        for _ in 0..50 {
            if published(&scene).0 == 1 {
                break;
            }
            scene.round();
        }
        assert_eq!(published(&scene), (1, 0), "the owner published the upload");
        scene.lost = true;
        assert_eq!(
            scene.end(put, 700).outcome,
            Outcome::Unknown,
            "no PUT RESULT reached the client"
        );
        scene.lost = false;
        install(&scene, Vec::new());
        for _ in 0..2 {
            let get = scene.submit(key(3), Request::Get, &[], WAIT_US);
            let terminal = scene.end(get, 200);
            assert_eq!(
                (terminal.outcome, terminal.status),
                (Outcome::Complete, None)
            );
            assert!(
                terminal.bytes() == fresh.as_slice(),
                "the get returns the published object"
            );
        }
        assert_eq!(
            put_cancels(&scene),
            1,
            "the first get's frames drew one PUT CANCEL"
        );
        assert_eq!(published(&scene), (1, 0), "the PUT CANCEL ended no upload");
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

const HEDGED: Sizes = Sizes {
    entries: 16,
    owner: OwnerConfig {
        request_slots: 6,
        peer_requests: 4,
        ..FOUR_SLOTS
    },
    ..SIZES
};

#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    asked: u64,
    complete: u64,
    unplaced: u64,
    cancelled: u64,
    failed: std::collections::BTreeMap<String, u64>,
}

struct Asked {
    object: usize,
    turn: u64,
    attempts: [Option<OperationId>; 2],
    hedged: bool,
    first_end: Option<String>,
}

fn ask(scene: &mut Scene<'_, '_>, object: usize) -> Option<OperationId> {
    let now = scene.now();
    let room = (scene.limits.metadata_cap + scene.limits.body_cap) as usize;
    let submit = crate::net::driver::Submit {
        key: key(object as u8 + 1),
        request: Request::Get,
        intended_us: now,
        attempted_us: now,
        deadline_us: now + WAIT_US,
        buffer: vec![0; room].into(),
    };
    scene.driver.submit(submit, now).ok()
}

fn gets_over_a_lossy_link(seed: u64, loss: u64, hedge_rounds: Option<u64>, rounds: u64) -> Tally {
    let objects: Vec<Vec<u8>> = (0..2).map(|at| payload(1_000, 0xB0B + at)).collect();
    let published: Vec<_> = (objects.iter().zip(1..))
        .map(|(object, at)| (key(at), 40, &object[..]))
        .collect();
    let mut tally = Tally::default();
    scene_sized(seed, slot_zero, &published, HEDGED, |mut scene| {
        scene.open(1);
        let lossy = Faults {
            loss,
            ..Faults::default()
        };
        for side in 0..2 {
            scene.net.borrow_mut().set_faults(side, lossy);
        }
        let began = scene.turn;
        let mut gets: Vec<Asked> = Vec::new();
        let mut losers: Vec<OperationId> = Vec::new();
        loop {
            let passed = scene.turn - began;
            if passed >= rounds && gets.is_empty() && losers.is_empty() {
                break;
            }
            assert!(passed < rounds + 30_000, "every get ends by its wait");
            if passed < rounds && passed % 4 == 0 {
                let object = (tally.asked % 2) as usize;
                tally.asked += 1;
                match ask(&mut scene, object) {
                    Some(id) => gets.push(Asked {
                        object,
                        turn: scene.turn,
                        attempts: [Some(id), None],
                        hedged: false,
                        first_end: None,
                    }),
                    None => tally.unplaced += 1,
                }
            }
            scene.round();
            losers.retain(|id| matches!(scene.driver.take(*id), Taken::Pending));
            for mut get in std::mem::take(&mut gets) {
                let mut won = false;
                for attempt in 0..2 {
                    let Some(id) = get.attempts[attempt] else {
                        continue;
                    };
                    let Taken::Done(terminal) = scene.driver.take(id) else {
                        continue;
                    };
                    get.attempts[attempt] = None;
                    if terminal.outcome == Outcome::Complete {
                        assert!(
                            terminal.bytes() == objects[get.object].as_slice(),
                            "a complete get returns its object"
                        );
                        won = true;
                    } else {
                        let end = format!("{:?}({:?})", terminal.outcome, terminal.status);
                        get.first_end.get_or_insert(end);
                    }
                }
                if won {
                    tally.complete += 1;
                    for loser in get.attempts.iter_mut().filter_map(Option::take) {
                        tally.cancelled += u64::from(scene.driver.cancel(loser));
                        losers.push(loser);
                    }
                    continue;
                }
                if get.attempts.iter().all(Option::is_none) {
                    *tally
                        .failed
                        .entry(get.first_end.unwrap_or_default())
                        .or_default() += 1;
                    continue;
                }
                let waited = scene.turn - get.turn;
                if hedge_rounds.is_some_and(|hedge| !get.hedged && waited >= hedge) {
                    get.hedged = true;
                    get.attempts[1] = ask(&mut scene, get.object);
                }
                gets.push(get);
            }
        }
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
    tally
}

#[test]
fn a_caller_that_hedges_its_gets_completes_ninety_nine_in_a_hundred_at_one_datagram_in_a_hundred_lost()
 {
    for seed in [11, 12, 13] {
        let plain = gets_over_a_lossy_link(seed, 1, None, HEDGE_ROUNDS);
        assert_eq!(
            (plain.complete, plain.unplaced),
            (plain.asked, 0),
            "seed {seed}: every unhedged get completes: {plain:?}"
        );
        let hedged = gets_over_a_lossy_link(seed, 1, Some(3), HEDGE_ROUNDS);
        assert!(
            hedged.cancelled * 4 >= hedged.asked,
            "seed {seed}: a quarter of the gets cancel a loser: {hedged:?}"
        );
        assert!(
            hedged.complete * 100 >= hedged.asked * 99,
            "seed {seed}: the hedged caller completed {} of {} gets: {hedged:?}",
            hedged.complete,
            hedged.asked
        );
    }
}

const HEDGE_ROUNDS: u64 = 20_000;

#[test]
fn a_get_the_caller_cancels_during_the_outage_leaves_the_ended_upload_its_put_cancel() {
    let other = payload(1_000, 0xB0D);
    scene_with(0x1055, slot_zero, &[], |mut scene| {
        scene.open(1);
        let fresh = payload(200_000, 0xB0C);
        let put = scene.submit(key(3), put_of(7, &fresh), &fresh, WAIT_US);
        for _ in 0..5 {
            scene.round();
        }
        scene.lost = true;
        let dark_from = scene.turn;
        let ended = scene.end(put, 700);
        assert_eq!(
            ended.outcome,
            Outcome::Unknown,
            "the outage outlasts the upload's resends"
        );
        let get = scene.submit(key(1), Request::Get, &[], WAIT_US);
        for _ in 0..20 {
            scene.round();
        }
        assert!(scene.cancel(get), "a get in flight takes a cancel");
        assert_eq!(scene.end(get, 10).outcome, Outcome::Cancelled);
        assert_eq!(
            scene.driver.record().standing,
            Standing::Up { silence_us: None },
            "premise: a get cancelled inside the silence floor shows the policy nothing"
        );
        while scene.turn < dark_from + 2_000 {
            scene.round();
        }
        scene.lost = false;
        let lit = scene.turn;
        let (refused, published_us) = puts_until_published(&mut scene, &other, lit);
        assert_eq!(
            refused,
            vec![Some(Status::RequestPressure)],
            "the one put the owner refused drew the ended upload's PUT CANCEL"
        );
        assert!(
            published_us <= 100_000,
            "the put is published {published_us} us behind the link's return"
        );
        assert_eq!(put_cancels(&scene), 1, "one PUT CANCEL reached the owner");
        assert_eq!(scene.allocated, 0, "no driver call allocated");
    });
}

#[test]
fn a_second_upload_the_owner_never_answered_leaves_the_first_ended_upload_its_put_cancel() {
    let stored = payload(200_000, 0xB0B);
    let other = payload(1_000, 0xB0D);
    scene_with(
        0x1055,
        slot_zero,
        &[(key(1), 40, &stored[..])],
        |mut scene| {
            scene.open(1);
            let get = scene.submit(key(1), Request::Get, &[], WAIT_US);
            let fresh = payload(200_000, 0xB0C);
            let first = scene.submit(key(3), put_of(7, &fresh), &fresh, WAIT_US);
            for _ in 0..5 {
                scene.round();
            }
            install(&scene, vec![Rule::new(Selector::Toward(1), Effect::Drop)]);
            let dark_from = scene.turn;
            assert_eq!(
                scene.end(first, 700).outcome,
                Outcome::Unknown,
                "the outage outlasts the first upload's resends"
            );
            let second = scene.submit(key(5), put_of(9, &other), &other, WAIT_US);
            assert_eq!(
                scene.end(second, 700).outcome,
                Outcome::Unknown,
                "no frame of the second upload reached the owner"
            );
            while scene.turn < dark_from + 2_000 {
                scene.round();
            }
            install(&scene, Vec::new());
            let lit = scene.turn;
            let terminal = scene.end(get, 500);
            assert_eq!(
                (terminal.outcome, terminal.status),
                (Outcome::Complete, None),
                "the get the owner kept sending outlasts the outage"
            );
            let (refused, published_us) = puts_until_published(&mut scene, &other, lit);
            assert_eq!(
                refused,
                vec![Some(Status::RequestPressure)],
                "the one put the owner refused drew the first upload's PUT CANCEL"
            );
            assert!(
                published_us <= 100_000,
                "the put is published {published_us} us behind the link's return"
            );
            let puts = scene.owner.as_ref().expect("an owner stands").put_report();
            assert_eq!(
                (puts.begun, puts.cancelled, puts.published),
                (2, 1, 1),
                "the owner began the first upload and the published put, and the PUT CANCEL ended the first"
            );
            assert_eq!(
                scene.driver.session_generation(0),
                1,
                "the session of the two ended uploads stands"
            );
            assert_eq!(scene.allocated, 0, "no driver call allocated");
        },
    );
}

#[test]
fn puts_behind_an_upload_whose_replies_one_dead_flow_lost_take_another_wire_slot_and_are_published()
{
    let stored = payload(200_000, 0xB0B);
    let fresh = payload(1_000, 0xB0C);
    let other = payload(1_000, 0xB0D);
    scene_with(
        0x1055,
        slot_zero,
        &[(key(1), 40, &stored[..])],
        |mut scene| {
            scene.open(1);
            let dead = Selector::All(vec![Selector::Slot(0), Selector::Toward(0)]);
            install(&scene, vec![Rule::new(dead, Effect::Drop)]);
            let first = scene.submit(key(3), put_of(7, &fresh), &fresh, WAIT_US);
            scene.round();
            let began = scene.turn;
            let mut get = scene.submit(key(1), Request::Get, &[], WAIT_US);
            let mut gets = 0;
            let ended = loop {
                assert!(
                    scene.turn < began + 1_000,
                    "the first upload's resends run out"
                );
                scene.round();
                if let Taken::Done(terminal) = scene.take(get) {
                    assert_eq!(
                        (terminal.outcome, terminal.status),
                        (Outcome::Complete, None),
                        "a get on a wire slot whose flow stands"
                    );
                    gets += 1;
                    get = scene.submit(key(1), Request::Get, &[], WAIT_US);
                }
                if let Taken::Done(terminal) = scene.take(first) {
                    break terminal;
                }
            };
            assert_eq!(
                ended.outcome,
                Outcome::Unknown,
                "no reply of the first upload reached the client"
            );
            assert!(gets > 0, "gets completed beside the first upload");
            assert_eq!(scene.end(get, 100).outcome, Outcome::Complete);
            let puts = |scene: &Scene<'_, '_>| {
                let puts = scene.owner.as_ref().expect("an owner stands").put_report();
                (
                    puts.begun,
                    puts.cancelled,
                    puts.published,
                    puts.refused_live,
                )
            };
            assert_eq!(
                (put_cancels(&scene), puts(&scene)),
                (1, (1, 1, 0, 0)),
                "a get's frame drew the first upload's PUT CANCEL, which ended it at the owner"
            );
            for attempt in 0..3 {
                let put = scene.submit(key(4), put_of(8 + attempt, &other), &other, WAIT_US);
                let terminal = scene.end(put, 2_000);
                assert_eq!(
                    (terminal.outcome, terminal.status),
                    (Outcome::Published, None),
                    "put {attempt} behind the upload whose replies the dead flow lost"
                );
            }
            assert_eq!(puts(&scene), (4, 1, 3, 0), "the owner refused no put");
            let slots: Vec<u16> = (scene.begins.iter())
                .map(|wire| RequestId::from_wire(*wire).slot())
                .collect();
            assert_eq!(
                slots,
                [0, 1, 1, 1],
                "the later puts passed over the first upload's wire slot"
            );
            assert_eq!(
                scene.driver.session_generation(0),
                1,
                "the session stands throughout"
            );
            assert_eq!(scene.allocated, 0, "no driver call allocated");
        },
    );
}

/// When fragments 1 and 2 arrive before session loss and fragment 0 is missing, the failed get clears any object bytes copied into the caller's buffer. `Plant::LentKept` leaves those bytes in place.
#[test]
fn a_get_that_fails_behind_fragments_held_out_of_order_gives_no_byte() {
    const MARK: u8 = 0xEE;
    let fragment = crate::net::geometry::FRAGMENT_LEN as usize;
    let stored: Vec<u8> = payload(6 * fragment, 8)
        .into_iter()
        .map(|byte| if byte == 0 || byte == MARK { 1 } else { byte })
        .collect();
    for kept in [true, false] {
        scene_with(0x1AD, slot_zero, &[(key(1), 0, &stored)], |mut scene| {
            scene.open(1);
            let whole = scene.submit(key(1), Request::Get, &vec![MARK; 6 * fragment], 40_000);
            let terminal = scene.end(whole, 300);
            assert_eq!(
                (terminal.outcome, terminal.bytes()),
                (Outcome::Complete, &stored[..]),
                "premise: the session's first get completes"
            );
            let first_data = Selector::All(vec![Selector::Kind(Kind::Data), Selector::Toward(0)]);
            install(
                &scene,
                vec![Rule::new(first_data, Effect::Drop).window(0, 1)],
            );
            let id = scene.submit(key(1), Request::Get, &vec![MARK; 6 * fragment], 40_000);
            for _ in 0..8 {
                scene.round();
            }
            let reached = |index: u32| {
                let net = scene.net.borrow();
                let captures = net.rules().captures().iter();
                captures
                    .filter(|seen| {
                        (seen.kind, seen.toward, seen.index) == (Some(Kind::Data), 0, Some(index))
                            && seen.decision.drop.is_none()
                    })
                    .count()
            };
            assert_eq!(
                (reached(0), reached(1) > 0, reached(2) > 0),
                (0, true, true),
                "premise: fragments 1 and 2 reached the driver and fragment 0 did not"
            );
            scene.cut_replies();
            let now = scene.now();
            let _planted = kept.then(|| plant(Plant::LentKept));
            scene.driver.lose_session(now);
            let terminal = scene.end(id, 300);
            assert_eq!(
                (terminal.outcome, terminal.status, terminal.bytes()),
                (Outcome::Failed, Some(Status::SessionMismatch), &[][..]),
                "planted: {kept}"
            );
            let buffer = terminal.into_buffer();
            let foreign = buffer[..stored.len()]
                .iter()
                .filter(|&&byte| byte != 0 && byte != MARK)
                .count();
            assert_eq!(
                foreign > 0,
                kept,
                "bytes of the object in the buffer, planted: {kept}: {foreign}"
            );
            scene.drain();
        });
    }
}

fn unmarked(bytes: Vec<u8>, mark: u8) -> Vec<u8> {
    let other = |byte| if byte == 0 || byte == mark { 1 } else { byte };
    bytes.into_iter().map(other).collect()
}

fn data_reached(scene: &Scene<'_, '_>, index: u32) -> usize {
    let net = scene.net.borrow();
    let captures = net.rules().captures().iter();
    captures
        .filter(|seen| {
            (seen.kind, seen.toward, seen.index) == (Some(Kind::Data), 0, Some(index))
                && seen.decision.drop.is_none()
        })
        .count()
}

#[test]
fn a_late_fragment_of_a_cancelled_get_changes_no_byte_of_the_next_get_of_its_wire_slot() {
    const MARK: u8 = 0xEE;
    const LATE: u64 = 16;
    let fragment = crate::net::geometry::FRAGMENT_LEN as usize;
    let long = unmarked(payload(3 * fragment, 8), MARK);
    let short = unmarked(payload(fragment, 9), MARK);
    let stored = [(key(1), 0, &long[..]), (key(2), 0, &short[..])];
    scene_with(0x1AE, slot_zero, &stored, |mut scene| {
        scene.open(1);
        let last = Selector::All(vec![
            Selector::Kind(Kind::Data),
            Selector::Toward(0),
            Selector::Fragments { first: 2, last: 2 },
        ]);
        install(
            &scene,
            vec![Rule::new(last, Effect::Delay(LATE)).window(0, 1)],
        );
        let cancelled = scene.submit(key(1), Request::Get, &vec![MARK; 3 * fragment], WAIT_US);
        for _ in 0..6 {
            scene.round();
        }
        assert_eq!(
            [0, 1, 2].map(|index| data_reached(&scene, index)),
            [1, 1, 1],
            "premise: the owner sent each fragment once"
        );
        assert!(scene.cancel(cancelled), "a get in flight takes a cancel");
        assert_eq!(scene.end(cancelled, 10).outcome, Outcome::Cancelled);
        let next = scene.submit(key(2), Request::Get, &vec![MARK; 3 * fragment], WAIT_US);
        scene.silent = true;
        let dropped = scene.driver.counters().fetch.dropped;
        for _ in 0..LATE {
            scene.round();
        }
        assert_eq!(
            (
                scene.take(next),
                scene.driver.counters().fetch.dropped - dropped
            ),
            (Taken::Pending, 1),
            "premise: the cancelled get's last fragment reached the driver while the next get was pending"
        );
        scene.silent = false;
        let terminal = scene.end(next, 300);
        assert_eq!(
            (terminal.outcome, terminal.bytes()),
            (Outcome::Complete, &short[..])
        );
        let buffer = terminal.into_buffer();
        assert!(
            buffer[fragment..3 * fragment]
                .iter()
                .all(|&byte| byte == MARK),
            "the bytes behind the object are the caller's"
        );
        let owner = scene.owner.as_ref().expect("an owner stands");
        let slots = [0, 1].map(|slot| owner.request_slot(crate::net::datagram::PeerId(0), slot));
        assert_eq!(
            slots.map(|slot| slot.and_then(|slot| slot.watermark)),
            [Some(1), None],
            "both gets took wire slot 0"
        );
        scene.drain();
    });
}

#[test]
fn a_get_cancelled_with_its_fragments_on_the_link_gives_no_byte() {
    const MARK: u8 = 0xEE;
    let fragment = crate::net::geometry::FRAGMENT_LEN as usize;
    let stored = unmarked(payload(3 * fragment, 8), MARK);
    for kept in [true, false] {
        scene_with(0x1AF, slot_zero, &[(key(1), 0, &stored)], |mut scene| {
            scene.open(1);
            let id = scene.submit(key(1), Request::Get, &vec![MARK; 3 * fragment], WAIT_US);
            scene.round();
            scene.round();
            scene.held = true;
            for _ in 0..6 {
                scene.round();
            }
            assert_eq!(
                scene.net.borrow().pending(0),
                3,
                "premise: the get's three fragments stand on the link"
            );
            assert!(scene.cancel(id), "a get in flight takes a cancel");
            scene.held = false;
            let _planted = kept.then(|| plant(Plant::LentKept));
            let terminal = scene.end(id, 1);
            assert_eq!(
                (terminal.outcome, terminal.bytes()),
                (Outcome::Cancelled, &[][..]),
                "planted: {kept}"
            );
            let buffer = terminal.into_buffer();
            let foreign = buffer[..stored.len()]
                .iter()
                .filter(|&&byte| byte != 0 && byte != MARK)
                .count();
            assert_eq!(
                foreign > 0,
                kept,
                "bytes of the object in the buffer, planted: {kept}: {foreign}"
            );
            drop(_planted);
            scene.drain();
        });
    }
}

/// The driver's test record holds what an engine handed a get that did not complete: each fragment its steps took, in their order. The owner holds an object of three fragments and the link drops every DATA frame of the third, so the get takes the first two and ends without its object: its terminal carries no byte, and the record holds exactly the first two fragments' bytes. A record that kept the first fragment alone would hold half of them, and a reader that holds a get's exposed bytes to its key's uploads would leave the second fragment unjudged.
#[test]
fn the_record_of_an_incomplete_get_holds_each_fragment_its_steps_took_in_their_order() {
    use crate::net::geometry::FRAGMENT_LEN;
    let two = 2 * FRAGMENT_LEN as usize;
    let stored = payload(two + FRAGMENT_LEN as usize, 61);
    scene_with(0x0E5D, slot_zero, &[(key(1), 0, &stored)], |mut scene| {
        scene.open(1);
        let third = Selector::All(vec![
            Selector::Kind(Kind::Data),
            Selector::Fragments { first: 2, last: 2 },
        ]);
        install(&scene, vec![Rule::new(third, Effect::Drop)]);
        let _exposing = crate::net::driver::expose();
        let id = scene.submit(key(1), Request::Get, &[], 50_000);
        let terminal = scene.end(id, 1_000);
        assert_ne!(terminal.outcome, Outcome::Complete);
        assert!(terminal.bytes().is_empty());
        let exposed = crate::net::driver::take_exposed(&terminal);
        let exposed = exposed.expect("the get's steps took a fragment");
        assert_eq!(exposed.endpoint, 0);
        assert!(
            exposed.bytes == stored[..two],
            "the record holds {} bytes, where the first two fragments are {two}",
            exposed.bytes.len()
        );
        drop(terminal);
        install(&scene, Vec::new());
        scene.drain();
    });
}
