//! Template discovery and deletion share the contract's effect-timeout window. Once the deletion is
//! confirmed, [`Episode::delete_template`] lists the experiments that ran from the template. A
//! template that may remain and an experiment another principal started from it keep the host
//! quarantined.
//!
//! - If the creation reply is lost, [`Episode::delete_template`] finds the template by its creation
//!   tag. It retries the deletion until it receives a truthy reply or the window expires; after the
//!   window, one listing of templates decides whether the template is gone.
//! - [`Episode::template_experiments`] lists a deleted template's experiments page by page under one
//!   deadline.
//! - [`Episode::late_start`] claims the single listed experiment tagged with the start token and
//!   requests a stop if the experiment has yet to reach a terminal state.
//!
//! Another principal's experiment, an incomplete listing, and a listing that omits the controller's
//! own experiment each contaminate the row and leave the fault's end unconfirmed.

use super::aws::words;
use super::deadline::{call, now};
use super::episode::Episode;
use super::failure::Failure;
use super::replies::{listed, object, paged, terminal};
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

/// `found` retains experiments in listing order even when the listing stops early.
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
    /// Ends the episode's template within one effect window from one clock reading. A template
    /// found by the creation's tag goes into the section as `template_id`; the episode then holds
    /// no template, and `template_gone` records whether the deletion was confirmed.
    ///
    /// # Errors
    ///
    /// A clock reading's system error, a call's or a sleep's signal, and [`Failure::Refused`] for an
    /// effect timeout past the largest float.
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
        let mut gone = true;
        self.template_gone = false;
        loop {
            let reply = self.ask(
                seam,
                record,
                &["fis", "delete-experiment-template", "--id"],
                &[&template],
                Some(deadline),
            )?;
            if reply.as_ref().is_some_and(truthy) {
                break;
            }
            if now(seam.clocks())? > deadline {
                let confirmation = deadline + self.invocation.aws_seconds;
                gone = self.deleted(seam, record, &template, confirmation)?;
                if !gone {
                    self.insert("template_retained", Value::String(template.clone()));
                    self.insert("fault_end_unconfirmed", Value::Bool(true));
                    let reason = text!("the experiment template ", template, " was not deleted");
                    self.fail(record, Verdict::Inconclusive, reason, None)?;
                }
                break;
            }
            self.deadlines
                .nap(seam.clocks(), record, &[Some(deadline)])?;
        }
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
            let reading = now(seam.clocks())?;
            let later = if reading > deadline {
                reading
            } else {
                deadline
            };
            self.confirm_quiet(
                seam,
                record,
                &template,
                own,
                later + self.invocation.aws_seconds,
            )?;
        }
        Ok(())
    }

    /// Lists the template's experiments under `deadline`, one request per page, each answered page
    /// counted in the section's `experiment_pages`. The listing is incomplete where a page has no
    /// reply by the deadline, has another shape, names both continuation tokens, or names a token
    /// that is no nonempty string or that started an earlier page.
    ///
    /// # Errors
    ///
    /// A clock reading's system error, and a call's or a sleep's signal.
    pub fn template_experiments<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        template: &Text,
        deadline: f64,
    ) -> Result<Experiments, Failure> {
        let mut found = Vec::new();
        let mut starts: Vec<Option<Text>> = Vec::new();
        let mut resume: Option<(Text, Text)> = None;
        self.insert("experiment_pages", Value::Integer(Integer::from(0u64)));
        loop {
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
                    return Ok(Experiments {
                        found,
                        incomplete: Some(reason),
                    });
                }
                self.deadlines
                    .nap(seam.clocks(), record, &[Some(deadline)])?;
                continue;
            };
            let Some(page) = listed(&reply, "experiments", &["tags", "state"]) else {
                return Ok(Experiments {
                    found,
                    incomplete: Some(Text::from(
                        "the template's experiments were listed in an unreadable shape",
                    )),
                });
            };
            found.extend_from_slice(page);
            starts.push(resume.take().map(|(_, token)| token));
            self.insert(
                "experiment_pages",
                Value::Integer(Integer::from(starts.len())),
            );
            let members = object(&reply).expect("a listed reply is an object");
            let named: Vec<(&str, &Value)> = CONTINUATIONS
                .iter()
                .filter_map(|(key, flag)| {
                    members
                        .get(key)
                        .filter(|token| **token != Value::Null)
                        .map(|token| (*flag, token))
                })
                .collect();
            let token = match named.as_slice() {
                [] => {
                    return Ok(Experiments {
                        found,
                        incomplete: None,
                    });
                }
                [(flag, token)] => (*flag, *token),
                _ => {
                    let tokens =
                        Value::Array(named.iter().map(|(_, token)| (*token).clone()).collect());
                    return Ok(Experiments {
                        found,
                        incomplete: Some(text!(
                            "the template's experiment listing named two continuation tokens ",
                            repr(&tokens),
                            ", so its pages may be incomplete"
                        )),
                    });
                }
            };
            match token {
                (flag, Value::String(next))
                    if !next.is_empty()
                        && !starts.iter().any(|start| start.as_ref() == Some(next)) =>
                {
                    resume = Some((Text::from(flag), next.clone()));
                }
                (_, other) => {
                    return Ok(Experiments {
                        found,
                        incomplete: Some(text!(
                            "the template's experiment listing returned the continuation token ",
                            repr(other),
                            " again or in another shape, so its pages may be incomplete"
                        )),
                    });
                }
            }
        }
    }

    /// The controller's own start, where exactly one of `experiments` carries the section's
    /// `start_token` as its `request` tag: its ID goes into the section as `experiment_id` and joins
    /// `unconfirmed_experiments`, its listed state sets the run status unless the status is
    /// `CONTROLLER_LOST`, a state that names no ended experiment sends it one stop request with no
    /// deadline of its own, and the fault's end stays unconfirmed. No match and two matches change
    /// nothing and return none.
    ///
    /// # Errors
    ///
    /// [`Failure::Unreadable`] for an entry of `experiments` of a shape the listing refuses, before
    /// any change, and for an `unconfirmed_experiments` that is no list; a clock reading's system
    /// error, and the stop's signal.
    pub fn late_start<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        experiments: &[Value],
    ) -> Result<Option<Text>, Failure> {
        if !experiments.iter().all(listable) {
            return Err(Failure::Unreadable(Text::from(
                "an experiment of the template's listing has a shape the listing refuses",
            )));
        }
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
        self.insert("fault_end_unconfirmed", Value::Bool(true));
        let mut earlier = self.earlier()?;
        let named = Value::String(id.clone());
        if !earlier.iter().any(|one| equal(one, &named)) {
            earlier.push(named);
            self.insert("unconfirmed_experiments", Value::Array(earlier));
        }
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
        let reply = self.ask(
            seam,
            record,
            &["fis", "list-experiment-templates"],
            &[],
            Some(deadline),
        )?;
        let Some(reply) = reply else {
            return Ok(None);
        };
        let Some(templates) = listed(&reply, "experimentTemplates", &["tags"]) else {
            return Ok(None);
        };
        if paged(&reply) {
            return Ok(None);
        }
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
        let reply = self.ask(
            seam,
            record,
            &["fis", "list-experiment-templates"],
            &[],
            Some(deadline),
        )?;
        let Some(reply) = reply else {
            return Ok(false);
        };
        Ok(match listed(&reply, "experimentTemplates", &[]) {
            Some(templates) => {
                !paged(&reply) && !templates.iter().any(|item| identity(item) == template)
            }
            None => false,
        })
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
            own = self
                .late_start(seam, record, &listing.found)?
                .map(Value::String);
        }
        let mut others: Vec<Value> = Vec::new();
        for id in &ids {
            let foreign = own.as_ref().is_none_or(|own| !equal(id, own));
            if foreign && !others.iter().any(|other| equal(other, id)) {
                others.push(id.clone());
            }
        }
        if !others.is_empty() {
            self.insert("fault_end_unconfirmed", Value::Bool(true));
            let mut unconfirmed = self.earlier()?;
            let added: Vec<Value> = others
                .iter()
                .filter(|one| !unconfirmed.iter().any(|earlier| equal(earlier, one)))
                .cloned()
                .collect();
            unconfirmed.extend(added);
            self.insert("unconfirmed_experiments", Value::Array(unconfirmed));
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

    /// One call of `fixed` and then `rest`, with the contract's region, under `deadline`; none
    /// without a call where a word holds no operating-system string.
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
        match words(&request, self.operator) {
            Some(request) => call(seam, &self.deadlines, record, &request, deadline),
            None => Ok(None),
        }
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

/// Whether `entry` is an experiment of the shape a listing admits.
fn listable(entry: &Value) -> bool {
    let page = Value::Array(vec![entry.clone()]);
    let mut reply = crate::json::Object::new();
    reply.insert("experiments", page);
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

/// Python's equality of two values where none stands for an absent member and JSON `null` alike.
fn same(left: Option<&Value>, right: Option<&Value>) -> bool {
    let left = left.filter(|value| **value != Value::Null);
    let right = right.filter(|value| **value != Value::Null);
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => equal(left, right),
        _ => false,
    }
}

#[cfg(test)]
#[path = "deletion_tests.rs"]
mod tests;
