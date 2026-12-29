use super::*;

fn due(storage: &Storage<TestPlatform>) -> bool {
    let SuffixBounds { step, margin, .. } = wide();
    storage
        .with_suffix(|log| log.extension(step, margin).is_some() || log.certification_due(margin))
        .expect("the capture mutex")
}

#[test]
fn a_need_whose_sample_lost_the_capture_mutex_is_sampled_again_on_the_next_turn_over_a_log_that_stands()
 {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, None, 1 << 40);
        let storage = stage.storage;
        let mut churn = Churn::new();
        let SuffixBounds { step, margin, .. } = wide();
        let (mut turn, mut held, mut quiet) = (0_u32, 0_u32, 0_u32);
        let (mut freed_at, mut stepped_at) = (None::<u32>, None::<u32>);
        let (mut lost, mut stands) = ((0, 0), false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let at = duties.step_at;
                let opened = duties.open == Open::Opened;
                let exit = match opened && freed_at.is_none() && (held > 0 || due(storage)) {
                    true => {
                        if held == 0 {
                            lost.0 = storage.capture_lost();
                        }
                        let (exit, idle, needs) = storage
                            .with_suffix(|log| {
                                let needs = log.extension(step, margin).is_some()
                                    || log.certification_due(margin);
                                let idle = log.idle();
                                (duties.turn(owner, now), idle, needs)
                            })
                            .expect("the capture mutex");
                        held += 1;
                        quiet += u32::from(idle);
                        lost.1 = storage.capture_lost();
                        if quiet >= 3 {
                            (freed_at, stands) = (Some(turn), needs);
                        }
                        exit
                    }
                    false => duties.turn(owner, now),
                };
                let early = duties.step_at != at && now < at;
                if freed_at.is_some_and(|freed| freed < turn) && stepped_at.is_none() && early {
                    stepped_at = Some(turn);
                }
                if duties.open == Open::Opened && held == 0 && !due(storage) {
                    churn.step(owner, storage, now);
                }
                exit.or((stepped_at.is_some() || turn > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let freed_at = freed_at.expect("premise: the log stood idle under the held mutex");
        assert!(
            stands,
            "premise: the need stands when the mutex is released"
        );
        assert!(
            lost.1 > lost.0,
            "premise: the need's sample lost a try of the capture mutex"
        );
        assert_eq!(
            stepped_at,
            Some(freed_at + 1),
            "the step by need goes out on the next turn, over a log that did not move"
        );
    });
}

#[test]
fn a_step_behind_a_publish_whose_sample_lost_the_capture_mutex_is_followed_by_a_step_over_a_log_that_stands()
 {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, Some(policy_every(NEVER)), 1 << 40);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let mut churn = Churn::new();
        let first = shard_record(&shared).checkpoint;
        let capacity = || storage.with_suffix(|log| log.capacity());
        let (mut turn, mut lost_at, mut stepped_at) = (0_u32, None::<u32>, None::<u32>);
        let (mut before, mut after) = (None::<u64>, None::<u64>);
        let (mut lost, mut stood, mut submitted) = ((0, 0), false, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                let published = shard_record(&shared).checkpoint != first;
                let at = duties.step_at;
                let exit = match published && lost_at.is_none() {
                    true => {
                        before = capacity().ok();
                        let stamp = storage.suffix_stamp();
                        stood = duties.suffix_seen == stamp;
                        lost.0 = owner.report().lane_lost.sample;
                        let exit = storage
                            .with_suffix(|_| duties.turn(owner, now))
                            .expect("the capture mutex");
                        stood &= storage.suffix_stamp() == stamp;
                        (lost_at, submitted) = (Some(turn), duties.stepping);
                        exit
                    }
                    false => duties.turn(owner, now),
                };
                if lost_at.is_some_and(|lost| lost + 1 == turn) {
                    lost.1 = owner.report().lane_lost.sample;
                }
                let early = duties.step_at != at && now < at;
                if lost_at.is_some_and(|lost| lost < turn) && stepped_at.is_none() && early {
                    stepped_at = Some(turn);
                }
                let running = (duties.capture.as_ref())
                    .is_some_and(|capture| !matches!(capture.pass, Pass::Idle));
                if !published && !running {
                    churn.step(owner, storage, now);
                }
                if stepped_at.is_some_and(|stepped| stepped + 2 <= turn) {
                    after = capacity().ok();
                }
                exit.or((after.is_some() || turn > 6_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let lost_at = lost_at.expect("premise: the tenure's pass published");
        assert!(
            submitted,
            "premise: the turn that adopts the Publish submits the step behind it"
        );
        assert!(
            lost.1 > lost.0,
            "premise: the step's sample lost its try of the capture mutex"
        );
        assert!(
            stood,
            "premise: the need had read the log's ends, and they stood through the lost step"
        );
        assert_eq!(
            stepped_at,
            Some(lost_at + 2),
            "the turn behind the lost step's adoption submits a step by need, over a log that did not move"
        );
        assert!(
            after > before,
            "that step raises the capacity to the floor the Publish settled: {before:?} to {after:?}"
        );
    });
}
