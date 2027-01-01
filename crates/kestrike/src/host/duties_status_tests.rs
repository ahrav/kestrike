use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::capture_tests::{capture_duties_under, policy_every, shard_record};
use super::tests::{TEST_VIEW_US as VIEW_US, periods, records};
use super::{Duties, Linked, Open, STATUS_US};
use crate::failover::records::{MAX_CHAIN, Suffix};
use crate::failover::report::{Ended, Observed, Phase, RecoveryStatus, VolumeEntry, Withdrawal};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Event, State};
use crate::host::agent::tests::healthy_behind;
use crate::host::lane::Lane;
use crate::host::lane::tests::bounds;
use crate::host::link::{Inbound, Link, Message, Request, Run, Status, decode, encode_status};
use crate::host::serve::loop_tests::{
    ROUND_US, Rounds, Stage, read_held, refusing_two_gets, staged, staged_over,
};
use crate::host::serve::tests::warm_volume_certified;
use crate::host::{Exit, HostGate, Rerun};
use crate::net::{Outcome as Fetched, SessionState, UploadOutcome};
use crate::storage::checkpoint::SuffixDue;
use crate::storage::device::sim::{Fault, HeldCommand, Media, SimControl};
use crate::storage::device::{Operation, RefusalReason, SubmitRefusal};
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, object_key, region, shard_store_with};
use crate::storage::{CacheVersion, CommandToken, DeviceStatus, VolumeReport};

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
fn a_serving_tenure_s_status_states_the_gets_it_refused_ahead_of_its_end() {
    use crate::failover::report::GetRefusals;
    staged_over(warm_volume_certified(0), |mut stage| {
        let link = leaked();
        let mut duties = linked_duties(&stage, link);
        let stated: RefCell<Vec<(Phase, GetRefusals)>> = RefCell::default();
        let refused = |peer| GetRefusals {
            busy: Some(0),
            peer: Some(peer),
            table: Some(0),
            reads: Some(0),
            deadline: Some(0),
            followers: Some(0),
        };
        let both = (Phase::Serving, refused(2));
        let (served, record) = stage.serve_until(
            refusing_two_gets(|| stated.borrow().contains(&both)),
            |owner, now| {
                let exit = duties.turn(owner, now);
                if let Some(status) = link.status.take().map(|status| received(&status))
                    && let Some(entry) = status.entry
                {
                    let mut stated = stated.borrow_mut();
                    stated.push((status.phase, entry.get_refusals));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let stated = stated.into_inner();
        assert_eq!(
            stated.first().map(|(_, first)| *first),
            Some(refused(0)),
            "a tenure's counts start at 0"
        );
        assert!(
            record.contains(" busy 0 peer 2 table 0 reads 0 deadline 0 followers 0 "),
            "the tenure's last line states the same counts: {record}"
        );
    });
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

/// The rounds the device has held its commands when the clock steps: four status periods, so one status turn
/// noted them, a later one whose pick proved the queue empty knew them sent, and a third dated them.
const SEEN_ROUNDS: u64 = 4 * VIEW_US / ROUND_US;
/// Thirty seconds of the turn clock, written out.
const THIRTY_S: u64 = 30_000_000;

/// The token of a read that the simulated device holds and has not executed.
fn held_read(control: &SimControl) -> Option<CommandToken> {
    let read = |held: &HeldCommand| held.operation == Operation::Read && !held.moved;
    control.held().into_iter().find(read).map(|held| held.token)
}

/// What one tenure of [`unanswered_tenure`] left.
struct UnansweredTenure {
    /// Each entry the duties published in a status, in order.
    entries: Vec<VolumeEntry>,
    /// How many of them stand ahead of the clock's step.
    ahead: usize,
    /// The place among them of the entry that the turn of the clock's step published, where that turn published
    /// one: a case that reads the first entry behind the step as that turn's requires it to equal `ahead`.
    at_step: Option<usize>,
    /// The operations of the commands the device dropped.
    dropped: Vec<Operation>,
    /// The store, the media and the registry the tenure ran over, which a restart takes.
    volume: (Shared, Media),
    registry: crate::storage::gate_fixture::Control,
}

impl UnansweredTenure {
    fn counts(&self) -> Vec<Option<u32>> {
        (self.entries.iter())
            .map(|entry| entry.unanswered)
            .collect()
    }
}

/// One tenure whose duties capture, over the simulated device. Its client sends GET 1. Where `held`, the device
/// drops the read command of that GET and the first write command it is handed, so it answers neither; every other
/// command it answers in the round behind its submit. [`SEEN_ROUNDS`] behind the drops, or behind the GET's
/// answer, the clock steps 30 s, and the tenure stops at the first entry behind the step. The stop's drain waits
/// five rounds for the device and no longer, so a tenure whose device holds two commands ends with them held.
/// The tenure serves inside [`inline`](crate::host::serve::tests::inline), so the capture's encode, whose write
/// the held arm waits for, runs on this thread and needs no pool thread of its own.
fn unanswered_tenure(held: bool) -> UnansweredTenure {
    crate::host::serve::tests::inline(|| {
        staged_over(warm_volume_certified(0), |mut stage| {
            stage.patience = 5 * ROUND_US;
            let link = leaked();
            let mut duties =
                capture_duties_under(&stage, policy_every(1_000_000)).linked(linked(link));
            let entries = RefCell::new(Vec::new());
            let (stepped, at_step) = (Cell::new(false), Cell::new(None));
            let (mut sent, mut settled, mut ahead) = (None, None, None);
            let mut dropped = Vec::new();
            let (served, _) = stage.serve_until(
                |rounds, turn, stop| {
                    if sent.is_none() && rounds.client.borrow().state() == SessionState::Active {
                        sent = Some(rounds.get(1));
                    }
                    let Some(get) = sent else { return };
                    for command in rounds.control.held() {
                        let wanted =
                            held && !command.moved && !dropped.contains(&command.operation);
                        let fault = Fault::DropCommand;
                        if wanted && rounds.control.try_fault(command.token, fault).is_ok() {
                            dropped.push(command.operation);
                        }
                    }
                    let ready = match held {
                        true => dropped.len() == 2,
                        false => rounds.fetched(get, &mut Vec::new()) == Some(Fetched::Complete),
                    };
                    if ready && settled.is_none() {
                        settled = Some(turn);
                    }
                    if settled.is_some_and(|at| turn == at + SEEN_ROUNDS) {
                        ahead = Some(entries.borrow().len());
                        rounds.skip.set(rounds.skip.get() + THIRTY_S);
                        stepped.set(true);
                    }
                    if ahead.is_some_and(|ahead| entries.borrow().len() > ahead) {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let exit = duties.turn(owner, now);
                    // The script steps the clock ahead of its round, so this call is the step's own turn.
                    let step = stepped.take();
                    if let Some(entry) = link.status.take().and_then(|status| status.entry) {
                        if step {
                            at_step.set(Some(entries.borrow().len()));
                        }
                        entries.borrow_mut().push(entry);
                    }
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped);
            UnansweredTenure {
                entries: entries.into_inner(),
                ahead: ahead.unwrap(),
                at_step: at_step.get(),
                dropped,
                volume: (stage.store.clone(), stage.media.clone()),
                registry: stage.registry.clone(),
            }
        })
    })
}

/// A device that never answers a read and a write shows in the entry of the owner's status, and the row
/// `command-unanswered` fires once on it. Each entry ahead of the clock's step carries a known zero, since neither
/// command is 30 s old, and the first entry 30 s behind the turn that dated them carries 2, one for each. The
/// entries, sealed one a report in their order, fire the row once, on the rise. Duties that take no status turn
/// over the table and duties that read commands of one operation alone fail the counts; an owner whose entry
/// leaves the duties' count out fails them too, and its reports fire the row no time. The entry that carries the
/// 2 is the one that the turn of the clock's step published, so duties that built no status on that turn and
/// counted on a later one fail here as well.
///
/// The tenure's restart counts from zero: its first entry names a later tenure and carries a known zero, and that
/// report adds no firing behind the ended tenure's reports, nor alone behind the ended tenure's last. Duties that
/// carried the ended tenure's count into the restart fail the known zero, and in the history of two reports,
/// the ended tenure's last and the restart's first, they would fire the row on the restart's report. Over the
/// tenure's whole stream that report stands next to the report that rose, where a successor's first count
/// raises nothing more, so the stream's one firing does not tell such duties from these.
#[test]
fn a_read_and_a_write_the_device_never_answers_count_in_the_first_status_thirty_seconds_on() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    use crate::host::serve::loop_tests::staged_over_on;
    use crate::storage::warm_sim::storage;
    let ran = unanswered_tenure(true);
    let (counts, ahead) = (ran.counts(), ran.ahead);
    assert_eq!(ran.dropped.len(), 2, "{:?}", ran.dropped);
    assert!(ran.dropped.contains(&Operation::Read) && ran.dropped.contains(&Operation::Write));
    assert!(ahead >= 4, "entries ahead of the step: {ahead}");
    assert_eq!(counts[..ahead], vec![Some(0); ahead]);
    assert_eq!(counts[ahead..], [Some(2)]);
    assert_eq!(ran.at_step, Some(ahead), "the step's own turn counts");
    assert_eq!(fired_on_entries("command-unanswered", &ran.entries), 1);
    assert_eq!(
        fired_on_entries("command-unanswered", &ran.entries[..ahead]),
        0
    );

    let restart = staged_over_on(
        ran.volume,
        ran.registry,
        || storage(1),
        |mut stage| {
            let link = leaked();
            let duties = capture_duties_under(&stage, policy_every(1_000_000));
            let mut duties = duties.linked(linked(link));
            got(&mut stage, &mut duties, link, &[], 0).1
        },
    );
    let ended = ran.entries[ahead];
    let next = restart.entry.expect("a serving entry");
    assert_eq!(next.shard, ended.shard);
    assert!(next.tenure > ended.tenure, "{next:?}");
    assert_eq!(next.unanswered, Some(0));
    let through: Vec<VolumeEntry> = (ran.entries.iter().copied()).chain([next]).collect();
    assert_eq!(fired_on_entries("command-unanswered", &through), 1);
    assert_eq!(fired_on_entries("command-unanswered", &[ended, next]), 0);
}

/// The twin: the device answers every command, the clock steps the same 30 s, each entry carries a known zero, and
/// the row stays silent on the tenure's reports.
#[test]
fn a_device_that_answers_every_command_counts_none_unanswered_across_thirty_seconds() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    let ran = unanswered_tenure(false);
    assert_eq!(ran.dropped, []);
    assert!(ran.ahead >= 4, "{}", ran.ahead);
    assert_eq!(ran.counts(), vec![Some(0); ran.ahead + 1]);
    assert_eq!(ran.at_step, Some(ran.ahead), "the step's own turn");
    assert_eq!(fired_on_entries("command-unanswered", &ran.entries), 0);
}

/// The count is the tenure's total, and a counted command that the device then answers stays in it. The device
/// holds GET 1's read and answers every other command, and the duties publish a status each round.
/// [`SEEN_ROUNDS`] on, the clock steps 30 s, and an entry behind the step carries 1. The device then takes the
/// read up and answers it, so the table frees its slot while the tenure serves, and each entry behind that
/// answer carries 1 under the same tenure. Duties that state the commands held and overdue at the status, a
/// level, read 0 behind the answer.
#[test]
fn a_counted_read_that_the_device_then_answers_stays_in_the_tenure_s_count() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let link = leaked();
        let mut duties = each_turn(&stage, link);
        let entries = RefCell::new(Vec::new());
        let (mut sent, mut held, mut stepped) = (false, None, None);
        let (mut released, mut answered) = (None, None);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if !sent && rounds.client.borrow().state() == SessionState::Active {
                    rounds.get(1);
                    sent = true;
                }
                if let (None, Some(read)) = (held, held_read(&rounds.control)) {
                    let kept = rounds.control.try_hold(read);
                    kept.expect("the device holds the read");
                    held = Some((turn, read));
                }
                let Some((at, read)) = held else { return };
                if turn == at + SEEN_ROUNDS {
                    stepped = Some(entries.borrow().len());
                    rounds.skip.set(rounds.skip.get() + THIRTY_S);
                }
                let counted = |entry: &VolumeEntry| entry.unanswered > Some(0);
                if released.is_none() && entries.borrow().last().is_some_and(counted) {
                    rounds.control.release(read);
                    released = Some(entries.borrow().len());
                }
                let at_device = (rounds.control.held().iter()).any(|held| held.token == read);
                if released.is_some() && answered.is_none() && !at_device {
                    answered = Some(entries.borrow().len());
                }
                if answered.is_some_and(|answered| entries.borrow().len() >= answered + 3) {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if let Some(entry) = link.status.take().and_then(|status| status.entry) {
                    entries.borrow_mut().push(entry);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let entries = entries.into_inner();
        let counts: Vec<Option<u32>> = entries.iter().map(|entry| entry.unanswered).collect();
        let (stepped, released) = (stepped.expect("the step"), released.expect("a count"));
        let answered = answered.expect("the device answered the read while the tenure served");
        assert!(stepped >= 4, "entries ahead of the step: {counts:?}");
        assert_eq!(counts[..released - 1], vec![Some(0); released - 1]);
        assert!(
            released > stepped,
            "the count stands behind the step: {counts:?}"
        );
        assert!(
            counts.len() >= answered + 3,
            "entries behind the answer: {counts:?}"
        );
        let behind = &counts[released - 1..];
        assert_eq!(behind, vec![Some(1); behind.len()], "{answered}");
        let tenure = entries[0].tenure;
        assert!(tenure.is_some(), "an activated tenure");
        assert!(
            entries.iter().all(|entry| entry.tenure == tenure),
            "one tenure throughout"
        );
    });
}

/// The status that ends a tenure takes a sighting as each other does and counts a command that qualifies on it.
/// The device holds GET 1's read and answers every other command, and the duties publish a status a period.
/// By the rule, the first status behind the read's submit notes it, the second knows it sent and the third
/// dates it by its own sample. The clock then steps to one round short of 30 s above that date, where the
/// period's status is due and carries a known zero. On the next round, 30 s above the date and inside the
/// period, the caller suspends the authority ahead of the duties' turn, so that turn ends the tenure and
/// publishes its status whatever the period: its entry carries 1. Duties whose ending status takes no
/// sighting, and duties that take one where a period's status is due alone, state 0 there.
#[test]
fn the_status_that_ends_a_tenure_counts_a_command_that_qualifies_on_it() {
    staged_over(warm_volume_certified(0), |mut stage| {
        stage.patience = 5 * ROUND_US;
        let link = leaked();
        let mut duties = linked_duties(&stage, link);
        let taken = RefCell::new(Vec::new());
        let ending = Cell::new(false);
        let (mut sent, mut held, mut short) = (false, None, None);
        let (served, _) = stage.serve_until(
            |rounds, turn, _| {
                if !sent && rounds.client.borrow().state() == SessionState::Active {
                    rounds.get(1);
                    sent = true;
                }
                if let (None, Some(read)) = (held, held_read(&rounds.control)) {
                    let kept = rounds.control.try_hold(read);
                    kept.expect("the device holds the read");
                    // The poll of the round before this one submitted the read, under the sample that the
                    // rounds' clock cell still holds.
                    held = Some((turn, rounds.now.get()));
                }
                let Some((at, submitted)) = held else { return };
                if turn == at + SEEN_ROUNDS {
                    let statuses = taken.borrow();
                    let mut behind = (statuses.iter()).filter(|(sample, _)| *sample >= submitted);
                    let (dated, _) = *behind.nth(2).expect("three statuses behind the submit");
                    let plain = turn * ROUND_US + rounds.skip.get();
                    let step = dated + THIRTY_S - ROUND_US - plain;
                    rounds.skip.set(rounds.skip.get() + step);
                    short = Some((statuses.len(), dated));
                }
                ending.set(turn == at + SEEN_ROUNDS + 1);
            },
            |owner, now| {
                if ending.get() {
                    owner.authority_event(Event::Withdraw(Cause::Suspend), now);
                }
                let exit = duties.turn(owner, now);
                if let Some(status) = link.status.take() {
                    taken.borrow_mut().push((now, status));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn));
        let taken = taken.into_inner();
        let (short, dated) = short.expect("the step");
        let count = |status: &Status| status.entry.and_then(|entry| entry.unanswered);
        let read = |(sample, status): &(u64, Status)| (*sample, status.phase, count(status));
        // A status ahead of the first serving one carries no entry; each entry ahead of the step reads zero.
        let ahead: Vec<Option<u32>> = (taken[..short].iter())
            .filter_map(|(_, status)| status.entry)
            .map(|entry| entry.unanswered)
            .collect();
        assert!(ahead.len() >= 3, "entries ahead of the step: {ahead:?}");
        assert_eq!(ahead, vec![Some(0); ahead.len()], "ahead of the step");
        let last = dated + THIRTY_S;
        assert_eq!(
            taken[short..].iter().map(read).collect::<Vec<_>>(),
            [
                (last - ROUND_US, Phase::Serving, Some(0)),
                (last, Phase::Withdrawn, Some(1))
            ],
            "the period's status one round short of 30 s, and the ending status at 30 s"
        );
        // One round is shorter than a status period, so no period's status is due on the ending round.
        const { assert!(ROUND_US < VIEW_US) };
    });
}

/// A command is dated by the sample of a status turn behind the one that first saw it, and not by that turn's
/// own sample. The turn whose poll submits GET 1's read lasts 30 s: the fixture hands that turn's duties, which
/// run behind the poll and so behind the submit, a step reading of the turn clock 30 s above the turn's sample,
/// and each later turn's sample stands above that reading. The fixture sets no time between that turn's sample
/// and the submit itself, so the case holds the date to the samples and shows nothing of where in the turn the
/// 30 s passed. The device drops that read and answers every other command, and the duties publish a status each
/// round. Each entry of the [`SOON`] rounds behind the submit carries a known zero, since the device has held the
/// read for those rounds alone; the clock then steps 30 s, and an entry behind that step carries 1. Duties that
/// date a command by the sample of the turn that first saw it count the read in the first of those rounds whose
/// pick proves the queue empty.
#[test]
fn a_command_submitted_thirty_seconds_behind_its_turn_s_sample_is_dated_by_a_later_turn_s() {
    const SOON: u64 = 6;
    staged_over(warm_volume_certified(0), |mut stage| {
        stage.patience = 5 * ROUND_US;
        let link = leaked();
        let mut duties = each_turn(&stage, link);
        let control = stage.rounds.control.clone();
        let counts = RefCell::new(Vec::new());
        let submitted = Cell::new(false);
        let (mut sent, mut dropped_at, mut soon) = (false, None, None);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if !sent && rounds.client.borrow().state() == SessionState::Active {
                    rounds.get(1);
                    sent = true;
                }
                if let (None, Some(read)) = (dropped_at, held_read(&rounds.control)) {
                    let dropped = rounds.control.try_fault(read, Fault::DropCommand);
                    dropped.expect("the device drops the read");
                    // From the turn behind the submit on, the samples show the 30 s that the submit's turn stood.
                    rounds.skip.set(rounds.skip.get() + THIRTY_S);
                    dropped_at = Some(turn);
                }
                if dropped_at.is_some_and(|at| turn == at + SOON) {
                    soon = Some(counts.borrow().len());
                    rounds.skip.set(rounds.skip.get() + THIRTY_S);
                }
                if soon.is_some_and(|soon| counts.borrow().len() >= soon + 3) {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let paused = !submitted.get() && held_read(&control).is_some();
                submitted.set(submitted.get() || paused);
                let step = now + if paused { THIRTY_S } else { 0 };
                let exit = duties.turn_reading(owner, now, &mut || step);
                if let Some(entry) = link.status.take().and_then(|status| status.entry) {
                    let count = (submitted.get(), entry.unanswered);
                    counts.borrow_mut().push(count);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (counts, soon) = (counts.into_inner(), soon.expect("the second step"));
        let behind: Vec<Option<u32>> = (counts[..soon].iter())
            .filter(|(submitted, _)| *submitted)
            .map(|(_, count)| *count)
            .collect();
        assert!(behind.len() >= 4, "entries behind the submit: {counts:?}");
        assert_eq!(behind, vec![Some(0); behind.len()], "{counts:?}");
        assert_eq!(counts.last(), Some(&(true, Some(1))), "{counts:?}");
    });
}

/// A turn whose poll ran no tick proves nothing, though the tick before it proved the queue empty. The device
/// holds every command from GET 1's read on for [`SEEN_ROUNDS`], so status turns see the read over picks that
/// prove the queue empty. Then, ahead of one turn's poll, the device answers, the clock steps 30 s and the
/// owner's transport recovers at that turn's reclaim: the poll ends ahead of the volume's tick with a status due,
/// and the read's answer waits in the queue. That turn's entry carries a known zero, and so does each entry
/// behind it, the first of which follows the pick that delivers the answer: the device holds no read behind
/// them. Duties that read the proof the last tick left count the read on the turn that ran no tick.
///
/// The case reads the entry of the recovery's own turn, so it does not pass on the later zeros alone: duties
/// that build no status on a turn that ran no tick, beside an owner that hands them the proof the last tick
/// left, publish none there. It reads the pick of the read's answer while the tenure serves, ahead of the stop.
#[test]
fn a_turn_that_ends_behind_a_recovery_of_the_transport_counts_no_command_whose_answer_waits() {
    use crate::net::owner_tests::RECLAIM_RECOVERS;
    staged_over(warm_volume_certified(0), |mut stage| {
        let link = leaked();
        let mut duties = each_turn(&stage, link);
        let counts = RefCell::new(Vec::new());
        let (recovering, recovered) = (Cell::new(false), Cell::new(None));
        let control = stage.rounds.control.clone();
        let read =
            |held: &crate::storage::device::sim::HeldCommand| held.operation == Operation::Read;
        let (mut sent, mut held_at, mut ahead, mut picked) = (false, None, None, None);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if !sent && rounds.client.borrow().state() == SessionState::Active {
                    rounds.get(1);
                    sent = true;
                }
                if held_at.is_none() && rounds.control.held().iter().any(read) {
                    rounds.frozen.set(true);
                    held_at = Some(turn);
                }
                if held_at.is_some_and(|at| turn == at + SEEN_ROUNDS) {
                    ahead = Some(counts.borrow().len());
                    rounds.frozen.set(false);
                    rounds.skip.set(rounds.skip.get() + THIRTY_S);
                    RECLAIM_RECOVERS.set(true);
                    recovering.set(true);
                }
                let gone = !rounds.control.held().iter().any(read);
                if ahead.is_some() && picked.is_none() && gone {
                    picked = Some(counts.borrow().len());
                }
                let behind = ahead.is_some_and(|ahead| counts.borrow().len() >= ahead + 3);
                if behind && picked.is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                // The script sets the recovery ahead of its round, so this call is the recovery's own turn.
                let recovery = recovering.take();
                if let Some(entry) = link.status.take().and_then(|status| status.entry) {
                    if recovery {
                        recovered.set(Some(entry.unanswered));
                    }
                    counts.borrow_mut().push(entry.unanswered);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(!RECLAIM_RECOVERS.get(), "a reclaim took the recovery");
        let (counts, ahead) = (counts.into_inner(), ahead.expect("the recovery's turn"));
        assert!(ahead >= 2, "entries over the held read: {counts:?}");
        assert_eq!(
            recovered.get(),
            Some(Some(0)),
            "the entry of the turn that ran no tick: {counts:?}"
        );
        assert_eq!(counts, vec![Some(0); counts.len()], "{ahead}");
        let picked = picked.expect("a pick took the read's answer while the tenure served");
        assert!(
            picked > ahead,
            "behind the recovery's turn: {picked}, {ahead}"
        );
        assert!(
            !control.held().iter().any(read),
            "a pick took the read's answer"
        );
    });
}

/// A command is dated behind a pick that ran behind its acceptance. The turn whose poll submits GET 1's read
/// notes it; the device drops that read and answers every other command. The next turn's reclaim recovers the
/// transport, so its poll runs no tick and no pick, and its status step sees the read under a later sample. The
/// clock then steps 30 s, as it does where the owner's thread stands, and the duties publish a status each
/// round. Each entry of the [`SOON`] rounds behind that step carries a known zero: the first pick that proves
/// the queue empty shows the read sent, the turn behind it dates the read, and no turn stands 30 s above that
/// date. The clock steps 30 s again, and an entry behind that step carries 1. Duties whose date needs no pick
/// behind the acceptance date the read on the turn that ran no tick and count it in the first round behind the
/// first step whose pick proves the queue empty: a read that a driver took and had not sent would count for a
/// pause of the thread.
#[test]
fn a_command_seen_ahead_of_a_turn_with_no_pick_is_dated_behind_the_pick_that_shows_it_sent() {
    use crate::net::owner_tests::RECLAIM_RECOVERS;
    const SOON: u64 = 6;
    staged_over(warm_volume_certified(0), |mut stage| {
        stage.patience = 5 * ROUND_US;
        let link = leaked();
        let mut duties = each_turn(&stage, link);
        let counts = RefCell::new(Vec::new());
        let (mut sent, mut dropped_at) = (false, None);
        let (mut paused, mut soon) = (None, None);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if !sent && rounds.client.borrow().state() == SessionState::Active {
                    rounds.get(1);
                    sent = true;
                }
                if let (None, Some(read)) = (dropped_at, held_read(&rounds.control)) {
                    let dropped = rounds.control.try_fault(read, Fault::DropCommand);
                    dropped.expect("the device drops the read");
                    // The turn behind the one that submitted the read runs no tick.
                    RECLAIM_RECOVERS.set(true);
                    dropped_at = Some(turn);
                }
                if dropped_at.is_some_and(|at| turn == at + 1) {
                    paused = Some(counts.borrow().len());
                    rounds.skip.set(rounds.skip.get() + THIRTY_S);
                }
                if dropped_at.is_some_and(|at| turn == at + 1 + SOON) {
                    soon = Some(counts.borrow().len());
                    rounds.skip.set(rounds.skip.get() + THIRTY_S);
                }
                if soon.is_some_and(|soon| counts.borrow().len() >= soon + 3) {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if let Some(entry) = link.status.take().and_then(|status| status.entry) {
                    counts.borrow_mut().push(entry.unanswered);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(!RECLAIM_RECOVERS.get(), "a reclaim took the recovery");
        let counts = counts.into_inner();
        let (paused, soon) = (paused.expect("the pause"), soon.expect("the second step"));
        assert!(paused >= 2, "entries ahead of the pause: {counts:?}");
        assert!(soon - paused >= 4, "entries behind the pause: {counts:?}");
        assert_eq!(counts[..soon], vec![Some(0); soon], "{paused}");
        assert_eq!(counts.last(), Some(&Some(1)), "{counts:?}");
    });
}

/// Duties with no link take no status turn, so their part of the entry reads no count.
#[test]
fn duties_with_no_link_read_no_count_of_unanswered_commands() {
    staged_over(warm_volume_certified(0), |stage| {
        assert_eq!(unlinked_duties(&stage).observed().unanswered, None);
    });
}

#[test]
fn a_tenure_with_no_free_checkpoint_slot_publishes_roll_due_with_no_handoff() {
    crate::host::serve::tests::inline(|| {
        staged_over(warm_volume_certified(0), |mut stage| {
            stage.rounds.write_once(&layout());
            let link = leaked();
            let mut duties =
                capture_duties_under(&stage, policy_every(1_000_000)).linked(linked(link));
            let last = Cell::new(None);
            let mut changed = 0;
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
                    super::capture_tests::change_behind(&duties, owner, &mut changed);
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
    });
}

/// A capture pass whose encode panicked ends the tenure on the turn that takes its terminal, and that turn
/// publishes the tenure's last status before it returns: with the cell held on every turn, the duties keep the
/// status of the exit turn for the caller.
#[test]
fn a_turn_that_ends_on_a_panicked_encode_publishes_the_last_status() {
    crate::host::serve::tests::inline(|| {
        staged_over(warm_volume_certified(0), |mut stage| {
            let link = leaked();
            let mut duties =
                capture_duties_under(&stage, policy_every(1_000_000)).linked(linked(link));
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
fn a_tenure_behind_a_held_start_that_a_suspend_ends_publishes_a_last_status_that_declares_no_hold()
{
    staged_over(warm_volume_certified(0), |mut stage| {
        let link = leaked();
        let mut duties = unlinked_duties(&stage).linked(Linked {
            ended: Some(Ended::Held),
            ..linked(link)
        });
        let mut entered = false;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if entered {
                    owner.authority_event(Event::Withdraw(Cause::Suspend), now);
                    return duties.turn(owner, now);
                }
                let exit = duties.turn(owner, now);
                entered = (link.status.take()).is_some_and(|status| status.entry.is_some());
                exit
            },
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn));
        let last = link.status.take().expect("the exit turn's status");
        let entry = last.entry.expect("the last status carries the entry");
        assert_eq!(
            (last.phase, last.tenure.is_some(), entry.withdrawal),
            (Phase::Withdrawn, true, Some(Withdrawal::Suspend))
        );
        let bare = Status {
            entry: None,
            ..last
        };
        assert_eq!(
            (healthy_behind(&last), healthy_behind(&bare)),
            (true, false),
            "the host's health with the entry and without it"
        );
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
/// the payload and metadata commands and the requests in flight. While the device holds a GET's read, the request is
/// unanswered: `completions` reads zero, though the owner handled the session's datagrams and the GET's, and
/// `pending` counts the request beside the payload and metadata commands at the device, which the volume's report
/// gives at the same turn. Once the client holds the complete object, `completions` reads one and `io` counts the
/// read among the commands the same turn's report counts as ended.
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
        let held = Cell::new(None::<(Status, u64)>);
        let fetched = Cell::new(None::<u64>);
        let round = Cell::new(0);
        let answered = Cell::new(None::<(Status, VolumeReport)>);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                round.set(turn);
                if held.get().is_none() {
                    let mut id = sent.get();
                    read_held(rounds, &mut id);
                    sent.set(id);
                    return;
                }
                rounds.frozen.set(false);
                if fetched.get().is_none() {
                    let id = sent.get().expect("the GET was sent");
                    let outcome = rounds.fetched(id, &mut Vec::new());
                    if outcome == Some(Fetched::Complete) {
                        fetched.set(Some(turn));
                    }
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
                let acked = (fetched.get())
                    .is_some_and(|at| round.get() >= at + crate::net::owner_tests::RECEIPT_TURNS);
                if held.get().is_none() {
                    if sent.get().is_some() && control.pending() > 0 {
                        held.set(Some((status, outstanding(&owner.volume_report()))));
                    }
                } else if acked && answered.get().is_none() {
                    answered.set(Some((status, owner.volume_report())));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (held, commands) = held.get().expect("a status with the read at the device");
        assert_eq!(held.completions, 0, "no request is answered yet");
        assert!(commands > 0, "the read stands at the device");
        assert_eq!(
            held.pending,
            commands + 1,
            "the payload and metadata commands at the device and the one GET"
        );
        let (answered, report) = answered.get().expect("a status behind the GET's final ACK");
        assert_eq!(answered.completions, 1, "the one GET, answered once");
        assert!(report.reads_done > 0, "the GET's read ended: {report:?}");
        assert_eq!(
            answered.io,
            ended(&report),
            "each payload and metadata command the same turn's report counts as ended: {report:?}"
        );
    });
}

fn versioned(version: u16) -> [u8; 192] {
    let mut frame = [0; 192];
    frame[..8].copy_from_slice(b"IMGNET01");
    frame[8..10].copy_from_slice(&version.to_be_bytes());
    frame[12..14].copy_from_slice(&192u16.to_be_bytes());
    frame
}

#[test]
fn a_status_counts_the_frames_of_another_version_and_no_other_drop() {
    use crate::net::DropReason;
    staged(|mut stage| {
        let link = leaked();
        let mut duties = unlinked_duties(&stage).linked(Linked {
            status_us: 2 * ROUND_US,
            ..linked(link)
        });
        let sent = Cell::new(false);
        let counted = Cell::new(None::<(Status, u64)>);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                if !sent.replace(true) {
                    rounds.inject_toward_owner(&versioned(3));
                    rounds.inject_toward_owner(&versioned(6));
                    rounds.inject_toward_owner(&[0; 192]);
                }
                if counted.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let report = owner.report();
                if let Some(status) = link.status.take()
                    && report.dropped_by[DropReason::Version as usize] == 2
                {
                    counted.set(Some((status, report.dropped)));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (status, dropped) = counted.get().expect("a status behind the three datagrams");
        assert_eq!(dropped, 3, "the owner dropped all three");
        assert_eq!(status.other_version_frames, 2);
        assert_eq!(received(&status).other_version_frames, 2);
    });
}

fn count_bytes(status: &Status) -> [u8; 25] {
    let mut bytes = vec![0; crate::host::link::STATUS_LEN];
    let len = encode_status(status, &mut bytes).unwrap();
    bytes[len - 185..len - 160].try_into().unwrap()
}

/// `got` sends one GET for each object in `objects` after the previous GET's answer. It returns the client's
/// outcomes, the first status with `entry.is_some()` after all GETs have answers, and the storage eviction count from that status's turn.
fn got<'w>(
    stage: &mut Stage<'w>,
    duties: &mut LinkedDuties<'w>,
    link: &Link,
    objects: &[u8],
    wait: u64,
) -> (Vec<Fetched>, Status, u64) {
    let began = Cell::new(None::<u64>);
    let sent = Cell::new(None);
    let outcomes = RefCell::new(Vec::new());
    let last = Cell::new(None::<Status>);
    let evicted = Cell::new(0);
    let storage = stage.storage;
    let (served, _) = stage.serve_until(
        |rounds, turn, stop| {
            let first = began.get().unwrap_or(turn);
            began.set(Some(first));
            if turn - first < wait || rounds.client.borrow().state() != SessionState::Active {
                return;
            }
            if let Some(id) = sent.get() {
                if let Some(outcome) = rounds.fetched(id, &mut Vec::new()) {
                    outcomes.borrow_mut().push(outcome);
                    sent.set(None);
                }
                return;
            }
            let answered = outcomes.borrow().len();
            match objects.get(answered) {
                Some(n) => sent.set(Some(rounds.get(*n))),
                None if last.get().is_some() => stop.store(true, Ordering::Release),
                None => {}
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            let status = link.status.take().filter(|status| status.entry.is_some());
            if outcomes.borrow().len() == objects.len() && last.get().is_none() {
                last.set(status);
                evicted.set(storage.maintain_totals().evicted);
            }
            exit
        },
    );
    assert_eq!(served.exit, Exit::Stopped);
    let last = last.get().expect("a status behind the last answer");
    (outcomes.into_inner(), last, evicted.get())
}

fn each_turn<'w>(stage: &Stage<'w>, link: &'w Link) -> LinkedDuties<'w> {
    unlinked_duties(stage).linked(Linked {
        status_us: ROUND_US,
        ..linked(link)
    })
}

#[test]
fn a_status_counts_a_get_that_ends_whole_in_served_and_each_answer_of_missing_in_missed() {
    staged(|mut stage| {
        let link = leaked();
        let mut duties = each_turn(&stage, link);
        let (outcomes, status, _) = got(&mut stage, &mut duties, link, &[1, 9, 9], 0);
        assert_eq!(
            outcomes,
            [Fetched::Complete, Fetched::Missing, Fetched::Missing]
        );
        let entry = received(&status).entry.expect("a serving entry");
        assert_eq!(entry.served, Some(1), "one GET ended whole");
        assert_eq!(
            count_bytes(&status),
            [
                1, 0, 0, 0, 0, 0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0
            ],
            "two answers of missing, no eviction, no late Report and no command the device failed"
        );
    });
}

#[test]
fn a_get_that_ends_with_another_status_than_missing_counts_in_no_part_of_missed() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    use crate::storage::device::Operation;
    staged(|mut stage| {
        let link = leaked();
        let mut duties = each_turn(&stage, link);
        let (sent, faulted) = (Cell::new(None), Cell::new(false));
        let failed = Cell::new(None::<Fetched>);
        let last = Cell::new(None::<(Status, u64, u64)>);
        let entries = RefCell::new(Vec::new());
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                if last.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
                if failed.get().is_some() {
                    return;
                }
                let mut id = sent.get();
                let at_device = read_held(rounds, &mut id);
                sent.set(id);
                if at_device && !faulted.get() {
                    let held = rounds.control.held();
                    let read = held.iter().find(|held| held.operation == Operation::Read);
                    let read = read.expect("the GET's read stands at the device");
                    let fault = Fault::Status(DeviceStatus::Kernel(-5));
                    rounds.control.fault(read.token, fault);
                    rounds.frozen.set(false);
                    faulted.set(true);
                }
                if let Some(id) = id {
                    failed.set(rounds.fetched(id, &mut Vec::new()));
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let status = link.status.take();
                if last.get().is_none() {
                    entries
                        .borrow_mut()
                        .extend(status.and_then(|status| status.entry));
                }
                if let (Some(status), Some(_), None) = (status, failed.get(), last.get()) {
                    let report = owner.serve_report();
                    let missing = report.errors_of(crate::net::Status::Missing);
                    let errors = report.errors_by_status.iter().sum::<u64>();
                    last.set(Some((status, errors, missing)));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let failed = failed.get().expect("the GET ended");
        assert!(
            matches!(failed, Fetched::Failed(_)),
            "the GET failed ahead of its first byte: {failed:?}"
        );
        let (status, errors, missing) = last.get().expect("a status behind the failed GET");
        assert_eq!(
            (errors, missing),
            (1, 0),
            "the owner sent one ERROR frame, of another status than missing"
        );
        assert_eq!(count_bytes(&status)[..9], [1, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            count_bytes(&status)[23..],
            [1, 0],
            "the device ended one read with an error and no write"
        );
        let entries = entries.into_inner();
        let first = entries.first().expect("a status ahead of the GET");
        assert_eq!((first.read_errors, first.write_errors), (Some(0), Some(0)));
        assert_eq!(fired_on_entries("read-failed", &entries), 1, "{entries:?}");
        assert_eq!(fired_on_entries("write-failed", &entries), 0, "{entries:?}");
    });
}

#[test]
fn a_write_the_device_ends_with_an_error_counts_once_in_write_errors_and_fires_write_failed_once() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    use crate::storage::device::Operation;
    let statuses = crate::host::serve::tests::inline(|| {
        staged_over(warm_volume_certified(0), |mut stage| {
            let link = leaked();
            let duties = capture_duties_under(&stage, policy_every(1_000_000));
            let mut duties = duties.linked(Linked {
                status_us: ROUND_US,
                ..linked(link)
            });
            let script = |rounds: &Rounds<'_>, turned: &[Turned]| {
                let Some(last) = turned.last() else {
                    return;
                };
                if !rounds.frozen.get() {
                    let failed = last.report.write_errors > 0;
                    rounds
                        .frozen
                        .set(!failed && last.status.phase == Phase::Serving);
                    return;
                }
                let held = rounds.control.held();
                if let Some(write) = held.iter().find(|held| held.operation == Operation::Write) {
                    let failed = Fault::Status(DeviceStatus::Kernel(-5));
                    rounds.control.fault(write.token, failed);
                    rounds.frozen.set(false);
                }
            };
            let enough = |turned: &[Turned]| {
                (turned.last()).is_some_and(|last| last.report.write_errors > 0)
            };
            turned(&mut stage, &mut duties, link, script, enough)
        })
    });
    let [.., held, failed] = statuses.as_slice() else {
        panic!("a status over the held write and one behind its end: {statuses:?}");
    };
    assert_eq!(count_bytes(&held.status)[23..], [0, 0], "{held:?}");
    assert_eq!(count_bytes(&failed.status)[23..], [0, 1], "{failed:?}");
    assert_eq!(
        (failed.report.write_errors, failed.report.read_errors),
        (1, 0),
        "the device ended one write with an error and no read: {failed:?}"
    );
    let entries: Vec<VolumeEntry> = (statuses.iter())
        .filter_map(|turned| turned.status.entry)
        .collect();
    assert_eq!(fired_on_entries("write-failed", &entries), 1, "{entries:?}");
    assert_eq!(fired_on_entries("read-failed", &entries), 0, "{entries:?}");
}

fn pressed() -> crate::storage::Storage<TestPlatform> {
    use crate::storage::owner_fixture::{PUTS, floor_marks, largest_charge};
    crate::storage::warm_sim::storage_changed(|config| {
        let valid = config.validate().expect("a valid configuration");
        let marks = floor_marks(config, PUTS, largest_charge(config));
        config.volume.maintenance = Some(crate::storage::VolumeWatermarks {
            low_units: valid.placeable_ceiling(),
            ..marks
        });
    })
}

#[test]
fn a_status_counts_each_evicted_object_and_the_miss_of_its_next_get() {
    use crate::host::recover_tests::own_holds;
    use crate::host::serve::loop_tests::staged_over_on;
    use crate::host::serve::tests::warm_volume;
    staged_over_on(warm_volume(), own_holds(), pressed, |mut stage| {
        let link = leaked();
        let mut duties = each_turn(&stage, link);
        let (outcomes, status, evicted) = got(&mut stage, &mut duties, link, &[1, 2, 3, 4], 2_000);
        let missing = outcomes.iter().filter(|got| **got == Fetched::Missing);
        let missing = missing.count() as u64;
        let whole = outcomes.iter().filter(|got| **got == Fetched::Complete);
        assert_eq!(missing + whole.count() as u64, 4, "{outcomes:?}");
        assert!(
            missing > 0 && evicted > 0,
            "premise: the pressure evicted an object the client then asked for: {outcomes:?}"
        );
        let entry = received(&status).entry.expect("a serving entry");
        assert_eq!(
            (entry.evicted, entry.missed, entry.served),
            (Some(evicted), Some(missing), Some(4 - missing)),
            "the storage's evictions, the client's misses and its hits: {outcomes:?}"
        );
        let mut counts = vec![1];
        counts.extend(missing.to_be_bytes());
        counts.push(1);
        counts.extend(evicted.to_be_bytes());
        assert_eq!(count_bytes(&status)[..18], counts);
    });
}

#[test]
fn a_restart_s_status_names_its_own_tenure_and_counts_from_zero() {
    use crate::host::serve::loop_tests::staged_over_on;
    use crate::storage::warm_sim::storage;
    let (first, volume, registry) = staged(|mut stage| {
        let link = leaked();
        let mut duties = each_turn(&stage, link);
        let (outcomes, status, _) = got(&mut stage, &mut duties, link, &[1, 9], 0);
        assert_eq!(outcomes, [Fetched::Complete, Fetched::Missing]);
        let volume = (stage.store.clone(), stage.media.clone());
        (status, volume, stage.registry.clone())
    });
    let second = staged_over_on(
        volume,
        registry,
        || storage(1),
        |mut stage| {
            let link = leaked();
            let mut duties = each_turn(&stage, link);
            got(&mut stage, &mut duties, link, &[], 0).1
        },
    );
    let entries = [first, second].map(|status| received(&status).entry.expect("a serving entry"));
    let tenures = entries.map(|entry| entry.tenure.expect("a serving tenure"));
    assert_eq!(tenures[1].0, tenures[0].0, "one generation");
    assert_eq!(
        tenures[1].1.get(),
        tenures[0].1.get() + 2,
        "the restart's tenure stands one E above"
    );
    assert_eq!(
        (entries[0].served, entries[0].missed, entries[0].evicted),
        (Some(1), Some(1), Some(0))
    );
    assert_eq!(
        (entries[1].served, entries[1].missed, entries[1].evicted),
        (Some(0), Some(0), Some(0))
    );
    assert_eq!(
        count_bytes(&second)[..18],
        [1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]
    );
}

/// One published status with what the tenure and its device read at the same turn.
#[derive(Debug, Clone, Copy)]
struct Turned {
    status: Status,
    report: VolumeReport,
    /// The commands the owner's table holds, pending or abandoned.
    commands: u32,
    /// The owner's live requests.
    live: u32,
    /// The reservation commands the device accepted so far, and the Reports among them.
    reserved: usize,
    reports: usize,
    /// The reservation submits the device refused so far.
    unreserved: usize,
    /// The Publishes of the duties' capture that committed so far, zero for duties with no capture policy.
    published: u64,
}

/// Serves `duties` on `stage` and returns each status they publish to `link` as a [`Turned`], until `done` holds
/// of the statuses so far. `script` runs before each round with the statuses so far. The duties' status period is
/// the round, so every turn publishes a status, and each status carries in `io` the payload and metadata commands
/// its turn's volume report counts as ended.
///
/// # Panics
///
/// Where a turn publishes no status, where a status's `io` is another figure than its turn's report gives, or where
/// the tenure ends before `done` holds.
fn turned<'w>(
    stage: &mut Stage<'w>,
    duties: &mut LinkedDuties<'w>,
    link: &Link,
    mut script: impl FnMut(&Rounds<'w>, &[Turned]),
    done: impl Fn(&[Turned]) -> bool,
) -> Vec<Turned> {
    let registry = stage.registry.clone();
    let turned = RefCell::new(Vec::new());
    let (served, _) = stage.serve_until(
        |rounds, _, _| script(rounds, &turned.borrow()),
        |owner, now| {
            let exit = duties.turn(owner, now);
            let status = link.status.take().expect("each turn publishes a status");
            let report = owner.volume_report();
            assert_eq!(
                status.io,
                ended(&report) + report.following_ended,
                "the status counts each command its turn's report counts as ended, a following read among them: \
                 {status:?} {report:?}"
            );
            let registry = registry.borrow();
            turned.borrow_mut().push(Turned {
                status,
                report,
                commands: owner.report().retained.commands,
                live: owner.census().live(),
                reserved: registry.log.len(),
                reports: registry.reports(),
                unreserved: registry.refusals,
                published: (duties.capture.as_ref()).map_or(0, |capture| capture.published),
            });
            if exit.is_some() {
                return exit;
            }
            done(&turned.borrow()).then_some(Exit::Stopped)
        },
    );
    assert_eq!(served.exit, Exit::Stopped);
    let turned = turned.into_inner();
    assert!(
        done(&turned),
        "the tenure stopped on the case's own condition: {turned:?}"
    );
    turned
}

/// The payload and metadata commands the volume's report counts as ended, done or failed.
fn ended(report: &VolumeReport) -> u64 {
    report.reads_done
        + report.reads_failed
        + report.writes_done
        + report.writes_failed
        + report.metadata_done
        + report.metadata_failed
}

/// The payload and metadata commands the volume's report counts as submitted and not ended.
fn outstanding(report: &VolumeReport) -> u64 {
    report.reads_submitted + report.writes_submitted + report.metadata_submitted - ended(report)
}

#[test]
fn a_status_counts_a_following_read_in_io_from_its_end_on() {
    let out = VolumeReport {
        reads_submitted: 1,
        reads_done: 1,
        following_sent: 1,
        ..VolumeReport::default()
    };
    assert_eq!(
        super::status::ended_commands(&out),
        1,
        "an idle owner with one following read out: the GET's read alone ended"
    );
    let ended = VolumeReport {
        following_ended: 1,
        ..out
    };
    assert_eq!(
        super::status::ended_commands(&ended),
        2,
        "behind the following read's end, one completed device command more"
    );
}

/// A following read belongs to no GET, so its end moves `following_ended` alone. The case counts one end between two
/// statuses of an idle tenure, as the volume counts a following read's terminal, and reads the published `io`
/// against the turn's own report.
#[test]
fn a_published_status_counts_a_following_read_from_its_end_on() {
    staged(|mut stage| {
        let link = leaked();
        let mut duties = each_turn(&stage, link);
        let mut apart = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if apart.len() == 2 {
                    owner.volume_mut().count_following_end();
                }
                let exit = duties.turn(owner, now);
                let status = link.status.take().expect("each turn publishes a status");
                apart.push(status.io - ended(&owner.volume_report()));
                exit.or((apart.len() == 4).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            apart,
            [0, 0, 1, 1],
            "the ended commands of each status beside the payload and metadata commands of its report"
        );
    });
}

/// Whether nothing entered or left the table and the request census between two statuses: no command was
/// accepted, none ended, and no request came or was answered.
fn still(earlier: &Turned, later: &Turned) -> bool {
    let accepted = |turned: &Turned| {
        let report = &turned.report;
        let submitted =
            report.reads_submitted + report.writes_submitted + report.metadata_submitted;
        (submitted, turned.reserved)
    };
    let left = |turned: &Turned| (ended(&turned.report), turned.report.stale, turned.commands);
    let requests = |turned: &Turned| (turned.live, turned.status.completions);
    accepted(earlier) == accepted(later)
        && left(earlier) == left(later)
        && requests(earlier) == requests(later)
}

/// Metadata commands move the status's counts. A capturing tenure answers no request and its payload counters stay
/// at zero, while its capture pass writes a checkpoint through metadata commands and commits its Publish. Each
/// status of the tenure, one a turn, counts in `io` every payload and metadata command that the same turn's volume
/// report counts as ended, and in `pending` every one the report counts as submitted and not ended: a status of
/// the pass carries its commands at the device, and the status behind the Publish carries their ends.
#[test]
fn a_status_behind_a_committed_publish_counts_the_metadata_commands_that_ended() {
    let statuses = crate::host::serve::tests::inline(|| {
        staged_over(warm_volume_certified(0), |mut stage| {
            let link = leaked();
            let duties = capture_duties_under(&stage, policy_every(1_000_000));
            let mut duties = duties.linked(Linked {
                status_us: ROUND_US,
                ..linked(link)
            });
            let committed =
                |turned: &[Turned]| turned.last().is_some_and(|last| last.published > 0);
            turned(&mut stage, &mut duties, link, |_, _| {}, committed)
        })
    });
    let behind = statuses.last().expect("a status behind the Publish");
    let report = &behind.report;
    assert_eq!(
        behind.status.completions, 0,
        "the tenure answered no request"
    );
    assert_eq!(
        report.reads_done + report.reads_failed + report.writes_done + report.writes_failed,
        0,
        "no payload command ended: {report:?}"
    );
    assert!(
        statuses
            .iter()
            .any(|turned| outstanding(&turned.report) > 0),
        "a status carried a metadata command of the pass at the device: {statuses:?}"
    );
    assert!(
        report.metadata_done > statuses[0].report.metadata_done,
        "metadata commands ended behind the tenure's first status: {report:?}"
    );
    for turned in &statuses {
        assert_eq!(
            turned.status.io,
            ended(&turned.report),
            "the status counts each payload and metadata command its turn's report counts as ended: {turned:?}"
        );
        assert_eq!(
            turned.status.pending,
            outstanding(&turned.report) + u64::from(turned.live),
            "the status carries each payload and metadata command at the device and each live request: {turned:?}"
        );
    }
}

/// A metadata command that ends failed counts in `io` as one that ended. A capturing tenure answers no request. The
/// device holds the first command of a capture pass and then ends it as failed. The status behind that end
/// carries one more in `io` than the status over the held command, while the volume's report counts one failed
/// metadata command more and no further command done, and its `pending` no longer carries the command.
#[test]
fn a_metadata_command_that_ends_failed_counts_in_io_as_one_that_ended() {
    let statuses = crate::host::serve::tests::inline(|| {
        staged_over(warm_volume_certified(0), |mut stage| {
            let link = leaked();
            let duties = capture_duties_under(&stage, policy_every(1_000_000));
            let mut duties = duties.linked(Linked {
                status_us: ROUND_US,
                ..linked(link)
            });
            let script = |rounds: &Rounds<'_>, turned: &[Turned]| {
                let Some(last) = turned.last() else {
                    return;
                };
                if !rounds.frozen.get() {
                    let failed = last.report.metadata_failed > 0;
                    rounds
                        .frozen
                        .set(!failed && last.status.phase == Phase::Serving);
                } else if outstanding(&last.report) > 0 {
                    let held = rounds.control.held()[0].token;
                    let failed = Fault::Status(DeviceStatus::Kernel(-5));
                    rounds.control.fault(held, failed);
                    rounds.frozen.set(false);
                }
            };
            let enough = |turned: &[Turned]| {
                (turned.last()).is_some_and(|last| last.report.metadata_failed > 0)
            };
            turned(&mut stage, &mut duties, link, script, enough)
        })
    });
    let [.., held, failed] = statuses.as_slice() else {
        panic!("a status over the held command and one behind its end: {statuses:?}");
    };
    assert_eq!(
        (outstanding(&held.report), held.status.pending),
        (1, 1),
        "the device held one metadata command: {held:?}"
    );
    assert_eq!(
        (failed.report.metadata_failed, failed.report.metadata_done),
        (held.report.metadata_failed + 1, held.report.metadata_done),
        "the held command ended failed, and no other command ended: {held:?} then {failed:?}"
    );
    assert_eq!(
        (failed.status.io, failed.status.pending),
        (held.status.io + 1, 0),
        "a metadata command that ends failed counts as one that ended: {held:?} then {failed:?}"
    );
}

/// A payload write that ends counts in `io`. A tenure FILLs on every turn once its open settled and answers no
/// request, so payload writes end at its volume beside the metadata commands of its suffix. Each status of the
/// tenure, one a turn, carries in `io` every payload and metadata command the same turn's report counts as ended,
/// the ended writes among them, and in `pending` every one the report counts at the device.
#[test]
fn a_status_of_a_filling_tenure_counts_each_payload_write_that_ended() {
    use super::step_tests::{Churn, step_duties};
    const WRITES: u64 = 4;
    let statuses = staged_over(warm_volume_certified(1), |mut stage| {
        let link = leaked();
        let mut duties = step_duties(&stage, None).linked(Linked {
            status_us: ROUND_US,
            ..linked(link)
        });
        let storage = stage.storage;
        let mut churn = Churn::new();
        let mut statuses = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                let status = link.status.take().expect("each turn publishes a status");
                let report = owner.volume_report();
                statuses.push((status, report, owner.census().live()));
                if exit.is_some() {
                    return exit;
                }
                if report.writes_done >= WRITES {
                    return Some(Exit::Stopped);
                }
                if matches!(duties.open(), Open::Opened | Open::Stopped) {
                    churn.step(owner, storage, now);
                }
                None
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        statuses
    });
    let (_, last, _) = statuses.last().expect("a status of the tenure");
    assert!(
        last.writes_done >= WRITES && last.writes_failed == 0,
        "payload writes ended at the volume, and none failed: {last:?}"
    );
    assert_eq!(
        last.reads_done + last.reads_failed,
        0,
        "no payload read ended: {last:?}"
    );
    for (status, report, live) in &statuses {
        assert_eq!(
            (status.io, status.pending),
            (ended(report), outstanding(report) + u64::from(*live)),
            "the status counts each ended command and each one at the device: {status:?} {report:?}"
        );
    }
}

/// A reservation command moves neither count while the table holds it attached. An idle tenure publishes a status
/// each turn with no request live,
/// and its one command at the device is the serving machine's Report. Between two statuses the device accepted one
/// more Report while the table held one command at each and no payload or metadata command was outstanding, so the
/// earlier Report ended between them, and it alone: the six payload and metadata counts and the stale count stand
/// still. Each status reads `pending` at zero under its outstanding Report, and the later one carries the earlier
/// one's `io`. No status of the tenure counts a Report: each reads `pending` at the commands the report counts at
/// the device beside the live requests.
#[test]
fn a_report_at_the_device_and_its_end_move_neither_io_nor_pending() {
    let statuses = staged(|mut stage| {
        let link = leaked();
        let mut duties = unlinked_duties(&stage).linked(Linked {
            status_us: ROUND_US,
            ..linked(link)
        });
        let enough = |turned: &[Turned]| turned.len() >= 40;
        turned(&mut stage, &mut duties, link, |_, _| {}, enough)
    });
    let reporting = |turned: &Turned| {
        turned.commands == 1 && turned.live == 0 && outstanding(&turned.report) == 0
    };
    let lone = statuses.windows(2).find(|pair| {
        let (earlier, later) = (&pair[0], &pair[1]);
        reporting(earlier)
            && reporting(later)
            && later.reports == earlier.reports + 1
            && later.reserved == earlier.reserved + 1
            && ended(&later.report) == ended(&earlier.report)
            && later.report.stale == earlier.report.stale
    });
    let lone = lone.unwrap_or_else(|| panic!("two statuses one ended Report apart: {statuses:?}"));
    let (earlier, later) = (&lone[0].status, &lone[1].status);
    assert_eq!(
        later.io, earlier.io,
        "the one ended Report moves no count: {lone:?}"
    );
    assert_eq!(
        (earlier.pending, later.pending),
        (0, 0),
        "a status under an outstanding Report alone reads no work pending: {lone:?}"
    );
    for turned in &statuses {
        assert_eq!(
            turned.status.pending,
            outstanding(&turned.report) + u64::from(turned.live),
            "no status of the tenure counts a Report at the device: {turned:?}"
        );
    }
}

#[test]
fn a_report_past_its_deadline_counts_in_pending_until_its_late_terminal() {
    const LATE: usize = 6;
    const SETTLED: usize = 4;
    fn late(turned: &Turned) -> bool {
        let reservations_alone = turned.live == 0 && outstanding(&turned.report) == 0;
        turned.status.phase == Phase::Serving && reservations_alone && turned.commands >= 2
    }
    /// The statuses behind the first `LATE` ones past the deadline at which a late terminal reached the volume,
    /// which its report counts as stale, and the table holds one command or none.
    fn settled(turned: &[Turned]) -> Vec<&Turned> {
        let Some(at) = turned.iter().position(late) else {
            return Vec::new();
        };
        let stale = turned[at - 1].report.stale;
        let behind = turned.iter().skip(at + LATE);
        behind
            .filter(|turned| turned.report.stale > stale && turned.commands <= 1)
            .collect()
    }
    let statuses = staged(|mut stage| {
        let link = leaked();
        let mut duties = unlinked_duties(&stage).linked(Linked {
            status_us: ROUND_US,
            ..linked(link)
        });
        let registry = stage.registry.clone();
        let lates = |turned: &[Turned]| turned.iter().filter(|turned| late(turned)).count();
        let script = |_: &Rounds<'_>, turned: &[Turned]| {
            let serving = (turned.last()).is_some_and(|last| last.status.phase == Phase::Serving);
            registry.borrow_mut().budget = (serving && lates(turned) < LATE).then_some(0);
        };
        let enough = |turned: &[Turned]| settled(turned).len() >= SETTLED;
        turned(&mut stage, &mut duties, link, script, enough)
    });
    let at = statuses.iter().position(late);
    let at = at.expect("a status behind the Report's deadline");
    let ahead = &statuses[at - 1];
    assert!(
        ahead.status.phase == Phase::Serving && ahead.live == 0,
        "the tenure served idle ahead of the deadline: {ahead:?}"
    );
    let held = &statuses[at..at + LATE];
    let given_up = |turned: &Turned| turned.status.entry.and_then(|entry| entry.reports_late);
    assert_eq!(
        given_up(ahead),
        Some(0),
        "the tenure gave up no Report ahead of the deadline: {ahead:?}"
    );
    assert!(
        given_up(&held[0]) >= Some(1),
        "the detached Report counts as given up: {held:?}"
    );
    let counts: Vec<Option<u32>> = statuses[at - 1..].iter().map(given_up).collect();
    assert!(
        counts.windows(2).all(|pair| pair[0] <= pair[1]),
        "the count only rises: {counts:?}"
    );
    assert!(
        (held.iter()).any(|turned| turned.commands == 2 && given_up(turned) >= Some(2)),
        "a status whose table holds two detached Reports counts two given up: {held:?}"
    );
    let mut before = ahead;
    let mut replaced = 0;
    for turned in held {
        let serving = turned.status.entry.and_then(|entry| entry.serving);
        assert!(
            late(turned) && serving == Some(State::Serving),
            "the tenure goes on serving beside its detached Report: {turned:?}"
        );
        assert!(
            turned.commands >= 1 && turned.live == 0 && outstanding(&turned.report) == 0,
            "the table holds reservation commands alone: {turned:?}"
        );
        assert!(
            turned.status.pending >= 1,
            "the detached Report counts as work pending: {turned:?}"
        );
        assert_eq!(
            (turned.status.io, turned.status.completions),
            (ahead.status.io, ahead.status.completions),
            "no count of progress moves: {turned:?}"
        );
        // A Report the device accepted on this turn stands attached, and every other command of the table is a
        // Report past its deadline.
        if turned.reports > before.reports {
            replaced += 1;
            assert_eq!(
                turned.status.pending,
                u64::from(turned.commands) - 1,
                "the Report accepted on this turn counts as no work pending: {turned:?}"
            );
        }
        before = turned;
    }
    assert!(
        replaced > 0,
        "the device accepted a further Report beside a detached one: {held:?}"
    );
    assert!(
        (held.iter()).any(|turned| turned.commands == 2 && turned.status.pending == 2),
        "a status whose table holds two detached Reports counts both: {held:?}"
    );
    for turned in settled(&statuses) {
        assert!(
            turned.live == 0 && outstanding(&turned.report) == 0,
            "the tenure stayed idle: {turned:?}"
        );
        assert_eq!(
            (turned.status.io, turned.status.pending),
            (ahead.status.io, 0),
            "the late terminal ends the Report's count and moves no other: {turned:?}"
        );
    }
}

/// A tenure whose payload command stays outstanding reads no progress, whatever its Reports do. The device holds a
/// GET's read while the serving machine's Reports go on ending, one a turn. Between the first and the last status
/// built over the held read the device accepted two further Reports or more, so a Report ended between them, and
/// no payload or metadata command did. The later status carries the earlier one's `io` and `completions`, and
/// both carry the read and its request as work pending, so a heartbeat over the later one adds nothing to the
/// detector's progress sum. The device then ends the read as failed, and the status behind that end raises `io` by
/// each command the volume's report counts as ended since, the failed read among them. Once the request is
/// answered and has left the owner's records, the status reads one completion more and no work pending. Every
/// status of the tenure reads `pending` at the commands the report counts at the device beside the live requests.
#[test]
fn a_payload_command_held_at_the_device_reads_no_progress_while_reports_end() {
    const HELD: usize = 8;
    fn holding(turned: &Turned) -> bool {
        let report = &turned.report;
        turned.live == 1 && report.reads_submitted > report.reads_done + report.reads_failed
    }
    let statuses = staged(|mut stage| {
        let link = leaked();
        let mut duties = unlinked_duties(&stage).linked(Linked {
            status_us: ROUND_US,
            ..linked(link)
        });
        let mut sent = None;
        let held = |turned: &[Turned]| turned.iter().filter(|turned| holding(turned)).count();
        let script = |rounds: &Rounds<'_>, turned: &[Turned]| {
            if held(turned) < HELD {
                read_held(rounds, &mut sent);
            } else if rounds.frozen.get() {
                let read = rounds.control.held()[0].token;
                let failed = Fault::Status(DeviceStatus::Kernel(-5));
                rounds.control.fault(read, failed);
                rounds.frozen.set(false);
            }
        };
        let enough = |turned: &[Turned]| {
            (turned.last()).is_some_and(|last| last.report.reads_failed > 0 && last.live == 0)
        };
        turned(&mut stage, &mut duties, link, script, enough)
    });
    for turned in &statuses {
        assert_eq!(
            turned.status.pending,
            outstanding(&turned.report) + u64::from(turned.live),
            "the commands at the device and the live requests, and no Report: {turned:?}"
        );
    }
    let held: Vec<&Turned> = statuses.iter().filter(|turned| holding(turned)).collect();
    let (earlier, later) = (held[0], held[held.len() - 1]);
    assert!(
        later.reports >= earlier.reports + 2,
        "a Report ended between the two statuses: {earlier:?} then {later:?}"
    );
    assert_eq!(
        ended(&later.report),
        ended(&earlier.report),
        "no payload or metadata command ended between them"
    );
    assert_eq!(
        (later.status.io, later.status.completions),
        (earlier.status.io, earlier.status.completions),
        "the Reports that ended moved no count: {earlier:?} then {later:?}"
    );
    assert_eq!(
        (earlier.status.pending, later.status.pending),
        (2, 2),
        "each status carries the held read and its one request as work pending: {earlier:?} then {later:?}"
    );
    let failed = (statuses.iter()).find(|turned| turned.report.reads_failed > 0);
    let failed = failed.expect("a status behind the failed read");
    assert_eq!(
        (failed.report.reads_failed, later.report.reads_failed),
        (1, 0),
        "the held read ended failed: {failed:?}"
    );
    assert_eq!(
        failed.status.io - later.status.io,
        ended(&failed.report) - ended(&later.report),
        "a command that ends failed counts as one that ended: {later:?} then {failed:?}"
    );
    let drained = statuses.last().expect("a status behind the request's end");
    assert_eq!(
        (drained.status.completions, drained.status.pending),
        (later.status.completions + 1, 0),
        "the answered request and its ended read leave no work pending: {drained:?}"
    );
}

/// The kinds of command that take a slot of the volume's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Payload,
    Metadata,
    Reservation,
}

/// The statuses a tenure published, one a turn, across refused submits of `command`. Once the tenure serves (for a
/// payload command with the client's session active, for a metadata command with a command of its capture pass at
/// the device), the device refuses every reservation submit, which holds back the tenure's Reports. For a payload
/// or a metadata command it also refuses the next three payload or metadata submits: a payload tenure's client
/// then sends one GET, whose read the device refuses, and a metadata tenure's capture pass goes on staging its unit
/// commands. The tenure ends twelve statuses later.
fn turned_across_refusals(command: Command) -> Vec<Turned> {
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    crate::host::serve::tests::inline(|| {
        staged_over(warm_volume_certified(0), |mut stage| {
            let link = leaked();
            let duties = match command {
                Command::Metadata => capture_duties_under(&stage, policy_every(1_000_000)),
                Command::Payload | Command::Reservation => unlinked_duties(&stage),
            };
            let mut duties = duties.linked(Linked {
                status_us: ROUND_US,
                ..linked(link)
            });
            let registry = stage.registry.clone();
            let refusing_from = Cell::new(None);
            let script = |rounds: &Rounds<'_>, turned: &[Turned]| {
                let Some(last) = turned.last() else {
                    return;
                };
                let ready = last.status.phase == Phase::Serving
                    && match command {
                        Command::Payload => rounds.client.borrow().state() == SessionState::Active,
                        Command::Metadata => outstanding(&last.report) > 0,
                        Command::Reservation => true,
                    };
                if !ready || refusing_from.get().is_some() {
                    return;
                }
                refusing_from.set(Some(turned.len()));
                // A Report the device's queue refuses as full ends the turn's submits, the payload and metadata ones
                // behind it among them, so a tenure whose payload or metadata submit the device is to refuse holds its
                // Reports back by a refusal the queue does not give.
                registry.borrow_mut().refuse = Some(match command {
                    Command::Payload | Command::Metadata => RefusalReason::InvalidRange,
                    Command::Reservation => RefusalReason::QueueFull,
                });
                if command != Command::Reservation {
                    for _ in 0..3 {
                        rounds.control.refuse_next(full);
                    }
                }
                if command == Command::Payload {
                    rounds.get(1);
                }
            };
            let enough = |turned: &[Turned]| {
                (refusing_from.get()).is_some_and(|from| turned.len() >= from + 12)
            };
            turned(&mut stage, &mut duties, link, script, enough)
        })
    })
}

/// A refused submit stays out of both counts. For each kind of command, two statuses of a tenure stand on either
/// side of a submit the device refused, with nothing else between them: no command accepted, none ended, and no
/// request arrived or answered. The later status carries the earlier one's `io` and `pending`, and every status of
/// the tenure reads `pending` at the payload and metadata commands the volume's report counts at the device beside
/// the live requests. With its Reports refused, a payload or a metadata tenure shows a status over a command at the
/// device and no reservation command in the table.
#[test]
fn a_refused_submit_of_each_kind_moves_neither_io_nor_pending() {
    for command in [Command::Payload, Command::Metadata, Command::Reservation] {
        let statuses = turned_across_refusals(command);
        let refused = |turned: &Turned| match command {
            Command::Payload => turned.report.reads_refused,
            Command::Metadata => turned.report.metadata_refused,
            Command::Reservation => turned.unreserved as u64,
        };
        let apart = statuses
            .windows(2)
            .find(|pair| still(&pair[0], &pair[1]) && refused(&pair[1]) > refused(&pair[0]));
        let apart = apart.unwrap_or_else(|| {
            panic!(
                "{command:?}: two statuses with only a refused submit between them: {statuses:?}"
            )
        });
        let (earlier, later) = (&apart[0].status, &apart[1].status);
        assert_eq!(
            (later.io, later.pending),
            (earlier.io, earlier.pending),
            "{command:?}: {apart:?}"
        );
        for turned in &statuses {
            assert_eq!(
                turned.status.pending,
                outstanding(&turned.report) + u64::from(turned.live),
                "{command:?}: the commands at the device and the live requests: {turned:?}"
            );
        }
        // With the tenure's Reports refused, a payload or metadata command stands at the device beside no
        // reservation command.
        let alone = |turned: &Turned| {
            let held = outstanding(&turned.report);
            held > 0 && held == u64::from(turned.commands)
        };
        assert!(
            command == Command::Reservation || statuses.iter().any(alone),
            "{command:?}: a status over a command at the device and no reservation command: {statuses:?}"
        );
    }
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
    unreserved: u32,
    captured: u64,
}

/// [`churned_over`] a fresh warm volume; `unnamed` writes the stored shard record with no standby before the tenure.
fn churned(
    policy: Option<crate::storage::CapturePolicy>,
    rolling: bool,
    unnamed: bool,
    limit: usize,
) -> Churned {
    churned_each((false, VIEW_US, 0), policy, (rolling, unnamed), limit)
}

fn churned_each(
    (periodic, status_us, rest): (bool, u64, usize),
    policy: Option<crate::storage::CapturePolicy>,
    (rolling, unnamed): (bool, bool),
    limit: usize,
) -> Churned {
    let volume = warm_volume_certified(1);
    if unnamed {
        crate::failover::takeover::tests::designate(&volume.0, None);
    }
    churned_over_each(volume, policy, rolling, (limit, periodic, status_us, rest))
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
    churned_over_each(volume, policy, rolling, (limit, false, VIEW_US, 0))
}

fn churned_over_each(
    volume: (Shared, crate::storage::device::sim::Media),
    policy: Option<crate::storage::CapturePolicy>,
    rolling: bool,
    (limit, periodic, status_us, rest): (usize, bool, u64, usize),
) -> Churned {
    use super::step_tests::{Churn, step_duties};
    staged_over(volume, |mut stage| {
        stage.rounds.write_once(&layout());
        let link = leaked();
        let mut duties = step_duties(&stage, policy);
        duties.period_only = periodic;
        if rolling {
            duties = duties.rolling(super::roll_tests::deadline(), 0);
        }
        let mut duties = duties.linked(Linked {
            status_us,
            ..linked(link)
        });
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
                if matches!(duties.open(), Open::Opened | Open::Stopped) && entries.len() >= rest {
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
            unreserved: churn.unreserved,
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
    crate::host::serve::tests::inline(|| {
        use crate::failover::report::alarm_tests::{controls, fired_on_entries, window_of};
        let window = window_of("handoff-due");
        let policy = || Some(super::capture_tests::policy_every(super::step_tests::NEVER));
        let Churned {
            exit,
            entries: stuck,
            raised_by,
            ..
        } = churned_each((true, VIEW_US, 0), policy(), (true, true), 2 * window + 4);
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
        } = churned_each(
            (false, 4 * VIEW_US, 2),
            policy(),
            (true, false),
            2 * window + 4,
        );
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
        assert_eq!(twin, controls::handoff_due(), "handoff-due: {rolled:?}");
        assert_eq!(fired_on_entries("handoff-due", &stuck), 1, "{stuck:?}");
        assert_eq!(fired_on_entries("handoff-due", &rolled), 0, "{rolled:?}");
    });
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
    crate::host::serve::tests::inline(|| {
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
    });
}

/// A capture pass that lasts longer than the window of `publication-stuck` fires the row only where it cannot settle
/// the publication by going on, or keeps PUTs waiting. A tenure owes a publication from the turn its log opens with
/// room, as the start's reading of the log ahead makes one due, and the pass that starts for it is held for twice the
/// row's window. Held between two unit writes, a tenure's first such pass reads no publication due on each status of
/// the hold, and the row stays silent. So does a pass held there for a later publication of a tenure that dropped a
/// pass and settled since. Each status reads the publication due, and the row fires once, where a pass was dropped and
/// the next one is held at the same place, where FILLs and INVALIDATEs go on until the journal has no room for a record
/// of the largest size, and where the first pass is held with every unit written, as while no view reads the store.
#[test]
fn a_long_pass_fires_the_publication_stuck_row_only_where_it_cannot_settle_by_going_on() {
    use super::capture::Pass;
    use super::step_tests::{Churn, NEVER, step_duties};
    use crate::failover::report::Gauge;
    use crate::failover::report::alarm_tests::{fired_on_entries, window_of};
    use crate::host::lane::{PASS_HOOK, Point};
    thread_local! {
        static HELD: Cell<Option<Point>> = const { Cell::new(None) };
    }
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            PASS_HOOK.set(None);
        }
    }
    let _cleared = Cleared;
    PASS_HOOK.set(Some(&|point, _| point.is_some() && point == HELD.get()));
    let limit = 2 * window_of("publication-stuck") + 4;
    for (at, drops, settles, fills, stuck) in [
        (Point::UnitWritten(1), false, false, false, false),
        (Point::UnitWritten(1), true, false, false, true),
        (Point::UnitWritten(1), true, true, false, false),
        (Point::UnitWritten(1), false, false, true, true),
        (Point::UnitsVerified, false, false, false, true),
    ] {
        HELD.set(Some(at));
        let (exit, entries, abandoned) = crate::host::serve::tests::inline(|| {
            staged_over(warm_volume_certified(1), |mut stage| {
                stage.rounds.write_once(&layout());
                let link = leaked();
                let policy = super::capture_tests::policy_every(NEVER);
                let mut duties = step_duties(&stage, Some(policy)).linked(Linked {
                    status_us: VIEW_US,
                    ..linked(link)
                });
                let storage = stage.storage;
                let (mut churn, mut entries, mut owed) = (Churn::new(), Vec::new(), 0);
                let (served, _) = stage.serve_until(
                    |_, _, _| {},
                    |owner, now| {
                        let exit = duties.turn(owner, now);
                        let status = link.status.take();
                        let capture = duties.capture.as_mut().expect("a capture policy");
                        let held = match at {
                            Point::UnitsVerified => matches!(capture.pass, Pass::Proving { .. }),
                            _ => matches!(capture.pass, Pass::Writing { .. }),
                        };
                        let dropped = capture.abandoned == 1;
                        let settled = capture.published == 1;
                        if held && drops && !dropped {
                            capture.dropped = true;
                            HELD.set(None);
                        } else if dropped && settled == settles {
                            HELD.set(Some(at));
                        }
                        let counts = match (drops, settles, fills) {
                            (true, true, _) => held && settled,
                            (true, false, _) => dropped,
                            (false, _, true) => held && storage.room_out(),
                            (false, _, false) => held,
                        };
                        if counts {
                            entries.extend(status.and_then(|status| status.entry));
                        }
                        if exit.is_some() {
                            return exit;
                        }
                        if entries.len() >= limit {
                            assert!(held, "{at:?}: the statuses end inside a held pass");
                            return Some(Exit::Stopped);
                        }
                        if duties.open() == Open::Opened {
                            if owed == u64::from(settled) {
                                assert!(!storage.room_out(), "{at:?}: the log has room");
                                duties.owe_publication();
                                owed += 1;
                            }
                            if fills {
                                churn.step(owner, storage, now);
                            }
                        }
                        None
                    },
                );
                let capture = duties.capture.as_ref().expect("a capture policy");
                assert_eq!(capture.published, u64::from(settles), "{at:?}");
                (served.exit, entries, capture.abandoned)
            })
        });
        let case = format!(
            "held at {at:?}, a pass dropped ahead: {drops}, settled since: {settles}, fills go on: {fills}"
        );
        assert_eq!(
            (exit, abandoned),
            (Exit::Stopped, u64::from(drops)),
            "{case}"
        );
        for entry in &entries {
            assert_ne!(entry.suffix.blocks, Gauge::Unavailable, "{case}: {entry:?}");
            assert_eq!(entry.publication_due, Some(stuck), "{case}: {entry:?}");
        }
        assert_eq!(
            fired_on_entries("publication-stuck", &entries),
            usize::from(stuck),
            "{case}"
        );
    }
}

/// A settled Publish ends what the tenure owes. A capturing tenure churns until a suffix step samples the log's
/// publication signal, which sets the capture's flag, and its capture pass publishes. On every turn the entry the
/// owner builds over [`Duties::observed`] reads `publication_due` true only while the capture holds the publication
/// due and no pass walks, encodes or writes its units: the turn on which the Publish settles reads it false, though
/// the last step's sampled bit is from before the Publish and the next step has not sampled the raised floor.
#[test]
fn a_settled_publish_clears_the_owed_publication_before_the_next_step_samples() {
    crate::host::serve::tests::inline(|| {
        use super::capture::Pass;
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
                    let waits = matches!(
                        capture.pass,
                        Pass::Idle
                            | Pass::Proving { .. }
                            | Pass::Publishing { .. }
                            | Pass::Finishing { .. }
                    );
                    let (owed, published) = (capture.publish_due, capture.published);
                    let entry = owner.report_entry(now, &duties.observed());
                    let reported = entry.and_then(|entry| entry.publication_due);
                    turns.push((
                        (owed, waits),
                        published,
                        duties.due.map(|due| due.publication),
                        reported,
                    ));
                    if exit.is_some() {
                        return exit;
                    }
                    let settled = turns.iter().any(|turn| turn.0.0 && turn.1 == 0)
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
        let due = turns.iter().position(|turn| turn.0.0);
        let due = due.expect("a step samples the publication signal");
        let settled = turns[due..].iter().position(|turn| !turn.0.0);
        let settled = due + settled.expect("the capture's Publish settles");
        assert!(
            turns[settled].1 > 0,
            "a Publish committed: {:?}",
            turns[settled]
        );
        assert!(
            turns[due..settled].iter().any(|turn| !turn.0.1),
            "a pass ran"
        );
        for (turn, ((owed, waits), _, sampled, reported)) in turns.iter().enumerate() {
            assert_eq!(
                *reported == Some(true),
                *owed && *waits,
                "turn {turn}, settled at {settled}, sampled {sampled:?}"
            );
        }
    });
}

/// Why a tenure's suffix reservation refuses `Chain`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refused {
    /// The record's chain holds `MAX_CHAIN` suffixes.
    Cap,
    /// The record's required history fills the delta region, with the chain below its cap.
    Region,
}

/// The warm volume under a shard record that refuses the next tenure's suffix reservation. Beside the fixture's one
/// written suffix the record names, for [`Refused::Cap`], a one-block reservation of each of three later tenures, and
/// for [`Refused::Region`], one later tenure's reservation that ends at the region's bound over the cut. The later
/// tenures wrote no block.
pub(super) fn refusing_volume(refused: Refused) -> (Shared, Media) {
    refusing(warm_volume_certified(0), refused)
}

pub(super) fn refusing((store, media): (Shared, Media), refused: Refused) -> (Shared, Media) {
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
    held: Option<(
        Option<crate::storage::FillReserveError>,
        Option<crate::storage::HeldCause>,
    )>,
    taken: Option<bool>,
    waits: Option<(String, u64, Option<u64>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sent {
    GetUnderTheHold,
    GetBehindIt,
    PutAlone,
}

fn lines_of(sent: Sent) -> (Vec<String>, String) {
    let serve = || staged(|mut stage| lines_on(&mut stage, sent));
    crate::host::serve::tests::inline(serve)
}

fn lines_on(stage: &mut Stage<'_>, sent: Sent) -> (Vec<String>, String) {
    let mut duties = linked_duties(stage, leaked());
    let storage = stage.storage;
    let open = || storage.with_suffix(|log| log.is_open()) == Ok(true);
    let (released, mut request, mut left) = (Cell::new(false), None, 8);
    let (mut prepared, mut published) = (false, false);
    let mut opened = None;
    let (served, record) = stage.serve_until(
        |rounds, turn, stop| {
            let lines = rounds.lines().len();
            let mut client = rounds.client.borrow_mut();
            let active = client.state() == SessionState::Active;
            match (sent, request) {
                (Sent::PutAlone, Some(id)) => {
                    prepared = prepared || client.prepare(id, 0, 0, 60_000).is_ok();
                    published |= client.put_outcome(id) == Some(UploadOutcome::Published);
                }
                (Sent::PutAlone, None) if active => {
                    let now = turn * ROUND_US;
                    let put = client.put(object_key(200), CacheVersion(0), now, 30_000_000);
                    request = put.ok();
                }
                (_, None) if active && open() == (sent == Sent::GetBehindIt) => {
                    drop(client);
                    request = Some(rounds.get(1));
                }
                _ => {}
            }
            let (due, ended) = match sent {
                Sent::GetUnderTheHold => (lines > 0, lines == 2),
                Sent::GetBehindIt => (true, lines == 2),
                Sent::PutAlone => (request.is_some(), published),
            };
            released.set(due);
            left -= u32::from(ended);
            stop.store(left == 0 || turn > 4_000, Ordering::Release);
        },
        |owner, now| {
            let exit = released.get().then(|| duties.turn(owner, now));
            if opened.is_none() && open() {
                let (g, a) = owner.authority_report().tenure;
                opened = Some(format!("fills-open g {} a {} at {now}", g.get(), a.get()));
            }
            exit.flatten()
        },
    );
    assert_eq!(served.exit, Exit::Stopped);
    assert_eq!(published, sent == Sent::PutAlone);
    let lines = record.lines().map(str::to_owned).collect();
    (lines, opened.expect("the log opened"))
}

#[test]
fn a_hold_on_the_fills_ends_in_one_line_at_its_turn_ahead_of_a_get_behind_it_and_with_none() {
    let (lines, opened) = lines_of(Sent::GetUnderTheHold);
    let [recovery, open] = &lines[..] else {
        panic!("{lines:?}");
    };
    assert!(recovery.contains(" until-log-opens "), "{recovery}");
    assert_eq!(*open, opened);

    let (lines, opened) = lines_of(Sent::GetBehindIt);
    let [open, recovery] = &lines[..] else {
        panic!("{lines:?}");
    };
    assert_eq!(*open, opened);
    assert!(recovery.contains(" fills-held 0 none "), "{recovery}");

    let (lines, opened) = lines_of(Sent::PutAlone);
    assert_eq!(lines, [opened]);
}

/// Serves a tenure of duties under `policy` over [`refusing_volume`] until `limit` statuses carried an entry or the
/// tenure ended. The tenure serves no request, and a capture pass's helpers run on the test thread, so the pass
/// takes the same turns in every run.
fn owing(refused: Refused, policy: Option<crate::storage::CapturePolicy>, limit: usize) -> Owing {
    let volume = refusing_volume(refused);
    let serve = || staged_over(volume, |stage| owed_on(stage, policy, limit));
    crate::host::serve::tests::inline(serve)
}

fn owed_on(
    mut stage: Stage<'_>,
    policy: Option<crate::storage::CapturePolicy>,
    limit: usize,
) -> Owing {
    let link = leaked();
    let duties = super::step_tests::step_duties(&stage, policy);
    let mut duties = duties.linked(linked(link));
    let (storage, store) = (stage.storage, stage.store.clone());
    let mut entries = Vec::new();
    let mut closed = false;
    let (mut held, mut taken, mut waits) = (None, None, None);
    let (served, _) = stage.serve_until(
        |_, _, _| {},
        |owner, now| {
            let exit = duties.turn(owner, now);
            closed |= duties.open_again;
            let key = object_key(60);
            let fill = || {
                let version = CacheVersion(0);
                crate::storage::owner_fixture::reserve_at(storage, &key, version, 4, 40)
            };
            let open = storage.with_suffix(|log| log.is_open()) == Ok(true);
            if duties.open_again && !open && held.is_none() {
                held = Some((fill().err(), owner.fills_held().map(|held| held.cause)));
                let ended = (owner.recovery_report())
                    .phase(crate::storage::RecoveryPhase::Initialization)
                    .end;
                waits = crate::host::serve::fills_wait(owner).map(|wait| {
                    let units = owner.fills_held().map_or(0, |held| held.units);
                    (wait.to_string(), units, ended)
                });
            }
            if closed && open && taken.is_none() {
                taken = Some(fill().is_ok());
            }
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
        held,
        taken,
        waits,
    }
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
/// a firing, sorted. The rows are judged for a monitor whose first report of the writer boot carries the tenure's
/// first status, so each tenure count's first reading is its baseline; a monitor that holds the writer's report one
/// sequence below with no entry of the tenure counts that first reading from zero, and no case here judges it.
/// `store-unknown-rate`, `store-refused-rate` and `store-unavailable-rate`, the three such rows whose window is a
/// time and not a count of reports, measure gains in `entries.store.unknown`, `entries.store.refused` and
/// `entries.store.unavailable`: the first entry reads each of the three counts, and every entry reads them the
/// same, so each rate is zero.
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
    assert_eq!(
        timed,
        [
            ("store-unknown-rate", "entries.store.unknown"),
            ("store-refused-rate", "entries.store.refused"),
            ("store-unavailable-rate", "entries.store.unavailable"),
        ]
    );
    let counts = |entry: &VolumeEntry| {
        let store = entry.store;
        (store.unknown, store.refused, store.unavailable)
    };
    let first = counts(&entries[0]);
    assert!(
        first.0.is_some() && first.1.is_some() && first.2.is_some(),
        "the three store counts on the first entry: {first:?}"
    );
    for entry in entries {
        assert_eq!(counts(entry), first, "{entry:?}");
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
/// serving [`plateau`], so `owner-stalled` fires once on both, and each tenure's firings are compared whole. The
/// held tenure's count of refused capture starts rises from status to status, so `replacement-refused` fires once
/// on it and stays silent on its twin.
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
            &[
                "chain-at-cap",
                "owner-stalled",
                "publication-stuck",
                "replacement-refused",
            ],
            &["chain-at-cap", "owner-stalled"],
        ),
        Refused::Region => (
            &["owner-stalled", "publication-stuck", "replacement-refused"],
            &["owner-stalled"],
        ),
    };
    // The storage holds more slots than the policy's bound admits, so every capture start is refused.
    let stuck = owing(refused, Some(policy_bounded(NEVER, 1)), limit);
    let entries = &stuck.entries;
    assert_eq!(stuck.exit, Exit::Stopped, "{refused:?}");
    assert!(stuck.closed, "{refused:?}: the open settled closed");
    assert_eq!(
        (stuck.held, stuck.taken),
        (
            Some((
                Some(crate::storage::FillReserveError::Bootstrapping),
                Some(crate::storage::HeldCause::Tail)
            )),
            None
        ),
        "{refused:?}: behind an open that settled with the log closed a FILL is refused its reservation"
    );
    let (line, units, ended) = stuck
        .waits
        .clone()
        .expect("the held tenure states its hold");
    let tick = ended.expect("the load ended");
    assert!(
        units > 0
            && line
                == format!(
                    "fills: {units} units held until the log opens, since the load ended at tick {tick}"
                ),
        "{refused:?}: {line}"
    );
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
    // The count of refused capture starts rises on each status behind the first, which is the one run that
    // `replacement-refused` fires on.
    for pair in entries.windows(2) {
        let rose = pair[0].captures.refused < pair[1].captures.refused;
        assert!(
            pair[0].captures.refused.is_some() && rose,
            "{refused:?}: {pair:?}"
        );
    }
    assert_eq!(
        (stuck.published, stuck.ended.0, stuck.ended.1),
        (0, Open::Opened, false),
        "{refused:?}"
    );

    let commits = owing(refused, Some(policy_every(NEVER)), limit);
    let entries = &commits.entries;
    assert_eq!(commits.exit, Exit::Stopped, "{refused:?}");
    assert!(commits.closed, "{refused:?}: the open settled closed");
    assert_eq!(
        commits.taken,
        Some(true),
        "{refused:?}: behind the Publish and the log's open the FILL reserves"
    );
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
/// and `publication-stuck` and `replacement-refused` once each while the owed Publish is held.
#[test]
fn a_held_publication_at_a_chain_at_its_cap_gives_the_publication_stuck_row() {
    a_held_publication_fires_the_row_and_a_committed_one_is_its_twin(Refused::Cap);
}

/// A required history that fills the delta region refuses the reservation with the chain below its cap:
/// `chain-at-cap` stays silent, `owner-stalled` fires once on both tenures, and `publication-stuck` and
/// `replacement-refused` once each while the owed Publish is held.
#[test]
fn a_held_publication_at_a_full_delta_region_gives_the_publication_stuck_row() {
    a_held_publication_fires_the_row_and_a_committed_one_is_its_twin(Refused::Region);
}

/// A wire PUT under a tenure whose suffix reservation was refused. The record's required history fills the delta
/// region, so the open settles with the log closed and the capture owes the Publish that reopens it. Every capture
/// start is refused, so the Publish stays owed and the owner's entry reads `publication_due` true, the value the
/// row `publication-stuck` fires on. The log is required and never opened, and the client's PUT of an empty object
/// waits for the open ahead of its grant: the owner counts one PREPARE that began a wait for journal room and no
/// reservation refused under a cause of the log, so the PUT reached its PREPARE and was granted nothing, and from
/// its start to its end the volume submits no payload write, where a granted PUT of an empty object submits the
/// write of its record's header.
#[test]
fn a_put_under_a_refused_suffix_reservation_waits_ahead_of_its_grant_while_the_publish_is_owed() {
    use super::capture_tests::policy_bounded;
    use super::step_tests::NEVER;
    /// Rounds the upload gets from its start.
    const ROUNDS: u64 = 4_000;
    /// The upload's wait. The owner's deadline counts whole milliseconds from the BEGIN, so it follows the client's.
    const WAIT_US: u64 = 200_500;
    let volume = refusing_volume(Refused::Region);
    let serve = || {
        staged_over(volume, |mut stage| {
            let link = leaked();
            let duties = super::step_tests::step_duties(&stage, Some(policy_bounded(NEVER, 1)));
            let mut duties = duties.linked(linked(link));
            let storage = stage.storage;
            // What each turn of the owner shows the client's side: whether the open settled closed with its
            // Publish owed, the payload writes the volume submitted, the PREPAREs that began a wait for journal
            // room and the reservations the owner refused under a cause of the log so far, the log's requirement
            // and opening, and the entry's `publication_due`.
            let (owed, counts) = (Cell::new(false), Cell::new((0_u64, 0_u64, 0_u64)));
            let (log, due) = (Cell::new(None), Cell::new(None));
            // The upload, with whether it is prepared, its first round and the three counts at its start.
            let mut upload = None;
            let mut ended = None;
            let mut waited = None;
            let (served, _) = stage.serve_until(
                |rounds, turn, stop| {
                    let mut client = rounds.client.borrow_mut();
                    if !owed.get() || client.state() != SessionState::Active {
                        return;
                    }
                    let (id, prepared, from, before) = upload.get_or_insert_with(|| {
                        let begun =
                            client.put(object_key(200), CacheVersion(0), turn * ROUND_US, WAIT_US);
                        let id = begun.expect("premise: the client starts its PUT");
                        (id, false, turn, counts.get())
                    });
                    *prepared = *prepared || client.prepare(*id, 0, 0, 60_000).is_ok();
                    if let Some(outcome) = client.put_outcome(*id) {
                        let (writes, waits, causes) = counts.get();
                        let rose = (writes - before.0, waits - before.1, causes - before.2);
                        ended = Some((outcome, rose, owed.get(), log.get(), due.get()));
                        waited = Some(turn - *from);
                        stop.store(true, Ordering::Release);
                    }
                    assert!(turn < *from + ROUNDS, "the client decides its PUT");
                },
                |owner, now| {
                    let exit = duties.turn(owner, now);
                    let owes = (duties.capture.as_ref()).is_some_and(|capture| capture.publish_due);
                    owed.set(duties.open_again && owes);
                    let puts = owner.put_report();
                    counts.set((
                        owner.volume_report().writes_submitted,
                        puts.journal_waits,
                        puts.reserve_refused_history_unready + puts.reserve_refused_history_full,
                    ));
                    log.set((storage.with_suffix(|log| (log.required(), log.is_open()))).ok());
                    let entry = owner.report_entry(now, &duties.observed());
                    due.set(entry.and_then(|entry| entry.publication_due));
                    exit
                },
            );
            (served.exit, ended, waited)
        })
    };
    let (exit, ended, waited) = crate::host::serve::tests::inline(serve);
    assert_eq!(exit, Exit::Stopped);
    let deadline = WAIT_US.div_ceil(ROUND_US);
    assert!(
        waited.is_some_and(|rounds| (deadline - 40..deadline).contains(&rounds)),
        "the owner answers each PREPARE that comes again and refuses the upload inside the 4 ms ahead of its \
         deadline, {deadline} rounds from its start; the wrong form leaves the PREPAREs unanswered and the upload \
         ends at the client's resend budget, 63 ms: {waited:?}"
    );
    assert_eq!(
        ended,
        Some((
            UploadOutcome::Failed(crate::net::Status::Contended),
            (0, 1, 0),
            true,
            Some((true, false)),
            Some(true)
        )),
        "the PUT's outcome, its payload writes, its wait for journal room and its refusals under a cause of the log, the owed Publish, the log required and unopened, and the entry's publication_due"
    );
}

#[test]
fn a_refused_capture_start_pages_over_a_lost_unit_beside_a_damaged_one_and_not_over_the_damage_alone()
 {
    use super::capture_tests::{policy_bounded, staged_losing_a_unit};
    use super::step_tests::NEVER;
    use crate::failover::report::Damage;
    use crate::failover::report::alarm_tests::fired_on_entries;
    use crate::storage::warm_sim::layout;
    for (lost, account) in [
        (true, (Some(Damage::Unread), 1, 1)),
        (false, (Some(Damage::Header), 1, 0)),
    ] {
        let volume = refusing(crate::host::serve::tests::warm_volume_wide(), Refused::Cap);
        let named = shard_record(&volume.0).checkpoint.expect("a checkpoint");
        let counts = layout()
            .prefix_unit(named.slot, 0)
            .expect("the slot's unit 0");
        volume.1.borrow_mut()[counts as usize * crate::storage::IO_UNIT] ^= 0xff;
        let policy = Some(policy_bounded(NEVER, 1));
        let owing = crate::host::serve::tests::inline(|| match lost {
            true => staged_losing_a_unit(volume, |stage| owed_on(stage, policy, 6)),
            false => staged_over(volume, |stage| owed_on(stage, policy, 6)),
        });
        let entries = &owing.entries;
        assert_eq!(
            (&owing.exit, owing.published),
            (&Exit::Stopped, 0),
            "lost {lost}"
        );
        let refused: Vec<_> = entries.iter().map(|entry| entry.captures.refused).collect();
        assert!(
            refused.last() > refused.first(),
            "lost {lost}, premise: a capture start is refused between two reports: {refused:?}"
        );
        assert_eq!(
            ["retention-damage", "replacement-refused"].map(|id| fired_on_entries(id, entries)),
            [1, usize::from(lost)],
            "lost {lost}: {refused:?}"
        );
        for entry in entries {
            let kept = entry.retention.expect("the load's account");
            assert_eq!(
                (kept.first_damage, kept.failed_units, kept.unread_units),
                account,
                "lost {lost}"
            );
            assert_eq!(entry.publication_due, Some(true), "lost {lost}");
        }
    }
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
/// of the shipped catalog that reads an entry signal on a window of reports stays silent over these statuses, as
/// [`fired_rows`] judges them, and the three rows on a window of time read counts that stay constant across the
/// status entries.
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

#[test]
fn rolling_duties_with_no_capture_policy_start_no_roll_at_their_bound_and_hold_their_standby_s_restart()
 {
    crate::host::serve::tests::inline(|| {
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
            raised_by.is_some_and(|due| due.handoff || due.publication),
            "a signal of the suffix at its bound raised roll_due: {raised_by:?}"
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
    });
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
    crate::host::serve::tests::inline(|| {
        use crate::failover::report::alarm_tests::window_of;
        use crate::failover::rollout::tests::admitted_pairs;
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
            second.unreserved > 0 && second.refused.is_empty(),
            "the storage refuses each FILL at its reservation, since the stopped open left the log closed: {} refused there, {:?} at their publication",
            second.unreserved,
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
    });
}

#[path = "duties_store_window_tests.rs"]
mod store_window_tests;
