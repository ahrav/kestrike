use super::super::capture::nanos;
use super::*;
use crate::failover::records::Namespace;
use crate::host::lane::Done;
use crate::net::{SessionState, UploadOutcome};
use crate::storage::checkpoint::LostTries;
use crate::storage::owner_fixture::set_clock;

const LOST: usize = 3;

const VIEW_TURNS: u64 = VIEW_US / ROUND_US;

fn submits(before: (Open, bool)) -> bool {
    before == (Open::Confirming, true) || before == (Open::Opening, false)
}

fn release_at_a_due_view<S: Store>(
    duties: &mut Duties<'_, S, MemLog, TestPlatform>,
    now: u64,
) -> bool {
    let due = now >= duties.view_at;
    if due {
        duties.lane.inline_mut().release_all();
    }
    due
}

#[test]
fn a_waiting_put_publishes_behind_three_opens_that_lost_their_try_and_ran_again_in_the_next_turn() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let (mut duties, _) = inline_duties(&stage);
        let (storage, store) = (stage.storage, stage.store.clone());
        let committed = shard_commits(&store);
        let mut put: Option<(RequestId, bool)> = None;
        let outcome = Cell::new(None::<(u64, UploadOutcome)>);
        let turn_now = Cell::new(0_u64);
        let mut released = false;
        let mut opens: Vec<(u64, bool)> = Vec::new();
        let mut asks: Vec<u64> = Vec::new();
        let mut free: Vec<bool> = Vec::new();
        let (mut opened_at, mut waited, mut written) = (None, true, 0);
        let (mut report, mut lost) = (None, LostTries::default());
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if rounds.client.borrow().state() != SessionState::Active {
                    return;
                }
                let mut client = rounds.client.borrow_mut();
                let now = turn * ROUND_US;
                if put.is_none()
                    && let Ok(id) = client.put(object_key(200), CacheVersion(0), now, 30_000_000)
                {
                    put = Some((id, false));
                }
                if let Some((id, prepared)) = put.as_mut() {
                    if !*prepared {
                        *prepared = client.prepare(*id, 0, 0, 60_000).is_ok();
                    }
                    if outcome.get().is_none()
                        && let Some(ended) = client.put_outcome(*id)
                    {
                        outcome.set(Some((turn_now.get(), ended)));
                        let _ = client.retire(*id);
                    }
                }
                if outcome.get().is_some() || turn > 4_000 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                set_clock(storage, &[Some(nanos(now))]);
                let turn = now / ROUND_US;
                turn_now.set(turn);
                if !released {
                    let exit = duties.turn(owner, now);
                    released = owner.put_report().journal_waits == 1
                        && release_at_a_due_view(&mut duties, now);
                    return exit;
                }
                let before = (duties.open, duties.writing);
                let held = submits(before) && opens.len() < LOST;
                let exit = match held {
                    true => (storage.with_suffix(|_| duties.turn(owner, now)))
                        .expect("the capture mutex"),
                    false => duties.turn(owner, now),
                };
                if submits(before) && (duties.open, duties.writing) == (Open::Opening, true) {
                    opens.push((turn, held));
                }
                if !opens.is_empty() && opened_at.is_none() {
                    let puts = owner.put_report();
                    asks.push(puts.run_waits);
                    free.push(!duties.writing && duties.lane.outstanding() == 0);
                    waited &= puts.journal_waits == 1 && puts.published == 0;
                    opened_at = log_open(storage).then_some(turn);
                    written = shard_commits(&store) - committed;
                }
                (report, lost) = (Some(owner.put_report()), owner.report().lane_lost);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let first = opens.first().expect("the tenure's first Open").0;
        let behind: Vec<(u64, bool)> = opens.iter().map(|(at, held)| (at - first, *held)).collect();
        assert_eq!(
            behind,
            [(0, true), (2, true), (4, true), (6, false)],
            "each Open that lost its try runs again in the turn behind its adoption, two turns behind its own \
             submit, and the fourth runs with the mutex free: {opens:?}, the log opened at {opened_at:?}, the \
             PUT ended {:?}, its asks {asks:?}",
            outcome.get()
        );
        let opened_at = opened_at.expect("the log opens");
        assert_eq!(
            free,
            [false, true, false, true, false, true, false],
            "the turn that adopts a lost Open submits none, so the lane stands idle for the other duties"
        );
        assert_eq!(
            opened_at,
            first + 2 * LOST as u64,
            "the fourth Open opens the log"
        );
        let placements = LostTries {
            placement: LOST as u64,
            ..LostTries::default()
        };
        assert_eq!(
            lost, placements,
            "the owner's report holds the three lost placements"
        );
        assert!(
            waited,
            "the PUT waits for the journal, unpublished, until the log opens"
        );
        assert!(
            asks.len() == 2 * LOST + 1
                && asks
                    .windows(2)
                    .take(2 * LOST - 1)
                    .all(|at| at[1] == at[0] + 1),
            "the waiting PUT asks the journal for room in every turn the log stays closed: {asks:?}"
        );
        let (published_at, ended) = outcome.get().expect("the PUT ends inside the run");
        assert_eq!(
            ended,
            UploadOutcome::Published,
            "the PUT that waited publishes"
        );
        assert!(
            published_at <= opened_at + 8 && published_at < first + VIEW_TURNS,
            "the PUT publishes within eight turns of the log's opening, inside one view period of the first \
             Open: published at {published_at}, opened at {opened_at}, first Open at {first}"
        );
        let report = report.expect("a turn behind the release");
        assert_eq!(
            (
                report.published,
                report.refused_journal,
                report.failed_publish
            ),
            (1, 0, 0),
            "the owner refused no PUT for its journal: {report:?}"
        );
        assert_eq!(
            written, 3,
            "the Confirm, the certification and the reservation: no Open writes what the record holds"
        );
    });
}

