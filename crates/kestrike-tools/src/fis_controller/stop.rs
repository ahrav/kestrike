//! [`Episode::stop`] asks FIS once to stop the experiment whose start the run acknowledged, under the
//! call's own limit cut at the run's deadline, records `abort` as `issued` for a truthy reply and
//! `refused` for any other, records the fault's end as unconfirmed, then waits one effect window for
//! the experiment's end. `abort` records the stop request's outcome; the restoration poll decides
//! whether the volumes' I/O recovered.
//!
//! [`Episode::await_end`] makes one `fis get-experiment` call a turn within one effect window, caps
//! each call at the window's end and waits one poll interval between calls. The first reply that
//! [`observed`] accepts with a status in [`TERMINAL`](super::TERMINAL) ends the wait: the stop is
//! attributed, the experiment bound, the episode marked terminal and the restoration poll run, which
//! may find the volumes unrestored; an experiment its binding finds unbound keeps the fault's end
//! unconfirmed. The wait's `Some` reports the observed end alone; the poll's outcome stands in
//! [`Episode::restoration`] and `fault_end_unconfirmed`.
//!
//! [`Episode::restored`] keeps the result of a poll that completed, true or false, once the episode
//! has observed its experiment's end, and a later caller gets that result with no call and no edit
//! of the section. A poll that fails or is interrupted, or that runs before the end, leaves no
//! result, and a later call polls again in a new effect window. The poll sets
//! `fault_end_unconfirmed` first, so a step that ends the poll early leaves it set, then makes one
//! `ec2 describe-volume-status --volume-ids <volumes>` call
//! a turn within one effect window. Each answered call records its reply's statuses as
//! `volume_status`. The poll confirms the restoration on a reply whose `VolumeStatuses` holds as many
//! rows as the contract names volumes, with the reported key set equal to the contract's volume ID
//! set and the last status of each key reading `ok`; past the window it records `the volume's I/O
//! was not restored`.
//!
//! The poll maps each `VolumeId` to its last reported status, with keys compared by
//! [`same`](crate::python::same): strings by code point, numbers by exact value with a boolean
//! as 0 or 1, null equal to null, and every `nan` one key. A `VolumeId` that is an array or
//! an object fails the poll with [`Failure::Unreadable`] and leaves its result unset.
//!
//! Each step reads the signal record before it records `abort`, `volume_status` or a failure from a
//! call's result, so a signal stored during the call raises in place of that record.

use std::ffi::OsString;

use super::aws::words;
use super::deadline::now;
use super::episode::Episode;
use super::failure::Failure;
use super::replies::{ask, object, observed, terminal};
use super::seam::{Case, Seam};
use super::section::Verdict;
use super::template::Template;
use crate::host_stop::Record;
use crate::json::{Object, Value};
use crate::python::{repr, same, truthy};
use crate::text::{Text, text};

/// What the section's `abort` records of the controller's stop, once it sent one: the request's
/// outcome, `issued` or `refused`, then `stopped` once the stop is attributed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Abort {
    Issued,
    Refused,
    Stopped,
}

impl Abort {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Issued => "issued",
            Self::Refused => "refused",
            Self::Stopped => "stopped",
        }
    }
}

/// The status of a target whose I/O is restored.
const RESTORED: &str = "ok";

