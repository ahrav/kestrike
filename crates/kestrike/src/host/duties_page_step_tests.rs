use std::collections::VecDeque;

use super::super::cover_tests::{commits, entry, hold, key_on, pages};
use super::*;
use crate::failover::records::{CoveragePage, Namespace};
use crate::storage::store::{Read, Refusal};
use crate::storage::store_tests::client as store_client;

const SPAN: u64 = 4 * VIEW_US / ROUND_US;

#[derive(Clone)]
struct Called {
    inner: Shared,
    writes: Rc<RefCell<Vec<Vec<Key>>>>,
    reads: Rc<Cell<usize>>,
    page: Rc<RefCell<VecDeque<Arm>>>,
    record: Rc<RefCell<VecDeque<Arm>>>,
}

impl Called {
    fn over(inner: &Shared) -> Self {
        Self {
            inner: inner.clone(),
            writes: Rc::default(),
            reads: Rc::default(),
            page: Rc::default(),
            record: Rc::default(),
        }
    }

    fn written(&mut self, key: &Key, write: &Write) -> Outcome {
        let armed = match key {
            Key::Page(..) => self.page.borrow_mut().pop_front(),
            Key::Shard(_) => self.record.borrow_mut().pop_front(),
            _ => None,
        };
        if let Some(arm) = armed {
            self.inner.schedule(arm);
        }
        self.inner.write(key, write)
    }
}

