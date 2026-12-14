//! `Checker` checks the ledger's scenario rows, a scenario derived from a parent, and the properties
//! the ledger leaves out. Each method adds its findings through [`Checker::add`] in the order it reads
//! the ledger.

use std::collections::HashSet;

use crate::chaos_contract::Checker;
use crate::chaos_contract::reads::Refusal;
use crate::chaos_contract::values::{
    Parameters, Table, as_dict, as_list, get, is_string, names, number, one_of, positive, text,
};
use crate::json::{Integer, Object, Text, Value};
use crate::python::{equal, less, repr_3_9, str_3_9};
use crate::text::text;

pub const STATUSES: [&str; 4] = ["open", "held", "broken", "fixed"];
pub const SOURCES: [&str; 3] = ["owner", "incident", "survey"];
pub const REASONS: [&str; 5] = [
    "hypothesis",
    "no-control",
    "no-oracle",
    "out-of-envelope",
    "owner-declined",
];
/// A derived scenario may differ from its parent in these fields: `id`, `parent`, `text`, `source`
/// and `status` are its own, and `judge`, `fault` and `invariants` meet rules of their own in
/// [`Checker::derived`].
pub const DERIVED_OWN: [&str; 8] = [
    "id",
    "parent",
    "text",
    "source",
    "status",
    "judge",
    "fault",
    "invariants",
];

/// `judge_words` cuts Python's `str` of the member `judge` at white space, the empty text standing for
/// an absent member.
pub(super) fn judge_words(row: &Object) -> Vec<Text> {
    row.get("judge").map(str_3_9).unwrap_or_default().split()
}

impl Checker {
    /// `scenario_rows` checks each scenario row of the checker's map in its order, and the derived
    /// scenario of a row that holds the member `parent`.
    ///
    /// # Errors
    ///
    /// `scenario_rows` stops and returns the first [`Refusal`] from [`Checker::judge`].
    pub fn scenario_rows(&mut self) -> Result<(), Refusal> {
        for (ident, row) in self.scenarios.clone().iter() {
            let at = Some(ident);
            self.unknown(at, Table::Scenario, row);
            let source = as_dict(get(row, "source"));
            self.unknown(at, Table::Source, source);
            if !text(get(row, "text")) {
                let detail = "the scenario needs one sentence saying what happens";
                self.add(at, "missing-text", Text::from(detail));
            }
            if !one_of(get(source, "kind"), &SOURCES) || !text(get(source, "ref")) {
                let detail = text!(
                    "source needs kind (",
                    SOURCES.join(", "),
                    ") and ref: where the owner accepted it"
                );
                self.add(at, "missing-source", detail);
            }
            let load = as_dict(get(row, "load"));
            self.parameters(at, Parameters::Load, get(row, "load"));
            if !text(get(load, "reference")) || !positive(get(load, "multiple")) {
                let detail =
                    "load needs reference (the real traffic figure and its source) and multiple";
                self.add(at, "missing-load", Text::from(detail));
            }
            let fault = as_dict(get(row, "fault"));
            self.parameters(at, Parameters::Fault, get(row, "fault"));
            if !text(get(fault, "kind")) {
                let detail = "fault.kind is required; write none for a load-only scenario";
                self.add(at, "missing-fault", Text::from(detail));
            } else if !is_string(get(fault, "kind"), "none") {
                if !text(get(fault, "target")) {
                    let detail = "fault.target names what the fault is injected on";
                    self.add(at, "missing-fault", Text::from(detail));
                }
                if !text(get(row, "injection_oracle")) {
                    let detail =
                        "say what independent observation shows the fault happened on its target";
                    self.add(at, "missing-injection-oracle", Text::from(detail));
                }
                if !text(get(as_dict(get(row, "reach")), "text")) {
                    let detail = "reach.text states the activity the fault must land in";
                    self.add(at, "missing-reach", Text::from(detail));
                }
            } else if row
                .get("injection_oracle")
                .is_some_and(|oracle| !text(oracle))
            {
                let detail = "injection_oracle must be text";
                self.add(at, "missing-injection-oracle", Text::from(detail));
            }
            self.parameters(at, Parameters::Reach, get(row, "reach"));
            let delivery = as_dict(get(row, "load_delivery"));
            self.parameters(at, Parameters::LoadDelivery, get(row, "load_delivery"));
            if !delivery.iter().any(|(_, value)| number(value)) {
                let detail =
                    "load_delivery needs the limit below which the load counts as delivered";
                self.add(at, "missing-load-delivery", Text::from(detail));
            }
            if !text(get(row, "restoration")) {
                let detail = "say what returns the copy to its state before the run";
                self.add(at, "missing-restoration", Text::from(detail));
            }
            let stops = as_list(get(row, "stop_conditions"));
            if stops.is_empty() || !stops.iter().all(text) {
                let detail = "stop_conditions lists what ends a run early";
                self.add(at, "missing-stop-conditions", Text::from(detail));
            }
            if !positive(get(row, "deadline_s")) {
                let detail = "deadline_s is the wall-clock limit after which the harness ends the run as incomplete";
                self.add(at, "missing-deadline", Text::from(detail));
            }
            self.judge(at, get(row, "judge"))?;
            let listed = as_list(get(row, "invariants"));
            if listed.is_empty() {
                let detail = "a scenario checks at least one invariant";
                self.add(at, "missing-invariants", Text::from(detail));
            }
            for name in listed {
                let known = matches!(name, Value::String(name) if self.invariants.contains(name));
                if !known {
                    let detail = text!(repr_3_9(name), " is not an invariant row");
                    self.add(at, "unknown-invariant", detail);
                }
            }
            let runs = get(row, "runs_required");
            let two = Value::Integer(Integer::from(2u64));
            if !matches!(runs, Value::Integer(_)) || less(runs, &two) == Some(true) {
                let detail = "runs_required is an integer of at least 2";
                self.add(at, "bad-runs-required", Text::from(detail));
            }
            let status = get(row, "status");
            let receipts = self
                .args
                .receipts
                .as_ref()
                .is_some_and(|receipts| !receipts.is_empty());
            if !one_of(status, &STATUSES) {
                self.add(
                    at,
                    "bad-status",
                    text!("status must be one of ", STATUSES.join(", ")),
                );
            } else if !is_string(status, "open") && !receipts {
                let detail = text!(
                    "status ",
                    str_3_9(status),
                    " was not compared with receipts; pass --receipts"
                );
                self.add(at, "status-unchecked", detail);
            }
            if row.get("parent").is_some() {
                self.derived(ident, row);
            }
        }
        Ok(())
    }

