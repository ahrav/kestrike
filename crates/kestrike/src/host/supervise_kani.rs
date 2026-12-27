//! Kani proofs of the supervisor core, [`Core`](super::supervise::Core), and of its policy constructor,
//! [`Policy::new`](super::supervise::Policy::new).
//!
//! The first harness steps a core through six events and has the judge of `supervise_rules` pass every event
//! with the output that answered it, so every sequence of at most six events keeps rules 1 to 5: no start while
//! an incarnation runs, from its start to the end that names it, or while a publish try is unanswered, a
//! publish try only in answer to a refused try or to the running child's end that names an unpublished status
//! of that incarnation, and none behind a stop request,
//! each start numbered `Incarnation::next` of the last one and its tick, each start but the first at least the
//! first backoff past the last end of the running child, or past the tick that started that child where the
//! end reads earlier,
//! at most the policy's tries a hand-over and each of them before it is abandoned, and no start behind a stop
//! request.
//! The judge reads rule 6 in the same run, as far as six events show it: an end of the running child and the
//! close of a hand-over are answered with a publish try or a wake unless a stop was requested or the wake's
//! time may pass `u64::MAX`, and no exit comes without a stop request.
//! The judge does not hold that a tick at or past a backoff's end starts the next incarnation, nor that the exit
//! behind a forwarded stop request answers the end that names that child; the core's cases state both with
//! exact outputs. The planted cores and the refused pairs of the core's cases break each rule under this judge.
//!
//! Bounds of the first harness: six events, each a tick, a status, an end, an answer or a stop request; every
//! time any `u64`, in any order; every incarnation any value above zero, so an event names the running
//! incarnation or another; a status in any of the eight phases; an end of any incarnation, the running child's
//! or another, under any of the eight exit labels or by a signal, with an unpublished final status of any
//! incarnation or none; any terms the constructor admits,
//! with a named wait or none; a core built behind any last incarnation or none. `kani::unwind(7)` covers the
//! harness's loop of six events, the only loop it reaches.
//!
//! The second harness takes every `Terms`, with a named wait or none, compares the constructor's answer with
//! the rule written over a 128-bit sum, which no three `u64` bounds overflow, and holds the backoff of an
//! admitted policy inside its first value and its cap for every streak, at the first value for a streak of zero
//! and of one, and from a streak of one on at the next streak twice the backoff or the cap, whichever is less.

#[cfg(kani)]
mod verification {
    use crate::failover::report::Ended;
    use crate::host::agent::RESTART_GRACE_US;
    use crate::host::link::Incarnation;
    use crate::host::supervise::{
        BACKOFF_CAP_US, Carry, Core, Event, Output, Policy, PolicyError, State, Terms, Wait,
    };
    use crate::host::supervise_rules::{Judge, LABELS};
    use crate::host::time_namespace::Source;

    /// The events of one sequence.
    const EVENTS: usize = 6;

    /// The wait a harness names. The constructor reads only that neither text is empty.
    const WAIT: Wait = Wait {
        name: "a bound past the grace",
        effect: "the agent reads the owner silent",
    };

    fn terms() -> Terms {
        Terms {
            backoff_us: kani::any(),
            cap_us: kani::any(),
            run_behind_us: kani::any(),
            start_us: kani::any(),
            tries: kani::any(),
        }
    }

    fn incarnation() -> Incarnation {
        let incarnation = Incarnation::new(kani::any());
        kani::assume(incarnation.is_some());
        incarnation.unwrap()
    }

    /// Any value of `values`.
    fn any_of<T: Copy>(values: &[T]) -> T {
        let at: usize = kani::any();
        kani::assume(at < values.len());
        values[at]
    }

    fn event() -> Event {
        match kani::any::<u8>() % 5 {
            0 => Event::Tick {
                now_us: kani::any(),
            },
            1 => Event::Status {
                incarnation: incarnation(),
                served: kani::any(),
            },
            2 => Event::End {
                incarnation: incarnation(),
                now_us: kani::any(),
                label: any_of(&LABELS),
                planned: kani::any(),
                unpublished: kani::any::<bool>().then(incarnation),
            },
            3 => Event::Published {
                incarnation: incarnation(),
                accepted: kani::any(),
            },
            _ => Event::Stop,
        }
    }