impl Store for Called {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        let paged = keys.iter().any(|key| matches!(key, Key::Page(..)));
        self.reads.set(self.reads.get() + usize::from(paged));
        keys.iter().map(|key| self.inner.read(key)).collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.writes.borrow_mut().push(vec![*key]);
        self.written(key, write)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        let keys = writes.iter().map(|(key, _)| *key).collect();
        self.writes.borrow_mut().push(keys);
        let each = |(key, write): &(Key, Write)| self.written(key, write);
        writes.iter().map(each).collect()
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn page_key() -> Key {
    Key::Page(shard(), 0)
}

fn record_key() -> Key {
    Key::Shard(shard())
}

fn outpace(store: &Shared, key: Key) {
    let mut client = store_client(store);
    match key {
        Key::Page(..) => {
            let read: Read<CoveragePage> = client.read(key).unwrap();
            let same = read.value().clone();
            client.replace(&read, same).unwrap();
        }
        _ => {
            let read: Read<ShardRecord> = client.read(key).unwrap();
            let same = *read.value();
            client.replace(&read, same).unwrap();
        }
    }
}

#[derive(Debug)]
struct Joined {
    submitted: (bool, bool, usize),
    calls: Vec<Vec<Key>>,
    acknowledged: usize,
    refusal: Option<WriteRefused>,
    versions: (Version, Option<Version>),
    follow_ups: usize,
    held: bool,
    set_here: bool,
    later: Option<u64>,
    last: Option<Version>,
    all: Vec<Vec<Key>>,
    reads: usize,
    commits: (usize, usize),
    /// The record's commits by the end of the job's own turn.
    committed: usize,
    exit: Exit,
}

fn joined(arrange: impl FnOnce(&Shared, &Called), mid: impl FnMut(&Shared, u64)) -> Joined {
    joined_over(1, arrange, mid)
}

fn joined_over(
    held: u16,
    arrange: impl FnOnce(&Shared, &Called),
    mut mid: impl FnMut(&Shared, u64),
) -> Joined {
    if held > 1 {
        crate::storage::store_tests::PAGES.with(|count| count.set(held));
    }
    staged_over(warm_volume_certified(0), |mut stage| {
        let called = Called::over(&stage.store);
        let mut duties = step_duties_on(&stage, called.clone(), None, STEP_US);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let record_commits = || shared.0.borrow().commit_count(&record_key());
        let mut churn = Churn::new();
        let mut arrange = Some(arrange);
        let mut found = None::<Joined>;
        let (mut turns, mut from) = (0_u64, (0, 0, 0));
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let Some(joined) = found.as_mut() else {
                    let certifies =
                        storage.with_suffix(|log| log.durable() > log.recorded().certified);
                    let due = duties.open == Open::Opened
                        && duties.lane.outstanding() == 0
                        && (duties.step_at..duties.view_at).contains(&now)
                        && matches!(certifies, Ok(true));
                    let named = (duties.read.as_ref())
                        .filter(|read| due && read.value().checkpoint.is_some());
                    let Some(before) = named.map(Read::version) else {
                        let exit = duties.turn(owner, now);
                        if duties.open == Open::Opened {
                            churn.step(owner, storage, now);
                        }
                        return exit;
                    };
                    let count = pages(owner);
                    for page in 0..held {
                        hold(owner, entry(key_on(page, count, 0)));
                    }
                    (arrange.take().expect("one job a case"))(&shared, &called);
                    let writes = called.writes.borrow().len();
                    from = (writes, commits(&shared, 0), record_commits());
                    let reads = called.reads.get();
                    let exit = duties.turn(owner, now);
                    found = Some(Joined {
                        submitted: (duties.paging, duties.stepping, duties.lane.outstanding()),
                        calls: called.writes.borrow()[writes..].to_vec(),
                        acknowledged: 0,
                        refusal: None,
                        versions: (before, None),
                        follow_ups: 0,
                        held: false,
                        set_here: false,
                        later: None,
                        last: None,
                        all: Vec::new(),
                        reads,
                        commits: (0, 0),
                        committed: record_commits() - from.2,
                        exit: Exit::Stopped,
                    });
                    return exit;
                };
                turns += 1;
                mid(&shared, turns);
                let exit = duties.turn(owner, now);
                if turns == 1 {
                    joined.acknowledged = duties.acknowledged().len();
                    joined.refusal = duties.step_refusal;
                    joined.versions.1 = duties.read.as_ref().map(Read::version);
                    joined.follow_ups = duties.page_next.len();
                    joined.held = duties.page_single && duties.page_at > now;
                    joined.set_here = duties.set_here();
                } else if joined.later.is_none() && !duties.acknowledged().is_empty() {
                    joined.later = Some(turns);
                }
                joined.last = duties.read.as_ref().map(Read::version);
                exit.or((turns == SPAN).then_some(Exit::Stopped))
            },
        );
        let mut joined = found.expect("a turn found a step and a page job due");
        joined.all = called.writes.borrow()[from.0..].to_vec();
        joined.reads = called.reads.get() - joined.reads;
        joined.commits = (commits(&shared, 0) - from.1, record_commits() - from.2);
        joined.exit = served.exit;
        joined
    })
}

fn one_call() -> Vec<Vec<Key>> {
    vec![vec![page_key(), record_key()]]
}

const CONDITION: WriteRefused = WriteRefused::Store(StoreError::Refused(Refusal::Condition));

const UNKNOWN: WriteRefused = WriteRefused::Store(StoreError::Unknown);

#[test]
fn a_due_step_and_a_due_page_job_leave_in_one_lane_job_and_one_store_call() {
    let joined = joined(|_, _| {}, |_, _| {});
    assert_eq!(joined.submitted, (true, true, 1), "{joined:?}");
    assert_eq!(joined.calls, one_call(), "{joined:?}");
    assert_eq!(
        (joined.acknowledged, joined.refusal),
        (1, None),
        "{joined:?}"
    );
    assert_eq!(joined.versions.1, joined.versions.0.next(), "{joined:?}");
    assert_eq!((joined.reads, joined.follow_ups), (0, 0), "{joined:?}");
    assert_eq!(joined.exit, Exit::Stopped, "{joined:?}");
}

