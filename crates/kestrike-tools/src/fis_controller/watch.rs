//! [`Episode::watch`] takes an episode from its start's acknowledgement to the experiment's end: the
//! fault's start, the case's first timeout, the experiment's end or its stop, and the volumes'
//! restoration. It ends where the episode's state holds the experiment's end; the case's end and its
//! judgment follow it.
//!
//! The first-timeout window is one effect window. Each turn reads the experiment with
//! [`experiment`], up to three calls cut at the window's end, and acts on the first state that fits,
//! in this order:
//!
//! 1. No experiment: inside the window the telemetry is lost (`CONTROLLER_LOST`), behind it the
//!    experiment ran without an observed timeout (`HALTED`); either way the experiment is stopped.
//! 2. A first observation the episode's binding finds unbound: `INVALID` with `HALTED`, a stop, and
//!    the fault's end unconfirmed.
//! 3. `failed`: terminal, `INVALID` for a failed action and `INCONCLUSIVE` without one, both
//!    `FAILED_TO_INJECT`, then the restoration poll.
//! 4. Another state of [`TERMINAL`](super::TERMINAL): terminal; a `timeout` of the case past the
//!    fault-start mark goes to the restoration as the first timeout, and without one the experiment
//!    ended before the case observed a timeout (`COMPLETED` for `completed`, `HALTED` for the rest),
//!    then the restoration poll.
//! 5. A failed action while running: `INVALID` with `FAILED_TO_INJECT`, and a stop.
//! 6. A running experiment whose fault action runs: the fault-start mark once, by [`Marks::start`],
//!    then the case's `timeout` past the mark's ordinal.
//!
//! A turn that finds no timeout ends the watch as `HALTED` with a stop where the window has passed or
//! the case has ended, and else waits one poll interval.
//!
//! An episode is watched once: a watch refuses an episode that an earlier watch entered, whatever
//! that watch's outcome, and one whose binding has run, that observed its end, that holds a
//! restoration result, or whose section holds an `abort`, an `effect_window` or a first timeout, so
//! a second call opens no second window and writes no second mark.
//!
//! A step's failure ends the watch at that step and stops nothing behind it: the acknowledged
//! experiment may still run, and `fault_end_unconfirmed` stands only where a stop or the
//! restoration poll set it. The caller reconciles the experiment from [`Episode::terminal`], the
//! section's `abort` and [`Episode::restoration`].
//!
//! The terminal window is the profile's `duration_seconds` plus one effect timeout, cut at the run's
//! deadline. Each turn reads the experiment the same way: a lost reading inside the window is
//! `CONTROLLER_LOST` with a stop, and behind it ends the turns; a terminal state goes to the
//! restoration. A `stop` event of the case past the first timeout counts as proven under the fault
//! where the section records no `abort` and no `stop_under_fault`, the event's `monotonic_ns` stands
//! before the start request's reading plus `duration_seconds` in nanoseconds, and a fresh reading,
//! taken only then, shows the fault action running: the section records the event's ordinal as
//! `stop_under_fault` and the experiment is stopped, and a stop that observed the end goes to the
//! restoration. Behind the window the experiment outlived its duration (`HALTED`) and is stopped.
//!
//! The restoration records the experiment's `startTime`, `endTime` and the first timeout's ordinal
//! in `effect_window`; it records a failed action as `INVALID` and a state other than `completed` or
//! `stopped` as `INCONCLUSIVE`, each before the restoration poll, and else sets the status, attributes
//! a stop, and makes a `stopped` that the controller's own stop did not end `INCONCLUSIVE` with any
//! `stop_under_fault` removed. The fault-end mark, by [`Marks::end`], follows a confirmed
//! restoration alone, so a volume that stays impaired gets no mark.
//!
//! Each step reads the signal record behind a reading or a call and before it records a failure or a
//! mark from its result, so a signal stored during the step returns [`Failure::Interrupted`] with
//! nothing recorded at that place; the caller records the interruption.
//!
//! [`Marks::start`]: super::Marks::start
//! [`Marks::end`]: super::Marks::end
//! [`experiment`]: super::experiment

use super::deadline::now;
use super::episode::{Episode, field, lane};
use super::failure::Failure;
use super::marks::event;
use super::replies::{experiment, faulting, object, partial, terminal};
use super::seam::{Case, Seam};
use super::seconds::{Seconds, whole_float, whole_sum};
use super::section::{Status, Verdict};
use super::stop::{Abort, status};
use crate::host_stop::{Files, Record};
use crate::json::{Integer, Object, Value};
use crate::text::{Text, text};

