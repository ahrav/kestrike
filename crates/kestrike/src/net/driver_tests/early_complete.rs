//! A get's early COMPLETE: the owner sends COMPLETE behind the first send of the last fragment of a read that completed, ahead of the last receipt, so the reader's success waits on no round trip behind its last fragment.
//!
//! The reader's rule keeps its three parts, START, every fragment and COMPLETE, in any order of the last two. The last receipt still goes out, and the owner ends the get at that receipt with no second COMPLETE, at its client's next GET on the wire slot, or at the CANCEL that its resend of an unreceipted fragment draws. A round of the owner's that restarts from the receipt base, a retry's or a repeated GET's, sends the early COMPLETE again behind its last fragment, and a client that missed the early COMPLETE and holds every fragment sends its last ACK again and draws the owner's cached terminal.
//!
//! Each case names the wrong implementation it rejects.

use crate::net::driver::{OperationId, Outcome, Request, Taken, Terminal};
use crate::net::frame::{Header, Kind};
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::owner_tests::{key, payload};
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};

use super::{SIZES, Scene, Sizes, scene_sized, sent_by_the_owner, slot_zero};

/// The object's fragments: two whole ones and a part of a third.
const COUNT: u32 = 3;

/// The object's bytes, metadata and body together.
const TOTAL: usize = 2 * FRAGMENT_LEN as usize + 100;

/// Rounds until `id` has its terminal, at most `rounds`, with the frames that stood toward the driver ahead of each round.
fn noted(scene: &mut Scene<'_, '_>, id: OperationId, rounds: u64) -> (Terminal, Vec<Vec<Header>>) {
    let mut stood = Vec::new();
    for _ in 0..rounds {
        let mut standing = Vec::new();
        sent_by_the_owner(scene, &mut standing);
        stood.push(standing);
        scene.round();
        if let Taken::Done(terminal) = scene.take(id) {
            return (terminal, stood);
        }
    }
    panic!("the get ends within {rounds} rounds");
}

/// Rounds until the owner holds no request, at most `rounds`; returns the rounds it took.
fn owner_idle(scene: &mut Scene<'_, '_>, rounds: u64) -> u64 {
    for taken in 0..rounds {
        let census = scene.owner.as_ref().expect("an owner stands").census();
        if census.active + census.draining == 0 {
            return taken;
        }
        scene.round();
    }
    panic!("the owner's get ends within {rounds} rounds");
}

/// A rule that drops the datagrams every selector of `selectors` matches, the `take` of them behind the first `skip`.
fn dropped(selectors: Vec<Selector>, skip: u32, take: u32) -> Rule {
    Rule::new(Selector::All(selectors), Effect::Drop).window(skip, take)
}

/// The link decides by `rules`.
fn ruled(scene: &Scene<'_, '_>, rules: Vec<Rule>) {
    let chain = Chain::new(rules, &[], &MANIFEST).expect("a chain within the manifest");
    scene.net.borrow_mut().set_rules(chain);
}

/// The link drops the first `take` datagrams that every selector of `selectors` matches.
fn drop_first(scene: &Scene<'_, '_>, selectors: Vec<Selector>, take: u32) {
    ruled(scene, vec![dropped(selectors, 0, take)]);
}

fn complete_with(terminal: &Terminal, bytes: &[u8], what: &str) {
    assert_eq!(terminal.outcome, Outcome::Complete, "{what}: {terminal:?}");
    assert!(terminal.bytes() == bytes, "{what}: the get reads its bytes");
}

/// The COMPLETE stands on the link beside the last fragment, the get ends in the turn that receives both, and the owner ends its get at the last receipt with one COMPLETE sent in all. Rejects an owner that holds the COMPLETE for the last receipt, whose COMPLETE stands a round behind the last fragment, and one that answers the last receipt with a second COMPLETE.
#[test]
fn a_get_s_complete_stands_beside_its_last_fragment_and_its_last_receipt_draws_no_second_one() {
    let bytes = payload(TOTAL, 0xEA01);
    let published = [(key(1), 40, bytes.as_slice())];
    scene_sized(0xEA01, slot_zero, &published, SIZES, |mut scene| {
        scene.open(1);
        let id = scene.submit(key(1), Request::Get, &[], 40_000);
        let (terminal, mut stood) = noted(&mut scene, id, 400);
        complete_with(&terminal, &bytes, "a get with nothing lost");
        let last = (stood.iter())
            .position(|frames| {
                (frames.iter()).any(|h| h.kind == Kind::Data && h.index == COUNT - 1)
            })
            .expect("the last fragment stood toward the driver");
        assert!(
            stood[last].iter().any(|h| h.kind == Kind::Complete),
            "the COMPLETE stands beside the last fragment: {:?}",
            stood[last]
        );
        assert_eq!(
            last + 1,
            stood.len(),
            "the turn that received the last fragment wrote the terminal"
        );
        for _ in 0..40 {
            let mut standing = Vec::new();
            sent_by_the_owner(&scene, &mut standing);
            stood.push(standing);
            scene.round();
        }
        let completes = (stood.iter().flatten())
            .filter(|h| h.kind == Kind::Complete)
            .count();
        let owner = scene.owner.as_ref().expect("an owner stands");
        let report = owner.serve_report();
        assert_eq!(
            (completes, report.completed, report.replays, report.retries),
            (1, 1, 0, 0),
            "one COMPLETE, one completed get, no replay and no retry"
        );
        assert_eq!(
            owner_idle(&mut scene, 1),
            0,
            "the last receipt ended the owner's get"
        );
        scene.drain();
    });
}