    /// `derived` requires `parent` to name a top-level scenario and checks the row against it.
    /// Members compare by Python's `!=`, an absent member equal to `null`.
    pub fn derived(&mut self, ident: &Text, row: &Object) {
        let parent_id = get(row, "parent");
        let parent = match parent_id {
            Value::String(parent_id) => self.scenarios.get(parent_id),
            _ => None,
        };
        let Some(parent) = parent.filter(|parent| parent.get("parent").is_none()) else {
            let detail = "parent must name a scenario that was agreed with the owner";
            self.add(Some(ident), "unknown-parent", Text::from(detail));
            return;
        };
        let mut shared: Vec<&str> = Table::Scenario
            .fields()
            .iter()
            .copied()
            .filter(|field| !DERIVED_OWN.contains(field))
            .collect();
        shared.sort_unstable();
        let mut reasons: Vec<Text> = shared
            .into_iter()
            .filter(|key| !equal(get(row, key), get(parent, key)))
            .map(|key| text!("another ", key))
            .collect();
        let mut words = judge_words(parent);
        if words.is_empty() {
            words.push(Text::new());
        }
        let expected: Vec<Text> = words
            .iter()
            .enumerate()
            .map(|(at, word)| {
                let named = matches!(parent_id, Value::String(parent_id) if word == parent_id);
                if at > 0 && named {
                    ident.clone()
                } else {
                    word.clone()
                }
            })
            .collect();
        if judge_words(row) != expected {
            reasons.push(Text::from("another judge command"));
        }
        for key in ["kind", "target"] {
            let (mine, theirs) = (as_dict(get(row, "fault")), as_dict(get(parent, "fault")));
            if !equal(get(mine, key), get(theirs, key)) {
                reasons.push(text!("another fault ", key));
            }
        }
        let held: HashSet<&Text> = names(get(row, "invariants")).into_iter().collect();
        if !names(get(parent, "invariants"))
            .iter()
            .all(|name| held.contains(name))
        {
            reasons.push(Text::from("fewer invariants"));
        }
        if !reasons.is_empty() {
            let detail = text!(
                "a derived scenario has its own id, text and source, its parent's judge command under its own id, ",
                "its parent's invariants or more, and other parameters of the same fault, and equals its parent ",
                "in every other field; this one has ",
                Text::join(", ", &reasons),
                ", so it is a new scenario for the owner"
            );
            self.add(Some(ident), "outside-envelope", detail);
        }
    }

    /// `excluded` checks the member `excluded`, an array, and each of its entries in order; an entry
    /// that is no object reads as an empty object.
    pub fn excluded(&mut self) {
        let excluded = get(&self.doc, "excluded").clone();
        if !matches!(excluded, Value::Array(_)) {
            let detail = "excluded is a list of entries, empty when no property was left out";
            self.add(
                Some(&Text::from("excluded")),
                "bad-excluded",
                Text::from(detail),
            );
        }
        for (index, raw) in as_list(&excluded).iter().enumerate() {
            let entry = as_dict(raw);
            let label = text!("excluded[", index, "]");
            self.unknown(Some(&label), Table::Excluded, entry);
            if !text(get(entry, "property"))
                || !one_of(get(entry, "reason"), &REASONS)
                || !text(get(entry, "detail"))
            {
                let detail = text!(
                    "an excluded entry needs property, reason (",
                    REASONS.join(", "),
                    ") and detail"
                );
                self.add(Some(&label), "bad-excluded", detail);
            }
        }
    }
}

#[cfg(test)]
#[path = "scenarios_tests.rs"]
mod tests;
