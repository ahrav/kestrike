use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use super::{Duties, Open, Periods, Records};
use crate::failover::attachments::InstanceId;
use crate::failover::fresh::tests::holder;
use crate::failover::records::Host;
use crate::failover::records::{
    Ancestry, Namespace, Record, ShardRecord, Suffix, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::restart::tests::{shard_now, volume_id};
use crate::failover::serving::{Cause, Event};
use crate::failover::takeover::tests::instance_of;
use crate::host::lane::tests::{Locked, SharedLog, bounds, landed, landed_or, locked_client};
use crate::host::lane::{Job, Lane};
use crate::host::serve::loop_tests::{ROUND_US, Rounds, Stage, TestOwner, staged, staged_over};
use crate::host::serve::tests::{content, warm_volume_certified};
use crate::host::{Exit, HostGate, Rerun};
use crate::net::{Outcome as Fetched, RequestId};
use crate::storage::checkpoint::{SuffixBounds, required_history};
use crate::storage::device::sim::Media;
use crate::storage::gate_fixture::{bounds_of, limits};
use crate::storage::owner_fixture::reserve_at;
use crate::storage::store::sim::{Arm, MemLog, Point, Recorder, Shared, hooked};
use crate::storage::store::{Client, Item, Key, Outcome, Store, Unavailable, WatermarkLog, Write};
use crate::storage::store_tests::{client as store_client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{object_key, storage as test_storage};
use crate::storage::{
    CacheVersion, CpuSet, Disk, FillPublishError, LoadedEnds, Storage, WorkBudget, WritableFill,
};

const VIEW_US: u64 = TEST_VIEW_US;

#[path = "duties_open_retry_tests.rs"]
mod open_retry_tests;

pub(crate) const TEST_VIEW_US: u64 = 2_500;

pub(crate) fn periods() -> Periods {
    let bounds = bounds_of(limits());
    Periods::new(&bounds, TEST_VIEW_US, 50 * TEST_VIEW_US, (500, 1_000)).unwrap()
}

pub(crate) fn brisk_periods() -> Periods {
    let bounds = bounds_of(limits());
    Periods::new(&bounds, 500, 50 * TEST_VIEW_US, (100, 200)).unwrap()
}

fn instance(host: Host) -> Option<InstanceId> {
    Some(instance_of(host))
}

pub(crate) fn records() -> Records<'static> {
    records_of(volume_id())
}

/// The records of `host`'s duties over the restart fixtures' volume.
pub(crate) fn records_for(host: Host) -> Records<'static> {
    Records {
        holder: crate::failover::takeover::tests::holder_of(host),
        instance: &instance,
    }
}

fn records_of(volume: VolumeId) -> Records<'static> {
    Records {
        holder: crate::failover::poll::Holder { volume, ..holder() },
        instance: &instance,
    }
}

/// Every store request a duties' recorder issued, in issue order as `(write, key)`.
#[derive(Clone)]
struct Calls {
    recorder: Recorder,
    issued: Rc<RefCell<Vec<(bool, Key)>>>,
}

impl Calls {
    fn over(store: &Shared) -> Self {
        Self {
            recorder: Recorder::new(store),
            issued: Rc::default(),
        }
    }

    /// The requests issued so far: those an earlier call collected and those the recorder holds.
    fn borrow(&self) -> std::cell::Ref<'_, Vec<(bool, Key)>> {
        let recorded = crate::host::wait_tests::keyed(&self.recorder);
        self.issued.borrow_mut().extend(recorded);
        self.issued.borrow()
    }
}

type InlineDuties<'w> = Duties<'w, Recorder, MemLog, TestPlatform>;

fn duties_over<'w, S: Store, L: WatermarkLog>(
    lane: Lane<'w, S, L, TestPlatform>,
) -> Duties<'w, S, L, TestPlatform> {
    Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        lane,
        records(),
        None,
        bounds(),
        periods(),
    )
}

fn duties_with<'w>(
    stage: &Stage<'w>,
    log: MemLog,
    volume: VolumeId,
    bounds: SuffixBounds,
) -> (InlineDuties<'w>, Calls) {
    let calls = Calls::over(&stage.store);
    let lane = Lane::inline(
        Client::open(calls.recorder.clone(), log).unwrap(),
        stage.storage,
    );
    let duties = Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        lane,
        records_of(volume),
        None,
        bounds,
        periods(),
    );
    (duties, calls)
}

fn inline_duties<'w>(stage: &Stage<'w>) -> (InlineDuties<'w>, Calls) {
    let (mut duties, calls) = duties_with(stage, MemLog::default(), volume_id(), bounds());
    duties.lane.inline_mut().hold();
    (duties, calls)
}

fn writes(calls: &Calls) -> Vec<Key> {
    (calls.borrow().iter())
        .filter(|(write, _)| *write)
        .map(|(_, key)| *key)
        .collect()
}

fn shard_commits(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
}

fn serve_turns<'w>(
    stage: &mut Stage<'w>,
    turns: u64,
    duties: impl FnMut(&mut TestOwner<'w>, u64) -> Option<Exit>,
) -> Exit {
    let mut first = None;
    let (served, _) = stage.serve_until(
        |_, turn, stop| {
            if turn >= *first.get_or_insert(turn) + turns {
                stop.store(true, Ordering::Release);
            }
        },
        duties,
    );
    served.exit
}

/// One turn of `duties` at the turn's sample `now`, on a thread that pauses for `pause_us` between that sample and
/// the turn's later steps: the turn clock reads `now + pause_us` at each reading behind the sample. Returns the
/// turn's exit and the count of those readings.
pub(crate) fn turn_behind_a_pause<'w, S: Store, L: WatermarkLog, D: Disk>(
    duties: &mut Duties<'_, S, L, TestPlatform>,
    owner: &mut TestOwner<'w, D>,
    now: u64,
    pause_us: u64,
) -> (Option<Exit>, u32) {
    let mut reads = 0;
    let exit = duties.turn_reading(owner, now, &mut || {
        reads += 1;
        now + pause_us
    });
    (exit, reads)
}

pub(crate) fn rewrite<R: Record>(store: &Shared, key: Key, edit: impl FnOnce(R) -> R) {
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let write = Write::Exact {
        expect: item.version,
        value: edit(R::decode(&item.value).unwrap()).encode(),
    };
    let mut raw = store.clone();
    assert!(matches!(
        Store::write(&mut raw, &key, &write),
        Outcome::Committed(_)
    ));
}

fn delta_blocks(store: &Shared) -> u64 {
    let mut reader = store_client(store);
    let volume = reader
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    required_history(&shard_now(store), &volume.value().layout).1
}

pub(super) fn unnamed_volume() -> (Shared, Media) {
    let (store, media) = warm_volume_certified(1);
    rewrite::<ShardRecord>(&store, Key::Shard(shard()), |record| ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::new(&[]).unwrap(),
        ..record
    });
    (store, media)
}

#[derive(Default)]
struct Gets {
    pending: Option<(RequestId, Vec<u8>)>,
    done: usize,
}

impl Gets {
    /// Sends the next GET when none is pending and reports whether the pending one completed.
    fn pump(&mut self, rounds: &Rounds<'_>, stop: &AtomicBool) -> bool {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        let active = rounds.client.borrow().state() == crate::net::SessionState::Active;
        if active && self.pending.is_none() {
            let n = 1 + (self.done % 4) as u8;
            self.pending = Some((rounds.get(n), Vec::new()));
        }
        let Some((id, bytes)) = self.pending.as_mut() else {
            return false;
        };
        let Some(outcome) = rounds.fetched(*id, bytes) else {
            return false;
        };
        assert_eq!(outcome, Fetched::Complete);
        self.pending = None;
        self.done += 1;
        true
    }
}

pub(crate) type Filling<'w> = Option<(WritableFill<'w, 'w, TestPlatform>, usize)>;

pub(crate) fn fill_step<'w, D: Disk>(
    owner: &mut TestOwner<'w, D>,
    storage: &'w Storage<TestPlatform>,
    filling: &mut Filling<'w>,
    n: u8,
) -> Option<Result<(), FillPublishError>> {
    fill_bytes_until(owner, storage, filling, (n, &content(n, n)), u64::MAX)
}

