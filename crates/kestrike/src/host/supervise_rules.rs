//! The six rules of the supervisor core ([`super::supervise`]) as a judge over one run. [`Judge::judge`] takes each
//! event with the output that answered it and returns the rule the pair breaks. The judge reads the run alone, the
//! events a caller sent and the outputs it was given, and nothing of a core's state, so it judges any stepper of
//! the protocol: the core in its cases, a planted core in their controls, and the core under the model checker.
//! The cases plant a core that breaks each rule and the judge names that rule, which is what a pass of the core
//! under the same judge rests on. The judge reads a child as running from its start to the end that names its
//! incarnation, so a stepper that takes an end of another incarnation for the running child's breaks rule 4 where
//! it answers that end with a publish try, and rule 1 at the start behind it.
//!
//! What the judge leaves to the cases that state exact outputs: that a tick at or past a backoff's end starts the
//! next incarnation, which backoff between the first value and the cap a streak asks for, the label a start
//! carries, and that the exit behind a forwarded stop request answers the end that names that child.

use super::link::{ENDINGS, Incarnation};
use super::plan::ROLL_LEAST_US;
use super::supervise::{Event, Output, Policy};
use crate::failover::report::{Ended, Phase};

/// Every phase of a status, as the status's wire codes list them.
pub(super) use super::link::PHASES;

/// None for a death by signal, and behind it every exit label of a child's end, as the wire codes list them.
pub(super) const LABELS: [Option<Ended>; ENDINGS.len() + 1] = {
    let mut labels = [None; ENDINGS.len() + 1];
    let mut at = 0;
    while at < ENDINGS.len() {
        labels[at + 1] = Some(ENDINGS[at]);
        at += 1;
    }
    labels
};

/// Rule 1: no start while an incarnation runs, from its start to the end that names it.
pub(super) const ONE_AT_A_TIME: &str = "one incarnation of a volume at a time";
/// Rule 2: a start's incarnation is `Incarnation::next` of the last start's and the tick's time.
pub(super) const INCREASE: &str = "incarnations increase";
/// Rule 3: each restart requires a tick at least `owed_us` after the running child's effective end, and each
/// wake between that end and the restart falls within `owed_us..=cap_us` of that end. `owed_us` is zero after a
/// planned end of a child that ran [`ROLL_LEAST_US`] or longer and the first backoff after any other end. An end
/// that reads earlier than its child's start tick takes effect at that tick.
pub(super) const BACKOFF: &str = "a backoff above zero precedes each start";
/// Rule 4: no start while a publish try is unanswered, and a publish try answers only a refused try or the end of
/// the running child that names an unpublished status of that incarnation, names that incarnation, and follows
/// no stop request.
pub(super) const HAND_OVER: &str = "hand-over precedes Starting";
/// Rule 4: one hand-over makes at most the policy's tries.
pub(super) const TRIES: &str = "publish tries are bounded";
/// Rule 4: the end of the running child that names an unpublished status of that incarnation is answered with a
/// publish try, and a refused try with the next one while the policy's tries last, unless a stop was requested.
pub(super) const EACH_TRY: &str = "a hand-over makes each of its tries";
/// Rule 5: no start after a stop request.
pub(super) const STOP: &str = "no start after a stop request";
/// Rule 6: the end of the running child, and the close of its hand-over, is answered with a publish try or a wake,
/// unless a stop was requested or the wake's time may pass `u64::MAX`.
pub(super) const RESTART: &str = "every end of a child starts a backoff";
/// Rule 6: no exit without a stop request.
pub(super) const ONLY_STOP: &str = "only a stop request ends the core";
pub(super) const LABEL: &str = "a start carries the kept label of the volume's ends";

/// What one run has shown so far, as far as the rules read it.
pub(super) struct Judge {
    backoff_us: u64,
    cap_us: u64,
    tries: u32,
    /// The incarnation of the last start, and before any the one the core was built with.
    last: Option<Incarnation>,
    /// Whether the last started incarnation has had no end that names it.
    running: bool,
    /// The time of the tick the last start answered.
    started_us: u64,
    /// The time of the last end of the running child, and no earlier than that child's start, until the start that
    /// follows it.
    ended_us: Option<u64>,
    /// Rule 3 measures this minimum restart delay from the running child's effective end.
    owed_us: u64,
    /// The incarnation of the status whose publish try is unanswered.
    pending: Option<Incarnation>,
    /// The publish tries since the last end of the running child.
    tried: u32,
    /// Whether a stop was requested.
    asked: bool,
    label: Option<Ended>,
    sent: bool,
    unknown: bool,
    served: bool,
}

impl Judge {
    /// The judge of a run that begins at a core built from `policy` and `last`.
    pub(super) fn new(policy: &Policy, last: Option<Incarnation>) -> Self {
        let terms = policy.terms();
        Self {
            backoff_us: terms.backoff_us,
            cap_us: terms.cap_us,
            tries: terms.tries,
            last,
            running: false,
            started_us: 0,
            ended_us: None,
            owed_us: terms.backoff_us,
            pending: None,
            tried: 0,
            asked: false,
            label: None,
            sent: false,
            unknown: true,
            served: false,
        }
    }

