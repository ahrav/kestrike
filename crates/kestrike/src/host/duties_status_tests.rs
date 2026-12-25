use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::capture_tests::{capture_duties_under, policy_every, shard_record};
use super::tests::{TEST_VIEW_US as VIEW_US, periods, records};
use super::{Duties, Linked, Open, STATUS_US};
use crate::failover::records::{MAX_CHAIN, Suffix};
use crate::failover::report::{Observed, Phase, RecoveryStatus, VolumeEntry};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Event, State};
use crate::host::lane::Lane;
use crate::host::lane::tests::bounds;
use crate::host::link::{Inbound, Link, Message, Request, Run, Status, decode, encode_status};
use crate::host::serve::loop_tests::{ROUND_US, Stage, read_held, staged, staged_over};
use crate::host::serve::tests::warm_volume_certified;
use crate::host::{Exit, HostGate, Rerun};
use crate::net::Outcome as Fetched;
use crate::storage::checkpoint::SuffixDue;
use crate::storage::device::sim::Media;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{region, shard_store_with};

type LinkedDuties<'w> = Duties<'w, Shared, MemLog, TestPlatform>;

const PID: u32 = 42;

/// The run the duties' link is given: process [`PID`] at its test incarnation.
fn run() -> Run {
    crate::host::link::tests::run(PID)
}

fn leaked() -> &'static Link {
    Box::leak(Box::default())
}

fn linked<'w>(link: &'w Link) -> Linked<'w> {
    Linked {
        link,
        run: run(),
        status_us: VIEW_US,
        recovery: Some(RecoveryStatus::NO_ATTEMPT),
        ended: None,
    }
}

/// Duties with no link, no control plane and no capture policy.
fn unlinked_duties<'w>(stage: &Stage<'w>) -> LinkedDuties<'w> {
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records(),
        None,
        bounds(),
        periods(),
    )
}

fn linked_duties<'w>(stage: &Stage<'w>, link: &'w Link) -> LinkedDuties<'w> {
    unlinked_duties(stage).linked(linked(link))
}

fn received(status: &Status) -> Status {
    let mut bytes = vec![0; crate::host::link::STATUS_LEN];
    let len = encode_status(status, &mut bytes).unwrap();
    match decode(&bytes[..len]) {
        Ok(Message::Status(status)) => *status,
        other => panic!("a status decodes to a status: {other:?}"),
    }
}

#[test]
fn a_serving_status_carries_the_entry_the_owner_builds_over_the_duties_values() {
    use crate::failover::report::alarm_tests::{fired_on_entries, window_of};
    staged_over(warm_volume_certified(0), |mut stage| {
        let link = leaked();
        let mut duties = linked_duties(&stage, link);
        let published = RefCell::new(Vec::new());
        let before = Cell::new(None);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                let stepped = published
                    .borrow()
                    .iter()
                    .any(|(status, _, _): &(Status, _, u64)| {
                        status
                            .entry
                            .is_some_and(|entry| entry.publication_due.is_some())
                    });
                if stepped {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if before.get().is_none() {
                    before.set(Some(duties.observed()));
                }
                let exit = duties.turn(owner, now);
                if let Some(status) = link.status.take() {
                    let entry = owner.report_entry(now, &duties.observed());
                    published.borrow_mut().push((status, entry, now));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(duties.open(), Open::Opened);
        let published = published.into_inner();
        let (status, entry, _) = published.last().copied().unwrap();
        for pair in published.windows(2) {
            let (earlier, later) = (&pair[0], &pair[1]);
            if earlier.0.phase == later.0.phase {
                assert!(
                    later.2 >= earlier.2 + VIEW_US,
                    "one status a period: {} then {}",
                    earlier.2,
                    later.2
                );
            }
        }
        assert_eq!(status.phase, Phase::Serving);
        assert_eq!(
            (status.run(), status.shard),
            (run(), crate::storage::store_tests::shard())
        );
        assert_eq!(status.volume, records().holder.volume);
        assert!(status.tenure.is_some() && status.target.is_some());
        assert_eq!(status.entry, entry, "the status entry is the owner's entry");
        let entry: VolumeEntry = entry.unwrap();
        let wire = VolumeEntry::decode(&entry.encode().unwrap()).unwrap();
        assert_eq!(wire, entry);
        assert_eq!(received(&status), status);
        assert_eq!(
            entry.roll_due,
            Some(false),
            "a sampled step reads roll_due known clear"
        );
        assert_eq!(
            before.get().map(|observed: Observed| observed.roll_due),
            Some(None),
            "before any suffix step sampled it, roll_due reads unavailable"
        );
        assert_eq!(entry.roll_active, Some(false));
        assert_eq!(
            entry.publication_due,
            duties.suffix_due().map(|due| due.publication)
        );
        assert_eq!(entry.exit, None, "the exit field is the owner's tracker's");
        assert_eq!(entry.recovery.attempts, Some(0));
        assert_eq!(
            entry.captures,
            crate::failover::report::Captures {
                refused: None,
                abandoned: None,
                side_list: false,
            },
            "duties with no capture policy read the counts unavailable"
        );
        assert_eq!(entry.pressure.quarantine, duties.quarantine());
        assert!(
            matches!(
                duties.quarantine(),
                crate::failover::report::Gauge::Known { .. }
            ),
            "the opened tenure's set gives the gauge"
        );
        assert_eq!(
            before
                .get()
                .map(|observed: Observed| observed.publication_due),
            Some(None),
            "before the first step the owed publication reads unavailable"
        );
        assert_eq!(
            before.get().map(|observed: Observed| observed.roll_due),
            Some(None),
            "before the first step the roll flag reads unavailable"
        );
        let periods = published.len();
        assert!(periods >= 2, "one status per period: {periods}");
        // The host agent seals this entry with the status's phase and exit label. So sealed, it is an entry
        // `owner-stalled` reads: an owner's in phase `serving`, with a served count at its tenure. Held at one
        // count for a baseline report and the row's window it fires the row once, and one report earlier it
        // raises nothing.
        let sealed = VolumeEntry {
            phase: Some(status.phase),
            ended: status.ended,
            ..entry
        };
        let window = window_of("owner-stalled");
        let flat = vec![sealed; window + 1];
        assert_eq!(fired_on_entries("owner-stalled", &flat), 1);
        assert_eq!(fired_on_entries("owner-stalled", &flat[..window]), 0);
    });
}

#[test]
fn a_tenure_with_no_free_checkpoint_slot_publishes_roll_due_with_no_handoff() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let link = leaked();
        let mut duties = capture_duties_under(&stage, policy_every(1_000_000)).linked(linked(link));
        let last = Cell::new(None);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                let rolled = last
                    .get()
                    .and_then(|status: Status| status.entry)
                    .is_some_and(|entry| entry.roll_due == Some(true));
                if rolled {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if let Some(status) = link.status.take() {
                    last.set(Some(status));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(duties.roll_due());
        assert!(
            !duties.suffix_due().is_some_and(|due| due.handoff),
            "no suffix handoff signal"
        );
        assert!(duties.captures().refused >= Some(1));
        let status = last.get().unwrap();
        assert_eq!(status.phase, Phase::Serving, "the tenure keeps serving");
        assert_eq!(status.entry.unwrap().roll_due, Some(true));
        assert_eq!(
            status.entry.unwrap().captures,
            duties.captures(),
            "the capture counts"
        );
        assert_eq!(
            status.entry.unwrap().pressure.quarantine,
            duties.quarantine(),
            "the quarantine gauge"
        );
        assert_eq!(received(&status).entry.unwrap().roll_due, Some(true));
    });
}

/// A capture pass whose encode panicked ends the tenure on the turn that takes its terminal, and that turn
/// publishes the tenure's last status before it returns: with the cell held on every turn, the duties keep the
/// status of the exit turn for the caller.
#[test]
fn a_turn_that_ends_on_a_panicked_encode_publishes_the_last_status() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let link = leaked();
        let mut duties = capture_duties_under(&stage, policy_every(1_000_000)).linked(linked(link));
        // The parked pool runs the encode on this thread, where the planted panic is set.
        crate::storage::PARK_RECOVERY.with(|park| park.set(true));
        crate::storage::ENCODE_PANIC.with(|panic| panic.set(true));
        let (served, _) = stage.serve_until(
            |_, turn, stop| {
                if turn >= 20_000 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                owner.release_parked();
                let held = link.status.hold();
                let exit = duties.turn(owner, now);
                assert!(held.is_none(), "the held cell took no status");
                drop(held);
                exit
            },
        );
        crate::storage::ENCODE_PANIC.with(|panic| panic.set(false));
        crate::storage::PARK_RECOVERY.with(|park| park.set(false));
        assert_eq!(served.exit, Exit::Rerun(Rerun::Unwound));
        let last = duties
            .take_unpublished()
            .expect("the exit turn's status stays with the duties");
        assert_eq!(last.run(), run());
    });
}

