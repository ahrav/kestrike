use super::*;
use crate::failover::records::Suffix;
use crate::storage::store::sim::{Asking, FULL_US};
use crate::storage::store::{Ask, Pace, Refusal};

const UNKNOWN: WriteRefused = WriteRefused::Store(StoreError::Unknown);

const REFUSED: Outcome = Outcome::NotCommitted(Refusal::Condition);

#[derive(Debug, Clone, PartialEq)]
struct Job {
    refusal: Option<WriteRefused>,
    asks: Vec<(Ask, Pace)>,
    log: Suffix,
    stored: (Version, Suffix),
    landed: Vec<Outcome>,
}

#[derive(Debug)]
struct Tenure {
    jobs: Vec<Job>,
    silent: u64,
    stated: Option<u64>,
    pace: Option<crate::host::duties::StorePace>,
    published: u32,
    refused: Vec<FillPublishError>,
    exit: Exit,
    paused_us: Option<u64>,
}

fn own(record: &ShardRecord, session: u64) -> Suffix {
    let chain = record.ancestry.as_slice();
    *(chain.iter().rfind(|suffix| suffix.session == session)).expect("the tenure's suffix")
}

fn tenure(most: usize, script: impl FnMut(&Asking, &[Job]) -> bool) -> Tenure {
    tenure_under(None, most, script)
}

fn tenure_under(
    policy: Option<CapturePolicy>,
    most: usize,
    script: impl FnMut(&Asking, &[Job]) -> bool,
) -> Tenure {
    tenure_viewed(
        crate::host::duties::tests::TEST_VIEW_US,
        policy,
        most,
        script,
    )
}

fn tenure_viewed(
    view_us: u64,
    policy: Option<CapturePolicy>,
    most: usize,
    mut script: impl FnMut(&Asking, &[Job]) -> bool,
) -> Tenure {
    let _reserve = plan_reserve_in_small();
    staged_over(warm_volume_certified(0), |mut stage| {
        let asking = Asking::over(&stage.store).clocked();
        let mut duties = step_duties_on(&stage, asking.clone(), policy, STEP_US);
        duties.periods.view_us = view_us;
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut churn = Churn::new();
        let mut jobs = Vec::<Job>::new();
        let mut asked = 0..0;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let session = owner.tenure().get();
                let stepping = duties.stepping;
                let releases = duties.open == Open::Opened
                    && !stepping
                    && duties.lane.outstanding() == 0
                    && script(&asking, &jobs);
                let landed = match releases {
                    true => shared.release(),
                    false => Vec::new(),
                };
                let sent = asking.asks.borrow().len();
                let exit = duties.turn(owner, now);
                if !stepping && duties.stepping {
                    asked = sent..asking.asks.borrow().len();
                }
                if duties.open != Open::Opened {
                    return exit;
                }
                if stepping && !duties.stepping {
                    let asks = asking.asks.borrow();
                    let record = shard_record(&shared);
                    jobs.push(Job {
                        refusal: duties.step_refusal,
                        asks: (asks[asked.clone()].iter())
                            .map(|&(_, ask, pace)| (ask, pace))
                            .collect(),
                        log: storage.with_suffix(|log| log.recorded()).unwrap(),
                        stored: (shard_version(&shared), own(&record, session)),
                        landed: Vec::new(),
                    });
                }
                if let Some(job) = jobs.last_mut() {
                    job.landed.extend(landed);
                }
                churn.step(owner, storage, now);
                exit.or((jobs.len() >= most).then_some(Exit::Stopped))
            },
        );
        Tenure {
            jobs,
            silent: duties.lane.monitors().map_or(0, |monitors| monitors.silent),
            stated: duties.observed().store_silent,
            pace: duties.store_pace(),
            published: churn.published,
            refused: churn.refused,
            exit: served.exit,
            paused_us: asking.clock.get(),
        }
    })
}

