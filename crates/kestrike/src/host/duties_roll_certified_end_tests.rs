//! The roll's certified end behind a lost try of the capture mutex. The turn that adopts a roll's acknowledged
//! certify raises the log's certified end to the end the store committed, under one try of the mutex on the owner
//! thread. The case holds the mutex across that turn and reads the log's certified end on the turns behind it.

use super::*;
use crate::host::duties::step_tests::{fill, settled_end, step_duties_on, tick_fills};
use crate::host::duties::tests::Filling;
use crate::host::serve::tests::content;

/// The certified end the store records for the suffix of `session`.
fn stored(store: &Shared, session: u64) -> Option<u64> {
    let last = shard_record(store).ancestry.as_slice().last().copied();
    last.filter(|last| last.session == session)
        .map(|last| last.certified)
}

/// The certified end the log holds, `None` where the read of the log is refused.
fn logged(
    storage: &crate::storage::Storage<crate::storage::test_platform::TestPlatform>,
) -> Option<u64> {
    storage.with_suffix(|log| log.recorded().certified).ok()
}

/// A bound roll over a tenure whose one FILL's record is durable and uncertified certifies the durable prefix. The
/// capture mutex is held across the turn that adopts the acknowledged certify, so that turn's try to raise the
/// log's certified end finds it held, and the store holds the certified end above the log's. On the next turn,
/// with the mutex free, the log's certified end stands at the store's, and the roll ends the tenure with
/// `Rerun::Planned`.
#[test]
fn a_roll_s_certified_end_that_lost_the_capture_mutex_at_its_adoption_reaches_the_log_on_the_next_turn()
 {
    let (mut held_at, mut lost) = (None::<u32>, 0_usize);
    let (mut behind, mut next) = (None, None);
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let policy = Some(policy_every(NEVER));
        let duties = step_duties_on(&stage, stage.store.clone(), policy, 1 << 40);
        let mut duties = duties.rolling(deadline(), 0);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling: Filling<'_> = None;
        let (mut turn, mut filled, mut planted) = (0_u32, false, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                assert!(turn < 20_000, "the roll stalled");
                let session = owner.tenure().get();
                tick_fills(storage, now);
                if duties.open() == crate::host::duties::Open::Opened && !filled {
                    let published = fill(owner, storage, &mut filling, (11, &content(11, 11)));
                    filled = published == Some(Ok(()));
                }
                if filled && !planted && settled_end(storage).is_some() {
                    planted = Trigger::Early.plant(&mut duties);
                }
                let adopts = duties.roll_certifying() && held_at.is_none();
                let exit = match adopts {
                    true => {
                        let ahead = (stored(&shared, session), logged(storage));
                        let before = storage.capture_lost();
                        let exit = storage
                            .with_suffix(|_| duties.turn(owner, now))
                            .expect("the capture mutex");
                        lost = storage.capture_lost() - before;
                        (held_at, behind) = (Some(turn), Some((ahead, logged(storage))));
                        exit
                    }
                    false => duties.turn(owner, now),
                };
                if held_at.is_some_and(|held| turn == held + 1) {
                    next = Some((stored(&shared, session), logged(storage)));
                }
                exit
            },
        );
        served.exit
    });
    let ((committed, ahead), held) = behind.expect("premise: the roll certified");
    assert_eq!(
        (committed, ahead, held),
        (Some(24), Some(23), Some(23)),
        "premise: the certify raised the store's certified end to 24, one FILL's block past the log's 23, and \
         the log holds 23 behind the adopting turn"
    );
    assert!(lost >= 1, "premise: the adopting turn lost a try: {lost}");
    let (stored, logged) = next.expect("the turn behind the adoption");
    assert_eq!(
        (logged, stored),
        (committed, committed),
        "on the turn behind the adoption the log's certified end stands at the store's"
    );
    assert_eq!(exit, Exit::Rerun(crate::host::Rerun::Planned));
}

/// The roll's certified end across a resume of the same tenure. The roll's deadline is 400 rounds. The lane holds
/// the certify's completion from the seal on, so the certify commits the certified end 24 in the store and stays
/// in flight until the clock passes the deadline and resumes the tenure in place, which rebuilds the roll. The
/// completion is then released, and the capture mutex is held across each turn until the certify is adopted: the
/// adopting turn stands outside `Sealed` and its try to raise the log's certified end finds the mutex held. On
/// the next turn, with the mutex free, the log's certified end stands at 24, and `Storage::admits_prepare` reads
/// room for a PUT of the resumed tenure.
#[test]
fn a_roll_s_certified_end_adopted_behind_a_resume_under_the_held_mutex_reaches_the_log_on_the_next_turn()
 {
    RESUMED.with(|cell| cell.set(None));
    let (mut held_at, mut behind, mut next) = (None::<u32>, None, None);
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let policy = Some(policy_every(NEVER));
        let duties = step_duties_on(&stage, stage.store.clone(), policy, 1 << 40);
        let deadline = Deadline::new(400 * crate::host::serve::loop_tests::ROUND_US).unwrap();
        let mut duties = duties.rolling(deadline, 0);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling: Filling<'_> = None;
        let (mut turn, mut filled, mut planted) = (0_u32, false, false);
        let (mut holding, mut released) = (false, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                assert!(turn < 20_000, "the roll stalled");
                let session = owner.tenure().get();
                tick_fills(storage, now);
                if duties.open() == crate::host::duties::Open::Opened && !filled {
                    let published = fill(owner, storage, &mut filling, (11, &content(11, 11)));
                    filled = published == Some(Ok(()));
                }
                if filled && !planted && settled_end(storage).is_some() {
                    planted = Trigger::Early.plant(&mut duties);
                }
                if duties.roll_sealed() && !holding {
                    duties.lane.inline_mut().hold();
                    holding = true;
                }
                if holding && !released && duties.roll_certifying() && !duties.roll_active() {
                    duties.lane.inline_mut().release_all();
                    released = true;
                }
                let exit = match released && duties.roll_certifying() {
                    true => {
                        let ahead = (stored(&shared, session), logged(storage));
                        let exit = storage
                            .with_suffix(|_| duties.turn(owner, now))
                            .expect("the capture mutex");
                        if !duties.roll_certifying() {
                            (held_at, behind) = (Some(turn), Some((ahead, logged(storage))));
                        }
                        exit
                    }
                    false => duties.turn(owner, now),
                };
                if held_at.is_some_and(|held| turn == held + 1) {
                    let admitted = storage.admits_prepare(1, 1) == Ok(Ok(()));
                    next = Some((stored(&shared, session), logged(storage), admitted));
                }
                exit.or(next.is_some().then_some(Exit::Stopped))
            },
        );
        served.exit
    });
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(
        RESUMED.with(Cell::get),
        Some(Resume::Deadline),
        "premise: the clock resumed the roll with its certify in flight"
    );
    let ((committed, ahead), held) =
        behind.expect("premise: the certify was adopted behind the resume");
    assert_eq!(
        (committed, ahead, held),
        (Some(24), Some(23), Some(23)),
        "premise: the store holds the certified end 24, and the log holds 23 ahead of the adopting turn and \
         behind it"
    );
    let next = next.expect("the turn behind the adoption");
    assert_eq!(
        next,
        (Some(24), Some(24), true),
        "on the turn behind the adoption the log's certified end stands at the store's, and the next PUT's \
         PREPARE reads room"
    );
}