/// FINAL-STATUS-KEPT for an exit the serving loop names while the duties return none. A lost device leaves the phase
/// at `Serving`, so the turn that first reads the loss ends the tenure inside a status period. That turn publishes
/// its status whatever the period, and with the cell held from the first status on, the duties keep it for the
/// caller.
#[test]
fn the_turn_that_reads_a_lost_device_publishes_the_last_status_inside_a_period() {
    for held in [false, true] {
        staged_over(warm_volume_certified(0), |mut stage| {
            let link = leaked();
            let mut duties = unlinked_duties(&stage).linked(Linked {
                status_us: STATUS_US,
                ..linked(link)
            });
            let registry = stage.registry.clone();
            let taken = RefCell::new(Vec::new());
            let turn = Cell::new(0);
            let mut gone = false;
            let (served, _) = stage.serve_until(
                |rounds, _, _| {
                    if !gone && !taken.borrow().is_empty() {
                        rounds.control.set_gone();
                        registry.borrow_mut().refuse =
                            Some(crate::storage::RefusalReason::DeviceGone);
                        gone = true;
                    }
                },
                |owner, now| {
                    let hold = (held && !taken.borrow().is_empty()).then(|| link.status.hold());
                    let exit = duties.turn(owner, now);
                    drop(hold);
                    if let Some(status) = link.status.take() {
                        taken.borrow_mut().push((now, status));
                    }
                    turn.set(now);
                    exit
                },
            );
            stage.registry.borrow_mut().refuse = None;
            assert_eq!(served.exit, Exit::Rerun(Rerun::ControllerEvent), "{held}");
            let (taken, ended_at) = (taken.into_inner(), turn.get());
            let first = taken[0].0;
            assert!(
                first < ended_at && ended_at < first + STATUS_US,
                "{held}: the loss ends the tenure inside the first status period: {first}, {ended_at}"
            );
            let last = match held {
                true => {
                    assert_eq!(taken.len(), 1, "the held cell took no later status");
                    duties
                        .take_unpublished()
                        .expect("the exit turn's status stays with the duties")
                }
                false => {
                    assert_eq!(duties.take_unpublished(), None, "the cell took it");
                    let (at, last) = taken.last().copied().unwrap();
                    assert_eq!(at, ended_at, "the exit turn published its status");
                    last
                }
            };
            assert_eq!((last.run(), last.phase), (run(), Phase::Serving), "{held}");
        });
    }
}

/// FINAL-STATUS-KEPT for a withdrawal the duties did not make: the caller withdraws the authority on a recorded
/// force detach before the duties' turn, so the serving loop ends the tenure with `Exit::Retire`, which parks, while
/// the duties return none. With the cell held on that turn the duties keep the withdrawn status, and the parked
/// status built from it carries the entry with the flip flag.
#[test]
fn a_cell_held_on_the_turn_a_force_detach_retires_keeps_the_withdrawn_status() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let link = leaked();
        let mut duties = linked_duties(&stage, link);
        let mut entered = false;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if !entered {
                    let exit = duties.turn(owner, now);
                    entered = (link.status.take()).is_some_and(|status| status.entry.is_some());
                    return exit;
                }
                owner.authority_event(Event::Withdraw(Cause::ForceDetach), now);
                let held = link.status.hold();
                let exit = duties.turn(owner, now);
                assert_eq!(
                    exit, None,
                    "the duties name no exit for the caller's withdrawal"
                );
                assert!(held.is_none(), "the held cell took no status");
                drop(held);
                exit
            },
        );
        assert!(matches!(served.exit, Exit::Retire(_)), "{:?}", served.exit);
        assert_eq!(link.status.take(), None);
        let last = duties
            .take_unpublished()
            .expect("the exit turn's status stays with the duties");
        assert_eq!(last.phase, Phase::Withdrawn);
        let entry = last.entry.expect("the withdrawn status carries the entry");
        assert_eq!((entry.serving, entry.flip), (Some(State::Withdrawn), true));
        let parked = last.parked(&served.exit);
        assert_eq!((parked.phase, parked.entry), (Phase::Parked, Some(entry)));
    });
}