fn silent(tenure: &Tenure) -> usize {
    (tenure.jobs.iter())
        .position(|job| job.asks.first() == Some(&(Ask::Short, Pace::Silent)))
        .expect("a job whose short ask ended silent")
}

fn wrote(job: &Job) -> bool {
    !job.asks.is_empty()
}

fn armed_once(arms: &'static [Arm], after: usize) -> impl FnMut(&Asking, &[Job]) -> bool {
    let mut armed = None::<usize>;
    move |asking, jobs| {
        let written = jobs.iter().filter(|job| wrote(job)).count();
        let brisk = jobs
            .iter()
            .any(|job| job.asks == [(Ask::Short, Pace::Brisk)]);
        if brisk && armed.is_none() {
            asking.record.borrow_mut().extend(arms.iter().copied());
            armed = Some(written);
        }
        let lands = armed.is_some_and(|armed| written >= armed + after);
        lands && asking.inner.0.borrow().parked().len() == arms.len()
    }
}

#[test]
fn the_first_write_of_a_step_lands_behind_the_second_ask_s_answer_and_moves_nothing() {
    let tenure = tenure(12, armed_once(&[Arm::Hold], 1));
    assert_eq!(tenure.exit, Exit::Stopped, "{tenure:?}");
    let at = silent(&tenure);
    let (before, job) = (&tenure.jobs[at - 1], &tenure.jobs[at]);
    assert_eq!(
        (job.refusal, &job.asks[..]),
        (
            None,
            &[(Ask::Short, Pace::Silent), (Ask::Rest, Pace::Brisk)][..]
        ),
        "{tenure:?}"
    );
    assert_eq!(job.stored.0, before.stored.0.next().unwrap(), "{tenure:?}");
    assert!(
        job.log.certified > before.log.certified && job.log == job.stored.1,
        "the log's ends are the ends the second ask committed: {tenure:?}"
    );
    assert_eq!((tenure.silent, tenure.stated), (1, Some(1)), "{tenure:?}");
    assert_eq!(
        tenure.pace.map(|pace| pace.to_string()).as_deref(),
        Some(
            "store calls: asks with no answer at the short deadline 1, calls over 150 ms unread, longest call of \
             the last hour unread"
        ),
        "the simulated store times no call"
    );
    let later: Vec<_> = tenure.jobs[at + 1..]
        .iter()
        .filter(|job| wrote(job))
        .collect();
    assert_eq!(
        (&later[0].asks[..], &later[1].asks[..]),
        (
            &[(Ask::Full, Pace::Brisk)][..],
            &[(Ask::Short, Pace::Brisk)][..]
        ),
        "one write under the full deadline, and the short ask behind its brisk commit: {tenure:?}"
    );
    let landed: Vec<_> = tenure.jobs.iter().flat_map(|job| &job.landed).collect();
    assert_eq!(landed, [&REFUSED], "{tenure:?}");
    for pair in tenure.jobs.windows(2) {
        let wrote = usize::from(wrote(&pair[1]) && pair[1].refusal.is_none());
        assert_eq!(
            pair[1].stored.0.get(),
            pair[0].stored.0.get() + wrote as u64,
            "a version rose that no acknowledged step wrote: {tenure:?}"
        );
        assert!(
            pair[1].log.certified <= pair[1].stored.1.certified
                && pair[1].log.end <= pair[1].stored.1.end,
            "{tenure:?}"
        );
    }
}