impl<C: Case> Episode<'_, C> {
    /// Watches the acknowledged experiment to its end, as the module states, and records what it
    /// finds in the section and the episode's state: whether the experiment ended, the restoration's
    /// result and the binding.
    ///
    /// # Errors
    ///
    /// [`Failure::Refused`] for an episode whose run acknowledged no experiment or took no start
    /// reading, or that a watch or a stop has already reached, before any call. Behind the start of
    /// the watch, each of these ends it at its step with the experiment as that step left it, as the
    /// module states: a clock's read, a
    /// profile whose `duration_seconds` is no number, the observer log's read or append, the marks'
    /// writes, a case event's `monotonic_ns` that is no number, the restoration poll's failure, a
    /// look at the case's end, and a call's or a sleep's signal.
    pub fn watch<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
    ) -> Result<(), Failure> {
        let id = self.acknowledged()?;
        let Some(requested) = self.requested_ns else {
            return Err(Failure::Refused(Text::from(
                "the episode's run took no reading before the start it acknowledged",
            )));
        };
        let reached = ["effect_window", "first_timeout"]
            .iter()
            .any(|key| self.section.contains(key));
        let ended = self.terminal || self.restoration.is_some();
        if self.watched || self.binding.checked() || ended || !self.abort_is_null() || reached {
            return Err(Failure::Refused(Text::from(
                "the episode's experiment has already been watched",
            )));
        }
        self.watched = true;
        let Some(timeout) = self.first_timeout(seam, files, record, &id)? else {
            return Ok(());
        };
        self.insert("first_timeout", Value::Object(timeout.clone()));
        let after = ordinal(&timeout)?;
        let end = self
            .deadlines
            .window(seam.clocks(), self.terminal_length()?)?;
        while now(seam.clocks())? < end {
            let Some(experiment) = self.observe(seam, record, &id, end)? else {
                if now(seam.clocks())? >= end {
                    break;
                }
                let reason = "the experiment's final state was lost";
                return self.halt(
                    seam,
                    record,
                    Verdict::Inconclusive,
                    reason,
                    Status::ControllerLost,
                );
            };
            if terminal(&status(&experiment)?) {
                self.terminal = true;
                return self.conclude(seam, files, record, &id, &experiment, &after);
            }
            if let Some(ended) = self.proven_end(seam, record, &id, requested, end, &after)? {
                self.terminal = true;
                return self.conclude(seam, files, record, &id, &ended, &after);
            }
            self.deadlines.nap(seam.clocks(), record, &[Some(end)])?;
        }
        let reason = "the experiment outlived its duration";
        self.halt(seam, record, Verdict::Inconclusive, reason, Status::Halted)
    }

    /// The first-timeout window, as the module states: the case's first `timeout` behind the
    /// fault-start mark while the experiment runs, or none where the turn that ended the window
    /// recorded the episode's end.
    fn first_timeout<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
        id: &Text,
    ) -> Result<Option<Object>, Failure> {
        let deadline = self.effect_window(seam)?;
        let mut start: Option<Value> = None;
        loop {
            let Some(experiment) = self.observe(seam, record, id, deadline)? else {
                if now(seam.clocks())? < deadline {
                    let reason = "the experiment's telemetry was lost";
                    self.halt(
                        seam,
                        record,
                        Verdict::Inconclusive,
                        reason,
                        Status::ControllerLost,
                    )?;
                } else {
                    let reason = "the experiment ran without an observed timeout";
                    self.halt(seam, record, Verdict::Inconclusive, reason, Status::Halted)?;
                }
                return Ok(None);
            };
            if !self.binding.checked() && self.unbound(&experiment) {
                let reason = "the experiment differs from the template the controller created";
                self.halt(seam, record, Verdict::Invalid, reason, Status::Halted)?;
                self.insert("fault_end_unconfirmed", Value::Bool(true));
                return Ok(None);
            }
            let state = status(&experiment)?;
            if state == "failed" {
                self.terminal = true;
                let (verdict, reason) = if failed_action(&experiment)? {
                    (Verdict::Invalid, "the fault injected partially")
                } else {
                    (Verdict::Inconclusive, "the experiment failed to inject")
                };
                self.settle(seam, record, verdict, reason, Some(Status::FailedToInject))?;
                return Ok(None);
            }
            if terminal(&state) {
                self.terminal = true;
                if let Some(start) = &start
                    && let Some(timeout) = self.case_event(seam, record, "timeout", start)?
                {
                    self.insert("first_timeout", Value::Object(timeout.clone()));
                    self.conclude(seam, files, record, id, &experiment, &ordinal(&timeout)?)?;
                    return Ok(None);
                }
                let status = if state == "completed" {
                    Status::Completed
                } else {
                    Status::Halted
                };
                let reason = text!(
                    "the experiment ended ",
                    state,
                    " before the case observed a timeout"
                );
                self.settle(seam, record, Verdict::Inconclusive, reason, Some(status))?;
                return Ok(None);
            }
            if failed_action(&experiment)? {
                let reason = "the fault injected partially";
                self.halt(
                    seam,
                    record,
                    Verdict::Invalid,
                    reason,
                    Status::FailedToInject,
                )?;
                return Ok(None);
            }
            if running(&experiment)? {
                if start.is_none() {
                    let ordinal = self.marks.start(
                        files,
                        &self.observer,
                        seam.clocks(),
                        record,
                        &mut self.section,
                        id,
                    )?;
                    start = Some(Value::Integer(ordinal));
                }
                if let Some(start) = &start
                    && let Some(timeout) = self.case_event(seam, record, "timeout", start)?
                {
                    return Ok(Some(timeout));
                }
            }
            if now(seam.clocks())? > deadline || self.case_exited()? {
                let reason = "the experiment ran without an observed timeout";
                self.halt(seam, record, Verdict::Inconclusive, reason, Status::Halted)?;
                return Ok(None);
            }
            self.deadlines
                .nap(seam.clocks(), record, &[Some(deadline)])?;
        }
    }

    /// The terminal experiment of a stop the case proves under the fault in this turn of the terminal
    /// window, as the module states. None where no stop is proven, and where a proven stop's wait saw
    /// no end: `stop_under_fault` then stands recorded with the experiment unended.
    fn proven_end<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        id: &Text,
        requested: u64,
        end: f64,
        after: &Value,
    ) -> Result<Option<Value>, Failure> {
        let Some(stop) = self.case_event(seam, record, "stop", after)? else {
            return Ok(None);
        };
        if !self.abort_is_null() || self.section.contains("stop_under_fault") {
            return Ok(None);
        }
        let reading = stop
            .get("monotonic_ns")
            .and_then(Seconds::of)
            .ok_or_else(|| {
                Failure::Unreadable(Text::from(
                    "the case's stop event holds no number monotonic_ns",
                ))
            })?;
        // A stop read before the start request's reading plus the duration came before the fault
        // action could have run its course; the fresh reading then shows the action still running.
        if reading.order(&self.lift(requested)?) != Some(std::cmp::Ordering::Less) {
            return Ok(None);
        }
        let Some(fresh) = self.observe(seam, record, id, end)? else {
            return Ok(None);
        };
        if !running(&fresh)? {
            return Ok(None);
        }
        self.insert("stop_under_fault", ordinal(&stop)?);
        self.stop(seam, record)
    }

    /// Records the end of the terminal experiment `experiment` of `id` and runs the restoration
    /// poll, as the module states; `after` is the first timeout's ordinal.
    fn conclude<S: Seam>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
        id: &Text,
        experiment: &Value,
        after: &Value,
    ) -> Result<(), Failure> {
        let state = status(experiment)?;
        let fields = object(experiment)
            .ok_or_else(|| Failure::Unreadable(Text::from("the experiment is no object")))?;
        let Some(Value::Object(window)) = self.section.get_mut("effect_window") else {
            return Err(Failure::Unreadable(Text::from(
                "the section records no effect window to end",
            )));
        };
        for (key, member) in [("start_time", "startTime"), ("end_time", "endTime")] {
            window.insert(key, fields.get(member).cloned().unwrap_or(Value::Null));
        }
        window.insert("end_after_ordinal", after.clone());
        if failed_action(experiment)? {
            let reason = "the fault injected partially";
            return self.settle(
                seam,
                record,
                Verdict::Invalid,
                reason,
                Some(Status::FailedToInject),
            );
        }
        if state != "completed" && state != "stopped" {
            let status = if state == "failed" {
                Status::FailedToInject
            } else {
                Status::Halted
            };
            let reason = text!("the experiment ended ", state);
            return self.settle(seam, record, Verdict::Inconclusive, reason, Some(status));
        }
        self.section.set_status(if state == "completed" {
            Status::Completed
        } else {
            Status::Halted
        });
        if !self.abort_is_null() {
            self.attribute_stop(&state);
        }
        if state == "stopped" && !self.abort_is(Abort::Stopped) {
            self.remove("stop_under_fault");
            let reason = "a stop condition ended the experiment, so its fault window is unknown";
            self.fail(record, Verdict::Inconclusive, Text::from(reason), None)?;
        }
        if !self.restored(seam, record)? {
            return Ok(());
        }
        self.marks.end(
            files,
            &self.observer,
            seam.clocks(),
            record,
            &mut self.section,
            id,
        )?;
        Ok(())
    }

    /// Records the failure behind a read of the record, then stops the experiment.
    fn halt<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        verdict: Verdict,
        reason: impl Into<Text>,
        status: Status,
    ) -> Result<(), Failure> {
        self.fail(record, verdict, reason.into(), Some(status))?;
        self.stop(seam, record)?;
        Ok(())
    }

    /// Records the failure behind a read of the record, then runs the restoration poll.
    fn settle<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        verdict: Verdict,
        reason: impl Into<Text>,
        status: Option<Status>,
    ) -> Result<(), Failure> {
        self.fail(record, verdict, reason.into(), status)?;
        self.restored(seam, record)?;
        Ok(())
    }

    /// The experiment by [`experiment`] within `deadline`, the record read behind it.
    fn observe<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        id: &Text,
        deadline: f64,
    ) -> Result<Option<Value>, Failure> {
        let found = experiment(
            seam,
            &self.deadlines,
            record,
            self.operator,
            id,
            Some(deadline),
        )?;
        record.read()?;
        Ok(found)
    }

    /// The case's first event `name` past `after` under the lane's profile and role, the record read
    /// behind it.
    pub(super) fn case_event<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        name: &str,
        after: &Value,
    ) -> Result<Option<Object>, Failure> {
        let (profile, role) = (lane(self.profile, "profile")?, lane(self.profile, "role")?);
        let found = event(
            &self.observer,
            seam.clocks(),
            record,
            name,
            after,
            &profile,
            &role,
        )?;
        record.read()?;
        Ok(found)
    }

    /// The terminal window's length: the profile's `duration_seconds` plus the contract's effect
    /// timeout, summed exactly where both are whole and as floats where the duration is one.
    fn terminal_length(&self) -> Result<f64, Failure> {
        let effect = self.operator.effect_timeout_seconds();
        let past = |_| Failure::Refused(Text::from("the terminal window passes the largest float"));
        match self.duration()? {
            Seconds::Whole(duration) => {
                whole_float(&whole_sum(&[&duration, effect]).map_err(past)?).map_err(past)
            }
            Seconds::Real(duration) => Ok(duration + whole_float(effect).map_err(past)?),
        }
    }

    /// The start request's reading `requested` plus `duration_seconds` in nanoseconds: a whole
    /// number for a whole duration, and for a float duration the float of the reading plus the
    /// duration times 1e9.
    fn lift(&self, requested: u64) -> Result<Seconds, Failure> {
        Ok(match self.duration()? {
            Seconds::Whole(duration) => {
                let lift = nanoseconds(&duration)
                    .and_then(|scaled| Integer::sum([&Integer::from(requested), &scaled]))
                    .ok_or_else(|| {
                        Failure::Refused(Text::from(
                            "the fault's lift passes the digits an integer holds",
                        ))
                    })?;
                Seconds::Whole(lift)
            }
            Seconds::Real(duration) => Seconds::Real(requested as f64 + duration * 1e9),
        })
    }

    /// The profile's `duration_seconds`.
    fn duration(&self) -> Result<Seconds, Failure> {
        Seconds::of(field(self.profile, "duration_seconds")?).ok_or_else(|| {
            Failure::Unreadable(Text::from("the profile's duration_seconds is no number"))
        })
    }
}

/// `seconds` times 10^9, by nine zero digits behind its digits: the sign stays, zero stays zero, and
/// none where the product passes the digits an [`Integer`] holds.
fn nanoseconds(seconds: &Integer) -> Option<Integer> {
    let shown = seconds.to_string();
    let (negative, digits) = match shown.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, shown.as_str()),
    };
    Integer::from_digits(negative, &format!("{digits}000000000"))
}

/// The `ordinal` of an event the observer log's read found, which that read compared.
fn ordinal(event: &Object) -> Result<Value, Failure> {
    event
        .get("ordinal")
        .cloned()
        .ok_or_else(|| Failure::Unreadable(Text::from("the case's event holds no ordinal")))
}

/// Whether an action of the experiment reports `failed`, by [`partial`].
fn failed_action(experiment: &Value) -> Result<bool, Failure> {
    partial(experiment).ok_or_else(unread)
}

/// Whether the experiment and its fault action both run, by [`faulting`].
fn running(experiment: &Value) -> Result<bool, Failure> {
    faulting(experiment).ok_or_else(unread)
}

fn unread() -> Failure {
    Failure::Unreadable(Text::from("the experiment's actions are no objects"))
}