/// One turn of a local FILL of object `n` with `payload`, four metadata bytes and the body after them, as
/// [`fill_step`] runs it.
pub(crate) fn fill_bytes_until<'w, D: Disk>(
    owner: &mut TestOwner<'w, D>,
    storage: &'w Storage<TestPlatform>,
    filling: &mut Filling<'w>,
    (n, payload): (u8, &[u8]),
    expires_at_ticks: u64,
) -> Option<Result<(), FillPublishError>> {
    if filling.is_none() {
        let reserved = reserve_at(
            storage,
            &object_key(n),
            CacheVersion(0),
            4,
            payload.len() - 4,
        );
        let fill = match reserved {
            Ok(fill) => fill,
            Err(crate::storage::FillReserveError::Bootstrapping) => return None,
            Err(refusal) => panic!("a FILL reserves at Live: {refusal:?}"),
        };
        *filling = Some((fill, 0));
    }
    let (fill, taken) = filling.as_mut()?;
    let progress = owner.fill_progress(fill);
    if !progress.is_ready() {
        // Once the payload is taken, a receive with no input submits a segment a refused submit left staged.
        let staged = progress.submitted_units < progress.len_units;
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        if (*taken < payload.len() || staged)
            && let Ok(more) = owner.receive_fill(fill, &payload[*taken..], &mut budget)
        {
            *taken += more;
        }
        return None;
    }
    let (fill, _) = filling.take()?;
    let mut budget = WorkBudget::new(1024);
    Some(
        owner
            .publish_fill(fill, expires_at_ticks, 2, &mut budget)
            .map(drop),
    )
}

pub(super) fn log_open(storage: &Storage<TestPlatform>) -> bool {
    storage.with_suffix(|log| log.is_open()).unwrap_or(false)
}

#[test]
fn the_tenure_open_confirms_certifies_and_reserves_before_a_fill_publishes() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let (mut duties, calls) = inline_duties(&stage);
        let (store, storage) = (stage.store.clone(), stage.storage);
        let before = shard_commits(&store);
        let recorded = shard_now(&store).ancestry.as_slice()[0];
        assert_eq!(recorded.certified, recorded.start);
        let mut viewed = None;
        let mut commits = Vec::new();
        let mut filling: Filling<'_> = None;
        let (mut closed, opened) = (None, Cell::new(None));
        let (mut session, mut ends) = (0, None);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if opened.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                session = owner.tenure().get();
                ends = owner.certified();
                let inline = duties.lane.inline_mut();
                if viewed.is_none() && duties.open == Open::Viewing && inline.held() == 1 {
                    viewed = Some(calls.borrow().clone());
                }
                match duties.open {
                    Open::Confirming if inline.held() == 1 && closed.is_none() => {
                        assert!(!log_open(storage));
                        let held = reserve_at(storage, &object_key(9), CacheVersion(0), 4, 40);
                        closed = Some(held.map(drop).err());
                    }
                    Open::Opened if opened.get().is_none() => {
                        assert!(log_open(storage));
                        opened.set(fill_step(owner, storage, &mut filling, 10));
                    }
                    _ => {
                        if inline.release() {
                            commits.push((duties.open, shard_commits(&store) - before));
                        }
                    }
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            viewed,
            Some(vec![
                (false, Key::Volume(volume_id())),
                (false, Key::Shard(shard()))
            ]),
            "READ-ORDER: the View reads the volume record first"
        );
        assert_eq!(
            ends.as_ref().map(LoadedEnds::as_slice),
            Some(&[(recorded.session, recorded.end)][..]),
            "the warm load read the predecessor's one block whole"
        );
        assert_eq!(
            closed,
            Some(Some(crate::storage::FillReserveError::Bootstrapping)),
            "a fill before the log opens is refused its reservation"
        );
        assert_eq!(opened.get(), Some(Ok(())), "a fill after the log opens");
        assert_eq!(
            commits,
            [
                (Open::Viewing, 0),
                (Open::Confirming, 1),
                (Open::Opening, 3),
                (Open::Opened, 3)
            ],
            "the first suffix step after the open has nothing to record"
        );
        let record = shard_now(&store);
        let chain = record.ancestry.as_slice();
        let predecessor = chain
            .iter()
            .find(|suffix| suffix.session == recorded.session)
            .unwrap();
        assert_eq!(predecessor.certified, recorded.end);
        let last = chain.last().copied().unwrap();
        assert_eq!(last.session, session, "the tenure recorded its own suffix");
    });
}

#[test]
fn a_warm_tenure_answers_each_wire_purge_of_a_resident_key_and_grants_its_wire_put_once_its_open_ends()
 {
    use super::capture::nanos;
    use crate::host::serve::loop_tests::OWNER_END;
    use crate::net::{Invalidated, SessionState, UploadOutcome};
    use crate::storage::owner_fixture::set_clock;
    const HELD: u64 = 200;
    const RESIDENTS: usize = 4;
    let interval = (3_u64, 5_u64);
    staged_over(warm_volume_certified(0), |mut stage| {
        let (mut duties, _) = inline_duties(&stage);
        let storage = stage.storage;
        let (running, opened) = (Cell::new(false), Cell::new(false));
        let held_open = Cell::new(None);
        let mut active_at = None;
        let mut get: Option<(RequestId, Vec<u8>)> = None;
        let mut gets: Vec<(u64, Fetched)> = Vec::new();
        // `purges` records each INVALIDATE the transport accepts as (round, object, request field, link-assigned datagram ordinal).
        let mut purges: Vec<(u64, u8, u64, u64)> = Vec::new();
        // Whether the link had delivered each INVALIDATE to the owner when the held rounds ended.
        let mut delivered: Option<Vec<bool>> = None;
        let mut answers: Vec<(u64, Invalidated)> = Vec::new();
        let mut puts: Vec<(RequestId, bool)> = Vec::new();
        let mut outcomes: [Option<(u64, UploadOutcome)>; 2] = [None; 2];
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                let now = turn * ROUND_US;
                if rounds.client.borrow().state() != SessionState::Active {
                    return;
                }
                let since = turn - *active_at.get_or_insert(turn);
                let asks = match gets.len() {
                    0 => true,
                    1 => answers.len() == RESIDENTS && outcomes[1].is_some(),
                    _ => false,
                };
                if asks && get.is_none() {
                    get = Some((rounds.get(1), Vec::new()));
                }
                let fetched = (get.as_mut()).and_then(|(id, bytes)| rounds.fetched(*id, bytes));
                if let Some(outcome) = fetched {
                    gets.push((since, outcome));
                    get = None;
                }
                let mut client = rounds.client.borrow_mut();
                while purges.len() < RESIDENTS || purges.len() == RESIDENTS && since >= HELD / 2 {
                    let n = (purges.len() % RESIDENTS) as u8 + 1;
                    let ordinal = rounds.carried();
                    let sent = client.invalidate(object_key(n), interval.0, interval.1);
                    let Ok(request) = sent else {
                        break;
                    };
                    purges.push((since, n, request, ordinal));
                }
                while let Some(invalidated) = client.take_invalidated() {
                    answers.push((since, invalidated));
                }
                // One PUT with the open held, and one behind the open and the first one's end.
                let next = match puts.len() {
                    0 => true,
                    1 => opened.get() && outcomes[0].is_some(),
                    _ => false,
                };
                let key = object_key(200 + puts.len() as u8);
                if next && let Ok(id) = client.put(key, CacheVersion(0), now, 30_000_000) {
                    puts.push((id, false));
                }
                for (at, (id, prepared)) in puts.iter_mut().enumerate() {
                    if !*prepared {
                        *prepared = client.prepare(*id, 0, 0, 60_000).is_ok();
                    }
                    if outcomes[at].is_none()
                        && let Some(outcome) = client.put_outcome(*id)
                    {
                        outcomes[at] = Some((since, outcome));
                        // A decided upload gives its request slot back.
                        let _ = client.retire(*id);
                    }
                }
                if since >= HELD {
                    let reached =
                        |purge: &(u64, u8, u64, u64)| rounds.delivered(OWNER_END, purge.3);
                    delivered.get_or_insert_with(|| purges.iter().map(reached).collect());
                    running.set(true);
                }
                if gets.len() == 2 {
                    stop.store(true, Ordering::Release);
                } else {
                    assert!(
                        since < 40 * HELD,
                        "the scene ends inside its budget of rounds"
                    );
                }
            },
            |owner, now| {
                set_clock(storage, &[Some(nanos(now))]);
                let exit = duties.turn(owner, now);
                if running.get() {
                    duties.lane.inline_mut().release();
                } else {
                    let waiting = owner.unremoved_invalidations();
                    held_open.set(Some((owner.put_report(), waiting)));
                    let lane = (duties.open, duties.lane.inline_mut().held());
                    assert_eq!(
                        (lane, owner.held_invalidations()),
                        ((Open::Viewing, 1), 0),
                        "the lane holds the View's completion, and the owner holds no INVALIDATE toward a page write"
                    );
                    if waiting == RESIDENTS {
                        let log = storage.with_suffix(|log| (log.required(), log.is_open()));
                        assert_eq!(log, Ok((true, false)), "the log is required and closed");
                    }
                }
                if !opened.get() && duties.open == Open::Opened && log_open(storage) {
                    opened.set(true);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(served.teardown.is_ok(), "the stopped tenure tears down");
        assert!(
            matches!(gets[0], (since, Fetched::Complete) if since < HELD),
            "the restored object is a hit while the open is held: {gets:?}"
        );
        assert_eq!(gets[1].1, Fetched::Missing, "no GET reads a purged object");
        assert!(
            purges[..RESIDENTS].iter().all(|purge| purge.0 == 0),
            "an INVALIDATE of each resident leaves in the round the session reads active: {purges:?}"
        );
        assert!(
            (HELD / 2..HELD).contains(&purges[RESIDENTS].0),
            "the first one's resend leaves inside the held rounds: {purges:?}"
        );
        assert_eq!(
            delivered,
            Some(vec![true; RESIDENTS + 1]),
            "the link delivered each INVALIDATE to the owner ahead of the lane's first landing"
        );
        let mut answered: Vec<_> = (answers.iter())
            .map(|(since, answer)| (answer.request, answer.key, *since >= HELD))
            .collect();
        answered.sort_unstable();
        let mut last: Vec<_> = (purges[1..].iter())
            .map(|&(_, n, request, _)| (request, object_key(n), true))
            .collect();
        last.sort_unstable();
        assert_eq!(
            answered, last,
            "the last INVALIDATE of each resident draws its INVALIDATED, behind the open: {purges:?}"
        );
        let [waited, published] = outcomes;
        let (held, waiting) = held_open.take().expect("a turn of the held open");
        assert_eq!(waiting, RESIDENTS, "each pair waits for its removal");
        assert_eq!(
            (held.journal_waits, held.published, held.failed_publish),
            (1, 0, 0),
            "at the last turn of the held open the PUT waits for journal room with no grant: {held:?}"
        );
        assert!(
            matches!(waited, Some((since, UploadOutcome::Published)) if since >= HELD),
            "the PUT of the held open publishes behind the open: {waited:?}"
        );
        assert!(
            matches!(published, Some((_, UploadOutcome::Published))),
            "the PUT behind the open publishes: {published:?}"
        );
    });
}

#[test]
fn a_held_open_completion_issues_no_store_request_and_gets_are_served() {
    staged(|mut stage| {
        let (mut duties, calls) = inline_duties(&stage);
        let held = Cell::new(None::<(u64, usize)>);
        let mut gets = Gets::default();
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                let Some((from, _)) = held.get() else {
                    return;
                };
                if turn >= from + 1_000 {
                    stop.store(true, Ordering::Release);
                }
                gets.pump(rounds, stop);
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let open_held = duties.open == Open::Opening && duties.lane.outstanding() == 1;
                let inline = duties.lane.inline_mut();
                match held.get() {
                    None if open_held && inline.held() == 1 => {
                        held.set(Some((now / ROUND_US, calls.borrow().len())));
                    }
                    None => {
                        inline.release();
                    }
                    Some((_, at)) => {
                        assert_eq!(
                            calls.borrow().len(),
                            at,
                            "no store request while the Open completion is held"
                        );
                        assert_eq!(duties.lane.outstanding(), 1, "no second shard-record job");
                    }
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(held.get().is_some(), "the Open completion was held");
        assert!(gets.done >= 10, "GETs were served: {}", gets.done);
        assert_eq!(duties.open, Open::Opening);
    });
}

#[test]
fn a_panicking_lane_job_ends_the_tenure_with_a_rerun() {
    staged(|mut stage| {
        let hook = hooked(&stage.store, Key::Shard(shard()), Point::AfterRead, || {
            panic!("a planted lane panic")
        });
        let lane = Lane::inline(
            Client::open(hook, MemLog::default()).unwrap(),
            stage.storage,
        );
        let mut duties = duties_over(lane);
        let returned = RefCell::new(None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                if exit.is_some() {
                    *returned.borrow_mut() = exit.clone();
                }
                exit
            },
        );
        assert_eq!(*returned.borrow(), Some(Exit::Rerun(Rerun::Unwound)));
        assert_eq!(served.exit, Exit::Rerun(Rerun::Unwound));
        assert_eq!(duties.open, Open::Stopped);
        assert_eq!(duties.lane.outstanding(), 0);
        assert!(served.teardown.is_ok(), "the owner still tears down");
    });
}

#[test]
#[should_panic(expected = "the duties start over an idle lane")]
fn duties_over_a_lane_with_an_outstanding_job_panic() {
    staged(|stage| {
        let mut lane = Lane::inline(store_client(&stage.store), stage.storage);
        lane.submit(Job::Mark).unwrap();
        duties_over(lane);
    });
}

#[test]
fn a_second_shard_record_job_while_open_is_outstanding_fails_the_single_holder_check() {
    staged(|mut stage| {
        let (mut duties, _) = inline_duties(&stage);
        let mut failure = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opening || !duties.writing {
                    duties.lane.inline_mut().release();
                    return exit;
                }
                let planted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    duties.take_set();
                }));
                failure = planted
                    .err()
                    .and_then(|panic| panic.downcast::<&str>().ok());
                Some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let failure = failure.expect("the planted second job fails");
        assert!(failure.starts_with("PossNamedCoversStore"), "{failure}");
    });
}

