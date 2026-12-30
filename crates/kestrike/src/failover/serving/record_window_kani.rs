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
//! Every admission lies inside the half-open window `[start, end)`, less than `delta` after its start.
//! From a renewing refresh until the next close, every observation from the window's start to before that
//! refresh's send time plus `delta` admits; the sum saturates at `u64::MAX`.
//!
//! Bounds: four events and five observations.
//! `delta` ranges over all `u64` values starting at 3, the minimum that `Bounds::new(1, 1, delta, 1, 1, 0)`
//! accepts.
//! The harness chooses each time independently, so a later event may carry an earlier time.
//! Unwind 17 bounds the token's 16-byte comparison and the four-event loop.
//!
//! Every observation carries the machine's own token.
//! A refresh stands for a naming read through its send time alone.
//!
//! [`Machine`]: super::Machine
//! [`Machine::step`]: super::Machine::step
//! [`Event::Refresh`]: super::Event::Refresh
//! [`Event::ReadFailed`]: super::Event::ReadFailed
//! [`Event::Expire`]: super::Event::Expire

#[cfg(kani)]
pub(super) mod verification {
    use super::super::{
        Denial, Effect, Event, Flips, Machine, MetadataKind, Outcome, Reason, Rejection, State,
        Token,
    };
    use crate::failover::bounds::Bounds;
    use crate::failover::identity::{Epoch, Exhid, Incarnation, Key};
    use crate::failover::records::Host;
    use crate::failover::retire::Target;
    use crate::failover::withhold::Withhold;
    use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
    use crate::storage::Basis;

    #[derive(Clone, Copy)]
    pub(in super::super) struct Window {
        pub(in super::super) start: Option<u64>,
        pub(in super::super) end: Option<u64>,
        pub(in super::super) closed: Option<u64>,
    }

    fn later(held: Option<u64>, time: u64) -> u64 {
        match held {
            Some(held) if held > time => held,
            _ => time,
        }
    }

    pub(in super::super) fn denied(denial: Denial) -> Outcome {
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

        pub(in super::super) fn admission(self, token: Token, now: u64) -> Outcome {
            match (self.start, self.end) {
                (Some(start), _) if now < start => denied(Denial::WindowNotStarted),
                (Some(_), Some(end)) if now < end => Outcome::Admitted(token),
                _ => denied(Denial::WindowExpired),
            }
        }
    }

    #[derive(Clone, Copy)]
    pub(in super::super) enum Step {
        Refresh(u64),
        ReadFailed(u64),
        Expire(u64),
    }

    /// The harness derives close times from the event stream and the setup's prior close.
    ///
    /// The proof seeds `latest` and `sealed` with the setup's prior close.
    /// A refresh renews when `latest` is unset or its send time exceeds `latest`, the greatest close so far.
    /// `sealed` holds the earliest close since the last renewing refresh and bars observations at or after that time.
    /// `start` holds the latest send time of a renewing refresh; a failed read sent after it closes the window.
    /// Every admission satisfies `start <= now < renewed.saturating_add(delta)`.
    #[derive(Clone, Copy)]
    pub(in super::super) struct Closes {
        latest: Option<u64>,
        sealed: Option<u64>,
        start: Option<u64>,
        renewed: Option<u64>,
    }

    impl Closes {
        pub(in super::super) fn behind(closed: Option<u64>) -> Self {
            Self {
                latest: closed,
                sealed: closed,
                start: None,
                renewed: None,
            }
        }

        pub(in super::super) fn step(&mut self, step: Step) -> Option<u64> {
            let close = match step {
                Step::Refresh(at) => {
                    if self.latest.is_none_or(|close| at > close) {
                        if self.sealed.take().is_some() {
                            self.renewed = None;
                        }
                        self.start = Some(self.start.map_or(at, |start| start.max(at)));
                        self.renewed = Some(self.renewed.map_or(at, |sent| sent.max(at)));
                    }
                    None
                }
                Step::ReadFailed(at) if self.start.is_none_or(|start| at > start) => Some(at),
                Step::ReadFailed(_) => None,
                Step::Expire(at) => Some(at),
            };
            if let Some(at) = close {
                self.latest = Some(self.latest.map_or(at, |close| close.max(at)));
                self.sealed = Some(self.sealed.map_or(at, |sealed| sealed.min(at)));
            }
            close
        }

        fn bars(self, now: u64) -> bool {
            self.sealed.is_some_and(|close| now >= close)
        }

        fn holds(self, now: u64, delta: u64) -> bool {
            self.sealed.is_none()
                && self.start.is_some_and(|start| start <= now)
                && self
                    .renewed
                    .is_some_and(|sent| now < sent.saturating_add(delta))
        }
    }

