use super::*;

const CEILING_US: u64 = 24 * VIEW_US;

#[test]
fn the_retry_behind_an_unspent_pass_that_follows_a_spent_one_holds_one_view_period_and_not_the_time_ceiling()
 {
    use crate::storage::device::sim::{Captured, Fault};
    use crate::storage::device::{DeviceStatus, Operation};
    let (starts, ends) = staged_fresh(fresh_store(), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(CEILING_US * 1_000));
        let (mut opened, mut kept) = (false, None);
        let (mut starts, mut ends) = (Vec::new(), Vec::new());
        let (failing, done) = (Cell::new(false), Cell::new(false));
        let (served, _) = crate::host::serve::tests::inline(|| {
            stage.serve_until(
                |rounds, _, stop| {
                    if failing.get() {
                        for event in &rounds.control.capture().events {
                            if let Captured::Submitted {
                                token,
                                operation: Operation::Write,
                                ..
                            } = *event
                            {
                                let status = Fault::Status(DeviceStatus::Kernel(-5));
                                let _ = rounds.control.try_fault(token, status);
                            }
                        }
                    }
                    rounds.control.clear_capture();
                    if done.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let was_idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                    let exit = duties.turn(owner, now);
                    if !opened {
                        if duties.open != Open::Opened {
                            return exit;
                        }
                        opened = true;
                    }
                    let quarantined = match &duties.possible {
                        super::super::Set::Here(possible) => Some(possible.quarantined().len()),
                        _ => None,
                    };
                    let capture = duties.capture.as_mut().unwrap();
                    match (was_idle, matches!(capture.pass, Pass::Idle)) {
                        (true, false) => {
                            starts.push((capture.serving_due, now));
                            if starts.len() == 2 {
                                let none = EngineBudget::new(0);
                                kept = Some(std::mem::replace(&mut capture.budget, none));
                            }
                        }
                        (false, true) => {
                            ends.push((now, capture.published, quarantined));
                            if let Some(budget) = kept.take() {
                                capture.budget = budget;
                            }
                        }
                        _ => {}
                    }
                    failing.set(ends.is_empty());
                    done.set(starts.len() == 3);
                    exit
                },
            )
        });
        assert_eq!(served.exit, Exit::Stopped);
        (starts, ends)
    });
    let (opened_at, spent_end) = (starts[0].1, ends[0]);
    assert_eq!(
        (starts[0].0, spent_end.1, spent_end.2),
        (true, 0, Some(1)),
        "premise: the pass at the open serves the owed publication and ends unpublished with its slot quarantined"
    );
    assert_eq!(
        starts[1],
        (true, opened_at + CEILING_US),
        "premise: the retry behind the spent pass waits for the time ceiling"
    );
    let (unspent_end, published, quarantined) = ends[1];
    assert_eq!(
        (published, quarantined),
        (0, Some(1)),
        "premise: the second pass ends unpublished ahead of a unit write, with no further slot quarantined"
    );
    let (serving, third) = starts[2];
    assert!(
        serving && unspent_end + VIEW_US <= third && third <= unspent_end + 2 * VIEW_US,
        "the retry behind the unspent pass starts one view period behind its end at {unspent_end}: {starts:?}"
    );
    assert!(
        third < starts[1].1 + CEILING_US,
        "and ahead of the turn the time ceiling is next due: {starts:?}"
    );
}