#[test]
fn a_failed_view_retries_one_view_period_after_its_submit() {
    staged(|mut stage| {
        let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
        stage.store.schedule(Arm::Unavailable);
        let mut views = Vec::new();
        let opened = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if opened.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let from = calls.borrow().len();
                let exit = duties.turn(owner, now);
                let volume = (false, Key::Volume(volume_id()));
                if calls.borrow()[from..].contains(&volume) {
                    views.push(now);
                }
                opened.set(duties.open == Open::Opened);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(views.len(), 2, "{views:?}");
        let gap = views[1] - views[0];
        assert!(
            (VIEW_US..VIEW_US + ROUND_US).contains(&gap),
            "the retry waits one view period: {gap}"
        );
    });
}

/// The open's View passes its reads to the owner, so a record of a later tenure deposes the tenure: one bumped on
/// the own volume, which the open's own checks admit as far as the Confirm, and one flipped to another volume.
#[test]
fn a_view_of_a_later_tenure_stops_the_open_before_any_write() {
    for case in ["bumped", "flipped"] {
        staged(|mut stage| {
            match case {
                "bumped" => {
                    let mut bumper = store_client(&stage.store);
                    let read = bumper.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                    bumper.bump(&read).unwrap();
                }
                _ => rewrite::<ShardRecord>(&stage.store, Key::Shard(shard()), |record| {
                    ShardRecord {
                        attempts: record.attempts + 1,
                        active: VolumeId::new("vol-ff").unwrap(),
                        ..record
                    }
                }),
            }
            let commits = shard_commits(&stage.store);
            let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
            let cause = Cell::new(None);
            assert_eq!(
                serve_turns(&mut stage, 300, |owner, now| {
                    let exit = duties.turn(owner, now);
                    cause.set(owner.authority_report().withdrawal);
                    exit
                }),
                Exit::Deposed,
                "{case}: the view's record names a later tenure"
            );
            assert_eq!(cause.get(), Some(Cause::Flipped), "{case}");
            assert_eq!(duties.open, Open::Stopped, "{case}");
            assert_eq!(shard_commits(&stage.store), commits, "{case}");
            assert_eq!(
                calls.borrow().len(),
                2,
                "{case}: the View's two reads alone"
            );
        });
    }
}

/// A Confirm that loses its exact-version write to a bump retries from a View, and that View's record of the later
/// tenure deposes the tenure with no further write.
#[test]
fn a_retry_view_of_a_later_tenure_deposes_the_tenure() {
    staged(|mut stage| {
        let (mut duties, calls) = inline_duties(&stage);
        let store = stage.store.clone();
        let mut commits = None;
        let exit = serve_turns(&mut stage, 300, |owner, now| {
            let exit = duties.turn(owner, now);
            if commits.is_none() && duties.lane.inline_mut().held() == 1 {
                let mut bumper = store_client(&store);
                let read = bumper.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                bumper.bump(&read).unwrap();
                commits = Some(shard_commits(&store));
            }
            duties.lane.inline_mut().release();
            exit
        });
        assert_eq!(exit, Exit::Deposed);
        assert_eq!(Some(shard_commits(&store)), commits, "the bump alone");
        let writes = calls.borrow().iter().filter(|(write, _)| *write).count();
        assert_eq!(writes, 1, "the Confirm the bump refused");
        assert_eq!(calls.borrow().len(), 5, "two Views and that Confirm");
    });
}

/// Control for the deposition: a record below the tenure's `(g, E)` names no later tenure. The owner withdraws on it
/// as a regression, which reruns.
#[test]
fn a_view_of_an_earlier_tenure_withdraws_the_tenure_as_a_regression() {
    staged(|mut stage| {
        rewrite::<ShardRecord>(&stage.store, Key::Shard(shard()), |record| ShardRecord {
            attempts: record.attempts - 1,
            ..record
        });
        let commits = shard_commits(&stage.store);
        let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
        let cause = Cell::new(None);
        assert_eq!(
            serve_turns(&mut stage, 300, |owner, now| {
                let exit = duties.turn(owner, now);
                cause.set(owner.authority_report().withdrawal);
                exit
            }),
            Exit::Rerun(Rerun::Withdrawn)
        );
        assert_eq!(cause.get(), Some(Cause::Regression));
        assert_eq!(duties.open, Open::Stopped);
        assert_eq!(shard_commits(&stage.store), commits);
        assert_eq!(calls.borrow().len(), 2, "the View's two reads alone");
    });
}