struct BusyBehindAWrite {
    store: Recorder,
    armed: Rc<Cell<bool>>,
}

impl Store for BusyBehindAWrite {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = self.store.write(key, write);
        if self.armed.take() {
            crate::storage::SUFFIX_BUSY.set(1);
        }
        outcome
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

#[test]
fn an_open_s_retries_behind_a_lost_placement_and_a_lost_write_of_the_log_send_nothing_the_record_holds()
 {
    staged_over(warm_volume_certified(0), |mut stage| {
        let calls = Calls::over(&stage.store);
        let armed = Rc::new(Cell::new(false));
        let busy = BusyBehindAWrite {
            store: calls.recorder.clone(),
            armed: Rc::clone(&armed),
        };
        let lane = Lane::inline(
            Client::open(busy, MemLog::default()).unwrap(),
            stage.storage,
        );
        let mut duties = duties_over(lane);
        duties.lane.inline_mut().hold();
        let (storage, store) = (stage.storage, stage.store.clone());
        let before = shard_commits(&store);
        let mut released = false;
        let mut opens: Vec<(u64, usize, usize)> = Vec::new();
        let mut losses: Vec<(u64, LostTries)> = Vec::new();
        let mut last = LostTries::default();
        let opened = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, turn, stop| {
                if opened.get() || turn > 4_000 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let turn = now / ROUND_US;
                if !released {
                    let exit = duties.turn(owner, now);
                    released = release_at_a_due_view(&mut duties, now);
                    return exit;
                }
                let submits = submits((duties.open, duties.writing));
                let nth = opens.len();
                let requests = calls.borrow().len();
                let from = (requests, writes(&calls).len());
                armed.set(submits && nth == 1);
                let exit = match submits && nth == 0 {
                    true => (storage.with_suffix(|_| duties.turn(owner, now)))
                        .expect("the capture mutex"),
                    false => duties.turn(owner, now),
                };
                armed.set(false);
                if submits && (duties.open, duties.writing) == (Open::Opening, true) {
                    let requests = calls.borrow().len() - from.0;
                    opens.push((turn, requests, writes(&calls).len() - from.1));
                }
                let lost = owner.report().lane_lost;
                if lost != last {
                    losses.push((turn, lost));
                    last = lost;
                }
                opened.set(duties.open == Open::Opened && log_open(storage));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let first = opens.first().expect("the tenure's first Open").0;
        let each: Vec<_> = (opens.iter())
            .map(|(at, requests, writes)| (at - first, *requests, *writes))
            .collect();
        assert_eq!(
            each,
            [(0, 1, 1), (2, 1, 1), (4, 0, 0)],
            "each Open as its turn behind the first, its store requests and its writes: the first writes the \
             certification and loses its placement, the second writes the reservation and loses its write of \
             the log, and the third sends nothing: {opens:?}, {losses:?}"
        );
        let [placement, both] = [0, 1].map(|open| LostTries {
            placement: 1,
            open,
            ..LostTries::default()
        });
        assert_eq!(
            losses,
            [(first + 1, placement), (first + 3, both)],
            "the report takes the lost placement and the lost write of the log, each at its Open's adoption"
        );
        assert_eq!(
            shard_commits(&store) - before,
            3,
            "the Confirm, the certification and the reservation, as an open that lost no try writes"
        );
        assert!(log_open(storage), "the third Open opens the log");
    });
}

#[test]
fn an_open_left_closed_with_no_lost_try_runs_again_one_view_period_later() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let (mut duties, calls) = inline_duties(&stage);
        let store = stage.store.clone();
        let before = shard_commits(&store);
        let mut closed_at = None;
        let mut opens: Vec<(u64, usize)> = Vec::new();
        let mut lost = LostTries::default();
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, turn, stop| {
                if ended.get() || turn > 4_000 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let turn = now / ROUND_US;
                if closed_at.is_none() {
                    let exit = duties.turn(owner, now);
                    let sent = duties.open == Open::Opening && duties.writing;
                    if !sent || duties.lane.inline_mut().held() != 1 {
                        duties.lane.inline_mut().release();
                        return exit;
                    }
                    duties.lane.inline_mut().release_all();
                    let Some(Done::Open {
                        possible,
                        opened,
                        spent,
                        lost,
                    }) = duties.lane.poll()
                    else {
                        panic!("the lane holds the first Open's completion")
                    };
                    assert!(
                        matches!(opened, Ok((_, true))) && lost == LostTries::default(),
                        "premise: the first Open opens the log and loses no try"
                    );
                    let closed = Done::Open {
                        possible,
                        opened: opened.map(|(read, _)| (read, false)),
                        spent,
                        lost,
                    };
                    closed_at = Some(turn);
                    return exit.or(duties.adopt(owner, closed, now, &mut || now));
                }
                let before = (duties.open, duties.writing);
                let from = writes(&calls).len();
                let exit = duties.turn(owner, now);
                if submits(before) && (duties.open, duties.writing) == (Open::Opening, true) {
                    opens.push((turn, writes(&calls).len() - from));
                }
                lost = owner.report().lane_lost;
                ended.set(opens.len() == 3);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let closed_at = closed_at.expect("the first Open's completion");
        let results = [Ok(true), Ok(false), Ok(false), Ok(false)];
        assert_eq!(
            duties.lane.inline_mut().opens(),
            results,
            "each Open behind the first finds the log its tenure opened and returns it unopened"
        );
        assert_eq!(lost, LostTries::default(), "no Open lost a try");
        let mut from = closed_at;
        for (at, written) in &opens {
            assert!(
                (from + VIEW_TURNS..from + 2 * VIEW_TURNS).contains(at),
                "an Open that left the log closed with no lost try runs again one view period later: \
                 {opens:?} behind the adoption at {closed_at}"
            );
            assert_eq!(*written, 0, "the Open writes nothing: {opens:?}");
            from = at + 1;
        }
        assert_eq!(
            shard_commits(&store) - before,
            3,
            "the first Open's writes alone"
        );
    });
}