    /// Rules 1 to 5, and rule 6 as far as the run shows it, over every sequence of six events.
    #[kani::proof]
    #[kani::unwind(7)]
    fn every_sequence_of_six_events_keeps_the_rules_under_the_judge() {
        let terms = terms();
        let policy = Policy::new(terms, kani::any::<bool>().then_some(WAIT));
        kani::assume(policy.is_ok());
        let policy = policy.unwrap();
        let last = kani::any::<bool>().then(incarnation);
        let mut core = Core::new(policy, last, &Source::INITIAL).unwrap();
        let mut judge = Judge::new(&policy, last);
        let (mut starts, mut tries, mut exits) = (0u8, 0u8, 0u8);
        let (mut forwarded, mut published, mut abandoned, mut doubled) =
            (false, false, false, false);
        // Whether a start followed a hand-over the cell accepted.
        let mut behind = false;
        // The time the backoff behind the last end of a running child counts from, for the wake behind it.
        let mut ended_us = 0u64;
        // The last child whose end the core took, whether its end came again while the next child ran, and
        // whether a start followed such an end, which the next child's own end stands between.
        let (mut ended, mut repeated, mut outlived) = (None, false, false);
        let (mut kept, mut held, mut settled) = (false, false, false);
        let (mut faulted, mut unsettled_again) = (false, false);
        // Whether an exit answered the end that names the child a stop request was forwarded to.
        let mut stopped = false;
        for _ in 0..EVENTS {
            let event = event();
            let handing = matches!(core.state(), State::HandingOver { .. });
            // The running child with the time of its start, or the child a stop request was forwarded to.
            let (running, stopping) = match *core.state() {
                State::Running {
                    incarnation,
                    started_us,
                    ..
                } => (Some((incarnation, started_us)), None),
                State::Stopping { incarnation } => (None, Some(incarnation)),
                State::Idle
                | State::HandingOver { .. }
                | State::Backoff { .. }
                | State::Stopped => (None, None),
            };
            let output = core.step(event);
            assert!(judge.judge(event, output).is_ok());
            let closed = handing && matches!(core.state(), State::Backoff { .. });
            match event {
                Event::End {
                    incarnation,
                    now_us,
                    ..
                } => {
                    stopped |=
                        stopping == Some(incarnation) && matches!(output, Some(Output::Exit));
                    match running {
                        Some((child, started_us)) if child == incarnation => {
                            ended_us = now_us.max(started_us);
                            ended = Some(child);
                        }
                        Some(_) => repeated |= ended == Some(incarnation),
                        None => {}
                    }
                }
                Event::Published { accepted, .. } if closed => {
                    published |= accepted;
                    abandoned |= !accepted;
                }
                Event::Tick { .. }
                | Event::Status { .. }
                | Event::Published { .. }
                | Event::Stop => {}
            }
            match output {
                Some(Output::Start {
                    ended: label,
                    unsettled,
                    ..
                }) => {
                    starts += 1;
                    behind |= published;
                    outlived |= repeated;
                    kept |= label == Some(Ended::Takeover) && core.carry() == Carry::Takeover;
                    held |= label == Some(Ended::Held) && core.carry() == Carry::Takeover;
                    faulted |= label == Some(Ended::Fault) && core.carry() == Carry::Takeover;
                    unsettled_again |= settled && unsettled && core.carry() == Carry::Unknown;
                    settled |= !unsettled;
                }
                Some(Output::Publish { .. }) => tries += 1,
                Some(Output::Wake { at_us }) => {
                    doubled |= terms.backoff_us < terms.cap_us / 2
                        && at_us.checked_sub(ended_us) == terms.backoff_us.checked_mul(2);
                }
                Some(Output::Forward) => forwarded = true,
                Some(Output::Exit) => exits += 1,
                None => {}
            }
        }
        // Three starts with two backoffs between them, the second twice the first.
        kani::cover!(starts == 3 && doubled);
        // A restart from a core that was built with no last incarnation.
        kani::cover!(last.is_none() && starts == 2);
        // A hand-over the cell accepts, and the restart behind it.
        kani::cover!(behind);
        // A hand-over abandoned at the third of three refused tries, and the restart behind it.
        kani::cover!(abandoned && terms.tries == 3 && tries == 3 && starts == 2);
        // A stop request forwarded to a running child, and the exit in answer to the end that names that child.
        kani::cover!(forwarded && stopped);
        // A stop request that abandons a pending hand-over.
        kani::cover!(tries == 1 && exits == 1 && !published && !abandoned && !forwarded);
        // A backoff whose end lies past the clock's last reading.
        kani::cover!(matches!(core.state(), State::Backoff { until_us: None }));
        // The end of an incarnation sent again behind the next start, which runs on to its own end and the
        // restart behind it.
        kani::cover!(outlived);
        // A hand-over of four tries under a first backoff above the working cap: terms other than the working
        // ones in the tries and in the backoff.
        kani::cover!(tries == 4 && terms.backoff_us > BACKOFF_CAP_US);
        // A restart from a core that was built behind a last incarnation.
        kani::cover!(last.is_some() && starts == 2);
        kani::cover!(kept && starts == 3);
        kani::cover!(held && core.ended() == Some(Ended::Takeover));
        kani::cover!(faulted && core.ended() == Some(Ended::Takeover));
        kani::cover!(unsettled_again);
        kani::cover!(settled);
    }

