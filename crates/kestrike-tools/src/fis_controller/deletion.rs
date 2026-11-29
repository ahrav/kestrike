//! Template discovery and deletion share the contract's effect-timeout window. Once the deletion is
//! confirmed, [`Episode::delete_template`] lists the experiments that ran from the template. A
//! template that may remain and an experiment another principal started from it keep the host
//! quarantined.
//!
//! - If the creation reply is lost, [`Episode::delete_template`] finds the template by its creation
//!   tag. It retries the deletion until it receives a truthy reply or the window expires; after the
//!   window, one listing of templates decides whether the template is gone.
//! - [`Episode::template_experiments`] lists one template's experiments page by page under one
//!   deadline, before or after the template's deletion.
//! - [`Episode::late_start`] claims the single listed experiment tagged with the start token and
//!   requests a stop if the experiment has yet to reach a terminal state.
//!
//! Another principal's experiment, an incomplete listing, and a listing that omits the controller's
//! own experiment each contaminate the row and leave the fault's end unconfirmed.

use std::collections::HashSet;

use super::aws::words;
use super::deadline::now;
use super::episode::Episode;
use super::failure::Failure;
use super::replies::{ask, listed, object, paged, terminal};
use super::seam::{Case, Seam};
use super::seconds::whole_float;
use super::section::{Status, Verdict};
use crate::host_stop::Record;
use crate::json::{Integer, Value};
use crate::python::{equal, repr, truthy};
use crate::text::{Text, text};

const CONTINUATIONS: [(&str, &str); 2] = [
    ("nextToken", "--next-token"),
    ("NextToken", "--starting-token"),
];

const UNFINISHED: &str =
    "the template's experiments were not listed whole before the deletion's phase failed";

/// [`Experiments::found`] holds the entries of one template's readable pages in listing order.
/// When [`Experiments::incomplete`] returns `Some`, [`Experiments::found`] can hold a partial
/// listing; with `None`, the listing reached its last page.
#[derive(Clone, Debug, PartialEq)]
pub struct Experiments {
    found: Vec<Value>,
    incomplete: Option<Text>,
}

impl Experiments {
    /// Each experiment is an object with a string `id`. Its `tags` and `state` fields contain
    /// objects when present.
    pub fn found(&self) -> &[Value] {
        &self.found
    }

    /// Why the listing is incomplete, or none when its last page was read.
    pub fn incomplete(&self) -> Option<&Text> {
        self.incomplete.as_ref()
    }
}