/// The link drops the early COMPLETE. The reader, which holds every fragment, sends its last ACK again, and the owner, whose get the first of those receipts ended, answers from its cached terminal. Rejects an owner that ends its get at the last receipt and keeps no terminal for it, under which this get ends at its wait.
#[test]
fn a_get_whose_early_complete_is_lost_completes_by_the_cached_terminal() {
    let bytes = payload(TOTAL, 0xEA02);
    let published = [(key(1), 40, bytes.as_slice())];
    scene_sized(0xEA02, slot_zero, &published, SIZES, |mut scene| {
        scene.open(1);
        drop_first(
            &scene,
            vec![Selector::Toward(0), Selector::Kind(Kind::Complete)],
            1,
        );
        let id = scene.submit(key(1), Request::Get, &[], 400_000);
        let terminal = scene.end(id, 4_000);
        complete_with(&terminal, &bytes, "a get whose early COMPLETE was lost");
        let report = (scene.owner.as_ref())
            .expect("an owner stands")
            .serve_report();
        assert_eq!(
            (report.completed, report.replays),
            (1, 1),
            "the owner completed the get once and replayed its terminal once"
        );
        owner_idle(&mut scene, 40);
        scene.drain();
    });
}

/// The link drops the reader's last receipt, behind which the reader has its terminal and closes. The next get on the same wire slot completes, and the owner refuses none for a busy slot. Rejects an owner that keeps the told get bound until its retries end, which refuses the next GET of that wire slot for request pressure.
#[test]
fn a_get_on_the_wire_slot_of_a_get_whose_last_receipt_was_lost_completes() {
    let bytes = payload(TOTAL, 0xEA03);
    let published = [(key(1), 40, bytes.as_slice())];
    let sizes = Sizes {
        request_slots: Some(1),
        ..SIZES
    };
    scene_sized(0xEA03, slot_zero, &published, sizes, |mut scene| {
        scene.open(1);
        drop_first(
            &scene,
            vec![
                Selector::Toward(1),
                Selector::Kind(Kind::Ack),
                Selector::Fragments {
                    first: COUNT,
                    last: COUNT,
                },
            ],
            1,
        );
        let first = scene.submit(key(1), Request::Get, &[], 400_000);
        let terminal = scene.end(first, 400);
        complete_with(&terminal, &bytes, "the get whose last receipt was lost");
        assert_eq!(
            (scene.owner.as_ref())
                .expect("an owner stands")
                .census()
                .active,
            1,
            "premise: the owner still holds the get whose last receipt the link dropped"
        );
        let second = scene.submit(key(1), Request::Get, &[], 400_000);
        let terminal = scene.end(second, 400);
        complete_with(&terminal, &bytes, "the next get on the wire slot");
        let report = (scene.owner.as_ref())
            .expect("an owner stands")
            .serve_report();
        assert_eq!(
            (report.completed, report.refused_pressure.busy),
            (2, 0),
            "both gets completed at the owner and no GET found its wire slot busy"
        );
        owner_idle(&mut scene, 40);
        scene.drain();
    });
}

/// The link drops the reader's last receipt and the client asks nothing more. The owner's resend of the unreceipted fragment draws the reader's CANCEL, which ends the owner's get well inside its retries. Rejects a reader that closes a get it decided ahead of its last receipt and leaves no identity behind, under which the owner resends for its whole ladder.
#[test]
fn the_owner_s_resend_behind_a_lost_last_receipt_draws_a_cancel_that_ends_its_get() {
    let bytes = payload(TOTAL, 0xEA04);
    let published = [(key(1), 40, bytes.as_slice())];
    scene_sized(0xEA04, slot_zero, &published, SIZES, |mut scene| {
        scene.open(1);
        drop_first(
            &scene,
            vec![
                Selector::Toward(1),
                Selector::Kind(Kind::Ack),
                Selector::Fragments {
                    first: COUNT,
                    last: COUNT,
                },
            ],
            1,
        );
        let id = scene.submit(key(1), Request::Get, &[], 400_000);
        let terminal = scene.end(id, 400);
        complete_with(&terminal, &bytes, "the get whose last receipt was lost");
        assert_eq!(
            (scene.owner.as_ref())
                .expect("an owner stands")
                .census()
                .active,
            1,
            "premise: the owner still holds the get whose last receipt the link dropped"
        );
        // The owner's first retry falls due one retry interval, 2 ms or twenty rounds, behind its last progress.
        let rounds = owner_idle(&mut scene, 60);
        let report = (scene.owner.as_ref())
            .expect("an owner stands")
            .serve_report();
        assert_eq!(
            report.retries, 1,
            "the owner's get ended behind its first retry, {rounds} rounds behind the terminal"
        );
        scene.drain();
    });
}

