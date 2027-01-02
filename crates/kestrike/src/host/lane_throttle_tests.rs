use super::*;
use crate::failover::records::Suffix;
use crate::storage::checkpoint::{WriteRefused, reserve_unbound};
use crate::storage::store::sim::{Asking, MemLog};
use crate::storage::store::{Ask, Version};
use crate::storage::{LossLatch, LossWord};

#[derive(Debug, Clone, Copy)]
enum Writer {
    Confirm,
    Open,
    Certify,
    /// A Certify of this end, over a record that holds a suffix of the tenure's session.
    Raise(u64),
    Publish,
}

const WRITERS: [Writer; 3] = [Writer::Confirm, Writer::Open, Writer::Certify];

#[derive(Debug)]
struct Wrote {
    result: Result<Version, WriteRefused>,
    asks: Vec<Ask>,
    same: bool,
    commits: usize,
    /// The record that the store holds behind the job.
    stored: ShardRecord,
}

fn wrote(writer: Writer, arm: Arm) -> Wrote {
    wrote_over(writer, arm, None, |_, _| {})
}

/// The job of `writer` whose first ask meets `arm`, over a client that `ahead` used first. A Publish carries `loss`.
fn wrote_over(
    writer: Writer,
    arm: Arm,
    loss: Option<LossWord>,
    ahead: impl FnOnce(&Asking, &mut Client<Asking, MemLog>),
) -> Wrote {
    let store = tenured_store();
    let asking = Asking::over(&store).clocked();
    let storage: Storage<TestPlatform> = storage(1);
    storage.set_attached_pair((shard(), SESSION)).unwrap();
    storage.set_attached_layout(layout()).unwrap();
    storage
        .set_block_write(crate::storage::device::BlockWrite::Atomic)
        .unwrap();
    let mut opened = Client::open(asking.clone(), MemLog::default()).unwrap();
    ahead(&asking, &mut opened);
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
                loss,
            }))
        }
        Writer::Confirm => Job::Confirm {
            possible,
            read,
            own,
            holds: HOLDS,
        },
        Writer::Certify | Writer::Raise(_) => Job::Certify {
            possible,
            read,
            own,
            session: SESSION,
            end: match writer {
                Writer::Raise(end) => end,
                _ => 0,
            },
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
        stored: crate::storage::store_tests::stored(&store).1,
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

/// A device that is lost while the lane pauses behind a throttled Publish gets no further ask, so the record goes
/// on naming the checkpoint it named. Every ask is throttled, and the loss falls into the first pause or into the
/// second, so the lane looks behind each of them. The throttled ask may have committed, so the job ends unknown and
/// never `Lost`. In the rows whose first ask did commit, the record names the stage.
#[test]
fn a_publish_whose_device_is_lost_in_the_pause_behind_a_throttle_is_asked_no_further() {
    for (commit, lost_in) in [(false, 1), (true, 1), (false, 2), (true, 2)] {
        let mut latch = LossLatch::default();
        let word = latch.word();
        let throttled = Arm::Throttled { commit };
        let wrote = wrote_over(Writer::Publish, throttled, Some(word), |asking, _| {
            (asking.every).set(Some(Arm::Throttled { commit: false }));
            let mut pause = 0;
            *asking.paused.borrow_mut() = Some(Box::new(move || {
                pause += 1;
                if pause == lost_in {
                    latch.latch();
                }
            }));
        });
        let asks = &[Ask::Full, Ask::Rest][..lost_in];
        assert_eq!(wrote.asks, asks, "{commit}, pause {lost_in}: {wrote:?}");
        assert_eq!(
            wrote.result,
            Err(WriteRefused::Store(StoreError::Unknown)),
            "{commit}: the ask that went out may have committed"
        );
        assert_eq!(wrote.commits, usize::from(commit));
        assert_eq!(
            wrote.stored.checkpoint == Some(checkpoint()),
            !commit,
            "{wrote:?}"
        );
    }
}

/// The client's last write committed briskly, so a write inside [`Client::asking`] would go out short and, in
/// silence, once more. A Publish stands outside it: its one ask has the full deadline and none follows.
#[test]
fn a_silent_publish_behind_a_brisk_commit_is_sent_once() {
    let silent = Arm::Timeout { commit: false };
    let wrote = wrote_over(Writer::Publish, silent, None, |_, client| {
        let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let same = *read.value();
        let brisk = client.asking(|client| client.replace(&read, same));
        brisk.expect("a brisk commit");
    });
    assert_eq!(wrote.result, Err(WriteRefused::Store(StoreError::Unknown)));
    assert_eq!(wrote.asks, [Ask::Full], "{wrote:?}");
    assert_eq!(
        (wrote.commits, wrote.stored.checkpoint),
        (0, Some(checkpoint()))
    );
}

/// A Certify over a record that holds the tenure's own suffix raises that suffix's certified end and leaves the
/// rest of the chain, also where its first ask is throttled. The stored chain shows the end, where the cases above
/// certify over a record with no suffix of the session, which the lane answers with a Confirm.
#[test]
fn a_certify_of_its_own_suffix_answered_throttled_once_raises_the_end_in_the_stored_chain() {
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 6,
    };
    let throttled = Arm::Throttled { commit: false };
    let wrote = wrote_over(Writer::Raise(4), throttled, None, |_, client| {
        let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout(), Some(checkpoint()));
        let tenure = (&read, Target::of(read.value()));
        reserve_unbound(client, &mut possible, tenure, suffix).expect("a suffix of the session");
    });
    assert!(wrote.result.is_ok(), "{wrote:?}");
    assert_eq!(
        (&wrote.asks[..], wrote.same, wrote.commits),
        (&[Ask::Full, Ask::Rest][..], true, 1)
    );
    let raised = Suffix {
        certified: 4,
        ..suffix
    };
    assert_eq!(wrote.stored.ancestry.as_slice(), [raised]);
}