impl<C: Case> Episode<'_, C> {
    /// Ends the episode's template within one effect window from one clock reading; each call opens
    /// a window of its own. A template found by the creation's tag goes into the section as
    /// `template_id`; the episode then holds no template, and `template_gone` records whether the
    /// deletion was confirmed. The confirmation listing of an unacknowledged deletion has a deadline
    /// of one call's seconds past the window's end. Behind a confirmed deletion the function lists
    /// the template's experiments with a deadline of one call's seconds past the later of the
    /// window's end and the reading after the deletion, records their IDs in `experiment_ids`, and,
    /// where the episode requested a start and knows no experiment of its own, binds a listed start
    /// through [`Episode::late_start`], which can send one stop request and write `experiment_id`,
    /// `status` and `abort`.
    ///
    /// A run deadline that stands cuts every call and sleep of the phase: past it each call sends no
    /// request and each sleep is zero, so the template ends retained or unconfirmed. The caller
    /// clears the run deadline first.
    ///
    /// # Errors
    ///
    /// A clock reading's system error. The signal an armed record raises at a call, at a sleep, or
    /// where a failure or a contamination is to be recorded, which then stays unrecorded; under a
    /// disarmed record a stored signal stays pending and the phase goes on. [`Failure::Refused`],
    /// before any reading, where the effect timeout exceeds the largest representable float, and
    /// for a call limit or a sleep past its range. [`Failure::Unreadable`] where the section's
    /// `unconfirmed_experiments` is truthy and no list once another principal's experiment or a late
    /// start is to join it. An error behind a confirmed deletion first sets `fault_end_unconfirmed`
    /// and, where no reason stands, a `template_experiments_unconfirmed` reason.
    pub fn delete_template<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<(), Failure> {
        let effect = whole_float(self.operator.effect_timeout_seconds()).map_err(|_| {
            Failure::Refused(Text::from("the effect timeout passes the largest float"))
        })?;
        let deadline = now(seam.clocks())? + effect;
        let held = self.template_id.as_ref().is_some_and(|id| !id.is_empty());
        if let Some(request) = self
            .lost_creation
            .clone()
            .filter(|tag| !held && !tag.is_empty())
        {
            self.template_id = self.discover_template(seam, record, &request, deadline)?;
            if let Some(found) = self.template_id.clone() {
                self.insert("template_id", Value::String(found));
            }
        }
        let Some(template) = self.template_id.clone().filter(|id| !id.is_empty()) else {
            return Ok(());
        };
        self.template_gone = false;
        let gone = loop {
            let reply = self.ask(
                seam,
                record,
                &["fis", "delete-experiment-template", "--id"],
                &[&template],
                Some(deadline),
            )?;
            if reply.as_ref().is_some_and(truthy) {
                break true;
            }
            if now(seam.clocks())? > deadline {
                let confirmation = deadline + self.invocation.aws_seconds;
                let gone = self.deleted(seam, record, &template, confirmation)?;
                if !gone {
                    self.insert("template_retained", Value::String(template.clone()));
                    self.insert("fault_end_unconfirmed", Value::Bool(true));
                    let reason = text!("the experiment template ", template, " was not deleted");
                    self.fail(record, Verdict::Inconclusive, reason, None)?;
                }
                break gone;
            }
            self.deadlines
                .nap(seam.clocks(), record, &[Some(deadline)])?;
        };
        self.template_id = None;
        self.template_gone = gone;
        let own = match self.experiment_id.clone().filter(|id| !id.is_empty()) {
            Some(id) => Some(Value::String(id)),
            None => self
                .section
                .get("experiment_id")
                .filter(|id| **id != Value::Null)
                .cloned(),
        };
        if gone {
            let quiet = self.after_deletion(seam, record, &template, own, deadline);
            if quiet.is_err() {
                self.doubt_listing();
            }
            quiet?;
        }
        Ok(())
    }

    /// Lists the deleted template's experiments with one call's seconds past the later of
    /// `deadline` and the reading after the deletion.
    fn after_deletion<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        template: &Text,
        own: Option<Value>,
        deadline: f64,
    ) -> Result<(), Failure> {
        let later = now(seam.clocks())?.max(deadline);
        self.confirm_quiet(
            seam,
            record,
            template,
            own,
            later + self.invocation.aws_seconds,
        )
    }

    /// Records the fault's end as unconfirmed and, where no reason stands, the listing as
    /// unfinished, for an error behind a confirmed deletion.
    fn doubt_listing(&mut self) {
        self.insert("fault_end_unconfirmed", Value::Bool(true));
        if !self
            .section
            .get("template_experiments_unconfirmed")
            .is_some_and(truthy)
        {
            self.insert(
                "template_experiments_unconfirmed",
                Value::String(Text::from(UNFINISHED)),
            );
        }
    }

    /// Lists the experiments of `template` under `deadline`, a monotonic reading in seconds. A page
    /// with no reply is requested again one poll later while no reading has passed the deadline.
    /// The section's `experiment_pages` starts at zero and counts each page of the listing's shape,
    /// a page whose continuation token is unusable included. The listing is incomplete where a page
    /// has no reply by the deadline, has another shape, names both continuation tokens, or names a
    /// token that is no nonempty string or that started an earlier page.
    ///
    /// # Errors
    ///
    /// [`Failure::Refused`], before any change, for a deadline that is no finite number, and for a
    /// call limit or a sleep past its range. A clock reading's system error, and the signal an armed
    /// record raises at a call or a sleep.
    pub fn template_experiments<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        template: &Text,
        deadline: f64,
    ) -> Result<Experiments, Failure> {
        if !deadline.is_finite() {
            return Err(Failure::Refused(Text::from(
                "the listing's deadline is no finite reading",
            )));
        }
        let mut found = Vec::new();
        let mut starts: Vec<Option<Text>> = Vec::new();
        let mut resume: Option<(Text, Text)> = None;
        self.insert("experiment_pages", Value::Integer(Integer::from(0u64)));
        let incomplete = loop {
            let mut rest = vec![template];
            if let Some((flag, token)) = &resume {
                rest.extend([flag, token]);
            }
            let reply = self.ask(
                seam,
                record,
                &["fis", "list-experiments", "--experiment-template-id"],
                &rest,
                Some(deadline),
            )?;
            let Some(reply) = reply else {
                if now(seam.clocks())? > deadline {
                    let mut reason = Text::from(
                        "the template's experiments were not listed before the quarantine lifted",
                    );
                    if !starts.is_empty() {
                        reason = text!(reason, ", after ", starts.len(), " pages");
                    }
                    break Some(reason);
                }
                self.deadlines
                    .nap(seam.clocks(), record, &[Some(deadline)])?;
                continue;
            };
            if listed(&reply, "experiments", &["tags", "state"]).is_none() {
                break Some(Text::from(
                    "the template's experiments were listed in an unreadable shape",
                ));
            }
            let Value::Object(mut members) = reply else {
                unreachable!("a listed reply is an object");
            };
            if let Some(Value::Array(page)) = members.remove("experiments") {
                found.extend(page);
            }
            starts.push(resume.take().map(|(_, token)| token));
            self.insert(
                "experiment_pages",
                Value::Integer(Integer::from(starts.len())),
            );
            let named: Vec<(&str, Value)> = CONTINUATIONS
                .iter()
                .filter_map(|(key, flag)| {
                    members
                        .remove(key)
                        .filter(|token| *token != Value::Null)
                        .map(|token| (*flag, token))
                })
                .collect();
            match named.as_slice() {
                [] => break None,
                [(flag, Value::String(next))]
                    if !next.is_empty()
                        && !starts.iter().any(|start| start.as_ref() == Some(next)) =>
                {
                    resume = Some((Text::from(*flag), next.clone()));
                }
                [(_, other)] => {
                    break Some(text!(
                        "the template's experiment listing returned the continuation token ",
                        repr(other),
                        " again or in another shape, so its pages may be incomplete"
                    ));
                }
                _ => {
                    let tokens = Value::Array(named.into_iter().map(|(_, token)| token).collect());
                    break Some(text!(
                        "the template's experiment listing named two continuation tokens ",
                        repr(&tokens),
                        ", so its pages may be incomplete"
                    ));
                }
            }
        };
        Ok(Experiments { found, incomplete })
    }

    /// The controller's own start, where exactly one of `experiments` carries the section's
    /// `start_token` as its `request` tag; with no token in the section, or a null one, an entry
    /// with no `request` tag matches. The caller passes the entries of a listing of the episode's
    /// template for a start whose experiment ID is unknown, and the tag is the one sign of the
    /// controller's request. The match's ID goes into the section as `experiment_id` and joins
    /// `unconfirmed_experiments`; its listed state sets the run status unless the status is
    /// `CONTROLLER_LOST`; the fault's end is recorded unconfirmed; and a state that names no ended
    /// experiment sends one stop request with no deadline of its own, whose reply `abort` records
    /// as `issued` or `refused`. An issued stop leaves the experiment's end unseen. No match and two
    /// matches change nothing and return none.
    ///
    /// # Errors
    ///
    /// [`Failure::Unreadable`] for an entry of `experiments` of a shape the listing refuses, before
    /// any change. On the one match: [`Failure::Unreadable`] for a truthy `unconfirmed_experiments`
    /// that is no list, after the ID, the status, the fault's end and the stop with its `abort` are
    /// recorded; [`Failure::Refused`] for the stop's call limit past its range; a clock reading's
    /// system error; and the signal an armed record raises at the stop.
    pub fn late_start<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        experiments: &[Value],
    ) -> Result<Option<Text>, Failure> {
        if !listable(experiments) {
            return Err(Failure::Unreadable(Text::from(
                "an experiment of the template's listing has a shape the listing refuses",
            )));
        }
        self.bind(seam, record, experiments)
    }

    /// [`Episode::late_start`] over entries a listing already admitted.
    fn bind<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        experiments: &[Value],
    ) -> Result<Option<Text>, Failure> {
        let token = self.section.get("start_token").cloned();
        let mine: Vec<&Value> = experiments
            .iter()
            .filter(|found| same(member(found, "tags", "request"), token.as_ref()))
            .collect();
        let [found] = mine.as_slice() else {
            return Ok(None);
        };
        let id = identity(found).clone();
        self.insert("experiment_id", Value::String(id.clone()));
        let state = match member(found, "state", "status") {
            Some(Value::String(state)) => Some(state.clone()),
            _ => None,
        };
        let controller_lost = matches!(
            self.section.get("status"),
            Some(Value::String(status)) if *status == Status::ControllerLost.as_str()
        );
        if !controller_lost {
            self.section.set_status(match &state {
                Some(state) if *state == "completed" => Status::Completed,
                Some(state) if *state == "failed" => Status::FailedToInject,
                _ => Status::Halted,
            });
        }
        self.insert("fault_end_unconfirmed", Value::Bool(true));
        if !state.as_ref().is_some_and(terminal) {
            let accepted = self.ask(
                seam,
                record,
                &["fis", "stop-experiment", "--id"],
                &[&id],
                None,
            )?;
            let abort = if accepted.as_ref().is_some_and(truthy) {
                "issued"
            } else {
                "refused"
            };
            self.insert("abort", Value::String(Text::from(abort)));
        }
        self.join_unconfirmed(&[Value::String(id.clone())])?;
        Ok(Some(id))
    }

    /// Lists the templates until the window's `deadline` for the one template under the tag
    /// `request`, sleeping one poll between two listings; with none by then the tag goes into the
    /// section as `template_unconfirmed` and the row fails as `INCONCLUSIVE`.
    fn discover_template<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        request: &Text,
        deadline: f64,
    ) -> Result<Option<Text>, Failure> {
        loop {
            if let Some(found) = self.tagged_template(seam, record, request, deadline)?
                && !found.is_empty()
            {
                return Ok(Some(found));
            }
            if now(seam.clocks())? > deadline {
                self.insert("template_unconfirmed", Value::String(request.clone()));
                self.insert("fault_end_unconfirmed", Value::Bool(true));
                let reason = text!(
                    "no listing confirmed the template; one tagged ",
                    request,
                    " may remain"
                );
                self.fail(record, Verdict::Inconclusive, reason, None)?;
                return Ok(None);
            }
            self.deadlines
                .nap(seam.clocks(), record, &[Some(deadline)])?;
        }
    }

    /// The ID of the one template a listing names under the tag `request`, or none for a listing
    /// with no reply, of another shape, that is one page of several, or that names no such template
    /// or several.
    fn tagged_template<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        request: &Text,
        deadline: f64,
    ) -> Result<Option<Text>, Failure> {
        let Some(reply) = self.whole_templates(seam, record, deadline)? else {
            return Ok(None);
        };
        let Some(templates) = listed(&reply, "experimentTemplates", &["tags"]) else {
            return Ok(None);
        };
        let matching: Vec<&Text> = templates
            .iter()
            .filter(|item| {
                matches!(member(item, "tags", "request"), Some(Value::String(tag)) if tag == request)
            })
            .map(identity)
            .collect();
        Ok(match matching.as_slice() {
            [one] => Some((*one).clone()),
            _ => None,
        })
    }

    /// Whether one listing of templates under `deadline` answers readably, whole, and without
    /// `template`.
    fn deleted<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        template: &Text,
        deadline: f64,
    ) -> Result<bool, Failure> {
        let reply = self.whole_templates(seam, record, deadline)?;
        Ok(reply
            .as_ref()
            .and_then(|reply| listed(reply, "experimentTemplates", &[]))
            .is_some_and(|templates| !templates.iter().any(|item| identity(item) == template)))
    }

    /// The reply to one listing of templates under `deadline`, none where it has no reply or is one
    /// page of several.
    fn whole_templates<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        deadline: f64,
    ) -> Result<Option<Value>, Failure> {
        let reply = self.ask(
            seam,
            record,
            &["fis", "list-experiment-templates"],
            &[],
            Some(deadline),
        )?;
        Ok(reply.filter(|reply| !paged(reply)))
    }

    /// Lists the deleted template's experiments under `deadline` and records what the listing
    /// leaves in doubt. `own` is the controller's experiment, or none where the episode started
    /// none it knows of; a start the episode requested and the listing names under its token
    /// becomes its own.
    fn confirm_quiet<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        template: &Text,
        own: Option<Value>,
        deadline: f64,
    ) -> Result<(), Failure> {
        let listing = self.template_experiments(seam, record, template, deadline)?;
        let ids: Vec<Value> = listing
            .found
            .iter()
            .map(|found| Value::String(identity(found).clone()))
            .collect();
        if self.section.get("experiment_pages").is_some_and(truthy) {
            self.insert("experiment_ids", Value::Array(ids.clone()));
        }
        let mut own = own;
        if own.is_none() && self.requested_ns.is_some() {
            own = self.bind(seam, record, &listing.found)?.map(Value::String);
        }
        let mut seen: HashSet<&Text> = HashSet::new();
        let mut others: Vec<Value> = Vec::new();
        for id in listing.found.iter().map(identity) {
            let named = Value::String(id.clone());
            if own.as_ref().is_none_or(|own| !equal(&named, own)) && seen.insert(id) {
                others.push(named);
            }
        }
        if !others.is_empty() {
            self.insert("fault_end_unconfirmed", Value::Bool(true));
            self.join_unconfirmed(&others)?;
            let reason = text!(
                "experiments ",
                repr(&Value::Array(others)),
                " from the template ran beside the controller's"
            );
            self.contaminate(record, reason)?;
        }
        if let Some(reason) = listing.incomplete {
            return self.unlisted(record, reason);
        }
        if let Some(own) = own
            && !ids.iter().any(|id| equal(id, &own))
        {
            return self.unlisted(
                record,
                Text::from(
                    "the template's listing omits the controller's own experiment, so it vouches \
                     for no other",
                ),
            );
        }
        Ok(())
    }

    /// Records the template's experiments as unconfirmed for `reason` and contaminates the row.
    fn unlisted(&mut self, record: &mut Record<'_>, reason: Text) -> Result<(), Failure> {
        self.insert("fault_end_unconfirmed", Value::Bool(true));
        self.insert(
            "template_experiments_unconfirmed",
            Value::String(reason.clone()),
        );
        self.contaminate(record, reason)
    }

    /// Reads the signal record, then contaminates the row as [`Section::contaminate`] does.
    ///
    /// [`Section::contaminate`]: super::Section::contaminate
    fn contaminate(&mut self, record: &mut Record<'_>, reason: Text) -> Result<(), Failure> {
        record.read()?;
        self.section.contaminate(reason);
        Ok(())
    }

    /// One call of `fixed` and then `rest`, with the contract's region, under `deadline`, through
    /// [`ask`].
    fn ask<S: Seam>(
        &self,
        seam: &mut S,
        record: &mut Record<'_>,
        fixed: &[&str],
        rest: &[&Text],
        deadline: Option<f64>,
    ) -> Result<Option<Value>, Failure> {
        let fixed: Vec<Text> = fixed.iter().map(|word| Text::from(*word)).collect();
        let request: Vec<&Text> = fixed.iter().chain(rest.iter().copied()).collect();
        let words = words(&request, self.operator);
        ask(seam, &self.deadlines, record, words.as_deref(), deadline)
    }

    /// Appends, in order, each of `ids` that the section's `unconfirmed_experiments` lacks, and
    /// writes the member where one was added.
    fn join_unconfirmed(&mut self, ids: &[Value]) -> Result<(), Failure> {
        let mut unconfirmed = self.earlier()?;
        let before = unconfirmed.len();
        for id in ids {
            if !unconfirmed.iter().any(|earlier| equal(earlier, id)) {
                unconfirmed.push(id.clone());
            }
        }
        if unconfirmed.len() > before {
            self.insert("unconfirmed_experiments", Value::Array(unconfirmed));
        }
        Ok(())
    }

    /// The section's `unconfirmed_experiments`, empty where it is absent or falsy.
    fn earlier(&self) -> Result<Vec<Value>, Failure> {
        match self.section.get("unconfirmed_experiments") {
            Some(Value::Array(items)) => Ok(items.clone()),
            Some(value) if truthy(value) => Err(Failure::Unreadable(text!(
                "the section's unconfirmed_experiments ",
                repr(value),
                " is no list"
            ))),
            _ => Ok(Vec::new()),
        }
    }
}

/// Whether every one of `experiments` has the shape a listing admits.
fn listable(experiments: &[Value]) -> bool {
    let mut reply = crate::json::Object::new();
    reply.insert("experiments", Value::Array(experiments.to_vec()));
    listed(&Value::Object(reply), "experiments", &["tags", "state"]).is_some()
}

/// The string `id` of a listed entry.
fn identity(entry: &Value) -> &Text {
    match object(entry).and_then(|fields| fields.get("id")) {
        Some(Value::String(id)) => id,
        _ => unreachable!("a listed entry holds a string id"),
    }
}

/// The member `key` of the object `outer` of a listed entry, none where either is absent.
fn member<'v>(entry: &'v Value, outer: &str, key: &str) -> Option<&'v Value> {
    object(entry)?.get(outer).and_then(object)?.get(key)
}

/// [`equal`] of two values where none stands for an absent member and JSON `null` alike; an
/// integer, a float and a boolean of one value compare unequal.
fn same(left: Option<&Value>, right: Option<&Value>) -> bool {
    equal(left.unwrap_or(&Value::Null), right.unwrap_or(&Value::Null))
}

#[cfg(test)]
#[path = "deletion_tests.rs"]
mod tests;
