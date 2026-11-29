//! [`Episode::stop`] asks FIS once to stop the experiment whose start the run acknowledged, under the
//! call's own limit cut at the run's deadline, records `abort` as `issued` for a truthy reply and
//! `refused` for any other, records the fault's end as unconfirmed, then waits one effect window for
//! the experiment's end. `abort` records the stop request's outcome; the restoration poll decides
//! whether the volumes' I/O recovered.
//!
//! [`Episode::await_end`] makes one `fis get-experiment` call a turn within one effect window, caps
//! each call at the window's end and waits one poll interval between calls. The first reply that
//! [`observed`] accepts with a status in [`TERMINAL`] ends the wait: the stop is attributed, the
//! experiment bound, the episode marked terminal and the restoration confirmed, and an experiment its
//! binding finds unbound keeps the fault's end unconfirmed.
//!
//! [`Episode::restored`] polls once an episode and keeps the result, which a later caller gets with
//! the poll's calls already made. The poll sets `fault_end_unconfirmed` first, so a step that ends the
//! poll early leaves it set, then makes one `ec2 describe-volume-status --volume-ids <volumes>` call
//! a turn within one effect window. Each answered call records its reply's statuses as
//! `volume_status`. The poll confirms the restoration on a reply whose `VolumeStatuses` holds exactly
//! one row for each target, named by its volume ID, whose status reads `ok`; past the window it
//! records `the volume's I/O was not restored`.
//!
//! The poll maps each `VolumeId` to its last reported status, with keys compared as Python's
//! dictionary compares them: strings by code point, numbers by exact value with a boolean as 0 or 1,
//! null equal to null, and `nan` unequal to every key. A `VolumeId` that is an array or an object
//! fails the poll with [`Failure::Unreadable`] and leaves its result unset.
//!
//! Each step reads the signal record before it records `abort`, `volume_status` or a failure from a
//! call's result, so a signal stored during the call raises in place of that record.

use std::cmp::Ordering;

use super::aws::words;
use super::deadline::{call, now};
use super::episode::Episode;
use super::failure::Failure;
use super::replies::{object, observed, terminal};
use super::seam::{Case, Seam};
use super::seconds::Seconds;
use super::section::{Status, Verdict};
use super::template::Template;
use crate::host_stop::Record;
use crate::json::{Object, Value};
use crate::python::{repr, truthy};
use crate::text::{Text, text};

/// The status of a target whose I/O is restored.
const RESTORED: &str = "ok";