impl<C: Case> Episode<'_, C> {
    /// Stops the experiment the run's start acknowledged and waits for its end, as the module states;
    /// returns the terminal experiment it observed, or none once the wait's window has passed. A
    /// returned experiment reports the observed end alone: the restoration's outcome stands in
    /// [`Episode::restoration`] and `fault_end_unconfirmed`.
    ///
    /// # Errors
    ///
    /// `stop` returns [`Failure::Refused`] before any clock read or call once [`Episode::cleanup`]
    /// has started. `stop` returns [`Failure::Refused`] before contacting FIS if the run lacks an acknowledged
    /// experiment or the episode has observed that experiment's end. `stop` propagates clock-read
    /// errors, restoration-poll failures, and signals from calls or sleeps. A failure of the stop's
    /// call leaves `abort` and `fault_end_unconfirmed` as they stood, while FIS may have received the
    /// request. A failure while waiting or polling for restoration preserves the stop-call outcome in
    /// `abort` and leaves `fault_end_unconfirmed` set. [`Episode::terminal`] indicates whether the
    /// episode has observed the experiment's end.
    pub fn stop<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<Option<Value>, Failure> {
        self.uncleaned()?;
        self.stop_unguarded(seam, record)
    }

    /// Cleanup uses `stop_unguarded` to request a stop and wait for the experiment's end.
    pub(super) fn stop_unguarded<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<Option<Value>, Failure> {
        self.request_stop(seam, record)?;
        self.await_end_unguarded(seam, record)
    }

    /// `uncleaned` returns [`Failure::Refused`] once [`Episode::cleanup`] has started.
    pub(super) fn uncleaned(&self) -> Result<(), Failure> {
        if self.cleaned {
            return Err(Failure::Refused(Text::from(
                "the episode has been cleaned up",
            )));
        }
        Ok(())
    }

    /// The episode sends `fis stop-experiment --id <the acknowledged experiment>`. The earlier of the
    /// call limit and the run deadline bounds the call. `abort` records `issued` for a truthy reply
    /// and `refused` otherwise. The episode then sets `fault_end_unconfirmed` to `true`. The episode
    /// sets `stop_requested` before the call, so subsequent watch attempts fail even if the call
    /// fails.
    ///
    /// # Errors
    ///
    /// `request_stop` returns [`Failure::Refused`] before contacting FIS if the run lacks an
    /// acknowledged experiment or the episode has observed that experiment's end. Clock-read errors
    /// and call signals propagate with `abort` and `fault_end_unconfirmed` as they stood.
    pub(super) fn request_stop<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<(), Failure> {
        let request = self.by_id("stop-experiment")?;
        if self.terminal {
            return Err(Failure::Refused(Text::from(
                "the episode has observed its experiment's end",
            )));
        }
        self.stop_requested = true;
        let accepted = self.watch_call(seam, record, request.as_deref(), None)?;
        let abort = if accepted.as_ref().is_some_and(truthy) {
            Abort::Issued
        } else {
            Abort::Refused
        };
        self.set_abort(abort);
        self.insert("fault_end_unconfirmed", Value::Bool(true));
        Ok(())
    }

    /// Waits one effect window for the acknowledged experiment's end, as the module states, and
    /// returns the terminal experiment, or none once the window has passed. A returned experiment
    /// reports the observed end alone, restored or not.
    ///
    /// # Errors
    ///
    /// `await_end` returns [`Failure::Refused`] before any call if [`Episode::cleanup`] has started
    /// or the run lacks an acknowledged experiment. `await_end` propagates clock-read errors,
    /// restoration-poll failures, and signals from calls or sleeps.
    pub fn await_end<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<Option<Value>, Failure> {
        self.uncleaned()?;
        self.await_end_unguarded(seam, record)
    }

    /// Cleanup uses `await_end_unguarded` to wait for the acknowledged experiment's end.
    pub(super) fn await_end_unguarded<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<Option<Value>, Failure> {
        let request = self.by_id("get-experiment")?;
        let deadline = self.effect_window(seam)?;
        while now(seam.clocks())? < deadline {
            let got = self.watch_call(seam, record, request.as_deref(), Some(deadline))?;
            if let Some(experiment) = got.as_ref().and_then(observed) {
                let state = status(experiment)?;
                if terminal(&state) {
                    self.attribute_stop(&state);
                    let unbound = self.unbound(experiment);
                    self.terminal = true;
                    self.restored_unguarded(seam, record)?;
                    // The poll reads the contract's volumes alone, and an unbound experiment may
                    // have faulted other targets, so its end stays unconfirmed whatever the poll found.
                    if unbound {
                        self.insert("fault_end_unconfirmed", Value::Bool(true));
                    }
                    return Ok(Some(experiment.clone()));
                }
            }
            self.deadlines
                .nap(seam.clocks(), record, &[Some(deadline)])?;
        }
        Ok(None)
    }

    /// The words of `fis <verb> --id <the acknowledged experiment>`, none where [`words`] finds a
    /// word no argument can carry.
    pub(super) fn by_id(&self, verb: &str) -> Result<Option<Vec<OsString>>, Failure> {
        let id = self.acknowledged()?;
        let (fis, verb, flag) = (Text::from("fis"), Text::from(verb), Text::from("--id"));
        Ok(words(&[&fis, &verb, &flag, &id], self.operator))
    }

    fn watch_call<S: Seam>(
        &self,
        seam: &mut S,
        record: &mut Record<'_>,
        request: Option<&[OsString]>,
        deadline: Option<f64>,
    ) -> Result<Option<Value>, Failure> {
        let reply = ask(seam, &self.deadlines, record, request, deadline)?;
        record.read()?;
        Ok(reply)
    }

    /// Records the controller's stop as `stopped` once the experiment ended in `state`: an `issued`
    /// abort, and a `refused` one where the experiment ended `stopped` and the contract names no stop
    /// alarm.
    pub(super) fn attribute_stop(&mut self, state: &Text) {
        let issued = self.abort_is(Abort::Issued);
        let unalarmed = self.abort_is(Abort::Refused)
            && *state == "stopped"
            && self.operator.stop_alarms().is_empty();
        if issued || unalarmed {
            self.set_abort(Abort::Stopped);
        }
    }

    /// Whether the experiment is unbound, by the episode's [`Binding`](super::Binding): its first
    /// call compares `experiment` with the episode's template, and every call reads the section's
    /// `unbound_targets`.
    pub(super) fn unbound(&mut self, experiment: &Value) -> bool {
        let episode = Text::from_os(self.invocation.episode);
        let template = Template::new(self.operator, self.profile, self.name, &episode);
        self.binding
            .unbound(&mut self.section, &template, &self.least, experiment)
    }

    /// Returns the I/O restoration result for the contract's volumes. A recorded result takes
    /// precedence. When `restoration` is `None` and `terminal` is `true`, `restored` caches the
    /// boolean returned by `poll_restored`.
    ///
    /// # Errors
    ///
    /// `restored` returns [`Failure::Refused`] before any read once [`Episode::cleanup`] has
    /// started. If `restoration` is `None` and `terminal` is `false`, `restored` returns [`Failure::Refused`]
    /// before polling. If `poll_restored` returns an error, `restored` propagates it and leaves
    /// `restoration` unset.
    pub fn restored<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<bool, Failure> {
        self.uncleaned()?;
        self.restored_unguarded(seam, record)
    }

    /// Cleanup uses `restored_unguarded` to check I/O restoration.
    pub(super) fn restored_unguarded<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<bool, Failure> {
        if let Some(restored) = self.restoration {
            return Ok(restored);
        }
        if !self.terminal {
            return Err(Failure::Refused(Text::from(
                "the episode has not observed its experiment's end",
            )));
        }
        let restored = self.poll_restored(seam, record)?;
        self.restoration = Some(restored);
        Ok(restored)
    }

    /// One effect window of `describe-volume-status` calls, as the module states.
    fn poll_restored<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<bool, Failure> {
        self.insert("fault_end_unconfirmed", Value::Bool(true));
        let deadline = self.effect_window(seam)?;
        let volumes = self.operator.volumes();
        let mut call_words = vec![
            Text::from("ec2"),
            Text::from("describe-volume-status"),
            Text::from("--volume-ids"),
        ];
        call_words.extend(volumes.iter().cloned());
        let request = words(&call_words.iter().collect::<Vec<_>>(), self.operator);
        loop {
            let status = self.watch_call(seam, record, request.as_deref(), Some(deadline))?;
            let rows = rows(status.as_ref());
            let reported = reported(&rows)?;
            if status.is_some() {
                let statuses = reported.iter().map(|(_, state)| state.clone()).collect();
                self.insert("volume_status", Value::Array(statuses));
            }
            if rows.len() == volumes.len() && each_target_ok(&reported, volumes) {
                self.remove("fault_end_unconfirmed");
                return Ok(true);
            }
            if now(seam.clocks())? > deadline {
                self.insert("fault_end_unconfirmed", Value::Bool(true));
                let reason = Text::from("the volume's I/O was not restored");
                self.fail(record, Verdict::Inconclusive, reason, None)?;
                return Ok(false);
            }
            self.deadlines
                .nap(seam.clocks(), record, &[Some(deadline)])?;
        }
    }

    /// The experiment the run's start acknowledged.
    pub(super) fn acknowledged(&self) -> Result<Text, Failure> {
        self.experiment_id.clone().ok_or_else(|| {
            Failure::Refused(Text::from(
                "the episode's run acknowledged the start of no experiment",
            ))
        })
    }

    /// Whether the section's `abort` is null.
    pub(super) fn abort_is_null(&self) -> bool {
        self.section.get("abort") == Some(&Value::Null)
    }

    /// Whether the section's `abort` is `abort`'s text.
    pub(super) fn abort_is(&self, abort: Abort) -> bool {
        matches!(self.section.get("abort"), Some(Value::String(held)) if *held == abort.as_str())
    }

    /// Records `abort`'s text as the section's `abort`.
    fn set_abort(&mut self, abort: Abort) {
        self.insert("abort", Value::String(Text::from(abort.as_str())));
    }

    pub(super) fn remove(&mut self, key: &str) {
        self.section
            .remove(key)
            .expect("the phase's keys are none the rules own");
    }
}

