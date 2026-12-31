use super::*;
use crate::storage::checkpoint::WriteRefused;
use crate::storage::store::sim::{Asking, MemLog};
use crate::storage::store::{Ask, Version};

#[derive(Debug, Clone, Copy)]
enum Writer {
    Confirm,
    Open,
    Certify,
    Publish,
}

const WRITERS: [Writer; 3] = [Writer::Confirm, Writer::Open, Writer::Certify];

#[derive(Debug)]
struct Wrote {
    result: Result<Version, WriteRefused>,
    asks: Vec<Ask>,
    same: bool,
    commits: usize,
}

fn wrote(writer: Writer, arm: Arm) -> Wrote {
    let store = tenured_store();
    let asking = Asking::over(&store).clocked();
    let storage: Storage<TestPlatform> = storage(1);
    storage.set_attached_pair((shard(), SESSION)).unwrap();
    storage.set_attached_layout(layout()).unwrap();
    storage
        .set_block_write(crate::storage::device::BlockWrite::Atomic)
        .unwrap();
    let opened = Client::open(asking.clone(), MemLog::default()).unwrap();
    let mut lane = Lane::inline(opened, &storage);
    let read = client(&store)
        .read::<ShardRecord>(Key::Shard(shard()))
        .unwrap();
    let own = Target::of(read.value());
    let possible = PossiblyNamed::new((shard(), SESSION), layout(), Some(checkpoint()));
    let job = match writer {
        Writer::Publish => {
            use crate::storage::checkpoint::tests::{cut, staged};
            let mut possible = possible;
            let next = NamedCheckpoint {
                slot: 1,
                session: SESSION,
                capture: 1,
                units: 1,
            };
            let staged = staged(&mut possible, next);
            Job::Publish(Box::new(crate::host::lane::Publish {
                possible,
                read,
                own,
                cut: cut(1),
                epoch: crate::storage::checkpoint::CaptureEpoch::default(),
                staged,
                holds: HOLDS,
                loss: None,
            }))
        }
        Writer::Confirm => Job::Confirm {
            possible,
            read,
            own,
            holds: HOLDS,
        },
        Writer::Certify => Job::Certify {
            possible,
            read,
            own,
            session: SESSION,
            end: 0,
            holds: HOLDS,
        },
        Writer::Open => {
            let confirm = Job::Confirm {
                possible,
                read,
                own,
                holds: HOLDS,
            };
            lane.submit(confirm).unwrap();
            let Some(Done::Confirm {
                possible,
                confirmed: Ok(confirmed),
            }) = lane.wait()
            else {
                panic!("a committed Confirm");
            };
            Job::Open {
                possible,
                read: confirmed,
                own,
                ends: raised_none(SESSION),
                bounds: bounds(),
                holds: HOLDS,
            }
        }
    };
    let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
    let (before, from) = (commits(), asking.leads.borrow().len());
    asking.record.borrow_mut().push_back(arm);
    lane.submit(job).unwrap();
    let result = match lane.wait() {
        Some(Done::Confirm { confirmed, .. }) => confirmed.map(|read| read.version()),
        Some(Done::Certify { certified, .. }) => certified.map(|read| read.version()),
        Some(Done::Open { opened, .. }) => opened.map(|(read, _)| read.version()),
        Some(Done::Publish { published, .. }) => published.map(|read| read.version()),
        other => panic!("{other:?}"),
    };
    let asks = asking.asks.borrow();
    let leads = asking.leads.borrow();
    Wrote {
        result,
        asks: asks[from..].iter().map(|&(_, ask, _)| ask).collect(),
        same: leads[from..].iter().all(|write| *write == leads[from]),
        commits: commits() - before,
    }
}

fn commits_behind_its_second_ask(writer: Writer) {
    let wrote = wrote(writer, Arm::Throttled { commit: false });
    assert!(wrote.result.is_ok(), "{wrote:?}");
    assert_eq!(wrote.asks, [Ask::Full, Ask::Rest], "{wrote:?}");
    assert!(wrote.same, "the second ask carries the first ask's write");
    assert_eq!(wrote.commits, 1, "{wrote:?}");
}

#[test]
fn a_confirm_answered_throttled_once_commits_in_its_own_job() {
    commits_behind_its_second_ask(Writer::Confirm);
}

#[test]
fn an_open_answered_throttled_once_reserves_its_suffix_in_its_own_job() {
    commits_behind_its_second_ask(Writer::Open);
}

#[test]
fn a_certify_answered_throttled_once_commits_in_its_own_job() {
    commits_behind_its_second_ask(Writer::Certify);
}

#[test]
fn a_confirm_an_open_and_a_certify_with_no_answer_are_each_sent_once() {
    for writer in WRITERS {
        let wrote = wrote(writer, Arm::Timeout { commit: true });
        assert_eq!(
            wrote.result,
            Err(WriteRefused::Store(StoreError::Unknown)),
            "{writer:?}"
        );
        assert_eq!(
            wrote.asks,
            [Ask::Full],
            "{writer:?}: the wrong form asks again behind a write that may have landed"
        );
        assert_eq!(wrote.commits, 1, "{writer:?}: the write landed");
    }
}

#[test]
fn a_publish_over_a_named_read_answered_throttled_once_commits_in_its_own_job() {
    commits_behind_its_second_ask(Writer::Publish);
    let named = crate::storage::store_tests::stored(&tenured_store())
        .1
        .checkpoint;
    assert_eq!(
        named,
        Some(checkpoint()),
        "premise: the read names a checkpoint"
    );
}

#[test]
fn a_publish_over_a_named_read_with_no_answer_is_sent_once() {
    let wrote = wrote(Writer::Publish, Arm::Timeout { commit: true });
    assert_eq!(wrote.result, Err(WriteRefused::Store(StoreError::Unknown)));
    assert_eq!(
        wrote.asks,
        [Ask::Full],
        "the wrong form asks again behind a Publish that may have landed"
    );
    assert_eq!(wrote.commits, 1, "the Publish landed");
}
