#[cfg(kani)]
mod verification {
    use super::super::record_window_kani::verification::{
        Closes, Step, Window, admits_inside_the_window, denied, observe, setup,
    };
    use super::super::{Denial, Event, Machine, Outcome, OwnReport, Reason, State, Token};
    use crate::failover::bounds::Bounds;
    use crate::failover::evidence::Pair;
    use crate::storage::Basis;

    #[derive(Clone, Copy)]
    enum Sent {
        Report {
            lineage: u32,
            submitted_at: u64,
            certified_at: u64,
        },
        Expire(u64),
        Refresh(u64),
        ReadFailed(u64),
    }

    impl Sent {
        fn any() -> Self {
            let time: u64 = kani::any();
            match kani::any::<u8>() % 4 {
                0 => Self::Report {
                    lineage: kani::any(),
                    submitted_at: time,
                    certified_at: kani::any(),
                },
                1 => Self::Expire(time),
                2 => Self::Refresh(time),
                _ => Self::ReadFailed(time),
            }
        }

        fn event(self, token: Token) -> Event {
            match self {
                Self::Report {
                    lineage,
                    submitted_at,
                    certified_at,
                } => Event::OwnHolder(OwnReport {
                    pair: Pair {
                        exhid: token.exhid,
                        key: token.key,
                    },
                    lineage,
                    submitted_at,
                    certified_at,
                }),
                Self::Expire(now) => Event::Expire { now },
                Self::Refresh(at) => Event::Refresh { at },
                Self::ReadFailed(sent_at) => Event::ReadFailed { sent_at },
            }
        }

        fn refused(self, token: Token, deadline: u64) -> Option<Reason> {
            match self {
                Self::Report { lineage, .. } if lineage != token.lineage => {
                    Some(Reason::LineageMismatch)
                }
                Self::Report {
                    submitted_at,
                    certified_at,
                    ..
                } if certified_at < submitted_at || certified_at - submitted_at > deadline => {
                    Some(Reason::ReportLate)
                }
                Self::Refresh(_) | Self::ReadFailed(_) => Some(Reason::Availability),
                Self::Report { .. } | Self::Expire(_) => None,
            }
        }

        fn moves(self, token: Token, deadline: u64) -> Option<Step> {
            match self {
                _ if self.refused(token, deadline).is_some() => None,
                Self::Report { submitted_at, .. } => Some(Step::Refresh(submitted_at)),
                Self::Expire(now) => Some(Step::Expire(now)),
                Self::Refresh(_) | Self::ReadFailed(_) => None,
            }
        }
    }

    fn reporting() -> (Token, u64, u64, State, Closes, Window, Machine) {
        let (token, delta, state, closed, reference, crossed) = setup();
        let deadline: u64 = kani::any();
        let bounds = Bounds::new(1, 1, delta, deadline, 1, 0);
        kani::assume(bounds.is_ok());
        let machine = Machine {
            bounds: bounds.unwrap(),
            basis: Some(Basis::Report),
            ..crossed
        };
        let closes = Closes::behind(closed);
        (token, delta, deadline, state, closes, reference, machine)
    }

    #[kani::proof]
    #[kani::unwind(17)]
    fn the_report_window_closes_and_renews_by_its_rule_over_four_events() {
        let (token, delta, deadline, state, mut closes, mut reference, mut machine) = reporting();
        let mut reopened = false;
        let fills = machine.fills;
        for _ in 0..4 {
            let sent = Sent::any();
            let before = reference;
            let step = sent.moves(token, deadline);
            let expected = match (step, sent.refused(token, deadline)) {
                (Some(step), _) => step.reference(&mut reference, state, delta),
                (None, Some(reason)) => Outcome::Stayed(reason),
                (None, None) => unreachable!(),
            };
            let outcome = machine.step(sent.event(token));
            if let Some(step) = step {
                closes.step(step);
            }
            let (now, answer) = observe(&machine, token);
            admits_inside_the_window(&machine, closes, delta, now, answer);
            assert!(
                outcome == expected,
                "each event's outcome equals the reference's"
            );
            assert!(machine.state() == state, "the state stays");
            assert!(machine.fills == fills, "the fill latch stays");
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
            let admitted = matches!(answer, Outcome::Admitted(_));
            reopened |= admitted
                && before.closed.is_some()
                && before.admission(token, now) == denied(Denial::WindowExpired);
            kani::cover!(
                matches!(sent, Sent::Report { submitted_at, .. } if before.closed == Some(submitted_at))
                    && outcome == Outcome::Stayed(Reason::BeforeExpiry),
                "a Report submitted at the close renews nothing"
            );
            kani::cover!(
                matches!(sent, Sent::Report { submitted_at, certified_at, .. }
                    if certified_at.checked_sub(submitted_at) == Some(deadline))
                    && matches!(outcome, Outcome::Moved { .. })
                    && admitted,
                "a Report certified at its deadline renews"
            );
            kani::cover!(
                matches!(sent, Sent::ReadFailed(at) if before.start.is_some_and(|start| at > start))
                    && admitted,
                "a failed read sent after the start leaves the window open"
            );
            kani::cover!(
                matches!(sent, Sent::Expire(_))
                    && answer == denied(Denial::WindowExpired)
                    && matches!(before.admission(token, now), Outcome::Admitted(_)),
                "an expiry cuts an open window"
            );
        }
        kani::cover!(reopened, "a Report reopens a closed window");
    }

    #[kani::proof]
    #[kani::unwind(17)]
    fn each_planted_report_window_differs_from_the_reference() {
        let (token, delta, deadline, state, _, mut reference, mut machine) = reporting();
        for _ in 0..2 {
            let sent = Sent::any();
            if let Some(step) = sent.moves(token, deadline) {
                step.reference(&mut reference, state, delta);
            }
            machine.step(sent.event(token));
        }
        let (submitted_at, certified_at): (u64, u64) = kani::any();
        let report = |certified_at| Sent::Report {
            lineage: token.lineage,
            submitted_at,
            certified_at,
        };
        let refused = report(certified_at).refused(token, deadline);
        let early = Machine {
            expired_at: machine.expired_at.map(|closed| closed.wrapping_sub(1)),
            ..machine.clone()
        }
        .step(report(certified_at).event(token));
        let punctual = machine
            .clone()
            .step(report(certified_at.wrapping_sub(1)).event(token));
        kani::cover!(
            matches!(early, Outcome::Moved { .. })
                && refused.is_none()
                && reference.closed == Some(submitted_at),
            "a planted earlier close renews on the Report the reference refuses at its close"
        );
        kani::cover!(
            matches!(punctual, Outcome::Moved { .. }) && refused == Some(Reason::ReportLate),
            "a planted earlier certification renews on the Report the reference refuses as late"
        );
    }
}