    /// Judges `output`, the answer to `event`.
    ///
    /// # Errors
    ///
    /// The name of the first rule the pair breaks.
    pub(super) fn judge(
        &mut self,
        event: Event,
        output: Option<Output>,
    ) -> Result<(), &'static str> {
        // An end of the running child and an answer to the pending try each owe the run its next step toward
        // the backoff: a publish try or the wake. A publish try may answer that end where it names an unpublished
        // status of the ended incarnation, and a refused try, and neither once a stop was requested. An end that
        // names another incarnation than the running child's is no end of that child.
        let (mut owed, mut tryable) = (false, false);
        match event {
            Event::Status {
                incarnation,
                served,
            } if self.running && Some(incarnation) == self.last => {
                if served {
                    (self.served, self.sent, self.unknown) = (true, false, false);
                }
            }
            Event::End {
                incarnation,
                now_us,
                label,
                unpublished,
                planned,
            } if self.running && Some(incarnation) == self.last => {
                let rolled = planned && now_us.saturating_sub(self.started_us) >= ROLL_LEAST_US;
                self.owed_us = if rolled { 0 } else { self.backoff_us };
                match label {
                    Some(Ended::RoleChanged) => (self.sent, self.unknown) = (false, false),
                    Some(Ended::Takeover) => (self.sent, self.unknown) = (true, false),
                    None | Some(Ended::Rerun) if !self.sent && !self.served => self.unknown = true,
                    Some(_) | None => {}
                }
                self.label = match (self.sent, label) {
                    (true, None | Some(Ended::Rerun)) => Some(Ended::Takeover),
                    _ => label,
                };
                self.running = false;
                self.ended_us = Some(now_us.max(self.started_us));
                self.tried = 0;
                (owed, tryable) = (true, !self.asked && unpublished == self.last);
            }
            Event::Published {
                incarnation,
                accepted,
            } if self.pending == Some(incarnation) => {
                self.pending = None;
                (owed, tryable) = (true, !accepted && !self.asked);
            }
            Event::Stop => self.asked = true,
            Event::Tick { .. }
            | Event::Status { .. }
            | Event::End { .. }
            | Event::Published { .. } => {}
        }
        // A hand-over is abandoned only behind the last of the policy's tries or behind a stop request.
        if tryable && self.tried < self.tries && !matches!(output, Some(Output::Publish { .. })) {
            return Err(EACH_TRY);
        }
        match output {
            Some(Output::Start {
                incarnation,
                ended,
                unsettled,
            }) => {
                self.start(event, incarnation)?;
                if ended != self.label || unsettled != (self.sent || self.unknown) {
                    return Err(LABEL);
                }
            }
            Some(Output::Publish { incarnation }) => {
                // The ended incarnation is the last one started: no start stands between an end and its tries.
                if !tryable || Some(incarnation) != self.last {
                    return Err(HAND_OVER);
                }
                self.tried = self.tried.saturating_add(1);
                if self.tried > self.tries {
                    return Err(TRIES);
                }
                self.pending = Some(incarnation);
            }
            Some(Output::Wake { at_us }) => {
                if let Some(ended_us) = self.ended_us
                    && !(self.waited(ended_us, at_us)).is_some_and(|waited| waited <= self.cap_us)
                {
                    return Err(BACKOFF);
                }
            }
            Some(Output::Exit) if !self.asked => return Err(ONLY_STOP),
            Some(Output::Exit | Output::Forward) | None => {}
        }
        // A backoff whose end may lie past the clock's last reading has no wake.
        let endless = (self.ended_us).is_some_and(|ended| ended.checked_add(self.cap_us).is_none());
        let answered = matches!(output, Some(Output::Publish { .. } | Output::Wake { .. }));
        if owed && !self.asked && !answered && !endless {
            return Err(RESTART);
        }
        Ok(())
    }

    /// Judges a start of `incarnation` that answers `event`, and records it.
    fn start(&mut self, event: Event, incarnation: Incarnation) -> Result<(), &'static str> {
        if self.asked {
            return Err(STOP);
        }
        if self.running {
            return Err(ONE_AT_A_TIME);
        }
        if self.pending.is_some() {
            return Err(HAND_OVER);
        }
        // A start that answers no tick has no time to have waited until.
        let Event::Tick { now_us } = event else {
            return Err(BACKOFF);
        };
        if let Some(ended_us) = self.ended_us
            && self.waited(ended_us, now_us).is_none()
        {
            return Err(BACKOFF);
        }
        if Incarnation::next(self.last, now_us) != Some(incarnation) {
            return Err(INCREASE);
        }
        self.last = Some(incarnation);
        self.running = true;
        self.served = false;
        self.started_us = now_us;
        self.ended_us = None;
        Ok(())
    }

    fn waited(&self, ended_us: u64, at_us: u64) -> Option<u64> {
        at_us
            .checked_sub(ended_us)
            .filter(|waited| *waited >= self.owed_us)
    }
}
