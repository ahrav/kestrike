//! [`Episode::cleanup`] reconciles the experiment, ends the case and deletes the template.
//!
//! `reconcile` acts on the first of five states that holds, in this order:
//!
//! 1. A run that its deadline cut, with an acknowledged experiment whose end is unobserved:
//!    `reconcile` sends one stop request where `abort` is null or `refused` and sets
//!    `fault_end_unconfirmed`.
//! 2. An acknowledged experiment whose end is unobserved and whose `abort` is null or `refused`:
//!    `reconcile` sends the stop and waits for the end.
//! 3. An acknowledged experiment whose end is unobserved after an accepted stop: `reconcile` waits
//!    for the end.
//! 4. An acknowledged experiment whose end is observed with no restoration result: `reconcile`
//!    runs the restoration poll.
//! 5. A requested start with no acknowledged experiment, a null `abort` and a template:
//!    `reconcile` calls `stop_unknown`.
//!
//! `cleanup` treats a run as cut when its clock reading passes the run's deadline and no signal
//! ended the run. `cleanup` clears the deadline before the reconciliation of a cut or signalled
//! run. For other runs with a deadline, the deadline limits each reconciliation call and sleep.
//! `cleanup` clears the deadline before ending the case.
//!
//! `stop_unknown` lists the template's experiments in one effect window until a listing names an
//! experiment under the start's token. It merges the rounds by ID: a later row replaces the
//! earlier row of the same ID. `stop_listed` then stops each listed experiment that has not ended,
//! reads the token-matched experiment's binding if present, and waits for each end. The stops,
//! the binding read and the waits share one effect window.
//!
//! When the reconciliation fails, `unreconciled` records `cleanup_failure`, and `cleanup` goes on
//! to the case's end and the template's deletion.

use std::collections::{HashMap, HashSet};

use super::aws::words;
use super::deadline::now;
use super::deletion::{identity, listable, member};
use super::episode::Episode;
use super::failure::Failure;
use super::replies::{ask, observed, terminal};
use super::seam::{Case, Seam};
use super::section::{Status, Verdict};
use super::stop::{Abort, status};
use crate::host_stop::{Files, Record};
use crate::json::Value;
use crate::python::{equal, truthy};
use crate::text::{Text, text};