/// The experiment's `state.status`, which [`observed`] makes a string.
pub(super) fn status(experiment: &Value) -> Result<Text, Failure> {
    object(experiment)
        .and_then(|fields| object(fields.get("state")?))
        .and_then(|state| match state.get("status") {
            Some(Value::String(status)) => Some(status.clone()),
            _ => None,
        })
        .ok_or_else(|| Failure::Unreadable(Text::from("the experiment holds no string status")))
}

/// The rows of a status reply: its `VolumeStatuses` where that is an array of objects, and none for
/// any other reply.
fn rows(status: Option<&Value>) -> Vec<&Object> {
    let listed = status
        .and_then(object)
        .and_then(|reply| match reply.get("VolumeStatuses") {
            Some(Value::Array(items)) => Some(items),
            _ => None,
        });
    listed
        .and_then(|items| items.iter().map(object).collect::<Option<Vec<_>>>())
        .unwrap_or_default()
}

/// Each row's `VolumeId` with its status, in the order the keys first appear, a later row of an
/// equal key taking the earlier one's place: the status is the `Status` of a truthy `VolumeStatus`
/// object, and null for a row whose `VolumeStatus` is falsy or no object.
fn reported(rows: &[&Object]) -> Result<Vec<(Value, Value)>, Failure> {
    let mut reported: Vec<(Value, Value)> = Vec::new();
    for row in rows {
        let key = row.get("VolumeId").cloned().unwrap_or(Value::Null);
        if matches!(key, Value::Array(_) | Value::Object(_)) {
            return Err(Failure::Unreadable(text!(
                "the volume status row's VolumeId ",
                repr(&key),
                " is unhashable"
            )));
        }
        let state = match row.get("VolumeStatus") {
            Some(Value::Object(held)) if !held.is_empty() => {
                held.get("Status").cloned().unwrap_or(Value::Null)
            }
            _ => Value::Null,
        };
        match reported.iter_mut().find(|(held, _)| same(held, &key)) {
            Some((_, standing)) => *standing = state,
            None => reported.push((key, state)),
        }
    }
    Ok(reported)
}

/// Whether `reported` maps each of `volumes`, counted once, to [`RESTORED`] and holds no other key.
fn each_target_ok(reported: &[(Value, Value)], volumes: &[Text]) -> bool {
    let mut targets: Vec<&Text> = Vec::new();
    for volume in volumes {
        if !targets.contains(&volume) {
            targets.push(volume);
        }
    }
    reported.len() == targets.len()
        && targets.iter().all(|target| {
            reported.iter().any(|(key, state)| {
                matches!(key, Value::String(id) if id == *target)
                    && matches!(state, Value::String(state) if *state == RESTORED)
            })
        })
}
