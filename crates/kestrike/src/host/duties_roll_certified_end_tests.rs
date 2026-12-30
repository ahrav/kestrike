//! The roll's certified end behind a lost try of the capture mutex. The turn that adopts a roll's acknowledged
//! certify raises the log's certified end to the end the store committed, under one try of the mutex on the owner
//! thread. Each case holds the mutex across that turn, one across the turn behind it as well, on which the tenure
//! resumes, and reads the log's certified end on the turns behind them.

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

/// When a case of [`certified_across_a_resume`] releases the roll's certify, which the lane holds from the seal
/// on, against the deadline's resume of the tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Released {
    /// One turn ahead of the deadline: the certify is adopted in `Sealed`, and the resume runs on the next turn
    /// with the certified end owed.
    Ahead,
    /// Behind the resume: the certify is adopted outside `Sealed`, by a roll that the resume rebuilt.
    Behind,
}

/// What a case of [`certified_across_a_resume`] read.
#[derive(Debug, PartialEq, Eq)]
struct Resumed {
    /// Why the tenure resumed.
    reason: Option<Resume>,
    /// The turn that resumed the tenure, counted from the turn that adopted the certify.
    resumed_behind: Option<i64>,
    /// The store's certified end and the log's ahead of the adopting turn.
    ahead: (Option<u64>, Option<u64>),
    /// The log's certified end behind each turn across which the case held the capture mutex.
    held: Vec<Option<u64>>,
    /// The store's certified end and the log's on the first turn with the mutex free, and whether
    /// `Storage::admits_prepare` refused no PUT there.
    next: Option<(Option<u64>, Option<u64>, bool)>,
}

/// A bound roll with a deadline of 400 rounds over a tenure whose one FILL's record is durable and uncertified.
/// The lane holds the certify's completion from the seal on, so the certify commits the certified end 24 in the
/// store and stays in flight, and the clock passes the deadline and resumes the tenure in place, which rebuilds
/// the roll. The case releases the completion as `released` names and holds the capture mutex across each turn
/// from the release until the certify is adopted and the tenure resumed, so the try of each of those turns to
/// raise the log's certified end finds the mutex held. It reads the first turn with the mutex free.
fn certified_across_a_resume(released: Released) -> Resumed {
    use crate::host::serve::loop_tests::ROUND_US;
    RESUMED.with(|cell| cell.set(None));
    let (mut adopted_at, mut resumed_at) = (None::<u32>, None::<u32>);
    let (mut ahead, mut held, mut next) = ((None, None), Vec::new(), None);
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let policy = Some(policy_every(NEVER));
        let duties = step_duties_on(&stage, stage.store.clone(), policy, 1 << 40);
        let deadline_us = 400 * ROUND_US;
        let mut duties = duties.rolling(Deadline::new(deadline_us).unwrap(), 0);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut filling: Filling<'_> = None;
        let (mut turn, mut filled, mut planted) = (0_u32, false, false);
        let (mut holding, mut freed, mut started) = (false, false, None::<u64>);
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
                let due = match released {
                    Released::Ahead => started.is_some_and(|at| now + ROUND_US >= at + deadline_us),
                    Released::Behind => !duties.roll_active(),
                };
                if holding && !freed && duties.roll_certifying() && due {
                    duties.lane.inline_mut().release_all();
                    freed = true;
                }
                let certifying = duties.roll_certifying();
                let resumed = RESUMED.with(Cell::get).is_some();
                let exit = match freed && (certifying || !resumed) {
                    true => {
                        if certifying {
                            ahead = (stored(&shared, session), logged(storage));
                        }
                        let exit = storage
                            .with_suffix(|_| duties.turn(owner, now))
                            .expect("the capture mutex");
                        held.push(logged(storage));
                        exit
                    }
                    false => {
                        let exit = duties.turn(owner, now);
                        if adopted_at.is_some() && next.is_none() {
                            let admitted = storage.admits_prepare(1, 1) == Ok(Ok(()));
                            next = Some((stored(&shared, session), logged(storage), admitted));
                        }
                        exit
                    }
                };
                if started.is_none() && duties.roll_active() {
                    started = Some(now);
                }
                if certifying && !duties.roll_certifying() {
                    adopted_at = Some(turn);
                }
                if !resumed && RESUMED.with(Cell::get).is_some() {
                    resumed_at = Some(turn);
                }
                exit.or(next.is_some().then_some(Exit::Stopped))
            },
        );
        served.exit
    });
    assert_eq!(exit, Exit::Stopped);
    Resumed {
        reason: RESUMED.with(Cell::get),
        resumed_behind: adopted_at
            .zip(resumed_at)
            .map(|(adopted, resumed)| i64::from(resumed) - i64::from(adopted)),
        ahead,
        held,
        next,
    }
}

/// The roll's certified end adopted behind a resume of the same tenure. The completion is released once the
/// clock resumed the tenure, and the turn that adopts it stands outside `Sealed`, under a roll that the resume
/// rebuilt: its try to raise the log's certified end finds the mutex held. On the next turn, with the mutex
/// free, the log's certified end stands at 24. `Storage::admits_prepare` refuses no PUT of the resumed tenure
/// there, as it refuses none while the log holds 23.
#[test]
fn a_roll_s_certified_end_adopted_behind_a_resume_under_the_held_mutex_reaches_the_log_on_the_next_turn()
 {
    let read = certified_across_a_resume(Released::Behind);
    assert_eq!(
        (read.reason, read.resumed_behind.map(|turns| turns < 0)),
        (Some(Resume::Deadline), Some(true)),
        "premise: the clock resumed the roll with its certify in flight, ahead of the certify's adoption"
    );
    assert_eq!(
        (read.ahead, read.held.as_slice()),
        ((Some(24), Some(23)), [Some(23)].as_slice()),
        "premise: the store holds the certified end 24, and the log holds 23 ahead of the adopting turn and \
         behind it"
    );
    assert_eq!(
        read.next,
        Some((Some(24), Some(24), true)),
        "on the turn behind the adoption the log's certified end stands at the store's, and \
         `Storage::admits_prepare` refuses no PUT there"
    );
}

/// The roll's certified end owed across a resume of the same tenure. The completion is released one turn ahead
/// of the deadline, so the certify is adopted in `Sealed` under the held mutex and the certified end 24 is owed.
/// The mutex stays held across the next turn, on which the clock passes the deadline and the resume rebuilds the
/// roll: the log's certified end stands at 23 behind both turns. On the turn behind the resume, with the mutex
/// free, the log's certified end stands at 24. A debt that the roll held would end with the roll the resume
/// replaced, and the log would keep 23.
#[test]
fn a_roll_s_certified_end_owed_when_a_resume_rebuilds_the_roll_reaches_the_log_on_the_turn_behind_the_resume()
 {
    let read = certified_across_a_resume(Released::Ahead);
    assert_eq!(
        (read.reason, read.resumed_behind),
        (Some(Resume::Deadline), Some(1)),
        "premise: the clock resumed the roll on the turn behind the certify's adoption"
    );
    assert_eq!(
        (read.ahead, read.held.as_slice()),
        ((Some(24), Some(23)), [Some(23), Some(23)].as_slice()),
        "premise: the store holds the certified end 24, and the log holds 23 ahead of the adopting turn, \
         behind it and behind the resume's turn"
    );
    assert_eq!(
        read.next.map(|(stored, logged, _)| (stored, logged)),
        Some((Some(24), Some(24))),
        "on the turn behind the resume the log's certified end stands at the store's"
    );
}