impl<C: Case> Episode<'_, C> {
    /// After reconciliation, `cleanup` ends the case through `finish_unguarded` in abandon mode if
    /// the episode has a case and the section lacks `case_exit`, then attempts the template's
    /// deletion through `delete_template_unguarded`. An error from the case's end returns before
    /// the deletion.
    ///
    /// `cleanup` sets `cleaned` once its entry checks pass. From then on each public phase function
    /// refuses the episode, including after `cleanup` returns an error.
    ///
    /// # Errors
    ///
    /// `cleanup` returns [`Failure::Refused`] before checking the run deadline if `self.ran` is
    /// false, `record` is armed, or `self.cleaned` is true.
    /// If the run deadline exists and the clock read fails, `cleanup` returns the system error
    /// before reconciliation.
    pub fn cleanup<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
        interrupted: bool,
    ) -> Result<(), Failure> {
        if !self.ran {
            return Err(Failure::Refused(Text::from("the episode has not run")));
        }
        if record.is_armed() {
            return Err(Failure::Refused(Text::from(
                "cleanup takes a disarmed signal record",
            )));
        }
        if self.cleaned {
            return Err(Failure::Refused(Text::from(
                "the episode has been cleaned up once",
            )));
        }
        self.cleaned = true;
        let past = match self.deadlines.run() {
            Some(deadline) => now(seam.clocks())? > deadline,
            None => false,
        };
        let signalled = interrupted || record.pending().is_some();
        if past || signalled {
            self.deadlines.set_run(None);
        }
        let cut = past && !signalled;
        if let Err(error) = self.reconcile(seam, record, cut) {
            self.unreconciled(record, &error)?;
        }
        self.deadlines.set_run(None);
        if self.case.is_some() && !self.section.contains("case_exit") {
            self.finish_unguarded(seam, files, record, true)?;
        }
        self.delete_template_unguarded(seam, record)
    }

    /// `reconcile` handles the first applicable case: deadline cut, stop request, end wait,
    /// restoration check, or unknown-start lookup. `cut`
    /// is true when the clock is past the run deadline, `interrupted` is false, and
    /// `record.pending()` is `None`.
    fn reconcile<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        cut: bool,
    ) -> Result<(), Failure> {
        let experiment = self.experiment_id.as_ref().is_some_and(|id| !id.is_empty());
        let unstopped = self.abort_is_null() || self.abort_is(Abort::Refused);
        if cut && experiment && !self.terminal {
            if unstopped {
                self.request_stop(seam, record)?;
            }
            self.insert("fault_end_unconfirmed", Value::Bool(true));
        } else if experiment && !self.terminal && unstopped {
            self.stop_unguarded(seam, record)?;
        } else if experiment && !self.terminal {
            self.await_end_unguarded(seam, record)?;
        } else if experiment && self.restoration.is_none() {
            self.restored_unguarded(seam, record)?;
            // The poll reads the contract's volumes alone, and an unbound experiment may have faulted
            // other targets, so its end stays unconfirmed whatever the poll found.
            if self.section.contains("unbound_targets") {
                self.insert("fault_end_unconfirmed", Value::Bool(true));
            }
        } else if !experiment
            && self.requested_ns.is_some()
            && self.abort_is_null()
            && let Some(template) = self.template_id.clone().filter(|id| !id.is_empty())
        {
            self.stop_unknown(seam, record, &template)?;
        }
        Ok(())
    }

    /// `unreconciled` records `error` as the section's failure `cleanup failed: <class>: <text>`
    /// with the verdict `INCONCLUSIVE` when the section holds no failure. A failure already in the
    /// section stays `first_failure` with its verdict. `unreconciled` sets the status
    /// `CONTROLLER_LOST` and writes `cleanup_failure` in both cases. It sets
    /// `fault_end_unconfirmed` when the episode holds an acknowledged
    /// experiment or requested a start.
    fn unreconciled(&mut self, record: &mut Record<'_>, error: &Failure) -> Result<(), Failure> {
        let classed = error.classed();
        let reason = text!("cleanup failed: ", classed);
        self.fail(record, Verdict::Inconclusive, reason, None)?;
        self.section.set_status(Status::ControllerLost);
        self.insert("cleanup_failure", Value::String(classed));
        let experiment = self.experiment_id.as_ref().is_some_and(|id| !id.is_empty());
        if experiment || self.requested_ns.is_some() {
            self.insert("fault_end_unconfirmed", Value::Bool(true));
        }
        Ok(())
    }

    /// `stop_unknown` lists the experiments of `template` in one effect window and merges the
    /// rounds by ID. When a listing names an experiment under the start's token, it passes the
    /// merged entries to `stop_listed`. When the window passes first, it sets
    /// `fault_end_unconfirmed`, writes `start_unconfirmed`, turns the status `NOT_STARTED` into
    /// `FAILED_TO_INJECT` and passes any listed entries to `stop_listed`.
    fn stop_unknown<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        template: &Text,
    ) -> Result<(), Failure> {
        let deadline = self.effect_window(seam)?;
        let token = self.section.get("start_token").cloned();
        let mut answered: Option<Vec<Value>> = None;
        let merged = loop {
            let listing = self.template_experiments_unguarded(seam, record, template, deadline)?;
            if self.section.get("experiment_pages").is_some_and(truthy) {
                let merged = merge(answered.take().unwrap_or_default(), listing.found());
                if listing
                    .found()
                    .iter()
                    .any(|found| mine(found, token.as_ref()))
                {
                    break merged;
                }
                answered = Some(merged);
            }
            if now(seam.clocks())? > deadline {
                self.insert("fault_end_unconfirmed", Value::Bool(true));
                let why = match answered {
                    None => "no listing answered",
                    Some(_) => "no experiment listed",
                };
                self.insert("start_unconfirmed", Value::String(Text::from(why)));
                if self.section.get("status") == Some(&string(Status::NotStarted.as_str())) {
                    self.section.set_status(Status::FailedToInject);
                }
                if let Some(listed) = answered.filter(|listed| !listed.is_empty()) {
                    let why = "the controller's own start was never listed";
                    self.insert("start_unconfirmed", Value::String(Text::from(why)));
                    self.stop_listed(seam, record, &listed)?;
                    self.insert("fault_end_unconfirmed", Value::Bool(true));
                }
                return Ok(());
            }
            self.deadlines
                .nap(seam.clocks(), record, &[Some(deadline)])?;
        };
        let bound = merged.iter().any(|found| mine(found, token.as_ref()));
        self.stop_listed(seam, record, &merged)?;
        // The merge keeps the last row of an ID, so a later row under another tag can displace the
        // row under the start's token; if that row was the only token match, the fault's end stays
        // unconfirmed.
        if !bound {
            self.insert("fault_end_unconfirmed", Value::Bool(true));
        }
        Ok(())
    }

    /// `stop_listed` writes the IDs of `experiments` as `experiment_ids` and takes the first entry
    /// under the start's token as the episode's own experiment. It sends a stop to each entry
    /// whose listed state is not terminal, the own experiment first, reads the own experiment's
    /// binding, and waits in one effect window for each end. When every entry has ended, it marks
    /// the episode terminal and runs the restoration poll. Both callers pass entries with distinct
    /// IDs.
    pub(super) fn stop_listed<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        experiments: &[Value],
    ) -> Result<(), Failure> {
        if !listable(experiments) {
            return Err(Failure::Unreadable(Text::from(
                "an experiment of the template's listing has a shape the listing refuses",
            )));
        }
        let ids: Vec<Text> = experiments
            .iter()
            .map(|found| identity(found).clone())
            .collect();
        let named = ids.iter().cloned().map(Value::String).collect();
        self.insert("experiment_ids", Value::Array(named));
        let token = self.section.get("start_token").cloned();
        let own = experiments
            .iter()
            .find(|found| mine(found, token.as_ref()))
            .map(|found| identity(found).clone());
        if let Some(own) = &own {
            self.insert("experiment_id", Value::String(own.clone()));
        }
        let mut live: Vec<Text> = Vec::new();
        let mut ended: HashMap<Text, Value> = HashMap::new();
        for (found, id) in experiments.iter().zip(&ids) {
            match member(found, "state", "status") {
                Some(Value::String(state)) if terminal(state) => {
                    ended.insert(id.clone(), Value::String(state.clone()));
                }
                _ => live.push(id.clone()),
            }
        }
        self.insert("fault_end_unconfirmed", Value::Bool(true));
        let lost = Some(&string(Status::ControllerLost.as_str()));
        if let Some(own) = &own
            && self.section.get("status") != lost
        {
            let state = ended.get(own);
            self.section.set_status(match state {
                Some(Value::String(state)) if *state == "completed" => Status::Completed,
                Some(Value::String(state)) if *state == "failed" => Status::FailedToInject,
                _ => Status::Halted,
            });
        }
        let deadline = self.effect_window(seam)?;
        live.sort_by_key(|one| own.as_ref() != Some(one));
        if !live.is_empty() {
            self.stop_requested = true;
        }
        let mut accepted: HashSet<Text> = HashSet::new();
        for one in &live {
            if self
                .by_id_call(seam, record, "stop-experiment", one, deadline)?
                .is_some_and(|reply| truthy(&reply))
            {
                accepted.insert(one.clone());
            }
        }
        if !live.is_empty() {
            self.set_stop(accepted.len() == live.len());
        }
        let mut unbound = false;
        if let Some(own) = &own
            && !self.binding.checked()
        {
            let got = self.by_id_call(seam, record, "get-experiment", own, deadline)?;
            match got.as_ref().and_then(observed) {
                Some(experiment) => unbound = self.unbound(experiment),
                None => {
                    unbound = true;
                    let why = "the controller's own experiment was never read";
                    self.insert("binding_unconfirmed", Value::String(Text::from(why)));
                }
            }
        }
        if !live.is_empty() {
            while now(seam.clocks())? < deadline && ended.len() < experiments.len() {
                for one in &live {
                    if ended.contains_key(one) {
                        continue;
                    }
                    let got = self.by_id_call(seam, record, "get-experiment", one, deadline)?;
                    let state = match got.as_ref().and_then(observed) {
                        Some(experiment) => Some(status(experiment)?),
                        None => None,
                    };
                    match state {
                        Some(state) if terminal(&state) => {
                            ended.insert(one.clone(), Value::String(state));
                        }
                        Some(state) if state != "stopping" && !accepted.contains(one) => {
                            let reply =
                                self.by_id_call(seam, record, "stop-experiment", one, deadline)?;
                            if reply.is_some_and(|reply| truthy(&reply)) {
                                accepted.insert(one.clone());
                            }
                        }
                        _ => {}
                    }
                }
                if ended.len() < experiments.len() {
                    self.deadlines
                        .nap(seam.clocks(), record, &[Some(deadline)])?;
                }
            }
            let issued = accepted.len() == live.len();
            self.set_stop(issued);
            if issued && ended.len() == experiments.len() {
                self.insert("abort", string(Abort::Stopped.as_str()));
            }
        }
        let unconfirmed: Vec<Value> = ids
            .iter()
            .filter(|id| !ended.contains_key(*id))
            .map(|id| Value::String(id.clone()))
            .collect();
        if !unconfirmed.is_empty() {
            self.insert("unconfirmed_experiments", Value::Array(unconfirmed));
            return Ok(());
        }
        self.terminal = true;
        self.restored_unguarded(seam, record)?;
        if unbound {
            self.insert("fault_end_unconfirmed", Value::Bool(true));
        }
        Ok(())
    }

    fn set_stop(&mut self, issued: bool) {
        let abort = if issued {
            Abort::Issued
        } else {
            Abort::Refused
        };
        self.insert("abort", string(abort.as_str()));
    }

    fn by_id_call<S: Seam>(
        &self,
        seam: &mut S,
        record: &mut Record<'_>,
        verb: &str,
        id: &Text,
        deadline: f64,
    ) -> Result<Option<Value>, Failure> {
        let (fis, verb, flag) = (Text::from("fis"), Text::from(verb), Text::from("--id"));
        let request = words(&[&fis, &verb, &flag, id], self.operator);
        let reply = ask(
            seam,
            &self.deadlines,
            record,
            request.as_deref(),
            Some(deadline),
        )?;
        record.read()?;
        Ok(reply)
    }
}

fn mine(found: &Value, token: Option<&Value>) -> bool {
    let tag = member(found, "tags", "request").unwrap_or(&Value::Null);
    equal(tag, token.unwrap_or(&Value::Null))
}

fn merge(mut answered: Vec<Value>, listed: &[Value]) -> Vec<Value> {
    let mut slots: HashMap<Text, usize> = answered
        .iter()
        .enumerate()
        .map(|(slot, held)| (identity(held).clone(), slot))
        .collect();
    for found in listed {
        match slots.get(identity(found)) {
            Some(&slot) => answered[slot] = found.clone(),
            None => {
                slots.insert(identity(found).clone(), answered.len());
                answered.push(found.clone());
            }
        }
    }
    answered
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}