#[test]
fn the_first_write_of_a_step_lands_behind_the_owner_s_next_step_and_moves_nothing() {
    let tenure = tenure(12, armed_once(&[Arm::Hold, Arm::Hold], 2));
    assert_eq!(tenure.exit, Exit::Stopped, "{tenure:?}");
    let at = silent(&tenure);
    let (before, job) = (&tenure.jobs[at - 1], &tenure.jobs[at]);
    assert_eq!(
        (job.refusal, &job.asks[..]),
        (
            Some(UNKNOWN),
            &[(Ask::Short, Pace::Silent), (Ask::Rest, Pace::Slow)][..]
        ),
        "{tenure:?}"
    );
    assert_eq!(
        (job.log, job.stored),
        (before.log, before.stored),
        "two asks with no answer moved an end: {tenure:?}"
    );
    let later: Vec<_> = tenure.jobs[at + 1..]
        .iter()
        .filter(|job| wrote(job))
        .collect();
    assert_eq!(
        (later[0].refusal, &later[0].asks[..]),
        (None, &[(Ask::Full, Pace::Brisk)][..]),
        "{tenure:?}"
    );
    assert_eq!(
        later[0].stored.0,
        before.stored.0.next().unwrap(),
        "{tenure:?}"
    );
    assert!(later[0].log.certified > before.log.certified, "{tenure:?}");
    let landed: Vec<_> = tenure.jobs.iter().flat_map(|job| &job.landed).collect();
    assert_eq!(landed, [&REFUSED, &REFUSED], "{tenure:?}");
    let last = tenure.jobs.last().unwrap();
    let acknowledged = (tenure.jobs[at + 1..].iter())
        .filter(|job| wrote(job) && job.refusal.is_none())
        .count() as u64;
    assert_eq!(
        last.stored.0.get(),
        before.stored.0.get() + acknowledged,
        "a parked write committed: {tenure:?}"
    );
    assert_eq!(tenure.silent, 1, "{tenure:?}");
}

#[test]
fn the_store_s_pace_reads_as_one_line_with_the_asks_the_slow_calls_and_the_longest_call() {
    use crate::host::duties::StorePace;
    use crate::storage::store::CallTimes;
    let timed = StorePace {
        silent: 3,
        calls: Some(CallTimes {
            slow: 7,
            longest_us: 912_345,
        }),
    };
    assert_eq!(
        timed.to_string(),
        "store calls: asks with no answer at the short deadline 3, calls over 150 ms 7, longest call of the last \
         hour 912 ms"
    );
}

fn every_write_takes(us: u64, from: usize) -> impl FnMut(&Asking, &[Job]) -> bool {
    move |asking, jobs| {
        let written = jobs.iter().filter(|job| wrote(job)).count();
        if written >= from {
            asking.every.set(Some(Arm::Takes { us }));
        }
        false
    }
}

#[test]
fn a_store_that_answers_each_call_late_certifies_with_each_step_as_it_does_with_no_short_deadline()
{
    const MINUTE_US: u64 = 60_000_000;
    for us in [260_000, 300_000, 500_000, 900_000] {
        assert!(us < FULL_US);
        let steps = (MINUTE_US / us) as usize;
        let policy = || Some(policy_every(NEVER));
        let slow = tenure_under(policy(), steps, every_write_takes(us, 0));
        let fast = tenure_under(policy(), steps, |_, _| false);
        assert_eq!(
            (&slow.exit, &fast.exit),
            (&Exit::Stopped, &Exit::Stopped),
            "{us} us"
        );
        assert_eq!(slow.silent, 0, "{us} us");
        for (at, job) in slow.jobs.iter().enumerate() {
            assert_eq!(job.refusal, None, "{us} us: step {at} of {steps}: {job:?}");
            assert!(
                job.asks.is_empty() || job.asks == [(Ask::Full, Pace::Slow)],
                "{us} us: step {at} of {steps}: {job:?}"
            );
        }
        let ends = |tenure: &Tenure| -> Vec<_> {
            (tenure.jobs.iter())
                .map(|job| (job.refusal, job.log, job.stored))
                .collect()
        };
        assert!(
            ends(&slow) == ends(&fast),
            "{us} us: an end rose at another step than with a store that answers at once"
        );
        let written = slow.jobs.iter().filter(|job| wrote(job)).count();
        let (first, last) = (&slow.jobs[0], slow.jobs.last().unwrap());
        assert!(
            written >= WRITTEN && last.log.certified > first.log.certified,
            "{us} us: {written} steps wrote, and the certified end went from {} to {}",
            first.log.certified,
            last.log.certified
        );
        assert_eq!(
            (slow.published, slow.refused.len()),
            (fast.published, fast.refused.len()),
            "{us} us: a fill was refused that a store that answers at once takes"
        );
        assert!(slow.refused == fast.refused, "{us} us");
    }
}