#[test]
fn a_view_that_contradicts_the_tenure_stops_the_open_with_no_write() {
    let other = VolumeId::new("vol-ff").unwrap();
    for case in ["other volume", "retired"] {
        staged(|mut stage| {
            let mut writer = store_client(&stage.store);
            let own = writer
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap();
            let target = match case {
                "other volume" => {
                    let record = VolumeRecord {
                        volume: other,
                        ..own.value().clone()
                    };
                    writer.create(Key::Volume(other), record).unwrap();
                    other
                }
                _ => {
                    let record = VolumeRecord {
                        state: VolumeState::Retired,
                        ..own.value().clone()
                    };
                    writer.replace(&own, record).unwrap();
                    volume_id()
                }
            };
            let commits = shard_commits(&stage.store);
            let (mut duties, calls) = duties_with(&stage, MemLog::default(), target, bounds());
            assert_eq!(
                serve_turns(&mut stage, 300, |owner, now| duties.turn(owner, now)),
                Exit::Deposed,
                "{case}: the view's records show another tenure"
            );
            assert_eq!(shard_commits(&stage.store), commits, "{case}");
            assert!(calls.borrow().iter().all(|(write, _)| !write), "{case}");
        });
    }
}

/// HOLD-UNDER-NAMED-SHARD at the open of the owner's duties. `Duties::begin` stops the open over a volume record
/// that names another shard than the shard record's, before any write of the open: no Confirm, no suffix
/// reservation and no log. With the shard's own name, the open confirms, reserves the tenure's
/// suffix and opens the log. In a tenure's turns the first View's poll judges the same two records ahead of the
/// open and retires the volume, so the case takes that View's poll snapshot away (`duties.viewing`), which leaves
/// `begin` the first reader whose judgment of the pair stops the open; the owner's view judges the pair ahead of
/// it in the same completion and clears the serving judgment alone. The second View's poll then ends the tenure
/// retired, as it does in every tenure over such a record.
#[test]
fn an_open_over_a_volume_record_that_names_another_shard_stops_before_any_write_of_the_open() {
    let another = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    for (named, opens) in [(Some(shard()), true), (Some(another), false)] {
        staged(|mut stage| {
            rewrite::<VolumeRecord>(&stage.store, Key::Volume(volume_id()), |record| {
                VolumeRecord {
                    shard: named,
                    ..record
                }
            });
            let (store, storage) = (stage.store.clone(), stage.storage);
            let before = shard_now(&store);
            let commits = shard_commits(&store);
            let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
            let (cause, session) = (Cell::new(None), Cell::new(0));
            let (mut cleared, mut adopted) = (false, None);
            let exit = serve_turns(&mut stage, 300, |owner, now| {
                let exit = duties.turn(owner, now);
                cause.set(owner.authority_report().withdrawal);
                session.set(owner.tenure().get());
                if cleared && adopted.is_none() {
                    adopted = Some((duties.open, exit.clone(), log_open(storage)));
                }
                if !cleared && duties.viewing.is_some() {
                    duties.viewing = None;
                    cleared = true;
                }
                exit
            });
            let view = [
                (false, Key::Volume(volume_id())),
                (false, Key::Shard(shard())),
            ];
            let after = shard_now(&store);
            let own = after.ancestry.as_slice().last().copied();
            let own = own.filter(|last| last.session == session.get());
            if opens {
                assert_eq!(
                    adopted,
                    Some((Open::Confirming, None, false)),
                    "naming {named:?}"
                );
                assert_eq!(
                    calls.borrow()[..3],
                    [view[0], view[1], (true, Key::Shard(shard()))],
                    "naming {named:?}: the Confirm follows the View's reads"
                );
                assert_eq!(
                    (exit, duties.open, log_open(storage)),
                    (Exit::Stopped, Open::Opened, true),
                    "naming {named:?}"
                );
                assert!(own.is_some(), "naming {named:?}: {after:?}");
                return;
            }
            assert!(
                writes(&calls).is_empty(),
                "no write of the open: {:?}",
                calls.borrow()
            );
            assert_eq!(
                adopted,
                Some((Open::Stopped, None, false)),
                "the open stops at the View that shows the name"
            );
            assert_eq!(
                *calls.borrow(),
                [view[0], view[1], view[0], view[1]],
                "the reads of two Views alone"
            );
            let retire = Exit::Retire(crate::failover::retire::Target::of(&before));
            assert_eq!(
                (exit, cause.get(), duties.open, log_open(storage)),
                (retire, Some(Cause::RestartCheck), Open::Stopped, false),
                "the second View's poll retires the volume"
            );
            assert_eq!((after, own), (before, None));
            assert_eq!(shard_commits(&store), commits);
        });
    }
}

#[test]
fn suffix_bounds_that_admit_no_log_stop_the_open_before_any_write() {
    let region = crate::storage::warm_sim::region();
    type Case = (&'static str, fn(&mut SuffixBounds, u64), bool);
    let cases: [Case; 9] = [
        (
            "no queue",
            |bounds, _| bounds.limits.queue_blocks = 0,
            false,
        ),
        ("a step of 0", |bounds, _| bounds.step = 0, false),
        ("a step of 2", |bounds, _| bounds.step = 2, false),
        ("a step of 4", |bounds, _| bounds.step = 4, false),
        ("a step of 5", |bounds, _| bounds.step = 5, false),
        ("a step of 6", |bounds, _| bounds.step = 6, true),
        ("a margin of 4", |bounds, _| bounds.margin = 4, false),
        (
            "a margin at the delta region",
            |bounds, region| bounds.margin = region,
            false,
        ),
        (
            "a step past the delta region",
            |bounds, region| bounds.step = region + 1,
            false,
        ),
    ];
    for (case, change, opens) in cases {
        staged(|mut stage| {
            let mut under = SuffixBounds {
                step: 8,
                margin: 5,
                ..bounds()
            };
            change(&mut under, region);
            let before = shard_now(&stage.store);
            let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), under);
            let settings = under.admitted().is_err();
            if settings {
                duties.lane.inline_mut().hold();
            }
            let mut session = 0;
            let exit = serve_turns(&mut stage, 100, |owner, now| {
                session = owner.tenure().get();
                duties.turn(owner, now)
            });
            assert_eq!(exit, Exit::Stopped);
            let after = shard_now(&stage.store);
            let own = after.ancestry.as_slice().last().copied();
            let own = own.filter(|last| last.session == session);
            if opens {
                assert_eq!(duties.open, Open::Opened, "{case}");
                let reserved = own.map(|own| own.end - own.start);
                assert_eq!(reserved, Some(under.step), "{case}: {after:?}");
                return;
            }
            assert_eq!(duties.open, Open::Stopped, "{case}");
            assert_eq!(settings, !case.ends_with("the delta region"), "{case}");
            assert!(writes(&calls).is_empty(), "{case}: {:?}", calls.borrow());
            assert_eq!((after, own), (before, None), "{case}");
        });
    }
}

#[test]
fn a_stored_layout_of_five_delta_blocks_stops_the_open_before_any_write_and_one_of_seven_opens() {
    for (blocks, opens) in [(5, false), (7, true)] {
        let case = format!("{blocks} delta blocks");
        let _region = crate::storage::warm_sim::regioned(blocks);
        staged(|mut stage| {
            let under = SuffixBounds {
                step: 6,
                margin: 5,
                ..bounds()
            };
            assert_eq!(under.admitted(), Ok(()), "{case}: premise");
            assert_eq!(delta_blocks(&stage.store), blocks, "{case}: premise");
            let before = shard_now(&stage.store);
            let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), under);
            let mut session = 0;
            let exit = serve_turns(&mut stage, 100, |owner, now| {
                session = owner.tenure().get();
                duties.turn(owner, now)
            });
            assert_eq!(exit, Exit::Stopped, "{case}");
            let after = shard_now(&stage.store);
            let own = after.ancestry.as_slice().last().copied();
            let own = own.filter(|last| last.session == session);
            if opens {
                assert_eq!(duties.open, Open::Opened, "{case}");
                let reserved = own.map(|own| own.end - own.start);
                assert_eq!(reserved, Some(6), "{case}: {after:?}");
                return;
            }
            assert_eq!(duties.open, Open::Stopped, "{case}");
            assert!(writes(&calls).is_empty(), "{case}: {:?}", calls.borrow());
            assert_eq!((after, own), (before, None), "{case}");
        });
    }
}