#[test]
fn a_held_status_cell_leaves_the_turn_unblocked_and_the_next_period_writes() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let link = leaked();
        let mut duties = linked_duties(&stage, link);
        let turns = Cell::new(0);
        let (skipped, written) = (Cell::new(None), Cell::new(None));
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if written.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turns.set(turns.get() + 1);
                if turns.get() == 1 {
                    let held = link.status.hold();
                    let exit = duties.turn(owner, now);
                    assert!(held.is_none(), "the held cell took no status");
                    drop(held);
                    skipped.set(Some(now));
                    return exit;
                }
                let exit = duties.turn(owner, now);
                if written.get().is_none()
                    && let Some(status) = link.status.take()
                {
                    written.set(Some((now, status)));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (at, status) = written.get().unwrap();
        assert!(at > skipped.get().unwrap());
        assert_eq!(status.run(), run());
        assert_eq!(
            duties.take_unpublished(),
            None,
            "a turn with a successor keeps no status"
        );
    });
}

#[test]
fn a_queued_peer_raises_the_peer_event_on_the_next_turn_and_a_request_is_kept() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let link = leaked();
        let mut duties = linked_duties(&stage, link);
        let request = Request::new(&[9; 95]).unwrap();
        let (before, after) = (Cell::new(None), Cell::new(None));
        let turns = Cell::new(0);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if after.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turns.set(turns.get() + 1);
                if turns.get() == 3 {
                    before.set(Some(owner.withhold().peer_read_at()));
                    let read_at = Some(now.saturating_sub(1));
                    assert!(link.inbox.deliver(Inbound::Peer { read_at }));
                    assert!(link.inbox.deliver(Inbound::Request(request)));
                    let witness = crate::failover::detect::host::Revalidated {
                        shard: crate::storage::store_tests::shard(),
                        target: Target::of(&crate::failover::restart::tests::shard_record(1)),
                        until_us: now,
                    };
                    assert!(link.inbox.deliver(Inbound::Nominate(witness)));
                }
                let exit = duties.turn(owner, now);
                if turns.get() == 3 {
                    after.set(Some((now, owner.withhold().peer_read_at())));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(before.get(), Some(None));
        let (at, read_at) = after.get().unwrap();
        assert_eq!(read_at, Some(at - 1), "the turn applied the peer read time");
        assert_eq!(duties.take_request(), Some(request));
        assert_eq!(duties.take_request(), None);
        let mut left = 0;
        link.inbox.drain(|_| left += 1);
        assert_eq!(left, 0, "the turn drained the nomination");
    });
}

/// The turns [`readings`] records.
const TURNS: usize = 200;

/// The serving-clock readings each of a tenure's first duty turns takes, with whether the turn published a status.
/// `link` links the duties; the tenure, its duties' periods and its rounds are the same with and without it.
fn readings(link: Option<&'static Link>) -> Vec<(u32, bool)> {
    staged_over(warm_volume_certified(0), |mut stage| {
        let reads = Rc::clone(&stage.rounds.clock_reads);
        let mut duties = unlinked_duties(&stage);
        if let Some(link) = link {
            duties = duties.linked(linked(link));
        }
        let turns = RefCell::new(Vec::new());
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if turns.borrow().len() >= TURNS {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let before = reads.get();
                let exit = duties.turn(owner, now);
                let published = link.is_some_and(|link| link.status.take().is_some());
                turns.borrow_mut().push((reads.get() - before, published));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        turns.into_inner()
    })
}

/// The status costs the owner thread one serving-clock reading on a turn that publishes and none on a turn between
/// statuses: turn for turn, linked duties read the clock as often as the same duties with no link, plus once on each
/// turn that published. The one reading dates the status's ages and its entry, so both describe one instant.
#[test]
fn a_linked_turn_reads_the_serving_clock_once_for_a_status_and_never_between_statuses() {
    let (plain, linked) = (readings(None), readings(Some(leaked())));
    assert_eq!(plain.len(), linked.len());
    let published = linked.iter().filter(|(_, published)| *published).count();
    assert!(
        (3..TURNS / 2).contains(&published),
        "statuses a period apart: {published}"
    );
    for (turn, (plain, linked)) in plain.iter().zip(&linked).enumerate() {
        assert_eq!(
            linked.0,
            plain.0 + u32::from(linked.1),
            "turn {turn}, published {}",
            linked.1
        );
    }
}

/// The status's request counts carry the heartbeat's meaning: `completions` counts answered requests and `pending`
/// the device commands and the requests in flight. While the device holds a GET's read, the request is unanswered:
/// `completions` reads zero, though the owner handled the session's datagrams and the GET's, and `pending` counts
/// the request beside the commands the owner's table holds, which the owner's retained census gives at the same
/// turn. Once the client holds the complete object, `completions` reads one.
#[test]
fn a_status_counts_an_answered_request_once_and_a_held_one_in_flight() {
    staged(|mut stage| {
        let link = leaked();
        let mut duties = unlinked_duties(&stage).linked(Linked {
            status_us: 2 * ROUND_US,
            ..linked(link)
        });
        let control = stage.rounds.control.clone();
        let sent = Cell::new(None);
        let held = Cell::new(None::<(Status, u32)>);
        let fetched = Cell::new(false);
        let answered = Cell::new(None::<Status>);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                if held.get().is_none() {
                    let mut id = sent.get();
                    read_held(rounds, &mut id);
                    sent.set(id);
                    return;
                }
                rounds.frozen.set(false);
                if !fetched.get() {
                    let id = sent.get().expect("the GET was sent");
                    let outcome = rounds.fetched(id, &mut Vec::new());
                    fetched.set(outcome == Some(Fetched::Complete));
                }
                if answered.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let Some(status) = link.status.take() else {
                    return exit;
                };
                if held.get().is_none() {
                    if sent.get().is_some() && control.pending() > 0 {
                        held.set(Some((status, owner.report().retained.commands)));
                    }
                } else if fetched.get() && answered.get().is_none() {
                    answered.set(Some(status));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (held, commands) = held.get().expect("a status with the read at the device");
        assert_eq!(held.completions, 0, "no request is answered yet");
        assert_eq!(
            held.pending,
            u64::from(commands) + 1,
            "the commands the owner's table holds and the one GET"
        );
        let answered = answered
            .get()
            .expect("a status after the client's COMPLETE");
        assert_eq!(answered.completions, 1, "the one GET, answered once");
    });
}

/// What a churned tenure published: its exit, the entries of its statuses in order, and the duties' suffix signal on
/// the turn their roll flag first read set. `exiting` tells whether a planned exit ran after any turn, and `open` is
/// the open's state when the tenure ended. `published` counts the churn's FILLs the storage acknowledged, and
/// `refused` holds the refusals of the others. `captured` counts the Publishes of the duties' capture that
/// committed, zero for duties with no capture policy.
struct Churned {
    exit: Exit,
    entries: Vec<VolumeEntry>,
    raised_by: Option<crate::storage::checkpoint::SuffixDue>,
    exiting: bool,
    open: Open,
    published: u32,
    refused: Vec<crate::storage::FillPublishError>,
    captured: u64,
}

/// [`churned_over`] a fresh warm volume; `unnamed` writes the stored shard record with no standby before the tenure.
fn churned(
    policy: Option<crate::storage::CapturePolicy>,
    rolling: bool,
    unnamed: bool,
    limit: usize,
) -> Churned {
    let volume = warm_volume_certified(1);
    if unnamed {
        crate::failover::takeover::tests::designate(&volume.0, None);
    }
    churned_over(volume, policy, rolling, limit)
}

/// Runs a churned tenure over the store and media of `volume`, a same-host restart of the tenure before it, until
/// `limit` statuses carried an entry or the tenure ended. Once the open reached `Opened` or stopped, the owner FILLs
/// and INVALIDATEs on every turn, so the suffix reaches the tenure's handoff bound and then the capacity its settled
/// floor allows. `policy` is the duties' capture policy; `rolling` builds them through [`Duties::rolling`]. Every
/// status after the first that carries an entry carries one, so the entries are the statuses' whole history from the
/// first.
fn churned_over(
    volume: (Shared, crate::storage::device::sim::Media),
    policy: Option<crate::storage::CapturePolicy>,
    rolling: bool,
    limit: usize,
) -> Churned {
    use super::step_tests::{Churn, step_duties};
    staged_over(volume, |mut stage| {
        let link = leaked();
        let mut duties = step_duties(&stage, policy);
        if rolling {
            duties = duties.rolling(super::roll_tests::deadline());
        }
        let mut duties = duties.linked(linked(link));
        let storage = stage.storage;
        let mut churn = Churn::new();
        let mut entries = Vec::new();
        let mut raised_by = None;
        let mut exiting = false;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                exiting |= duties.roll_active();
                if duties.roll_due() && raised_by.is_none() {
                    raised_by = Some(duties.suffix_due());
                }
                if let Some(status) = link.status.take() {
                    assert!(
                        status.entry.is_some() || entries.is_empty(),
                        "a status after the first entry carries one"
                    );
                    entries.extend(status.entry);
                }
                if exit.is_some() {
                    return exit;
                }
                if entries.len() >= limit {
                    return Some(Exit::Stopped);
                }
                if matches!(duties.open(), Open::Opened | Open::Stopped) {
                    churn.step(owner, storage, now);
                }
                None
            },
        );
        Churned {
            exit: served.exit,
            entries,
            raised_by: raised_by.flatten(),
            exiting,
            open: duties.open(),
            published: churn.published,
            refused: churn.refused,
            captured: (duties.capture.as_ref()).map_or(0, |capture| capture.published),
        }
    })
}

