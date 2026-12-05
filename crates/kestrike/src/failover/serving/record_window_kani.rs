//! Kani checks `serving` against RECORD-WINDOW after a record-basis crossing.
//!
//! The [`Machine`] starts in `Recovering` or `Serving` with an empty window, any prior close time or none, and
//! either fill-latch value.
//! Four events follow in any order: each an [`Event::Refresh`], [`Event::ReadFailed`] or [`Event::Expire`] at any
//! `u64` time.
//! The harness passes each event to [`Machine::step`].
//! After the setup and after each event, a `ResetRoot` metadata observation runs at any `u64` time.
//! The harness keeps a reference window in plain `u64` arithmetic.
//! It asserts that the machine's outcome, state, window bounds, last close and admission equal the reference.
//!
//! After a close at `t`, admission at or after `t` requires a refresh sent after the latest close to renew the
//! window.
//! Every admission lies inside the half-open window `[start, end)`.
//!
//! Bounds: four events and five observations.
//! `delta` ranges over all `u64` values starting at 3, the minimum that `Bounds::new(1, 1, delta, 1, 1, 0)`
//! accepts.
//! The harness chooses each time independently, so a later event may carry an earlier time.
//! Unwind 17 bounds the token's 16-byte comparison and the four-event loop.
//!
//! Every observation carries the machine's own token.
//! A refresh stands for a naming read through its send time alone.

#[cfg(kani)]
mod verification {
    use super::super::{
        Denial, Effect, Event, Machine, MetadataKind, Outcome, Reason, Rejection, State, Token,
    };
    use crate::failover::bounds::Bounds;
    use crate::failover::identity::{Epoch, Exhid, Incarnation, Key};
    use crate::failover::records::Host;
    use crate::failover::retire::Target;
    use crate::failover::withhold::Withhold;
    use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
    use crate::storage::Basis;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Window {
        start: Option<u64>,
        end: Option<u64>,
        closed: Option<u64>,
    }

    fn later(held: Option<u64>, time: u64) -> u64 {
        match held {
            Some(held) if held > time => held,
            _ => time,
        }
    }

    fn denied(denial: Denial) -> Outcome {
        Outcome::Rejected(Rejection::AuthorityDenied(denial))
    }

    impl Window {
        fn refresh(&mut self, state: State, at: u64, delta: u64) -> Outcome {
            if let Some(closed) = self.closed
                && at <= closed
            {
                return Outcome::Stayed(Reason::BeforeExpiry);
            }
            let reach = match at.checked_add(delta) {
                Some(end) => end,
                None => u64::MAX,
            };
            let until = later(self.end, reach);
            self.start = Some(later(self.start, at));
            self.end = Some(until);
            Outcome::Moved {
                to: state,
                effect: Effect::Renew { until },
            }
        }

        fn close(&mut self, at: u64) -> Outcome {
            self.closed = Some(later(self.closed, at));
            self.end = match self.end {
                Some(end) if end > at => Some(at),
                end => end,
            };
            Outcome::Stayed(Reason::WindowClosed)
        }

        fn read_failed(&mut self, sent_at: u64) -> Outcome {
            match self.start {
                Some(start) if sent_at <= start => Outcome::Stayed(Reason::Availability),
                _ => self.close(sent_at),
            }
        }