    impl Step {
        fn any() -> Self {
            let time: u64 = kani::any();
            match kani::any::<u8>() {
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

        pub(in super::super) fn reference(
            self,
            window: &mut Window,
            state: State,
            delta: u64,
        ) -> Outcome {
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

    fn crossed(token: Token, delta: u64, state: State, closed: Option<u64>) -> Machine {
        Machine {
            bounds: Bounds::new(1, 1, delta, 1, 1, 0).unwrap(),
            shard: token.shard,
            target: Target {
                generation: token.generation,
                owner: Host::new(1).unwrap(),
                attempts: 1,
            },
            epoch: token.epoch,
            state,
            token: Some(token),
            basis: Some(Basis::Record),
            window_start: None,
            window_end: None,
            expired_at: closed,
            fills: kani::any(),
            cause: None,
            superseded: false,
            successor: false,
            flips: Flips::Own,
            withhold: Withhold::default(),
        }
    }

    pub(in super::super) fn admits_inside_the_window(
        machine: &Machine,
        closes: Closes,
        delta: u64,
        now: u64,
        answer: Outcome,
    ) {
        let admitted = matches!(answer, Outcome::Admitted(_));
        if closes.bars(now) {
            assert!(
                !admitted,
                "an observation at or after a close admits only after a renewal sent after the latest close"
            );
        }
        if closes.holds(now, delta) {
            assert!(
                admitted,
                "an observation from the start to before a renewal's send time plus delta admits until a close"
            );
        }
        if admitted {
            assert!(
                machine.window_start().is_some_and(|start| start <= now)
                    && machine.window_end().is_some_and(|end| now < end),
                "an admission lies inside the half-open window"
            );
            assert!(
                machine
                    .window_start()
                    .is_some_and(|start| start <= now && now - start < delta),
                "an admission lies less than delta after the window's start"
            );
            assert!(
                closes.start.is_some_and(|start| start <= now),
                "an admission lies at or after the tracker's start"
            );
            assert!(
                closes
                    .renewed
                    .is_some_and(|sent| now < sent.saturating_add(delta)),
                "an admission lies before the tracker's renewal send time plus delta"
            );
        }
    }

    pub(in super::super) fn setup() -> (Token, u64, State, Option<u64>, Window, Machine) {
        let token = token();
        let delta = delta();
        let state = if kani::any() {
            State::Recovering
        } else {
            State::Serving
        };
        let closed: Option<u64> = kani::any();
        let reference = Window {
            start: None,
            end: None,
            closed,
        };
        (
            token,
            delta,
            state,
            closed,
            reference,
            crossed(token, delta, state, closed),
        )
    }

    pub(in super::super) fn observe(machine: &Machine, token: Token) -> (u64, Outcome) {
        let now: u64 = kani::any();
        let outcome = machine.clone().step(Event::Metadata {
            token,
            now,
            kind: MetadataKind::ResetRoot,
        });
        (now, outcome)
    }

    #[kani::proof]
    #[kani::unwind(17)]
    fn the_record_window_closes_and_renews_by_its_rule_over_four_events() {
        let (token, delta, state, closed, mut reference, mut machine) = setup();
        let mut closes = Closes::behind(closed);
        let (now, answer) = observe(&machine, token);
        kani::cover!(
            answer == denied(Denial::WindowExpired) && closes.bars(now),
            "the crossing admits nothing at or after the prior close"
        );
        admits_inside_the_window(&machine, closes, delta, now, answer);
        assert!(
            answer == reference.admission(token, now),
            "the crossing's answer equals the reference's"
        );
        let mut trace = 0u8;
        let mut traced: Option<u64> = None;
        for _ in 0..4 {
            let step = Step::any();
            let before = reference;
            let expected = step.reference(&mut reference, state, delta);
            let outcome = step.step(&mut machine);
            let close = closes.step(step);
            let earlier_expiry =
                matches!(step, Step::Expire(at) if traced.is_some_and(|traced| at < traced));
            if let Some(at) = close {
                traced = Some(traced.map_or(at, |traced| traced.max(at)));
            }
            let (now, answer) = observe(&machine, token);
            let admitted = matches!(answer, Outcome::Admitted(_));
            let cut = close.is_some_and(|at| at <= now)
                && matches!(before.admission(token, now), Outcome::Admitted(_))
                && !admitted;
            admits_inside_the_window(&machine, closes, delta, now, answer);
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
            assert!(
                answer == reference.admission(token, now),
                "the answer equals the reference's"
            );
            trace = match (trace, step, outcome) {
                (0, Step::Refresh(_), Outcome::Moved { .. }) if admitted => 1,
                (
                    1,
                    Step::ReadFailed(_) | Step::Expire(_),
                    Outcome::Stayed(Reason::WindowClosed),
                ) if cut => 2,
                (2, Step::Refresh(at), Outcome::Stayed(Reason::BeforeExpiry))
                    if traced.is_some_and(|traced| at <= traced)
                        && closed.is_none_or(|closed| closed < at) =>
                {
                    3
                }
                (3, Step::Refresh(_), Outcome::Moved { .. }) if admitted => 4,
                (trace, ..) => trace,
            };
            kani::cover!(
                matches!(step, Step::ReadFailed(_))
                    && outcome == Outcome::Stayed(Reason::WindowClosed)
                    && cut
                    && closes.bars(now),
                "a failed read cuts an open window"
            );
            kani::cover!(
                matches!(step, Step::Expire(_)) && cut,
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
                    && before.end != Some(u64::MAX)
                    && outcome
                        == Outcome::Moved {
                            to: state,
                            effect: Effect::Renew { until: u64::MAX },
                        }
                    && closes.holds(now, delta)
                    && admitted
                    && now == u64::MAX - 1,
                "a renewal's end saturates"
            );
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
            kani::cover!(
                answer == denied(Denial::WindowNotStarted),
                "an observation before the start is denied as not started"
            );
            kani::cover!(
                matches!(step, Step::Refresh(at) if before.start.is_some_and(|start| at < start)
                    && before.end.is_some_and(|end| at.saturating_add(delta) < end))
                    && matches!(outcome, Outcome::Moved { .. }),
                "an earlier refresh renews and keeps both bounds"
            );
            kani::cover!(
                earlier_expiry,
                "an expiry earlier than a close of the trace"
            );
            kani::cover!(
                matches!(step, Step::Refresh(at) if before.closed.is_some_and(|closed| closed.checked_add(1) == Some(at)))
                    && matches!(outcome, Outcome::Moved { .. })
                    && closes.holds(now, delta)
                    && admitted,
                "a refresh sent one after the close renews"
            );
            kani::cover!(
                admitted
                    && closes
                        .renewed
                        .is_some_and(|sent| sent.checked_add(delta - 1) == Some(now)),
                "an admission at a renewal's send time plus delta less one"
            );
            kani::cover!(
                admitted && state == State::Recovering,
                "an admission in Recovering"
            );
            kani::cover!(
                admitted && state == State::Serving,
                "an admission in Serving"
            );
        }
        kani::cover!(
            trace == 4,
            "one trace admits, cuts the window, refuses a refresh at or before the close and admits again"
        );
    }

    #[kani::proof]
    #[kani::unwind(17)]
    fn each_planted_window_differs_from_the_reference() {
        let (token, delta, state, _, mut reference, mut machine) = setup();
        let mut first = reference;
        for event in 0..2 {
            let step = Step::any();
            step.reference(&mut reference, state, delta);
            step.step(&mut machine);
            if event == 0 {
                first = reference;
            }
        }
        let at: u64 = kani::any();
        let now: u64 = kani::any();
        let metadata = Event::Metadata {
            token,
            now,
            kind: MetadataKind::ResetRoot,
        };
        let mut renewing = Machine {
            expired_at: machine.expired_at.map(|closed| closed.wrapping_sub(1)),
            ..machine.clone()
        };
        let renewed_at_close = renewing.step(Event::Refresh { at });
        let admitted_after_close = renewing.step(metadata);
        let mut closing = Machine {
            window_start: machine.window_start.map(|start| start.wrapping_sub(1)),
            ..machine.clone()
        };
        let closed_at_start = closing.step(Event::ReadFailed { sent_at: at });
        let admitted_at_end = Machine {
            window_end: machine.window_end.map(|end| end.wrapping_add(1)),
            ..machine.clone()
        }
        .step(metadata);
        let mut renewed = reference;
        let refresh = renewed.refresh(state, at, delta);
        let mut failed = reference;
        let failure = failed.read_failed(at);
        let reference_refuses =
            refresh == Outcome::Stayed(Reason::BeforeExpiry) && reference.closed == Some(at);
        kani::cover!(
            matches!(renewed_at_close, Outcome::Moved { .. }) && reference_refuses,
            "a planted earlier close renews on the refresh the reference refuses at its close"
        );
        kani::cover!(
            matches!(renewed_at_close, Outcome::Moved { .. })
                && reference_refuses
                && first.closed != reference.closed,
            "a planted earlier close renews on the refresh the reference refuses at a close the second event set"
        );
        kani::cover!(
            matches!(admitted_after_close, Outcome::Admitted(_))
                && reference_refuses
                && reference.closed == Some(now)
                && renewed.admission(token, now) == denied(Denial::WindowExpired),
            "a planted earlier close admits at the close an observation the reference refuses"
        );
        kani::cover!(
            closed_at_start == Outcome::Stayed(Reason::WindowClosed)
                && failure == Outcome::Stayed(Reason::Availability)
                && reference.start == Some(at)
                && matches!(reference.admission(token, at), Outcome::Admitted(_))
                && machine.window_end.is_some_and(|end| end > at)
                && closing.window_end == Some(at),
            "a planted earlier start closes on the failed read the reference keeps at its start"
        );
        kani::cover!(
            matches!(admitted_at_end, Outcome::Admitted(_))
                && reference.admission(token, now) == denied(Denial::WindowExpired)
                && reference.end == Some(now),
            "a planted later end admits at the end an observation the reference refuses"
        );
    }
}