/// `handoff-due`: the suffix's handoff bound raises the duties' roll flag, and the entry copies it as `roll_due`.
/// A tenure whose stored record names no standby cannot roll, so it keeps serving and every status from the bound on
/// reads the row's control value through the row's window, which fires the row once. The same tenure with its standby
/// named rolls at the bound, which its handoff signal raised: its sampled statuses read the clean value before the
/// bound and the control value from it, the roll ends the tenure `Rerun(Planned)` inside the window, and the row
/// stays silent.
#[test]
fn the_handoff_bound_gives_the_handoff_due_row_and_a_rolling_tenure_its_twin() {
    use crate::failover::report::alarm_tests::{controls, fired_on_entries, window_of};
    let window = window_of("handoff-due");
    let policy = || Some(super::capture_tests::policy_every(super::step_tests::NEVER));
    let Churned {
        exit,
        entries: stuck,
        raised_by,
        ..
    } = churned(policy(), true, true, 2 * window + 4);
    assert_eq!(exit, Exit::Stopped, "the unnamed tenure keeps serving");
    assert!(
        raised_by.is_some_and(|due| due.handoff),
        "the suffix's handoff signal raised roll_due: {raised_by:?}"
    );
    let raised = (stuck.iter()).position(|entry| entry.roll_due == Some(true));
    let raised = raised.expect("the handoff bound raises roll_due");
    assert!(
        stuck[raised..]
            .iter()
            .all(|entry| entry.roll_due == Some(true)),
        "roll_due stays raised with no standby: {stuck:?}"
    );
    assert!(stuck.len() - raised >= window, "{stuck:?}");
    let Churned {
        exit,
        entries: rolled,
        raised_by,
        ..
    } = churned(policy(), true, false, 2 * window + 4);
    assert_eq!(
        exit,
        Exit::Rerun(crate::host::Rerun::Planned),
        "the named tenure rolls"
    );
    assert!(
        raised_by.is_some_and(|due| due.handoff),
        "the suffix's handoff signal rolled the named tenure: {raised_by:?}"
    );
    let bound = (rolled.iter()).position(|entry| entry.roll_due == Some(true));
    let bound = bound.expect("a status of the named tenure reads roll_due raised");
    assert!(
        rolled[bound..]
            .iter()
            .all(|entry| entry.roll_due == Some(true)),
        "roll_due stays raised until the roll ends the tenure: {rolled:?}"
    );
    let sampled = (rolled.iter()).find(|entry| entry.roll_due.is_some());
    let twin = controls::Twin {
        fault: stuck.last().unwrap().roll_due,
        clean: sampled.unwrap().roll_due,
    };
    assert_eq!(twin, controls::handoff_due(), "handoff-due");
    assert_eq!(fired_on_entries("handoff-due", &stuck), 1, "{stuck:?}");
    assert_eq!(fired_on_entries("handoff-due", &rolled), 0, "{rolled:?}");
}