const WRITTEN: usize = 6;

#[test]
fn a_store_that_turns_slow_costs_one_step_and_every_later_step_certifies_with_one_ask() {
    for us in [300_000, 500_000, 900_000] {
        let tenure = tenure_under(Some(policy_every(NEVER)), 64, every_write_takes(us, 3));
        assert_eq!(tenure.exit, Exit::Stopped, "{us} us");
        let at = silent(&tenure);
        let (before, job) = (&tenure.jobs[at - 1], &tenure.jobs[at]);
        assert_eq!(
            (job.refusal, &job.asks[..]),
            (
                Some(UNKNOWN),
                &[(Ask::Short, Pace::Silent), (Ask::Rest, Pace::Slow)][..]
            ),
            "{us} us: {job:?}"
        );
        assert_eq!(
            job.log, before.log,
            "{us} us: the unknown step moved an end of the log"
        );
        let later: Vec<_> = tenure.jobs[at + 1..]
            .iter()
            .filter(|job| wrote(job))
            .collect();
        assert!(
            later.len() >= WRITTEN,
            "{us} us: {} steps wrote behind the silent ask",
            later.len()
        );
        for job in &later {
            assert_eq!(
                (job.refusal, &job.asks[..]),
                (None, &[(Ask::Full, Pace::Slow)][..]),
                "{us} us: {job:?}"
            );
        }
        assert!(
            later[0].log.certified >= job.stored.1.certified
                && later.last().unwrap().log.certified > later[0].log.certified,
            "{us} us: {:?} then {:?}",
            later[0],
            later.last()
        );
        assert_eq!(tenure.silent, 1, "{us} us");
    }
}

fn throttled(tenure: &Tenure) -> usize {
    (tenure.jobs.iter())
        .position(|job| job.asks.first() == Some(&(Ask::Short, Pace::Slow)))
        .expect("a job whose short ask the store answered throttled")
}

#[test]
fn a_step_whose_write_is_answered_throttled_once_commits_in_its_own_job() {
    let tenure = tenure(12, armed_once(&[Arm::Throttled { commit: false }], 1));
    assert_eq!(tenure.exit, Exit::Stopped, "{tenure:?}");
    let at = throttled(&tenure);
    let (before, job) = (&tenure.jobs[at - 1], &tenure.jobs[at]);
    assert_eq!(
        (job.refusal, &job.asks[..]),
        (
            None,
            &[(Ask::Short, Pace::Slow), (Ask::Rest, Pace::Brisk)][..]
        ),
        "{tenure:?}"
    );
    assert_eq!(job.stored.0, before.stored.0.next().unwrap(), "{tenure:?}");
    assert!(
        job.log.certified > before.log.certified && job.log == job.stored.1,
        "the log's ends are the ends the second ask committed: {tenure:?}"
    );
    assert_eq!(tenure.silent, 0, "{tenure:?}");
    for pair in tenure.jobs.windows(2) {
        let wrote = usize::from(wrote(&pair[1]) && pair[1].refusal.is_none());
        assert_eq!(
            pair[1].stored.0.get(),
            pair[0].stored.0.get() + wrote as u64,
            "a version rose that no acknowledged step wrote: {tenure:?}"
        );
    }
}