/// The recorded suffix ends three blocks under the capacity, fewer than the least region, so the open asks a
/// whole step from there and the store's chain rule refuses the reservation.
#[test]
fn a_reservation_the_chain_refuses_stops_the_open() {
    use crate::host::serve::tests::warm_volume_holding;
    let region = delta_blocks(&warm_volume_certified(0).0);
    let (store, media, _) = warm_volume_holding((0, region - 3), false, |replace, _| vec![replace]);
    staged_over((store, media), |mut stage| {
        let before = shard_commits(&stage.store);
        let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
        assert_eq!(
            serve_turns(&mut stage, 300, |owner, now| duties.turn(owner, now)),
            Exit::Stopped
        );
        assert_eq!(duties.open, Open::Stopped);
        assert_eq!(shard_commits(&stage.store) - before, 2);
        let writes = calls.borrow().iter().filter(|(write, _)| *write).count();
        assert_eq!(writes, 2, "the Confirm and the certification alone");
        assert!(!log_open(stage.storage));
    });
}

#[test]
fn an_open_over_a_busy_capture_mutex_reserves_nothing_and_its_repeat_reserves_and_opens() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let before = shard_commits(&stage.store);
        let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
        let storage = stage.storage;
        let store = stage.store.clone();
        let recorded = shard_now(&store).ancestry.as_slice()[0];
        let (mut busy, mut opens) = (false, Vec::new());
        let opened = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if opened.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let from = writes(&calls).len();
                let due = (duties.open == Open::Confirming && duties.writing)
                    || (duties.open == Open::Opening && !duties.writing);
                let exit = if due && !busy {
                    busy = true;
                    storage
                        .with_suffix(|_| duties.turn(owner, now))
                        .expect("the capture mutex")
                } else {
                    duties.turn(owner, now)
                };
                if due && duties.open == Open::Opening && duties.writing {
                    let chain = shard_now(&store).ancestry.as_slice().to_vec();
                    opens.push((now, writes(&calls).len() - from, chain));
                }
                opened.set(duties.open == Open::Opened && log_open(storage));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(opens.len(), 2, "{opens:?}");
        assert_eq!(opens[1].0, opens[0].0 + 2 * ROUND_US, "{opens:?}");
        assert_eq!(
            (opens[0].1, opens[1].1),
            (1, 1),
            "the open over the busy mutex writes the certification alone, and the repeat the reservation"
        );
        assert_eq!(shard_commits(&stage.store) - before, 3);
        let certified = Suffix {
            certified: recorded.start + 1,
            ..recorded
        };
        let reserved = Suffix {
            session: opens[1].2.last().map_or(0, |own| own.session),
            start: recorded.end,
            certified: recorded.end,
            end: recorded.end + bounds().step,
        };
        assert_ne!(reserved.session, recorded.session);
        assert_eq!(
            (opens[0].2.as_slice(), opens[1].2.as_slice()),
            (&[certified][..], &[certified, reserved][..]),
            "the record after the open over the busy mutex and after its repeat"
        );
        let own = shard_now(&stage.store).ancestry.as_slice().len();
        assert_eq!(own, 2, "the predecessor and one suffix of the tenure");
    });
}

#[test]
fn an_owner_withdrawal_stops_the_open_before_its_next_write() {
    for (held, late) in [
        (Open::Viewing, false),
        (Open::Confirming, false),
        (Open::Viewing, true),
        (Open::Confirming, true),
    ] {
        staged(|mut stage| {
            let (mut duties, _) = inline_duties(&stage);
            let store = stage.store.clone();
            let mut commits = None;
            let mut first = None;
            let (served, _) = stage.serve_until(
                |_, turn, stop| {
                    if turn >= *first.get_or_insert(turn) + 300 {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let exit = duties.turn(owner, now);
                    if commits.is_none() && duties.open == held && duties.lane.outstanding() == 1 {
                        owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                        commits = Some(shard_commits(&store));
                    } else if late && commits.is_some() && duties.lane.outstanding() == 1 {
                        assert_eq!(
                            duties.open,
                            Open::Stopped,
                            "stopped before the completion lands"
                        );
                    }
                    if !late || commits.is_none() || duties.open == Open::Stopped {
                        duties.lane.inline_mut().release();
                    }
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped, "{held:?}");
            assert_eq!(duties.open, Open::Stopped, "{held:?} {late}");
            assert_eq!(Some(shard_commits(&store)), commits, "{held:?}");
            assert!(!duties.writing, "{held:?}: no shard-record job outstanding");
            let returned = matches!(duties.possible, super::Set::Here(_));
            assert_eq!(
                returned,
                held == Open::Confirming || !late,
                "{held:?} {late}"
            );
        });
    }
}

#[test]
fn a_regressed_view_withdraws_the_tenure() {
    staged(|mut stage| {
        let log = MemLog::default();
        let mut reader = Client::open(stage.store.clone(), log.clone()).unwrap();
        reader.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let commits = shard_commits(&stage.store);
        let (mut duties, calls) = duties_with(&stage, log, volume_id(), bounds());
        stage.store.schedule(Arm::Pass);
        stage.store.schedule(Arm::StaleCurrentRead);
        let cause = Cell::new(None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                cause.set(owner.authority_report().withdrawal);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn));
        assert_eq!(cause.get(), Some(Cause::Regression));
        assert_eq!(duties.open, Open::Stopped);
        assert_eq!(shard_commits(&stage.store), commits);
        assert_eq!(calls.borrow().len(), 2);
    });
}

/// A shard record of another store instance withdraws the lane's client at the View, and the tenure ends with the
/// record unwritten.
#[test]
fn a_view_of_another_namespace_ends_the_tenure() {
    staged(|mut stage| {
        rewrite::<ShardRecord>(&stage.store, Key::Shard(shard()), |record| ShardRecord {
            namespace: Namespace::new([0xee; 16]).unwrap(),
            ..record
        });
        let commits = shard_commits(&stage.store);
        let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
        assert_eq!(
            serve_turns(&mut stage, 300, |owner, now| duties.turn(owner, now)),
            Exit::Rerun(Rerun::Withdrawn),
            "the withdrawn client ends the tenure"
        );
        assert_eq!(duties.open, Open::Stopped);
        assert_eq!(shard_commits(&stage.store), commits);
        assert_eq!(calls.borrow().len(), 2, "the View's two reads alone");
    });
}

/// A completion that shows the client withdrawn ends the tenure when the open stopped while its job ran. The owner
/// withdraws with nobody holding, which keeps the tenure polling, before the completion lands: a View of another
/// namespace, then a Confirm whose watermark record fails.
#[test]
fn a_withdrawn_client_ends_the_tenure_after_the_open_stopped() {
    for held in [Open::Viewing, Open::Confirming] {
        staged(|mut stage| {
            if held == Open::Viewing {
                rewrite::<ShardRecord>(&stage.store, Key::Shard(shard()), |record| ShardRecord {
                    namespace: Namespace::new([0xee; 16]).unwrap(),
                    ..record
                });
            }
            let log = MemLog::default();
            let (mut duties, _) = duties_with(&stage, log.clone(), volume_id(), bounds());
            duties.lane.inline_mut().hold();
            let (mut withdrawn, cause) = (false, Cell::new(None));
            let exit = serve_turns(&mut stage, 300, |owner, now| {
                let exit = duties.turn(owner, now);
                if !withdrawn && duties.open == held && duties.lane.outstanding() == 1 {
                    owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                    withdrawn = true;
                } else if (!withdrawn || duties.open == Open::Stopped)
                    && duties.lane.inline_mut().release()
                {
                    // The turn that adopts the View submits the Confirm.
                    log.fail.set(held == Open::Confirming);
                }
                cause.set(owner.authority_report().withdrawal);
                exit
            });
            assert!(withdrawn, "{held:?}");
            assert_eq!(exit, Exit::Rerun(Rerun::Withdrawn), "{held:?}");
            assert_eq!(cause.get(), Some(Cause::Unheld), "{held:?}");
            assert_eq!(duties.open, Open::Stopped, "{held:?}");
            assert_eq!(duties.lane.outstanding(), 0, "{held:?}");
        });
    }
}

#[test]
fn a_failed_watermark_record_stops_the_open() {
    staged(|mut stage| {
        let log = MemLog::default();
        let (mut duties, calls) = duties_with(&stage, log.clone(), volume_id(), bounds());
        duties.lane.inline_mut().hold();
        let before = shard_commits(&stage.store);
        let (mut first, mut jobs) = (None, 0);
        let (served, _) = stage.serve_until(
            |_, turn, stop| {
                if turn >= *first.get_or_insert(turn) + 300 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                log.fail.set(duties.open == Open::Confirming);
                let exit = duties.turn(owner, now);
                jobs += usize::from(duties.lane.inline_mut().release());
                exit
            },
        );
        assert_eq!(
            served.exit,
            Exit::Rerun(Rerun::Withdrawn),
            "the withdrawn client ends the tenure"
        );
        assert_eq!(duties.open, Open::Stopped);
        assert_eq!(shard_commits(&stage.store) - before, 2);
        let writes: Vec<_> = (calls.borrow().iter())
            .filter(|(write, _)| *write)
            .cloned()
            .collect();
        assert_eq!(
            writes.len(),
            2,
            "the Confirm and the reservation: {writes:?}"
        );
        assert!(jobs >= 3, "the View, the Confirm and the Open");
    });
}

#[test]
fn a_lane_over_other_storage_stops_the_open_before_any_request() {
    staged(|mut stage| {
        let other = test_storage(1);
        let calls = Calls::over(&stage.store);
        let traced = Client::open(calls.recorder.clone(), MemLog::default()).unwrap();
        let lane = Lane::inline(traced, &other);
        let mut duties = duties_over(lane);
        let exit = serve_turns(&mut stage, 100, |owner, now| duties.turn(owner, now));
        assert_eq!(exit, Exit::Stopped);
        assert_eq!(duties.open, Open::Stopped);
        assert!(writes(&calls).is_empty(), "{:?}", calls.borrow());
        assert!(!log_open(stage.storage) && !log_open(&other));
    });
}

#[test]
fn an_open_under_bounds_with_no_queue_stops_with_no_write() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut unbounded = bounds();
        unbounded.limits.queue_blocks = 0;
        let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), unbounded);
        let exit = serve_turns(&mut stage, 50, |owner, now| duties.turn(owner, now));
        assert_eq!(exit, Exit::Stopped);
        assert_eq!(duties.open, Open::Stopped);
        assert!(writes(&calls).is_empty());
    });
}

