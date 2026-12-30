use super::*;
use crate::storage::store::Ask;
use crate::storage::store::sim::Asking;

const CEILING_US: u64 = 24 * VIEW_US;

struct FirstPublish {
    /// At the end of the first pass, `end` holds `now`, `capture.published`, and `capture.refusal`, in that order.
    end: (u64, u64, Option<WriteRefused>),
    /// `asks` records the asks that carried the first Publish's write, in issue order.
    asks: Vec<Ask>,
    named: bool,
}

fn a_cold_first_publish_under(arm: Arm) -> FirstPublish {
    staged_fresh(fresh_store(), |mut stage| {
        let asking = Asking::over(&stage.store).clocked();
        let client = Client::open(asking.clone(), MemLog::default()).unwrap();
        let mut duties = Duties::new(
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
        .capturing(policy_every(CEILING_US * 1_000), EngineBudget::unlimited())
        .unwrap();
        let store = stage.store.clone();
        let (mut opened, mut armed, mut end) = (false, None, None);
        let done = Cell::new(false);
        let (served, _) = crate::host::serve::tests::inline(|| {
            stage.serve_until(
                |_, _, stop| {
                    if done.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let was_idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                    let exit = duties.turn(owner, now);
                    opened |= duties.open == Open::Opened;
                    if !opened {
                        return exit;
                    }
                    let capture = duties.capture.as_ref().unwrap();
                    if armed.is_none() && matches!(capture.pass, Pass::Proving { .. }) {
                        asking.record.borrow_mut().push_back(arm);
                        armed = Some(asking.leads.borrow().len());
                    }
                    if !was_idle && matches!(capture.pass, Pass::Idle) && end.is_none() {
                        end = Some((now, capture.published, capture.refusal));
                    }
                    done.set(end.is_some());
                    exit
                },
            )
        });
        assert_eq!(served.exit, Exit::Stopped);
        let from = armed.expect("the first pass stood proving");
        let asks = asking.asks.borrow();
        let leads = asking.leads.borrow();
        let published = (from..leads.len()).filter(|&at| leads[at] == leads[from]);
        FirstPublish {
            end: end.expect("the first pass ends"),
            asks: published.map(|at| asks[at].1).collect(),
            named: shard_record(&store).checkpoint.is_some(),
        }
    })
}

#[test]
fn a_cold_first_publish_answered_throttled_once_commits_in_its_own_job() {
    let read = a_cold_first_publish_under(Arm::Throttled { commit: false });
    let (_, published, refusal) = read.end;
    assert_eq!(
        (published, refusal),
        (1, None),
        "the first pass's Publish commits behind its second ask"
    );
    assert_eq!(
        read.asks,
        [Ask::Full, Ask::Rest],
        "two asks carry the Publish's write"
    );
    assert!(read.named, "the record names the tenure's first checkpoint");
}

#[test]
fn a_cold_first_publish_with_no_answer_is_sent_once_and_ends_in_a_store_error() {
    let read = a_cold_first_publish_under(Arm::Timeout { commit: false });
    let (_, published, refusal) = read.end;
    assert_eq!(
        (published, refusal),
        (0, Some(WriteRefused::Store(StoreError::Unknown))),
        "a Publish that got no answer is asked no second time"
    );
    assert_eq!(read.asks, [Ask::Full]);
    assert!(!read.named);
}
