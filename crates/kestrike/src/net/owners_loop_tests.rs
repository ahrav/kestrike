use std::sync::Mutex;
use std::sync::atomic::Ordering;

use super::adapters::{FRAGMENT, drive, upload};
use super::owner_tests::{PRINCIPALS, payload};
use super::put_tests::scene;
use super::upload::UploadOutcome;
use super::upload_read_back_tests::supply;
use super::upload_tests::Oracle;
use crate::failover::report::{Ended, Phase};
use crate::host::owners::tests::{Line, Seat, Stage, began, place, ran, status};
use crate::host::owners::{Ending, Over, Start};

/// One fill of `3 * FRAGMENT - 100` bytes under key `name` and one hit of it by the scene's second client,
/// over an owner, a volume and a simulated device of the calling thread. It returns whether the fill
/// published and the hit returned the fill's bytes.
fn filled_and_hit(name: u8, seed: u64) -> (bool, bool) {
    let mut served = (false, false);
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(3 * FRAGMENT - 100, seed);
        let fill = upload(&mut scene, name, &object, 30_000_000);
        let mut next = 0;
        for _ in 0..3_000 {
            supply(&mut scene, fill, &object, &mut next);
            drive(&mut scene, 1);
            if scene.clients[0].put_outcome(fill).is_some() {
                break;
            }
        }
        let outcome = scene.clients[0].put_outcome(fill);
        let mut oracle = Oracle::default();
        oracle.record(name, &object, outcome);
        served = (
            outcome == Some(UploadOutcome::Published),
            oracle.check(&mut scene).is_ok(),
        );
    });
    served
}

#[test]
fn two_owners_under_the_loop_each_serve_fills_and_hits_and_one_starts_again_beside_the_other() {
    let stage = Stage::default();
    let rounds: Mutex<Vec<(usize, (bool, bool))>> = Mutex::default();
    let round = |owner: usize| {
        let seed = rounds.lock().unwrap().len() as u64;
        let served = filled_and_hit(20 + owner as u8, 90 + seed);
        rounds.lock().unwrap().push((owner, served));
    };
    let served_by = |owner: usize| {
        let rounds = rounds.lock().unwrap();
        rounds.iter().filter(|(by, _)| *by == owner).count()
    };
    let (mut told, mut beside) = (None, None);
    let mut script = || {
        if told.is_none() && served_by(0) >= 1 && served_by(1) >= 1 {
            told = Some(served_by(1));
            stage.words[0].store(true, Ordering::Release);
        }
        if stage.count(began(0)) == 2 && served_by(0) >= 2 && beside.is_none() {
            beside = Some(served_by(1));
            stage.stop.store(true, Ordering::Release);
            stage.log(Line::AskedAll);
        }
    };
    let body = |start: Start<'_, Seat<'_>, u64>| {
        let Start {
            owner,
            incarnation,
            ended,
            seat,
            entry,
            stop,
            pulse,
            proof,
            ..
        } = start;
        stage.log(Line::Began {
            owner,
            entry,
            ended,
        });
        pulse.seated();
        let serving = status(incarnation, Phase::Serving);
        stage.until(owner, |_| {
            round(owner);
            pulse.status(&serving);
            stop.load(Ordering::Acquire)
        });
        drop(seat);
        stage.log(Line::Cleaned(owner));
        stage.leave_to_join(owner, proof);
        Ending {
            label: Some(Ended::Stopped),
            planned: true,
            unpublished: None,
            entry: entry.or(Some(100 + owner as u64)),
            last: false,
            held: false,
            lost: false,
            done: false,
        }
    };
    let over = ran(&stage, 2, &mut script, &body);
    assert_eq!(over, Over::Requested);
    let rounds = rounds.into_inner().unwrap();
    let wrong: Vec<_> = rounds
        .iter()
        .filter(|(_, served)| *served != (true, true))
        .collect();
    assert!(
        wrong.is_empty(),
        "each fill publishes and each hit returns the fill's bytes: {wrong:?} of {}",
        rounds.len()
    );
    let lines = stage.lines.lock().unwrap().clone();
    let again = Line::Began {
        owner: 0,
        entry: Some(100),
        ended: Some(Ended::Stopped),
    };
    assert!(
        place(&lines, Line::Cleaned(0), "owners") < place(&lines, again, "owners"),
        "{lines:?}"
    );
    assert_eq!(
        stage.count(began(1)),
        1,
        "the sibling keeps its one incarnation: {lines:?}"
    );
    assert!(
        beside > told,
        "the sibling served fills and hits while owner 0 ended and started again: {told:?} to {beside:?}"
    );
}