/// `publication-stuck`: once the suffix's reserved end reaches the capacity its settled floor allows, the duties'
/// suffix signal reads the publication due, and the entry copies it as `publication_due`. Duties with no capture
/// policy cannot publish, so every status from then on reads the row's control value through the row's window, which
/// fires the row once. The same churn under a capture policy publishes a checkpoint, which settles the publication:
/// the test asserts that the twin's capture committed a Publish in its run. A status reads the control value only
/// between the step that sampled the signal and that Publish, which this world's capture pass leaves no status, and
/// every status from the first clean one on reads the clean value, so the row stays silent.
/// [`a_settled_publish_clears_the_owed_publication_before_the_next_step_samples`] reads the same churn turn by turn.
#[test]
fn a_due_publication_no_capture_runs_gives_the_publication_stuck_row() {
    use crate::failover::report::alarm_tests::{controls, fired_on_entries, window_of};
    let window = window_of("publication-stuck");
    let limit = 2 * window + 4;
    let Churned {
        exit,
        entries: stuck,
        ..
    } = churned(None, false, false, limit);
    assert_eq!(exit, Exit::Stopped);
    let due = (stuck.iter()).position(|entry| entry.publication_due == Some(true));
    let due = due.expect("the churn reaches the publication capacity");
    assert!(
        stuck[due..]
            .iter()
            .all(|entry| entry.publication_due == Some(true)),
        "the publication stays due with no capture: {stuck:?}"
    );
    assert!(stuck.len() - due >= window, "{stuck:?}");
    let policy = super::capture_tests::policy_every(super::step_tests::NEVER);
    let Churned {
        exit,
        entries: published,
        captured,
        ..
    } = churned(Some(policy), false, false, limit);
    assert_eq!(exit, Exit::Stopped);
    assert!(
        captured > 0,
        "the twin's capture settled a Publish in its run: {published:?}"
    );
    let raised = (published.iter()).position(|entry| entry.publication_due == Some(true));
    let raised = raised.unwrap_or(0);
    let cleared =
        (published[raised..].iter()).position(|entry| entry.publication_due == Some(false));
    assert!(
        cleared.is_some(),
        "the capture's Publish clears the signal: {published:?}"
    );
    let cleared = raised + cleared.unwrap();
    assert!(
        published[cleared..]
            .iter()
            .all(|entry| entry.publication_due == Some(false)),
        "the signal stays clear after the Publish: {published:?}"
    );
    let twin = controls::Twin {
        fault: stuck.last().unwrap().publication_due,
        clean: published.last().unwrap().publication_due,
    };
    assert_eq!(twin, controls::publication_stuck(), "publication-stuck");
    assert_eq!(
        fired_on_entries("publication-stuck", &stuck),
        1,
        "{stuck:?}"
    );
    assert_eq!(
        fired_on_entries("publication-stuck", &published),
        0,
        "{published:?}"
    );
}

/// A settled Publish ends what the tenure owes. A capturing tenure churns until a suffix step samples the log's
/// publication signal, which sets the capture's flag, and its capture pass publishes. On every turn the entry the
/// owner builds over [`Duties::observed`] reads `publication_due` true only while the capture holds the publication
/// due: the turn on which the Publish settles reads it false, though the last step's sampled bit is from before the
/// Publish and the next step has not sampled the raised floor.
#[test]
fn a_settled_publish_clears_the_owed_publication_before_the_next_step_samples() {
    use super::step_tests::{Churn, NEVER, step_duties};
    let policy = super::capture_tests::policy_every(NEVER);
    let turns = staged_over(warm_volume_certified(1), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy));
        let storage = stage.storage;
        let mut churn = Churn::new();
        let mut turns = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().expect("a capture policy");
                let (owed, published) = (capture.publish_due, capture.published);
                let entry = owner.report_entry(now, &duties.observed());
                let reported = entry.and_then(|entry| entry.publication_due);
                turns.push((
                    owed,
                    published,
                    duties.due.map(|due| due.publication),
                    reported,
                ));
                if exit.is_some() {
                    return exit;
                }
                let settled = turns.iter().any(|turn| turn.0 && turn.1 == 0)
                    && published > 0
                    && duties.due.is_some_and(|due| !due.publication);
                if settled {
                    return Some(Exit::Stopped);
                }
                if matches!(duties.open(), Open::Opened | Open::Stopped) {
                    churn.step(owner, storage, now);
                }
                None
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        turns
    });
    let due = turns.iter().position(|turn| turn.0);
    let due = due.expect("a step samples the publication signal");
    let settled = turns[due..].iter().position(|turn| !turn.0);
    let settled = due + settled.expect("the capture's Publish settles");
    assert!(
        turns[settled].1 > 0,
        "a Publish committed: {:?}",
        turns[settled]
    );
    for (turn, (owed, _, sampled, reported)) in turns.iter().enumerate() {
        assert_eq!(
            *reported == Some(true),
            *owed,
            "turn {turn}, settled at {settled}, sampled {sampled:?}"
        );
    }
}

/// Why a tenure's suffix reservation refuses `Chain`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// The record's chain holds `MAX_CHAIN` suffixes.
    Cap,
    /// The record's required history fills the delta region, with the chain below its cap.
    Region,
}

/// The warm volume under a shard record that refuses the next tenure's suffix reservation. Beside the fixture's one
/// written suffix the record names, for [`Refused::Cap`], a one-block reservation of each of three later tenures, and
/// for [`Refused::Region`], one later tenure's reservation that ends at the region's bound over the cut. The later
/// tenures wrote no block.
fn refusing_volume(refused: Refused) -> (Shared, Media) {
    let (store, media) = warm_volume_certified(0);
    let record = shard_record(&store);
    let first = record.ancestry.as_slice()[0];
    let ends: Vec<u64> = match refused {
        Refused::Cap => (2..=MAX_CHAIN as u64).map(|at| first.start + at).collect(),
        Refused::Region => vec![record.cut + region()],
    };
    let mut chain = vec![first];
    for (at, end) in (1..).zip(ends) {
        let start = chain.last().unwrap().end;
        chain.push(Suffix {
            session: first.session + 2 * at,
            start,
            certified: start,
            end,
        });
    }
    let named = record.checkpoint.expect("the warm record names one");
    let store = shard_store_with(named, false, record.attempts, (record.cut, &chain));
    (store, media)
}

/// What a tenure over a [`refusing_volume`] published: its exit, the entries of its statuses in order, each under its
/// status's phase and exit label as the host agent seals it, whether its open settled with the log closed, the
/// Publishes of its capture that committed, and at its end its open state, whether the log was open and how many
/// suffixes the stored record named.
struct Owing {
    exit: Exit,
    entries: Vec<VolumeEntry>,
    closed: bool,
    published: u64,
    ended: (Open, bool, usize),
}

