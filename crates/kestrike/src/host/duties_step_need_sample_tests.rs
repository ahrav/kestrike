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
fn turns_over_a_log_that_did_not_move_take_no_try_of_the_capture_mutex() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, None, 1 << 40);
        let storage = stage.storage;
        let mut churn = Churn::new();
        let (mut turn, mut stepped_at) = (0_u32, None::<u32>);
        let (mut stamp, mut quiet, mut held) = (0_u64, 0_u32, 0_u32);
        let (mut tries, mut moved) = (None::<(usize, usize)>, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let at = duties.step_at;
                let seen = storage.suffix_stamp();
                quiet = match stepped_at.is_some() && seen == stamp {
                    true => quiet + 1,
                    false => 0,
                };
                stamp = seen;
                let exit = match quiet > 4 {
                    true => {
                        let before = tries.map_or(storage.capture_lost(), |tries| tries.0);
                        let exit = storage
                            .with_suffix(|_| duties.turn(owner, now))
                            .expect("the capture mutex");
                        tries = Some((before, storage.capture_lost()));
                        moved |= storage.suffix_stamp() != stamp;
                        held += 1;
                        exit
                    }
                    false => duties.turn(owner, now),
                };
                let early = duties.step_at != at && now < at;
                if stepped_at.is_none() && duties.open == Open::Opened && early {
                    stepped_at = Some(turn);
                }
                if duties.open == Open::Opened && stepped_at.is_none() {
                    churn.step(owner, storage, now);
                }
                exit.or((held >= 8 || turn > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(stepped_at.is_some(), "premise: a step went out by need");
        let (before, after) = tries.expect("premise: eight turns under the held mutex");
        assert!(!moved, "premise: the log's ends stand through those turns");
        assert_eq!(
            after, before,
            "a turn over a log that did not move takes no try of the capture mutex"
        );
    });
}