#[test]
fn a_closed_owner_stops_the_open_before_its_next_write() {
    staged(|mut stage| {
        let (mut duties, calls) = inline_duties(&stage);
        let commits = shard_commits(&stage.store);
        let mut closed = false;
        let exit = serve_turns(&mut stage, 200, |owner, now| {
            let exit = duties.turn(owner, now);
            if !closed && duties.open == Open::Viewing && duties.lane.outstanding() == 1 {
                owner.close(now);
                closed = true;
            }
            duties.lane.inline_mut().release();
            exit
        });
        assert!(closed);
        assert_eq!(duties.open, Open::Stopped, "{exit:?}");
        assert!(writes(&calls).is_empty(), "no write");
        assert_eq!(shard_commits(&stage.store), commits);
    });
}

#[test]
fn a_lost_device_stops_the_open_before_its_next_write() {
    staged(|mut stage| {
        let (mut duties, calls) = inline_duties(&stage);
        let commits = shard_commits(&stage.store);
        let registry = stage.registry.clone();
        let (gone, mut set) = (Cell::new(false), false);
        let (mut released, mut authority) = (false, None);
        let (served, _) = stage.serve_until(
            |rounds, _, _| {
                if gone.get() && !set {
                    rounds.control.set_gone();
                    set = true;
                }
            },
            |owner, now| {
                if gone.get() && owner.lost() && !released {
                    authority = Some(owner.authority_report().state);
                    released = duties.lane.inline_mut().release();
                }
                let exit = duties.turn(owner, now);
                if !gone.get()
                    && duties.open == Open::Viewing
                    && duties.lane.inline_mut().held() == 1
                {
                    registry.borrow_mut().refuse = Some(crate::storage::RefusalReason::DeviceGone);
                    gone.set(true);
                }
                exit
            },
        );
        stage.registry.borrow_mut().refuse = None;
        assert_eq!(served.exit, Exit::Rerun(Rerun::ControllerEvent));
        assert!(released, "the View landed once the device was lost");
        assert_ne!(authority, Some(crate::failover::serving::State::Withdrawn));
        assert_eq!(duties.open, Open::Stopped);
        assert!(writes(&calls).is_empty(), "no write");
        assert_eq!(shard_commits(&stage.store), commits);
    });
}

/// The layout cases run on a cold tenure, where the floor and the delta region determine whether the View's layout
/// can open a log.
#[test]
fn a_view_with_an_unopenable_layout_or_manifest_stops_the_open_with_no_write() {
    for case in [
        "no delta block",
        "below the floor",
        "suffix without checkpoint",
    ] {
        let volume = match case {
            "suffix without checkpoint" => warm_volume_certified(1),
            _ => unnamed_volume(),
        };
        staged_over(volume, |mut stage| {
            let store = stage.store.clone();
            match case {
                "no delta block" => {
                    rewrite::<VolumeRecord>(&store, Key::Volume(volume_id()), |mut volume| {
                        volume.layout.units = crate::failover::records::FIRST_SLOT_UNIT
                            + u64::from(volume.layout.slots) * u64::from(volume.layout.slot_units);
                        assert!(volume.layout.check_floor().is_ok());
                        volume
                    });
                }
                "below the floor" => {
                    rewrite::<VolumeRecord>(&store, Key::Volume(volume_id()), |mut volume| {
                        volume.layout.slots = 1;
                        assert!(volume.layout.check_floor().is_err());
                        volume
                    });
                }
                _ => rewrite::<ShardRecord>(&store, Key::Shard(shard()), |record| ShardRecord {
                    checkpoint: None,
                    cut: 0,
                    ..record
                }),
            }
            let commits = shard_commits(&store);
            let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
            let exit = serve_turns(&mut stage, 100, |owner, now| duties.turn(owner, now));
            match case {
                "below the floor" => {
                    assert!(matches!(exit, Exit::Retire(_)), "{case}: the poll retires")
                }
                _ => {
                    assert_eq!(exit, Exit::Stopped, "{case}");
                    assert_eq!(duties.open, Open::Stopped, "{case}");
                }
            }
            assert!(writes(&calls).is_empty(), "{case}");
            assert_eq!(shard_commits(&store), commits, "{case}");
        });
    }
}

#[test]
fn a_retry_view_with_another_layout_stops_the_open() {
    staged(|mut stage| {
        let store = stage.store.clone();
        let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
        store.schedule(Arm::Pass);
        store.schedule(Arm::Pass);
        store.schedule(Arm::Unavailable);
        let commits = shard_commits(&store);
        let mut changed = false;
        let mut was = Open::Due;
        let exit = serve_turns(&mut stage, 300, |owner, now| {
            let exit = duties.turn(owner, now);
            let returned = was == Open::Confirming && duties.open == Open::Viewing;
            was = duties.open;
            if !changed && returned {
                rewrite::<VolumeRecord>(&store, Key::Volume(volume_id()), |mut volume| {
                    volume.layout.units += 8;
                    volume
                });
                changed = true;
            }
            exit
        });
        assert_eq!(exit, Exit::Stopped);
        assert!(
            changed,
            "the Confirm failed and the open returned to its View"
        );
        assert_eq!(duties.open, Open::Stopped);
        assert_eq!(
            writes(&calls),
            [Key::Shard(shard())],
            "the failed Confirm alone"
        );
        assert_eq!(shard_commits(&store), commits);
    });
}

#[test]
fn a_cold_first_view_requires_the_layout_bound_at_attach() {
    for (changed, expected) in [(true, Open::Stopped), (false, Open::Confirming)] {
        staged_over(unnamed_volume(), |mut stage| {
            let store = stage.store.clone();
            let key = Key::Volume(volume_id());
            let owner = stage.owner.as_ref().unwrap();
            assert!(owner.warm_layout().is_none() && delta_blocks(&store) >= bounds().step);
            rewrite::<VolumeRecord>(&store, key, |mut volume| {
                assert!(owner.admits_layout(&volume.layout));
                volume.layout.entries -= u32::from(changed);
                assert!(volume.layout.check_floor().is_ok());
                volume
            });
            let commits = shard_commits(&store);
            let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
            assert!(matches!(duties.possible, super::Set::Unbuilt));
            let mut adopted = None;
            serve_turns(&mut stage, 100, |owner, now| {
                let viewing = duties.open == Open::Viewing;
                let exit = duties.turn(owner, now);
                if viewing && duties.open != Open::Viewing {
                    assert!(duties.viewed_tenure);
                    assert_eq!(duties.views, 1, "the first View decides");
                    assert_eq!(owner.readiness(), crate::storage::Readiness::Live);
                    adopted = Some((duties.open, log_open(owner.storage())));
                    return Some(Exit::Stopped);
                }
                exit
            });
            assert_eq!(adopted, Some((expected, false)));
            if changed {
                assert_eq!((writes(&calls), shard_commits(&store)), (vec![], commits));
            }
        });
    }
}

#[test]
fn a_first_view_with_another_layout_than_the_warm_load_read_stops_the_open() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = stage.store.clone();
        let storage = stage.storage;
        rewrite::<VolumeRecord>(&store, Key::Volume(volume_id()), |mut volume| {
            volume.layout.units += 8;
            assert!(volume.layout.check_floor().is_ok());
            volume
        });
        let commits = shard_commits(&store);
        let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
        let exit = serve_turns(&mut stage, 100, |owner, now| duties.turn(owner, now));
        assert_eq!(exit, Exit::Stopped);
        assert_eq!(duties.open, Open::Stopped);
        assert_eq!(writes(&calls), [], "the View's reads alone");
        assert_eq!(shard_commits(&store), commits);
        assert!(!log_open(storage), "no log opens over the other layout");
    });
}