/// Serves a tenure of duties under `policy` over [`refusing_volume`] until `limit` statuses carried an entry or the
/// tenure ended. The tenure serves no request, and a capture pass's helpers run on the test thread, so the pass
/// takes the same turns in every run.
fn owing(refused: Refused, policy: Option<crate::storage::CapturePolicy>, limit: usize) -> Owing {
    let volume = refusing_volume(refused);
    let serve = || {
        staged_over(volume, |mut stage| {
            let link = leaked();
            let duties = super::step_tests::step_duties(&stage, policy);
            let mut duties = duties.linked(linked(link));
            let (storage, store) = (stage.storage, stage.store.clone());
            let mut entries = Vec::new();
            let mut closed = false;
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    let exit = duties.turn(owner, now);
                    closed |= duties.open_again;
                    if let Some(status) = link.status.take() {
                        // A status with no entry behind the first collected entry would join two runs of reports
                        // into one window, so the case fails on one.
                        assert!(
                            status.entry.is_some() || entries.is_empty(),
                            "a published status with no entry behind the first entry"
                        );
                        // The host agent seals a status's entry, one of the status's tenure, volume and shard, under
                        // the status's phase and exit label (`Agent::seal`).
                        entries.extend(status.entry.map(|entry| {
                            assert_eq!(
                                (entry.tenure, entry.volume, entry.shard),
                                (status.tenure, status.volume, status.shard),
                                "the entry is its status's"
                            );
                            VolumeEntry {
                                phase: Some(status.phase),
                                ended: status.ended,
                                ..entry
                            }
                        }));
                    }
                    if exit.is_some() {
                        return exit;
                    }
                    (entries.len() >= limit).then_some(Exit::Stopped)
                },
            );
            let open = storage.with_suffix(|log| log.is_open()) == Ok(true);
            Owing {
                exit: served.exit,
                entries,
                closed,
                published: (duties.capture.as_ref()).map_or(0, |capture| capture.published),
                ended: (
                    duties.open(),
                    open,
                    shard_record(&store).ancestry.as_slice().len(),
                ),
            }
        })
    };
    crate::host::serve::tests::inline(serve)
}

/// The serving plateau the sealed `entries` of an [`owing`] tenure hold, read from what each status sampled: every
/// entry reads phase `serving` with no exit label, the owner's role, one tenure and a served count of zero. The
/// tenure serves no request, so the count stays at zero, and the entries are a baseline and at least the window of
/// `owner-stalled` of flat reports.
fn plateau(entries: &[VolumeEntry]) {
    use crate::failover::report::RecordedRole;
    use crate::failover::report::alarm_tests::window_of;
    let first = entries.first().expect("a sealed entry");
    assert!(first.tenure.is_some(), "{first:?}");
    for entry in entries {
        let sampled = (entry.phase, entry.ended, entry.role);
        let serving = (Some(Phase::Serving), None, Some(RecordedRole::Owner));
        assert_eq!(sampled, serving, "{entry:?}");
        let counted = (entry.tenure, entry.served);
        assert_eq!(counted, (first.tenure, Some(0)), "{entry:?}");
    }
    assert!(entries.len() > window_of("owner-stalled"), "{entries:?}");
}

/// Every firing over `entries` of the shipped report rows that read an entry signal on a window of reports, one id
/// a firing, sorted. `store-unknown-rate`, the one such row whose window is a time and not a count of reports, reads
/// the gain of `entries.store.unknown`, and every entry reads that count the same.
fn fired_rows(entries: &[VolumeEntry]) -> Vec<String> {
    use crate::failover::report::alarm_tests::{entry_rows, fired_on_entries};
    let (counted, timed) = entry_rows();
    let mut fired = Vec::new();
    for id in &counted {
        fired.extend(std::iter::repeat_n(
            id.clone(),
            fired_on_entries(id, entries),
        ));
    }
    for row in ["publication-stuck", "chain-at-cap", "owner-stalled"] {
        assert!(counted.iter().any(|id| id == row), "{row} is judged");
    }
    let timed: Vec<(&str, &str)> = (timed.iter())
        .map(|(id, signal)| (id.as_str(), signal.as_str()))
        .collect();
    assert_eq!(timed, [("store-unknown-rate", "entries.store.unknown")]);
    let unknown = entries[0].store.unknown;
    assert!(unknown.is_some(), "a store count on the first entry");
    for entry in entries {
        assert_eq!(entry.store.unknown, unknown, "{entry:?}");
    }
    fired.sort_unstable();
    fired
}

/// `publication-stuck` after a suffix reservation refused for `refused`. A capturing tenure whose reservation
/// refuses `Chain` settles its open with the log closed and owes the Publish that reopens it. While every capture
/// start is refused, every status reads the row's control value, from the first one on and with the suffix backlog
/// unavailable, so the row fires once inside its window; `chain-at-cap` fires beside it only at the cap. The same
/// tenure under a policy whose starts run publishes, reserves its suffix and opens the log inside the window: its
/// statuses from the open log on read the clean value and the row stays silent. Each tenure's entries hold the
/// serving [`plateau`], so `owner-stalled` fires once on both, and each tenure's firings are compared whole.
fn a_held_publication_fires_the_row_and_a_committed_one_is_its_twin(refused: Refused) {
    use super::capture_tests::policy_bounded;
    use super::step_tests::NEVER;
    use crate::failover::report::Gauge;
    use crate::failover::report::alarm_tests::{controls, fired_on_entries, window_of};
    let window = window_of("publication-stuck");
    // Twice the window of `publication-stuck`, and no fewer entries than a baseline and the window of
    // `owner-stalled`.
    let limit = (2 * window + 4).max(window_of("owner-stalled") + 1);
    let full = |entry: &VolumeEntry| entry.pressure.ancestry == Gauge::known(4, 4);
    let (held, committed): (&[&str], &[&str]) = match refused {
        Refused::Cap => (
            &["chain-at-cap", "owner-stalled", "publication-stuck"],
            &["chain-at-cap", "owner-stalled"],
        ),
        Refused::Region => (&["owner-stalled", "publication-stuck"], &["owner-stalled"]),
    };
    // The storage holds more slots than the policy's bound admits, so every capture start is refused.
    let stuck = owing(refused, Some(policy_bounded(NEVER, 1)), limit);
    let entries = &stuck.entries;
    assert_eq!(stuck.exit, Exit::Stopped, "{refused:?}");
    assert!(stuck.closed, "{refused:?}: the open settled closed");
    assert_eq!(entries.len(), limit, "{refused:?}");
    plateau(entries);
    assert_eq!(fired_rows(entries), held, "{refused:?}: {entries:?}");
    for entry in entries {
        assert_eq!(entry.publication_due, Some(true), "{refused:?}: {entry:?}");
        assert_eq!(entry.suffix.blocks, Gauge::Unavailable, "{refused:?}");
        assert_eq!(
            full(entry),
            refused == Refused::Cap,
            "{refused:?}: {entry:?}"
        );
    }
    let refusals = entries.last().unwrap().captures.refused;
    assert!(refusals >= Some(window as u64), "{refused:?}: {refusals:?}");
    assert_eq!(
        (stuck.published, stuck.ended.0, stuck.ended.1),
        (0, Open::Opened, false),
        "{refused:?}"
    );

    let commits = owing(refused, Some(policy_every(NEVER)), limit);
    let entries = &commits.entries;
    assert_eq!(commits.exit, Exit::Stopped, "{refused:?}");
    assert!(commits.closed, "{refused:?}: the open settled closed");
    assert!(commits.published >= 1, "{refused:?}: the Publish commits");
    assert_eq!(
        commits.ended,
        (Open::Opened, true, 1),
        "{refused:?}: the open, the log and the chain"
    );
    let opened = (entries.iter()).position(|entry| entry.suffix.blocks != Gauge::Unavailable);
    let opened = opened.expect("a status of the open log");
    assert!(opened < window, "{refused:?}: {entries:?}");
    for entry in &entries[opened..] {
        assert_eq!(entry.publication_due, Some(false), "{refused:?}: {entry:?}");
    }
    let twin = controls::Twin {
        fault: stuck.entries.last().unwrap().publication_due,
        clean: entries.last().unwrap().publication_due,
    };
    assert_eq!(twin, controls::publication_stuck(), "{refused:?}");
    // At the cap the full chain is reported on the statuses ahead of the open log alone, so `chain-at-cap` has
    // fired by then; the whole list below holds it to that one firing.
    if refused == Refused::Cap {
        let ahead = fired_on_entries("chain-at-cap", &entries[..opened]);
        assert_eq!(ahead, 1, "{refused:?}: {entries:?}");
    }
    plateau(entries);
    assert_eq!(fired_rows(entries), committed, "{refused:?}: {entries:?}");
}