#[test]
fn a_page_that_commits_beside_a_refused_step_is_acknowledged_and_the_step_waits_for_the_next_view()
{
    let joined = joined(|store, _| outpace(store, record_key()), |_, _| {});
    assert_eq!(joined.calls, one_call(), "{joined:?}");
    assert_eq!(
        (joined.acknowledged, joined.refusal),
        (1, Some(CONDITION)),
        "{joined:?}"
    );
    assert_eq!(joined.versions.1, None, "{joined:?}");
    assert!(joined.set_here, "{joined:?}");
    assert!(joined.last > Some(joined.versions.0), "{joined:?}");
    assert_eq!(joined.exit, Exit::Stopped, "{joined:?}");
}

#[test]
fn a_step_that_commits_beside_a_failed_page_condition_is_adopted_and_the_page_is_re_read() {
    let joined = joined(|store, _| outpace(store, page_key()), |_, _| {});
    assert_eq!(joined.calls, one_call(), "{joined:?}");
    assert_eq!(
        (joined.acknowledged, joined.refusal),
        (0, None),
        "{joined:?}"
    );
    assert_eq!(joined.versions.1, joined.versions.0.next(), "{joined:?}");
    assert_eq!((joined.follow_ups, joined.held), (1, false), "{joined:?}");
    assert!(joined.reads >= 1 && joined.later.is_some(), "{joined:?}");
    assert_eq!(joined.exit, Exit::Stopped, "{joined:?}");
}

#[test]
fn a_lost_page_answer_beside_a_step_that_commits_holds_the_pages_and_adopts_the_step() {
    let lost = Arm::Timeout { commit: true };
    let joined = joined(
        |_, called| called.page.borrow_mut().push_back(lost),
        |_, _| {},
    );
    assert_eq!(joined.calls, one_call(), "{joined:?}");
    assert_eq!(
        (joined.acknowledged, joined.refusal),
        (0, None),
        "{joined:?}"
    );
    assert_eq!(joined.versions.1, joined.versions.0.next(), "{joined:?}");
    assert_eq!((joined.follow_ups, joined.held), (0, true), "{joined:?}");
    assert!(joined.later.is_some(), "{joined:?}");
    assert_eq!(joined.exit, Exit::Stopped, "{joined:?}");
}

#[test]
fn a_lost_step_answer_beside_a_page_that_commits_acknowledges_the_page_and_the_next_view_reads_the_record()
 {
    let lost = Arm::Timeout { commit: true };
    let joined = joined(
        |_, called| called.record.borrow_mut().push_back(lost),
        |_, _| {},
    );
    assert_eq!(joined.calls, one_call(), "{joined:?}");
    assert_eq!(
        (joined.acknowledged, joined.refusal),
        (1, Some(UNKNOWN)),
        "{joined:?}"
    );
    assert_eq!(joined.versions.1, None, "{joined:?}");
    assert_eq!(
        joined.committed, 1,
        "the step whose answer was lost is the one that committed: {joined:?}"
    );
    assert!(joined.last >= joined.versions.0.next(), "{joined:?}");
    assert_eq!(joined.exit, Exit::Stopped, "{joined:?}");
}

#[test]
fn a_page_write_that_stalls_beside_a_step_that_commits_is_adopted_unresolved_on_the_step_s_turn() {
    let stall = |_: &Shared, called: &Called| called.page.borrow_mut().push_back(Arm::Hold);
    let release = |store: &Shared, turn: u64| {
        if turn == 2 {
            store.release();
        }
    };
    let joined = joined(stall, release);
    assert_eq!(joined.calls, one_call(), "{joined:?}");
    assert_eq!(
        (joined.acknowledged, joined.refusal),
        (0, None),
        "{joined:?}"
    );
    assert_eq!(joined.versions.1, joined.versions.0.next(), "{joined:?}");
    assert_eq!((joined.follow_ups, joined.held), (0, true), "{joined:?}");
    assert!(joined.later.is_some(), "{joined:?}");
    assert_eq!(joined.exit, Exit::Stopped, "{joined:?}");
}