    /// GRACE-SUM for every terms: the constructor answers as the rule written over the exact sum does, and an
    /// admitted policy backs off within its first value and its cap at every streak.
    #[kani::proof]
    fn the_constructor_admits_exactly_a_sum_inside_the_grace_or_a_named_wait() {
        let terms = terms();
        let named: bool = kani::any();
        let sum_us =
            u128::from(terms.run_behind_us) + u128::from(terms.cap_us) + u128::from(terms.start_us);
        let inside = sum_us <= u128::from(RESTART_GRACE_US);
        let stated = if terms.backoff_us == 0 {
            Some(PolicyError::ZeroBackoff)
        } else if terms.cap_us < terms.backoff_us {
            Some(PolicyError::CapBelowBackoff)
        } else if terms.tries == 0 {
            Some(PolicyError::NoTry)
        } else if !inside && !named {
            Some(PolicyError::PastGrace)
        } else {
            None
        };
        let answer = Policy::new(terms, named.then_some(WAIT));
        assert!(answer.err() == stated);
        if let Ok(policy) = answer {
            assert!(policy.terms() == terms && policy.wait().is_some() == (named && !inside));
            let streak: u32 = kani::any();
            let wait_us = policy.backoff_us(streak);
            assert!(terms.backoff_us <= wait_us && wait_us <= terms.cap_us && wait_us > 0);
            assert!(streak > 1 || wait_us == terms.backoff_us);
            if (1..u32::MAX).contains(&streak) {
                let twice = (2 * u128::from(wait_us)).min(u128::from(terms.cap_us));
                assert!(u128::from(policy.backoff_us(streak + 1)) == twice);
            }
            kani::cover!(streak > 70 && wait_us == terms.cap_us);
            kani::cover!(
                streak == 3
                    && Some(wait_us) == terms.backoff_us.checked_mul(4)
                    && wait_us < terms.cap_us
            );
        }
        let grace = u128::from(RESTART_GRACE_US);
        kani::cover!(answer.is_ok() && !named && sum_us == grace);
        kani::cover!(stated == Some(PolicyError::PastGrace) && sum_us == grace + 1);
        kani::cover!(answer.is_ok() && named && sum_us == grace + 1);
        kani::cover!(stated == Some(PolicyError::PastGrace) && sum_us > u128::from(u64::MAX));
        kani::cover!(answer.is_ok() && sum_us > u128::from(u64::MAX));
        kani::cover!(stated == Some(PolicyError::ZeroBackoff));
        kani::cover!(stated == Some(PolicyError::CapBelowBackoff));
        kani::cover!(stated == Some(PolicyError::NoTry));
    }
}