/// A chain at its cap refuses the reservation: `chain-at-cap` and `owner-stalled` fire once each on both tenures,
/// and `publication-stuck` once while the owed Publish is held.
#[test]
fn a_held_publication_at_a_chain_at_its_cap_gives_the_publication_stuck_row() {
    a_held_publication_fires_the_row_and_a_committed_one_is_its_twin(Refused::Cap);
}

/// A required history that fills the delta region refuses the reservation with the chain below its cap:
/// `chain-at-cap` stays silent, `owner-stalled` fires once on both tenures, and `publication-stuck` once while the
/// owed Publish is held.
#[test]
fn a_held_publication_at_a_full_delta_region_gives_the_publication_stuck_row() {
    a_held_publication_fires_the_row_and_a_committed_one_is_its_twin(Refused::Region);
}

/// The `publication_due` a tenure's entry reads in each of `states`: whether the capture holds a publication due,
/// which duties with no capture policy cannot, and the signal the last suffix step left. Serves duties under
/// `policy` until their open settled and the lane is idle, then sets each state and builds the owner's entry over
/// [`Duties::observed`].
fn reported(
    policy: Option<crate::storage::CapturePolicy>,
    states: &[(bool, Option<SuffixDue>)],
) -> Vec<Option<bool>> {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = super::step_tests::step_duties(&stage, policy);
        let mut read = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                if exit.is_some() || duties.open != Open::Opened || duties.lane.outstanding() != 0 {
                    return exit;
                }
                for (owed, due) in states {
                    duties.due = *due;
                    match duties.capture.as_mut() {
                        Some(capture) => capture.publish_due = *owed,
                        None => assert!(!owed, "duties with no capture policy hold no flag"),
                    }
                    let entry = owner.report_entry(now, &duties.observed());
                    read.push(entry.expect("the viewed volume's entry").publication_due);
                }
                Some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        read
    })
}

/// The entry's `publication_due` reads the publication the tenure owes. While the capture holds a publication due,
/// it reads true whatever the last suffix step sampled: no signal, a signal with the publication bit clear, as the
/// closed log of a refused reservation gives, or one with the handoff bit alone. While the capture holds none, and
/// for duties with no capture policy, it reads the publication bit of the last step's signal, where that bit differs
/// from the handoff bit, and unavailable when the last step sampled no signal.
#[test]
fn the_entry_reads_a_publication_the_capture_owes_or_the_last_step_sampled() {
    use super::step_tests::NEVER;
    let sampled = |handoff, publication| {
        Some(SuffixDue {
            handoff,
            publication,
        })
    };
    let signals = [
        None,
        sampled(true, false),
        sampled(false, true),
        sampled(false, false),
    ];
    let bits = [None, Some(false), Some(true), Some(false)];
    let unowed: Vec<_> = signals.iter().map(|due| (false, *due)).collect();
    let owed: Vec<_> = signals.iter().map(|due| (true, *due)).collect();
    assert_eq!(reported(None, &unowed), bits, "no capture policy");
    let capturing = || Some(policy_every(NEVER));
    assert_eq!(
        reported(capturing(), &unowed),
        bits,
        "a capture that holds no publication due"
    );
    assert_eq!(
        reported(capturing(), &owed),
        [Some(true); 4],
        "a capture that holds a publication due"
    );
}

/// An owner with no capture policy cannot publish, so a chain at its cap stops its open: no suffix step runs, every
/// status reads `publication_due` and `roll_due` unavailable, and `publication-stuck` stays silent through twice its
/// window. The tenure keeps serving and serves no request, so its entries hold the serving [`plateau`].
/// `chain-at-cap` and `owner-stalled` fire once each and are the two rows that report the tenure: every other row
/// of the shipped catalog that reads an entry signal on a window of reports stays silent over these statuses.
#[test]
fn an_owner_with_no_capture_policy_at_a_chain_at_its_cap_fires_chain_at_cap_and_owner_stalled() {
    use crate::failover::report::alarm_tests::window_of;
    // Twice the window of `publication-stuck`, and no fewer entries than a baseline and the window of
    // `owner-stalled`.
    let limit = (2 * window_of("publication-stuck") + 4).max(window_of("owner-stalled") + 1);
    let stopped = owing(Refused::Cap, None, limit);
    let entries = &stopped.entries;
    assert_eq!(stopped.exit, Exit::Stopped);
    assert_eq!(stopped.ended, (Open::Stopped, false, MAX_CHAIN));
    assert!(
        !stopped.closed,
        "the open stopped; it did not settle closed"
    );
    assert_eq!(entries.len(), limit);
    for entry in entries {
        let flags = (entry.publication_due, entry.roll_due);
        assert_eq!(flags, (None, None), "{entry:?}");
    }
    plateau(entries);
    assert_eq!(fired_rows(entries), ["chain-at-cap", "owner-stalled"]);
}

/// The roll and publication flags of `entry`, in the order `roll_due`, `roll_active`, `publication_due`.
fn roll_flags(entry: &VolumeEntry) -> (Option<bool>, Option<bool>, Option<bool>) {
    (entry.roll_due, entry.roll_active, entry.publication_due)
}

/// The deploy gate's first tick of a wave over color A in its table world, with the gate and the world. Host 1, the
/// color's one host, stands by for shard 3, and the entry of that shard's owner reads `flags` as [`roll_flags`]
/// orders them.
fn standby_wave(
    flags: (Option<bool>, Option<bool>, Option<bool>),
) -> (
    crate::failover::rollout::Gate,
    crate::failover::rollout::tests::World,
    crate::failover::rollout::TickOutcome,
) {
    use crate::failover::rollout::tests::{A, NEW, gate, release, solo, start, tick};
    let mut world = solo();
    let entry = world.entry(3);
    (entry.roll_due, entry.roll_active, entry.publication_due) = flags;
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    (gate, world, first)
}