#[test]
fn a_step_write_that_stalls_beside_a_page_that_commits_is_adopted_unknown_on_the_page_s_turn() {
    let stall = |_: &Shared, called: &Called| called.record.borrow_mut().push_back(Arm::Hold);
    let release = |store: &Shared, turn: u64| {
        if turn == 2 {
            store.release();
        }
    };
    let joined = joined(stall, release);
    assert_eq!(joined.calls, one_call(), "{joined:?}");
    assert_eq!(
        (joined.acknowledged, joined.refusal),
        (1, Some(UNKNOWN)),
        "{joined:?}"
    );
    assert_eq!(joined.versions.1, None, "{joined:?}");
    assert!(
        joined.set_here && joined.last >= joined.versions.0.next(),
        "{joined:?}"
    );
    assert_eq!(joined.exit, Exit::Stopped, "{joined:?}");
}

#[test]
fn a_page_commit_that_withdraws_the_client_leaves_the_step_unknown_and_ends_the_tenure_with_no_further_request()
 {
    let regress = |store: &Shared, called: &Called| {
        outpace(store, page_key());
        called.page.borrow_mut().push_back(Arm::DoubleWin);
    };
    let joined = joined(regress, |_, _| {});
    assert_eq!(joined.calls, one_call(), "{joined:?}");
    assert_eq!(joined.all, joined.calls, "{joined:?}");
    assert_eq!(
        (joined.acknowledged, joined.refusal),
        (0, Some(UNKNOWN)),
        "{joined:?}"
    );
    assert!(joined.set_here, "{joined:?}");
    assert_eq!(joined.exit, Exit::Rerun(Rerun::Withdrawn), "{joined:?}");
}

#[test]
fn sixteen_due_pages_beside_a_step_send_fifteen_with_it_and_the_sixteenth_in_the_next_page_job() {
    let joined = joined_over(16, |_, _| {}, |_, _| {});
    let page = |page: u16| Key::Page(shard(), page);
    let mut first: Vec<Key> = (0..15).map(page).collect();
    first.push(record_key());
    assert_eq!(joined.calls, [first], "{joined:?}");
    assert_eq!(
        (joined.acknowledged, joined.refusal),
        (15, None),
        "{joined:?}"
    );
    assert_eq!(joined.follow_ups, 1, "{joined:?}");
    assert_eq!(joined.later, Some(3), "{joined:?}");
    assert!(joined.all[1].contains(&page(15)), "{joined:?}");
    assert_eq!(joined.exit, Exit::Stopped, "{joined:?}");
}