/// The link drops the first send of the last fragment, so the COMPLETE reaches the reader ahead of it, and it drops the COMPLETE of the owner's restarted round, so the reader is sent no second one. The get ends in the turn that receives the resent fragment, with the object's exact bytes, on the COMPLETE it kept. Rejects a reader that succeeds at a COMPLETE with a fragment missing, whose bytes differ, and one that forgets a COMPLETE that came ahead of the last fragment, which then needs the owner's replay.
#[test]
fn a_complete_ahead_of_the_last_fragment_decides_the_get_once_the_fragment_arrives() {
    let bytes = payload(TOTAL, 0xEA05);
    let published = [(key(1), 40, bytes.as_slice())];
    scene_sized(0xEA05, slot_zero, &published, SIZES, |mut scene| {
        scene.open(1);
        let last = vec![
            Selector::Toward(0),
            Selector::Kind(Kind::Data),
            Selector::Fragments {
                first: COUNT - 1,
                last: COUNT - 1,
            },
        ];
        let complete = vec![Selector::Toward(0), Selector::Kind(Kind::Complete)];
        ruled(
            &scene,
            vec![dropped(last, 0, 1), dropped(complete, 1, u32::MAX)],
        );
        let id = scene.submit(key(1), Request::Get, &[], 400_000);
        let (terminal, stood) = noted(&mut scene, id, 4_000);
        complete_with(&terminal, &bytes, "a get whose last fragment was lost once");
        let first_complete = (stood.iter())
            .position(|frames| frames.iter().any(|h| h.kind == Kind::Complete))
            .expect("a COMPLETE stood toward the driver");
        let last_fragment = (stood.iter())
            .position(|frames| {
                (frames.iter()).any(|h| h.kind == Kind::Data && h.index == COUNT - 1)
            })
            .expect("the resent last fragment stood toward the driver");
        assert!(
            first_complete < last_fragment,
            "premise: the COMPLETE came ahead of the last fragment"
        );
        assert_eq!(
            last_fragment + 1,
            stood.len(),
            "the turn that received the resent fragment wrote the terminal"
        );
        let completes = (stood.iter().flatten())
            .filter(|h| h.kind == Kind::Complete)
            .count();
        owner_idle(&mut scene, 40);
        let report = (scene.owner.as_ref())
            .expect("an owner stands")
            .serve_report();
        assert_eq!(
            (completes, report.completed, report.replays),
            (1, 1, 0),
            "the one COMPLETE that reached the reader decided the get and the owner replayed none"
        );
        scene.drain();
    });
}

/// The link drops the START, so the early COMPLETE reaches a reader that has bound no manifest and takes nothing from it. The owner's next round from the receipt base sends START, the fragments and the COMPLETE again, and the get ends on that COMPLETE, with no replay of a cached terminal. Rejects an owner that sends its early COMPLETE once only, under which this get waits for the reader's repeated last ACK and the owner's replay.
#[test]
fn a_round_that_restarts_from_the_receipt_base_sends_the_early_complete_again() {
    let bytes = payload(TOTAL, 0xEA06);
    let published = [(key(1), 40, bytes.as_slice())];
    scene_sized(0xEA06, slot_zero, &published, SIZES, |mut scene| {
        scene.open(1);
        drop_first(
            &scene,
            vec![Selector::Toward(0), Selector::Kind(Kind::Start)],
            1,
        );
        let id = scene.submit(key(1), Request::Get, &[], 400_000);
        let (terminal, stood) = noted(&mut scene, id, 4_000);
        complete_with(&terminal, &bytes, "a get whose START was lost once");
        let completes = (stood.iter().flatten())
            .filter(|h| h.kind == Kind::Complete)
            .count();
        assert!(
            completes >= 2,
            "the early COMPLETE left with the first sends and again with the restarted round: {completes}"
        );
        assert!(
            (stood.last().expect("a round ran").iter()).any(|h| h.kind == Kind::Complete),
            "the turn that wrote the terminal received a COMPLETE"
        );
        owner_idle(&mut scene, 40);
        let report = (scene.owner.as_ref())
            .expect("an owner stands")
            .serve_report();
        assert_eq!(
            (report.completed, report.replays),
            (1, 0),
            "the owner completed the get once and replayed no terminal"
        );
        scene.drain();
    });
}