/// LOAD-BEFORE-CHAIN: a tenure that attached cold, over a record that named no checkpoint, builds no set when its
/// first View shows a record that names one. The record then names the warm fixture's checkpoint and holds its
/// predecessor suffix, whose certified end no load of this tenure wrote: the open stops with no write, no log
/// opens, and the record keeps that suffix as its last with its certified end unchanged. In the sibling arm the
/// record stays unnamed and the same cold tenure confirms its View, so the stop is the named checkpoint's.
#[test]
fn a_cold_tenures_first_view_of_a_record_that_names_a_checkpoint_builds_no_set() {
    for names in [true, false] {
        let (store, media) = warm_volume_certified(1);
        let named = shard_now(&store);
        assert!(
            named.checkpoint.is_some() && named.ancestry.as_slice().len() == 1,
            "premise: the fixture's record names a checkpoint and one predecessor suffix"
        );
        rewrite::<ShardRecord>(&store, Key::Shard(shard()), |record| ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::new(&[]).unwrap(),
            ..record
        });
        staged_over((store, media), |mut stage| {
            let (store, storage) = (stage.store.clone(), stage.storage);
            if names {
                rewrite::<ShardRecord>(&store, Key::Shard(shard()), |record| ShardRecord {
                    checkpoint: named.checkpoint,
                    cut: named.cut,
                    ancestry: named.ancestry,
                    ..record
                });
            }
            let commits = shard_commits(&store);
            let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
            let mut cold = None;
            let exit = serve_turns(&mut stage, 100, |owner, now| {
                cold.get_or_insert(owner.warm_layout().is_none());
                duties.turn(owner, now)
            });
            assert_eq!(cold, Some(true), "premise: the tenure attached cold");
            assert_eq!(exit, Exit::Stopped, "names {names}");
            let record = shard_now(&store);
            if names {
                assert_eq!(
                    duties.open,
                    Open::Stopped,
                    "the named checkpoint stops the open"
                );
                assert!(writes(&calls).is_empty(), "the View's reads alone");
                assert_eq!(shard_commits(&store), commits);
                assert_eq!(
                    record.ancestry.as_slice(),
                    named.ancestry.as_slice(),
                    "no suffix of the tenure follows the predecessor's, whose certified end stands"
                );
            } else {
                assert_eq!(
                    duties.open,
                    Open::Opened,
                    "the unnamed record's View is confirmed"
                );
                assert_eq!(writes(&calls), [Key::Shard(shard())], "the Confirm alone");
                assert!(record.ancestry.as_slice().is_empty());
            }
            assert!(!log_open(storage), "names {names}: no log opens");
        });
    }
}

/// LOAD-BEFORE-CHAIN on a later View: a tenure that attached cold builds its set over an unnamed record, its
/// Confirm meets a store error, and the open returns to its View. The record that View shows names a checkpoint
/// this tenure never published, stated under the tenure's own session, behind a predecessor suffix whose certified
/// end no load of this tenure wrote. The open stops there: no Confirm and no reservation of a suffix follow the
/// failed Confirm, no log opens, and the record keeps the predecessor's suffix as its last.
#[test]
fn a_cold_tenures_retry_view_of_a_record_that_names_a_checkpoint_it_never_published_stops_the_open()
{
    let (store, media) = warm_volume_certified(1);
    let named = shard_now(&store);
    let foreign = named
        .checkpoint
        .expect("premise: the fixture's record names a checkpoint");
    assert_eq!(
        named.ancestry.as_slice().len(),
        1,
        "premise: the fixture's record holds one predecessor suffix"
    );
    rewrite::<ShardRecord>(&store, Key::Shard(shard()), |record| ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::new(&[]).unwrap(),
        ..record
    });
    staged_over((store, media), |mut stage| {
        let (store, storage) = (stage.store.clone(), stage.storage);
        let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
        store.schedule(Arm::Pass);
        store.schedule(Arm::Pass);
        store.schedule(Arm::Unavailable);
        let mut cold = None;
        let mut shown = None;
        let mut was = Open::Due;
        let exit = serve_turns(&mut stage, 300, |owner, now| {
            cold.get_or_insert(owner.warm_layout().is_none());
            let session = owner.tenure().get();
            let exit = duties.turn(owner, now);
            let returned = was == Open::Confirming && duties.open == Open::Viewing;
            was = duties.open;
            if shown.is_none() && returned {
                let unpublished = crate::failover::records::NamedCheckpoint { session, ..foreign };
                rewrite::<ShardRecord>(&store, Key::Shard(shard()), |record| ShardRecord {
                    checkpoint: Some(unpublished),
                    cut: named.cut,
                    ancestry: named.ancestry,
                    ..record
                });
                shown = Some((unpublished, shard_commits(&store)));
            }
            exit
        });
        assert_eq!(cold, Some(true), "premise: the tenure attached cold");
        let (unpublished, commits) =
            shown.expect("premise: the Confirm failed and the open returned to its View");
        assert_ne!(
            unpublished, foreign,
            "premise: the record states the tenure's own session for a checkpoint it never published"
        );
        assert_eq!(exit, Exit::Stopped);
        assert_eq!(
            duties.open,
            Open::Stopped,
            "the retry View's named checkpoint stops the open"
        );
        assert_eq!(
            writes(&calls),
            [Key::Shard(shard())],
            "the failed Confirm alone: no Confirm and no reservation follow the retry View"
        );
        assert_eq!(
            shard_commits(&store),
            commits,
            "no write of the tenure commits"
        );
        let record = shard_now(&store);
        assert_eq!(
            (record.checkpoint, record.ancestry.as_slice()),
            (Some(unpublished), named.ancestry.as_slice()),
            "no suffix of the tenure follows the predecessor's, whose certified end stands"
        );
        assert!(!log_open(storage), "no log opens");
    });
}