#[test]
fn a_joined_job_with_a_page_write_a_re_read_and_a_step_makes_two_store_calls() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let called = Called::over(&stage.store);
        let mut duties = step_duties_on(&stage, called.clone(), None, STEP_US);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut churn = Churn::new();
        let mut phase = 0;
        let mut seen = None::<(Vec<Vec<Key>>, usize)>;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let certifies = storage.with_suffix(|log| log.durable() > log.recorded().certified);
                let named =
                    (duties.read.as_ref()).is_some_and(|read| read.value().checkpoint.is_some());
                let ready = duties.open == Open::Opened
                    && duties.lane.outstanding() == 0
                    && now < duties.view_at
                    && named
                    && matches!(certifies, Ok(true));
                if phase == 0 && ready && now >= duties.step_at {
                    let count = pages(owner);
                    hold(owner, entry(key_on(0, count, 0)));
                    outpace(&shared, page_key());
                    phase = 1;
                } else if phase == 2 && ready {
                    let count = pages(owner);
                    hold(owner, entry(key_on(1, count, 0)));
                    (duties.page_at, duties.step_at) = (0, now);
                    let (writes, reads) = (called.writes.borrow().len(), called.reads.get());
                    let exit = duties.turn(owner, now);
                    assert!(duties.paging && duties.stepping, "one job carries both");
                    let calls = called.writes.borrow()[writes..].to_vec();
                    seen = Some((calls, called.reads.get() - reads));
                    return exit.or(Some(Exit::Stopped));
                }
                let exit = duties.turn(owner, now);
                if phase == 1 && !duties.paging && duties.page_next.len() == 1 {
                    duties.page_at = u64::MAX;
                    phase = 2;
                }
                if duties.open == Open::Opened {
                    churn.step(owner, storage, now);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let joined = vec![Key::Page(shard(), 1), record_key()];
        assert_eq!(
            seen,
            Some((vec![joined], 1)),
            "one write call and one re-read call"
        );
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asks {
    Room,
    RoomWithPagesHeld,
    Upload,
    Margin,
}

fn jobs_behind_a_page(asks: Asks) -> [(bool, bool); 2] {
    crate::storage::warm_sim::MARKS.with(|cell| cell.set(Some((22, 4, 16))));
    let jobs = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_on(&stage, stage.store.clone(), None, 1 << 40);
        let storage = stage.storage;
        let mut churn = Churn::new();
        let mut held = 0;
        let (mut turns, mut jobs) = (0, Vec::new());
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let count = pages(owner);
                if held > 0 {
                    hold(owner, entry(key_on(0, count, held)));
                    held += 1;
                    let exit = duties.turn(owner, now);
                    turns += 1;
                    if duties.lane.outstanding() > 0 {
                        jobs.push((duties.paging, duties.stepping));
                    }
                    let ended = jobs.len() == 2 || turns == 8;
                    return exit.or(ended.then_some(Exit::Stopped));
                }
                let SuffixBounds { step, margin, .. } = duties.bounds;
                let rests = storage.with_suffix(|log| {
                    log.certifiable()
                        && log.extension(step, margin).is_none()
                        && !log.certification_due(margin)
                });
                let named =
                    (duties.read.as_ref()).is_some_and(|read| read.value().checkpoint.is_some());
                let ready = duties.open == Open::Opened
                    && duties.lane.outstanding() == 0
                    && now + 10 * ROUND_US < duties.view_at.min(duties.step_at)
                    && named
                    && storage.awaits_certified()
                    && !storage.asks_certified()
                    && rests == Ok(true);
                if ready {
                    hold(owner, entry(key_on(0, count, held)));
                    held += 1;
                }
                let exit = duties.turn(owner, now);
                if !ready {
                    if duties.open == Open::Opened {
                        churn.step(owner, storage, now);
                    }
                    return exit;
                }
                assert_eq!((duties.paging, duties.stepping), (true, false), "premise");
                let rest = crate::storage::Rest { units: 0, slots: 2 };
                storage
                    .rest_until_certified(rest)
                    .expect("the marks hold the rest");
                storage.fills_wait(asks == Asks::Upload);
                storage
                    .service(&mut WorkBudget::new(1 << 16))
                    .expect("slot service");
                assert!(
                    storage.asks_certified(),
                    "premise: one removed slot is half of the rest"
                );
                match asks {
                    Asks::Margin => duties.bounds.margin = duties.bounds.limits.uncertified,
                    Asks::RoomWithPagesHeld => duties.page_at = now + 6 * ROUND_US,
                    Asks::Room | Asks::Upload => {}
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        jobs.try_into().expect("two jobs in eight turns")
    });
    crate::storage::warm_sim::MARKS.with(|cell| cell.set(None));
    jobs
}

#[test]
fn a_step_the_room_alone_asks_goes_beside_the_next_page_and_one_an_upload_or_the_margin_asks_goes_ahead_of_it()
 {
    let (page, step) = ((true, false), (false, true));
    assert_eq!(jobs_behind_a_page(Asks::Room), [(true, true), page]);
    assert_eq!(jobs_behind_a_page(Asks::RoomWithPagesHeld), [step, page]);
    assert_eq!(jobs_behind_a_page(Asks::Upload), [step, page]);
    assert_eq!(jobs_behind_a_page(Asks::Margin), [step, page]);
}