impl<C: Case> Episode<'_, C> {
    /// Stops the experiment the run's start acknowledged and waits for its end, as the module states;
    /// returns the terminal experiment it observed, or none once the wait's window has passed.
    ///
    /// # Errors
    ///
    /// [`Failure::Refused`] for an episode whose run acknowledged none, before any call; a clock's
    /// read, the restoration poll's failure, and a call's or a sleep's signal.
    pub fn stop<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<Option<Value>, Failure> {
        let id = self.acknowledged()?;
        let request = words(
            &[
                &Text::from("fis"),
                &Text::from("stop-experiment"),
                &Text::from("--id"),
                &id,
            ],
            self.operator,
        );
        let accepted = match &request {
            Some(request) => call(seam, &self.deadlines, record, request, None)?,
            None => None,
        };
        record.read()?;
        let abort = if accepted.as_ref().is_some_and(truthy) {
            "issued"
        } else {
            "refused"
        };
        self.insert("abort", text_value(abort));
        self.insert("fault_end_unconfirmed", Value::Bool(true));
        self.await_end(seam, record)
    }

    /// Waits one effect window for the acknowledged experiment's end, as the module states, and
    /// returns the terminal experiment, or none once the window has passed.
    ///
    /// # Errors
    ///
    /// [`Failure::Refused`] for an episode whose run acknowledged none, before any call; a clock's
    /// read, the restoration poll's failure, and a call's or a sleep's signal.
    pub fn await_end<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<Option<Value>, Failure> {
        let id = self.acknowledged()?;
        let request = words(
            &[
                &Text::from("fis"),
                &Text::from("get-experiment"),
                &Text::from("--id"),
                &id,
            ],
            self.operator,
        );
        let deadline = self.effect_window(seam)?;
        while now(seam.clocks())? < deadline {
            let got = match &request {
                Some(request) => call(seam, &self.deadlines, record, request, Some(deadline))?,
                None => None,
            };
            record.read()?;
            if let Some(experiment) = got.as_ref().and_then(observed) {
                let state = status(experiment)?;
                if terminal(&state) {
                    self.attribute_stop(&state);
                    let unbound = self.unbound(experiment);
                    self.terminal = true;
                    self.restored(seam, record)?;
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

    /// Records the controller's stop as `stopped` once the experiment ended in `state`: an `issued`
    /// abort, and a `refused` one where the experiment ended `stopped` and the contract names no stop
    /// alarm, so nothing else could have stopped it. Any other abort stays as it is.
    pub(super) fn attribute_stop(&mut self, state: &Text) {
        let abort = self.section.get("abort");
        let issued = is(abort, "issued");
        let unalarmed =
            is(abort, "refused") && *state == "stopped" && self.operator.stop_alarms().is_empty();
        if issued || unalarmed {
            self.insert("abort", text_value("stopped"));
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

    /// Whether the volumes' I/O is restored, as the module states: the recorded result, or the
    /// poll's for an episode that holds none. A restored result removes `fault_end_unconfirmed`.
    ///
    /// # Errors
    ///
    /// The poll's failure, with the result left unset: a clock's read, a `VolumeId` that is an array
    /// or an object, and a call's or a sleep's signal.
    pub fn restored<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<bool, Failure> {
        let restored = match self.restoration {
            Some(restored) => restored,
            None => {
                let restored = self.poll_restored(seam, record)?;
                self.restoration = Some(restored);
                restored
            }
        };
        if restored {
            self.remove("fault_end_unconfirmed");
        }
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
            let status = match &request {
                Some(request) => call(seam, &self.deadlines, record, request, Some(deadline))?,
                None => None,
            };
            record.read()?;
            let rows = rows(status.as_ref());
            let reported = reported(&rows)?;
            if status.is_some() {
                let statuses = reported.iter().map(|(_, state)| state.clone()).collect();
                self.insert("volume_status", Value::Array(statuses));
            }
            if rows.len() == volumes.len() && restored(&reported, volumes) {
                self.remove("fault_end_unconfirmed");
                return Ok(true);
            }
            if now(seam.clocks())? > deadline {
                self.insert("fault_end_unconfirmed", Value::Bool(true));
                self.fail_read(
                    record,
                    Verdict::Inconclusive,
                    Text::from("the volume's I/O was not restored"),
                    None,
                )?;
                return Ok(false);
            }
            self.deadlines
                .nap(seam.clocks(), record, &[Some(deadline)])?;
        }
    }

    /// Reads the record, then records the failure by [`Section::fail`](super::Section::fail): a
    /// signal stored behind the step that found the failure raises in its place.
    ///
    /// # Errors
    ///
    /// The signal the record raised, with nothing recorded.
    pub(super) fn fail_read(
        &mut self,
        record: &mut Record<'_>,
        verdict: Verdict,
        reason: Text,
        status: Option<Status>,
    ) -> Result<(), Failure> {
        record.read()?;
        self.section.fail(verdict, reason, status);
        Ok(())
    }

    /// The experiment the run's start acknowledged.
    pub(super) fn acknowledged(&self) -> Result<Text, Failure> {
        self.experiment_id.clone().ok_or_else(|| {
            Failure::Refused(Text::from(
                "the episode's run acknowledged the start of no experiment",
            ))
        })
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

pub(super) fn text_value(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn is(value: Option<&Value>, text: &str) -> bool {
    matches!(value, Some(Value::String(found)) if *found == text)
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
        match reported.iter_mut().find(|(held, _)| same_key(held, &key)) {
            Some((_, standing)) => *standing = state,
            None => reported.push((key, state)),
        }
    }
    Ok(reported)
}

/// Whether `reported` maps each of `volumes`, counted once, to [`RESTORED`] and holds no other key.
fn restored(reported: &[(Value, Value)], volumes: &[Text]) -> bool {
    let mut targets: Vec<&Text> = Vec::new();
    for volume in volumes {
        if !targets.contains(&volume) {
            targets.push(volume);
        }
    }
    reported.len() == targets.len()
        && targets.iter().all(|target| {
            reported.iter().any(|(key, state)| {
                matches!(key, Value::String(id) if id == *target) && is(Some(state), RESTORED)
            })
        })
}

/// Whether two keys of a status mapping are equal, as the module states.
fn same_key(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::String(left), Value::String(right)) => left == right,
        (Value::Null, Value::Null) => true,
        _ => match (Seconds::of(left), Seconds::of(right)) {
            (Some(left), Some(right)) => left.order(&right) == Some(Ordering::Equal),
            _ => false,
        },
    }
}