#[test]
fn a_step_throttled_at_every_ask_ends_unknown_behind_its_seventh_and_the_next_step_commits() {
    const VIEW: u64 = 2_500_000;
    const PAUSES: [u64; 6] = [10_000, 20_000, 40_000, 80_000, 160_000, 312_500];
    let arms = &[Arm::Throttled { commit: false }; 7];
    let tenure = tenure_viewed(VIEW, None, 12, armed_once(arms, 2));
    assert_eq!(tenure.exit, Exit::Stopped, "{tenure:?}");
    let at = throttled(&tenure);
    let (before, job) = (&tenure.jobs[at - 1], &tenure.jobs[at]);
    let mut asks = [(Ask::Rest, Pace::Slow); 7];
    asks[0].0 = Ask::Short;
    assert_eq!(
        (job.refusal, &job.asks[..]),
        (Some(UNKNOWN), &asks[..]),
        "{tenure:?}"
    );
    assert_eq!(
        tenure.paused_us,
        Some(PAUSES.iter().sum()),
        "the lane pauses {PAUSES:?} us between the asks of one step"
    );
    assert_eq!((job.log, job.stored), (before.log, before.stored));
    let next = &tenure.jobs[at + 1];
    assert_eq!(
        (next.refusal, next.asks.len(), next.stored.0),
        (None, 1, before.stored.0.next().unwrap()),
        "the job behind the seventh ask commits: {tenure:?}"
    );
}

#[test]
fn a_silent_ask_that_landed_and_a_throttled_second_ask_end_the_step_unknown_with_no_third_ask() {
    let arms = &[Arm::Takes { us: 300_000 }, Arm::Throttled { commit: false }];
    let tenure = tenure(12, armed_once(arms, 2));
    assert_eq!(tenure.exit, Exit::Stopped, "{tenure:?}");
    let at = silent(&tenure);
    let (before, job) = (&tenure.jobs[at - 1], &tenure.jobs[at]);
    assert_eq!(
        (job.refusal, &job.asks[..]),
        (
            Some(UNKNOWN),
            &[(Ask::Short, Pace::Silent), (Ask::Rest, Pace::Slow)][..]
        ),
        "the wrong form asks a third time and meets its own commit as a failed condition: {tenure:?}"
    );
    assert_eq!(
        job.stored.0,
        before.stored.0.next().unwrap(),
        "the silent ask landed: {tenure:?}"
    );
    assert_eq!(
        job.log, before.log,
        "a step with no acknowledged commit moved an end of the log: {tenure:?}"
    );
    let later: Vec<_> = tenure.jobs[at + 1..]
        .iter()
        .filter(|job| wrote(job))
        .collect();
    assert_eq!(later[0].refusal, None, "{tenure:?}");
    assert_eq!(
        later[0].stored.0.get(),
        before.stored.0.get() + 2,
        "the next step writes over the record its view found, the owner's own: {tenure:?}"
    );
    assert!(
        later[0].log.certified >= job.stored.1.certified && later[0].log == later[0].stored.1,
        "{tenure:?}"
    );
}

#[test]
fn a_silent_ask_of_the_client_ahead_of_the_tenure_s_open_counts_in_no_part_of_store_silent() {
    use crate::storage::store_tests::shard;
    let _reserve = plan_reserve_in_small();
    staged_over(warm_volume_certified(0), |mut stage| {
        let asking = Asking::over(&stage.store).clocked();
        let mut client = Client::open(asking.clone(), MemLog::default()).unwrap();
        for arm in [None, Some(Arm::Hold)] {
            asking.record.borrow_mut().extend(arm);
            let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            let same = *read.value();
            let written = client.asking(|client| client.replace(&read, same));
            written.expect("each write commits");
        }
        stage.store.release();
        assert_eq!(client.silent(), 1, "the client's silent ask");
        let mut duties = step_duties_over(&stage, client, None, STEP_US);
        assert_eq!(duties.observed().store_silent, None, "no tenure is open");
        let mut opened = 0;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                opened += u32::from(duties.open == Open::Opened);
                exit.or((opened >= 10).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let monitors = duties.lane.monitors().expect("an adopted completion");
        assert_eq!(
            (monitors.silent, duties.observed().store_silent),
            (1, Some(0))
        );
    });
}