        fn admission(self, token: Token, now: u64) -> Outcome {
            match (self.start, self.end) {
                (Some(start), _) if now < start => denied(Denial::WindowNotStarted),
                (Some(_), Some(end)) if now < end => Outcome::Admitted(token),
                _ => denied(Denial::WindowExpired),
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Step {
        Refresh(u64),
        ReadFailed(u64),
        Expire(u64),
    }

    impl Step {
        fn any() -> Self {
            let time: u64 = kani::any();
            let kind: u8 = kani::any();
            kani::assume(kind < 3);
            match kind {
                0 => Self::Refresh(time),
                1 => Self::ReadFailed(time),
                _ => Self::Expire(time),
            }
        }

        fn step(self, machine: &mut Machine) -> Outcome {
            match self {
                Self::Refresh(at) => machine.step(Event::Refresh { at }),
                Self::ReadFailed(sent_at) => machine.step(Event::ReadFailed { sent_at }),
                Self::Expire(now) => machine.step(Event::Expire { now }),
            }
        }

        fn reference(self, window: &mut Window, state: State, delta: u64) -> Outcome {
            match self {
                Self::Refresh(at) => window.refresh(state, at, delta),
                Self::ReadFailed(sent_at) => window.read_failed(sent_at),
                Self::Expire(now) => window.close(now),
            }
        }
    }

    fn token() -> Token {
        Token {
            shard: Shard::new(1).unwrap(),
            generation: ShardGeneration::new(1).unwrap(),
            epoch: ActivatedEpoch::new(2).unwrap(),
            exhid: Exhid::new([1; 16]).unwrap(),
            key: Key::new(Epoch::new(1).unwrap(), Incarnation::new(1).unwrap()),
            lineage: 1,
        }
    }

    fn delta() -> u64 {
        let delta: u64 = kani::any();
        kani::assume(delta > 2);
        delta
    }

    fn crossed(token: Token, delta: u64) -> Machine {
        Machine {
            bounds: Bounds::new(1, 1, delta, 1, 1, 0).unwrap(),
            shard: token.shard,
            target: Target {
                generation: token.generation,
                owner: Host::new(1).unwrap(),
                attempts: 1,
            },
            epoch: token.epoch,
            state: if kani::any() {
                State::Recovering
            } else {
                State::Serving
            },
            token: Some(token),
            basis: Some(Basis::Record),
            window_start: None,
            window_end: None,
            expired_at: kani::any(),
            fills: kani::any(),
            cause: None,
            superseded: false,
            successor: false,
            withhold: Withhold::default(),
        }
    }

    fn observe(machine: &mut Machine, token: Token) -> (u64, Outcome) {
        let now: u64 = kani::any();
        let outcome = machine.step(Event::Metadata {
            token,
            now,
            kind: MetadataKind::ResetRoot,
        });
        (now, outcome)
    }

    #[kani::proof]
    #[kani::unwind(17)]
    fn the_record_window_closes_and_renews_by_its_rule_over_four_events() {
        let token = token();
        let delta = delta();
        let mut machine = crossed(token, delta);
        let state = machine.state();
        let mut reference = Window {
            start: None,
            end: None,
            closed: machine.expired_at(),
        };
        let mut latest = machine.expired_at();
        let mut sealed = machine.expired_at();
        let (now, answer) = observe(&mut machine, token);
        kani::cover!(
            answer == denied(Denial::WindowExpired),
            "the crossing admits nothing"
        );
        assert!(
            answer == reference.admission(token, now),
            "the answer equals the reference's"
        );
        let mut trace = 0u8;
        for _ in 0..4 {
            let step = Step::any();
            let before = reference;
            let expected = step.reference(&mut reference, state, delta);
            let outcome = step.step(&mut machine);
            match step {
                Step::Refresh(_) => assert!(
                    outcome == expected,
                    "a refresh's outcome equals the reference's"
                ),
                Step::ReadFailed(_) => assert!(
                    outcome == expected,
                    "a failed read's outcome equals the reference's"
                ),
                Step::Expire(_) => assert!(
                    outcome == expected,
                    "an expiry's outcome equals the reference's"
                ),
            }
            assert!(machine.state() == state, "the state stays");
            assert!(
                machine.window_start() == reference.start,
                "the window start equals the reference's"
            );
            assert!(
                machine.window_end() == reference.end,
                "the window end equals the reference's"
            );
            assert!(
                machine.expired_at() == reference.closed,
                "the last close equals the reference's"
            );
            let closes = match step {
                Step::Expire(at) => Some(at),
                Step::ReadFailed(at) if outcome == Outcome::Stayed(Reason::WindowClosed) => {
                    Some(at)
                }
                Step::Refresh(_) | Step::ReadFailed(_) => None,
            };
            if let Some(at) = closes {
                latest = Some(later(latest, at));
                sealed = Some(sealed.map_or(at, |close| close.min(at)));
            }
            if let Step::Refresh(at) = step
                && latest.is_none_or(|close| at > close)
            {
                sealed = None;
            }
            trace = match (trace, step, outcome) {
                (0, Step::Refresh(_), Outcome::Moved { .. }) => 1,
                (
                    1,
                    Step::ReadFailed(_) | Step::Expire(_),
                    Outcome::Stayed(Reason::WindowClosed),
                ) => 2,
                (2, Step::Refresh(_), Outcome::Stayed(Reason::BeforeExpiry)) => 3,
                (3, Step::Refresh(_), Outcome::Moved { .. }) => 4,
                (trace, ..) => trace,
            };
            kani::cover!(
                matches!(step, Step::ReadFailed(_))
                    && outcome == Outcome::Stayed(Reason::WindowClosed)
                    && before.end.is_some(),
                "a failed read closes an open window"
            );
            kani::cover!(
                matches!(step, Step::Expire(at) if before.end.is_some_and(|end| end > at)),
                "an expiry cuts an open window"
            );
            kani::cover!(
                matches!(step, Step::Refresh(at) if before.closed == Some(at))
                    && outcome == Outcome::Stayed(Reason::BeforeExpiry),
                "a refresh sent at the close renews nothing"
            );
            kani::cover!(
                matches!(step, Step::ReadFailed(at) if before.start == Some(at))
                    && outcome == Outcome::Stayed(Reason::Availability),
                "a failed read sent at the start leaves the window"
            );
            kani::cover!(
                matches!(step, Step::Refresh(at) if at.checked_add(delta).is_none())
                    && outcome
                        == Outcome::Moved {
                            to: state,
                            effect: Effect::Renew { until: u64::MAX },
                        },
                "a renewal's end saturates"
            );
            let (now, answer) = observe(&mut machine, token);
            let admitted = matches!(answer, Outcome::Admitted(_));
            assert!(
                answer == reference.admission(token, now),
                "the answer equals the reference's"
            );
            let after_close = sealed.is_some_and(|close| now >= close);
            kani::cover!(
                after_close && machine.window_start().is_some(),
                "an observation at or after the close of an opened window"
            );
            if after_close {
                assert!(
                    !admitted,
                    "an observation at or after a close admits only after a renewal sent after the latest close"
                );
            }
            if admitted {
                assert!(
                    machine.window_start().is_some_and(|start| start <= now)
                        && machine.window_end().is_some_and(|end| now < end),
                    "an admission lies inside the half-open window"
                );
            }
            kani::cover!(
                admitted && machine.window_start() == Some(now),
                "an admission at the included start"
            );
            kani::cover!(
                admitted && machine.window_start().is_some_and(|start| start < now),
                "an admission inside the window"
            );
            kani::cover!(
                answer == denied(Denial::WindowExpired)
                    && machine.window_end() == Some(now)
                    && machine.window_start().is_some_and(|start| start < now),
                "a denial at the exclusive end"
            );
        }
        kani::cover!(
            trace == 4,
            "one trace opens, closes, refuses a refresh at or before the close and reopens"
        );
    }

    #[kani::proof]
    #[kani::unwind(17)]
    fn each_planted_window_differs_from_the_reference() {
        let token = token();
        let delta = delta();
        let mut machine = crossed(token, delta);
        let state = machine.state();
        let mut reference = Window {
            start: None,
            end: None,
            closed: machine.expired_at(),
        };
        for _ in 0..2 {
            let step = Step::any();
            step.reference(&mut reference, state, delta);
            step.step(&mut machine);
        }
        let at: u64 = kani::any();
        let now: u64 = kani::any();
        let planted = |mut moved: Machine, event: Event| moved.step(event);
        let renewed_at_close = planted(
            Machine {
                expired_at: machine.expired_at.map(|closed| closed.wrapping_sub(1)),
                ..machine.clone()
            },
            Event::Refresh { at },
        );
        let closed_at_start = planted(
            Machine {
                window_start: machine.window_start.map(|start| start.wrapping_sub(1)),
                ..machine.clone()
            },
            Event::ReadFailed { sent_at: at },
        );
        let admitted_at_end = planted(
            Machine {
                window_end: machine.window_end.map(|end| end.wrapping_add(1)),
                ..machine.clone()
            },
            Event::Metadata {
                token,
                now,
                kind: MetadataKind::ResetRoot,
            },
        );
        let refresh = { reference }.refresh(state, at, delta);
        let failure = { reference }.read_failed(at);
        let admission = reference.admission(token, now);
        kani::cover!(
            matches!(renewed_at_close, Outcome::Moved { .. })
                && refresh == Outcome::Stayed(Reason::BeforeExpiry)
        );
        kani::cover!(
            closed_at_start == Outcome::Stayed(Reason::WindowClosed)
                && failure == Outcome::Stayed(Reason::Availability)
        );
        kani::cover!(
            matches!(admitted_at_end, Outcome::Admitted(_))
                && admission == denied(Denial::WindowExpired)
        );
    }
}