#[test]
fn a_write_of_unknown_outcome_retries_from_a_view_and_the_open_completes() {
    for (write, commit) in [(2, true), (2, false), (4, true), (4, false)] {
        staged_over(warm_volume_certified(0), |mut stage| {
            let store = stage.store.clone();
            let recorded = shard_now(&store).ancestry.as_slice()[0];
            for _ in 0..write {
                store.schedule(Arm::Pass);
            }
            store.schedule(Arm::Timeout { commit });
            let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
            let (mut views, mut failed) = (Vec::new(), None);
            let opened = Cell::new(false);
            let mut session = 0;
            let (served, _) = stage.serve_until(
                |_, _, stop| {
                    if opened.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    session = owner.tenure().get();
                    let from = calls.borrow().len();
                    let exit = duties.turn(owner, now);
                    if calls.borrow()[from..].contains(&(false, Key::Volume(volume_id()))) {
                        views.push(now);
                    }
                    if failed.is_none() && calls.borrow().len() > write {
                        failed = Some(now);
                    }
                    opened.set(duties.open == Open::Opened && log_open(stage.storage));
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped, "{write} {commit}");
            let failed = failed.unwrap();
            let retry = views.iter().find(|&&view| view > failed);
            assert!(
                retry.is_some(),
                "{write} {commit}: a later view retried the open: {views:?}"
            );
            let record = shard_now(&store);
            let chain = record.ancestry.as_slice();
            let own = chain
                .iter()
                .filter(|suffix| suffix.session == session)
                .count();
            assert_eq!(own, 1, "{write} {commit}: {chain:?}");
            let predecessor = chain
                .iter()
                .find(|suffix| suffix.session == recorded.session);
            assert_eq!(
                predecessor.unwrap().certified,
                recorded.end,
                "{write} {commit}"
            );
        });
    }
}

#[test]
fn a_record_that_names_no_checkpoint_ends_opened_with_the_log_closed() {
    staged_over(unnamed_volume(), |mut stage| {
        let before = shard_commits(&stage.store);
        let (mut duties, calls) = duties_with(&stage, MemLog::default(), volume_id(), bounds());
        let storage = stage.storage;
        let mut closed = None;
        let exit = serve_turns(&mut stage, 300, |owner, now| {
            let exit = duties.turn(owner, now);
            if duties.open == Open::Opened {
                closed = Some(storage.with_suffix(|log| log.is_open()));
            }
            exit
        });
        assert_eq!(exit, Exit::Stopped);
        assert_eq!(duties.open, Open::Opened);
        assert_eq!(
            closed,
            Some(Ok(false)),
            "the log stays closed while the owner serves"
        );
        assert_eq!(shard_commits(&stage.store) - before, 1, "the Confirm alone");
        assert_eq!(writes(&calls), [Key::Shard(shard())]);
    });
}

pub(super) fn on_the_lane_thread(store: &Locked) -> Result<usize, String> {
    let threads = store.threads();
    match threads
        .iter()
        .all(|thread| thread.as_deref() == Some("store-lane"))
    {
        true if !threads.is_empty() => Ok(threads.len()),
        _ => Err(format!("{threads:?}")),
    }
}

/// A store that raises `holding` from the thread that issues a request, then holds the request until `release`
/// receives `()` or the last sender of `release` drops. The issuing thread panics if `release` stays connected and
/// receives no signal for `limit`.
struct Gated {
    inner: Locked,
    holding: Arc<AtomicBool>,
    release: mpsc::Receiver<()>,
    limit: Duration,
}

impl Gated {
    fn hold(&self) {
        self.holding.store(true, Ordering::Release);
        let held = self.release.recv_timeout(self.limit);
        assert_ne!(held, Err(mpsc::RecvTimeoutError::Timeout), "a held request");
    }
}

/// Serves GETs over `duties`, whose store is a [`Gated`] one that raises `held` at its first request, and stops once
/// `GETS` of them completed after `held` rose, dropping `release` to free the store. Returns the tenure's exit,
/// whether a store request entered, and the count of those GETs.
fn gets_while_held(
    stage: &mut Stage<'_>,
    (held, release): (&AtomicBool, mpsc::Sender<()>),
    duties: impl FnMut(&mut TestOwner<'_>, u64) -> Option<Exit>,
) -> (Exit, bool, usize) {
    let mut pump = Gets::default();
    let mut release = Some(release);
    let mut during = 0;
    let (served, _) = stage.serve_until(
        |rounds, _, stop| {
            let holding = held.load(Ordering::Acquire);
            if pump.pump(rounds, stop) && holding {
                during += 1;
            }
            if during == GETS {
                release = None;
                stop.store(true, Ordering::Release);
            }
        },
        duties,
    );
    (served.exit, held.load(Ordering::Acquire), during)
}

const GETS: usize = 6;

impl Store for Gated {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.hold();
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.hold();
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// STORE-OFF-POLL: the owner completes six GETs while the lane thread waits for release on its first store request.
/// Every recorded store request runs on a thread named `store-lane`.
#[test]
fn gets_are_answered_while_the_lane_holds_a_store_request() {
    staged(|mut stage| {
        let store = Locked::of(&stage.store);
        let storage = stage.storage;
        let (release, held) = mpsc::channel();
        let holding = Arc::new(AtomicBool::new(false));
        let gated = Gated {
            inner: store.clone(),
            holding: Arc::clone(&holding),
            release: held,
            limit: Duration::from_secs(60),
        };
        std::thread::scope(|scope| {
            let lane = Lane::start(
                &HostGate::qualified(),
                scope,
                &mut Some(Client::open(gated, SharedLog::default()).unwrap()),
                storage,
                CpuSet::current().unwrap(),
            )
            .unwrap();
            let mut duties = duties_over(lane);
            let served = gets_while_held(&mut stage, (&holding, release), |owner, now| {
                let exit = duties.turn(owner, now);
                // Until the store holds the lane's first request, the turn ends once the lane thread has landed
                // every job it holds, so the stage's turn bound counts the duties' steps.
                landed_or(&duties.lane, || holding.load(Ordering::Acquire));
                exit
            });
            assert_eq!(served, (Exit::Stopped, true, GETS));
            drop(duties.end());
        });
        on_the_lane_thread(&store).unwrap();
    });
}

#[test]
fn a_threaded_lane_runs_the_whole_open_on_the_lane_thread() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Locked::of(&stage.store);
        let storage = stage.storage;
        let opened = Cell::new(false);
        std::thread::scope(|scope| {
            let lane = Lane::start(
                &HostGate::qualified(),
                scope,
                &mut Some(locked_client(&store)),
                storage,
                CpuSet::current().unwrap(),
            )
            .unwrap();
            let mut duties = duties_over(lane);
            let (served, _) = stage.serve_until(
                |_, _, stop| {
                    if opened.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let exit = duties.turn(owner, now);
                    // The turn ends once the lane thread has landed every job it holds, so the stage's turn bound
                    // counts the open's steps and the read below finds the `capture` mutex free.
                    landed(&duties.lane);
                    let log = storage.with_suffix(|log| log.is_open());
                    let log = log.expect("the capture mutex of a lane between jobs");
                    opened.set(duties.open == Open::Opened && log);
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped);
            drop(duties.end());
        });
        assert!(opened.get(), "the log opened");
        let writes = (store.requests().into_iter())
            .filter(|request| request.write && request.key == Key::Shard(shard()))
            .count();
        assert_eq!(
            writes, 3,
            "the Confirm, the certification and the reservation"
        );
        on_the_lane_thread(&store).unwrap();
    });
}

/// Control for STORE-OFF-POLL: the run of `gets_are_answered_while_the_lane_holds_a_store_request` with the store
/// request issued on the owner thread. The request enters the store and stalls the owner's turn, so no GET completes
/// while the store holds it, and the turn unwinds at the hold limit in place of the stop the six GETs give.
#[test]
fn a_store_call_on_the_owner_thread_answers_no_get_while_the_store_holds_it() {
    staged(|mut stage| {
        let store = Locked::of(&stage.store);
        let (release, held) = mpsc::channel();
        let holding = Arc::new(AtomicBool::new(false));
        let gated = Gated {
            inner: store.clone(),
            holding: Arc::clone(&holding),
            release: held,
            limit: Duration::from_millis(50),
        };
        let mut client = Client::open(gated, SharedLog::default()).unwrap();
        let served = gets_while_held(&mut stage, (&holding, release), |_, _| {
            let _ = client.read::<ShardRecord>(Key::Shard(shard()));
            None
        });
        assert_eq!(served, (Exit::Rerun(Rerun::Unwound), true, 0));
        assert!(
            store.requests().is_empty(),
            "the hold limit ended the request"
        );
    });
}

thread_local! {
    pub(super) static SNAPSHOT_AFTER_READS: Cell<bool> = const { Cell::new(false) };
    /// The planted control of READ-ORDER's bound on the last binding: a view whose volume read fails judges every
    /// listing, a later one included, against the binding of the last volume record.
    pub(super) static UNBOUNDED_BINDING: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn planted() -> bool {
    SNAPSHOT_AFTER_READS.with(Cell::get)
}

pub(super) fn unbounded() -> bool {
    UNBOUNDED_BINDING.with(Cell::get)
}

/// A builder of the duties, as a case that plants an unwind inside one names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Builder {
    New,
    Capturing,
    Rolling,
    Requesting,
    Linked,
}

thread_local! {
    /// The builder whose next run on this thread unwinds.
    static UNWINDING: Cell<Option<Builder>> = const { Cell::new(None) };
}

/// Plants an unwind inside the next run of `builder` on this thread.
pub(crate) fn unwind_in(builder: Builder) {
    UNWINDING.set(Some(builder));
}

/// Runs inside each builder of the duties, ahead of the step that changes them: unwinds once where a case planted
/// an unwind inside `builder`.
pub(in crate::host) fn building(builder: Builder) {
    if UNWINDING.get() == Some(builder) {
        UNWINDING.set(None);
        panic!("the builder {builder:?} unwinds");
    }
}

/// Whether a planted control that a turn of the serving duties reaches with no capture policy and no planned exit
/// is set on this thread: the view's snapshot after its reads, the unbounded last binding, a zeroed observation of
/// the duties' status, the default signal of a step that sampled none, the unguarded drop of ended pairs, or the
/// open that stops on a refused suffix reservation.
pub(crate) fn armed() -> bool {
    planted()
        || unbounded()
        || super::status::ZEROED.with(Cell::get).is_some()
        || super::step_tests::default_signal()
        || super::reclaim_tests::unguarded()
        || super::roll_tests::stopped_open()
}

/// [`armed`] reads each planted control a [`Duties::turn`] reaches with no capture policy: this module's two, a
/// zeroed status, the default signal of a step that sampled none, the unguarded drop and the stopped open.
#[test]
fn armed_reads_each_planted_control_a_turn_with_no_capture_policy_reaches() {
    use super::status::{ZEROED, Zeroed};
    /// A plant's name and its switch.
    type Switch = (&'static str, fn(bool));
    let plants: [Switch; 6] = [
        ("the snapshot after the reads", |on| {
            SNAPSHOT_AFTER_READS.with(|plant| plant.set(on));
        }),
        ("the unbounded binding", |on| {
            UNBOUNDED_BINDING.with(|plant| plant.set(on));
        }),
        ("a zeroed status", |on| {
            ZEROED.with(|plant| plant.set(on.then_some(Zeroed::Store)));
        }),
        ("the default signal", |on| {
            super::step_tests::DEFAULT_SIGNAL.with(|plant| plant.set(on));
        }),
        ("the unguarded drop", |on| {
            super::reclaim_tests::UNGUARDED.with(|plant| plant.set(on));
        }),
        ("the stopped open", |on| {
            super::roll_tests::STOPPED_OPEN.with(|plant| plant.set(on));
        }),
    ];
    assert!(!armed(), "no plant is set");
    for (name, set) in plants {
        set(true);
        let read = armed();
        set(false);
        assert!(read, "{name}");
        assert!(!armed(), "{name} cleared");
    }
}