/// Rolling duties with no capture policy end no bound by themselves. Over a record that names a standby, the
/// suffix's handoff bound raises their `roll_due` as it does under a capture policy, and ROLL-START then starts no
/// roll: the tenure keeps serving, every status from the bound on reads `roll_due` raised and `roll_active` clear,
/// and `handoff-due` fires once. A deploy gate whose report of that owner reads those flags refuses the restart of
/// the standby's host `Roll` on every tick, past its progress bound; with `roll_due` alone read clear it admits the
/// host's first shard on the first tick. The same churn under a capture policy rolls at the bound, so the stall
/// belongs to the missing policy and not to the churn.
#[test]
fn rolling_duties_with_no_capture_policy_start_no_roll_at_their_bound_and_hold_their_standby_s_restart()
 {
    use crate::failover::report::alarm_tests::{fired_on_entries, window_of};
    use crate::failover::rollout::tests::{admitted_pairs, bounds, tick};
    use crate::failover::rollout::{Reason, State as Zone};
    let window = window_of("handoff-due");
    let limit = 2 * window + 4;
    let Churned {
        exit,
        entries: stuck,
        raised_by,
        exiting,
        ..
    } = churned(None, true, false, limit);
    assert!(!exiting, "no roll starts with no capture policy");
    assert_eq!(
        exit,
        Exit::Stopped,
        "the tenure serves until the fixture stops it"
    );
    assert!(
        raised_by.is_some_and(|due| due.handoff),
        "the suffix's handoff signal raised roll_due: {raised_by:?}"
    );
    let raised = (stuck.iter()).position(|entry| entry.roll_due == Some(true));
    let raised = raised.expect("a status reads roll_due raised");
    assert!(stuck.len() - raised >= window, "{stuck:?}");
    for entry in &stuck[raised..] {
        assert_eq!(
            (entry.roll_due, entry.roll_active, entry.serving),
            (Some(true), Some(false), Some(State::Serving)),
            "the tenure serves at its bound and reports the roll due and none active: {stuck:?}"
        );
    }
    assert_eq!(fired_on_entries("handoff-due", &stuck), 1, "{stuck:?}");

    let due = roll_flags(stuck.last().unwrap());
    let (mut gate, mut world, first) = standby_wave(due);
    assert_eq!(
        (first.state, first.reason, admitted_pairs(&first)),
        (Zone::Held, Some(Reason::Roll), vec![]),
        "the gate holds the standby's host on the owner's roll_due"
    );
    let step_us = bounds().progress_us() / 4;
    for ticks in 1..=8 {
        world.later(step_us);
        let again = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (again.state, again.reason, admitted_pairs(&again)),
            (Zone::Held, Some(Reason::Roll), vec![]),
            "the hold stands {ticks} quarters of the progress bound later"
        );
    }
    let (_, _, clear) = standby_wave((Some(false), due.1, due.2));
    assert_eq!(
        admitted_pairs(&clear),
        [(1, 1)],
        "the same report with roll_due clear admits the standby's host"
    );

    let policy = super::capture_tests::policy_every(super::step_tests::NEVER);
    let rolled = churned(Some(policy), true, false, limit);
    assert!(
        rolled.raised_by.is_some_and(|due| due.handoff),
        "the same bound raised roll_due under a capture policy: {:?}",
        rolled.raised_by
    );
    assert_eq!(
        rolled.exit,
        Exit::Rerun(Rerun::Planned),
        "the same churn under a capture policy rolls"
    );
}

/// A same-host restart of rolling duties with no capture policy lowers `roll_due` and leaves the bound. The first
/// tenure stops at its handoff bound with the flag raised. The second runs over the same store and media, again with
/// no capture policy: the capacity over the record's unmoved floor refuses its suffix reservation and its open
/// stops, so no suffix step samples the signals. Every status of the second tenure reads `roll_due` and
/// `publication_due` unavailable while the tenure serves, and the storage refuses every FILL `History` and
/// acknowledges none. A deploy gate whose report of that owner reads those flags admits the restart of the standby's
/// host. The third tenure holds a capture policy: its Publish raises the floor, the storage acknowledges the same
/// churn's FILLs again, and the tenure rolls at its own bound.
#[test]
fn a_restart_at_the_bound_with_no_capture_policy_reads_roll_due_unavailable_and_acknowledges_no_fill()
 {
    use crate::failover::report::alarm_tests::window_of;
    use crate::failover::rollout::tests::admitted_pairs;
    use crate::storage::FillPublishError;
    let limit = 2 * window_of("handoff-due") + 4;
    let volume = warm_volume_certified(1);
    let restarted =
        |policy| churned_over((volume.0.clone(), volume.1.clone()), policy, true, limit);

    let first = restarted(None);
    assert_eq!(first.exit, Exit::Stopped);
    assert_eq!(
        first.entries.last().map(|entry| entry.roll_due),
        Some(Some(true)),
        "the first tenure stops at its bound with roll_due raised: {:?}",
        first.entries
    );
    assert!(first.published > 0, "the first tenure acknowledged FILLs");

    let second = restarted(None);
    assert_eq!(second.exit, Exit::Stopped);
    assert_eq!(
        second.open,
        Open::Stopped,
        "the refused reservation stops the open of duties with no capture policy"
    );
    assert_eq!(second.entries.len(), limit);
    for entry in &second.entries {
        assert_eq!(
            (roll_flags(entry), entry.serving),
            ((None, Some(false), None), Some(State::Serving)),
            "the restarted tenure serves with roll_due and publication_due unavailable: {:?}",
            second.entries
        );
    }
    assert_eq!(
        second.published, 0,
        "the bound stands: no FILL is acknowledged"
    );
    assert!(
        !second.refused.is_empty()
            && (second.refused.iter()).all(|refused| *refused == FillPublishError::History),
        "the storage refuses each FILL History: {:?}",
        second.refused
    );
    let (_, _, freed) = standby_wave(roll_flags(second.entries.last().unwrap()));
    assert_eq!(
        admitted_pairs(&freed),
        [(1, 1)],
        "the gate admits the standby's host once the owner's flag reads unavailable"
    );

    let policy = super::capture_tests::policy_every(super::step_tests::NEVER);
    let third = restarted(Some(policy));
    assert!(
        third.published > 0,
        "a Publish under a capture policy moves the bound, and FILLs are acknowledged again"
    );
    assert_eq!(
        third.exit,
        Exit::Rerun(Rerun::Planned),
        "the capturing tenure rolls at its own bound"
    );
}
