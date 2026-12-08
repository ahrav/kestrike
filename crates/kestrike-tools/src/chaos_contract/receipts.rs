//! When `frozen` is nonempty, the checker flags harness and judge paths that usable runs' receipts
//! name outside `frozen`. The checker also checks fence probes, runs with incomplete receipts, control
//! runs, each invariant's evidence requirements, and each scenario's status.

use std::collections::HashSet;

use crate::chaos_contract::Checker;
use crate::chaos_contract::reads::Refusal;
use crate::chaos_contract::run::{Reading, Run};
use crate::chaos_contract::values::{Rows, as_dict, as_list, get, is_string, row_id, text, under};
use crate::json::{Integer, Object, Text, Value};
use crate::python::{equal, repr_3_9, str_3_9, str_of};
use crate::text::text;

/// `detail` is [`str_3_9`] of the receipt's `detail` member, and the empty text where the member is
/// absent, so an absent member and `null` (`None`) give different texts.
pub(super) fn detail(receipt: &Object) -> Text {
    receipt.get("detail").map(str_3_9).unwrap_or_default()
}

pub(super) fn outcome(receipt: &Object, word: &str) -> bool {
    is_string(get(receipt, "outcome"), word)
}

pub(super) fn valid(run: &Run) -> bool {
    match &run.scenario {
        Value::String(scenario) => run
            .receipt(scenario)
            .is_some_and(|receipt| outcome(receipt, "held")),
        _ => false,
    }
}

/// The control runs of one invariant. `every` holds the runs of mode `control` whose scenario equals
/// the control's `scenario`, that have a receipt for the invariant and, for a `seeded-defect` control,
/// whose defect equals the control's `defect`. `valid` holds the runs of `every` that [`valid`]
/// accepts. `met` holds the runs of `valid` whose receipt for the invariant has the outcome `broken`
/// and a [`detail`] that contains the control's `expect`.
pub(super) struct Controls<'a> {
    pub(super) every: Vec<&'a Run>,
    pub(super) valid: Vec<&'a Run>,
    pub(super) met: Vec<&'a Run>,
}

impl Checker {
    /// # Errors
    ///
    /// `receipts` propagates refusals from [`Checker::read_receipts`] and [`Checker::probe`].
    pub fn receipts(&mut self) -> Result<(), Refusal> {
        let (runs, probes) = self.read_receipts()?;
        self.runs = runs;
        if !self.frozen.is_empty() {
            for kind in ["harness", "judge"] {
                let mut named: Vec<Text> = self
                    .runs
                    .iter()
                    .filter(|run| run.usable)
                    .flat_map(|run| run.receipts.iter())
                    .flat_map(|(_, receipt)| as_dict(get(receipt, kind)).iter())
                    .map(|(path, _)| path.clone())
                    .collect();
                named.sort();
                named.dedup();
                for path in named {
                    if !under(&path, &self.frozen) {
                        let detail = text!(
                            "a receipt names this file as its ",
                            kind,
                            " and frozen_paths leaves it out, so a campaign could edit what produces or judges its evidence"
                        );
                        self.add(Some(&path), &format!("{kind}-not-frozen"), detail);
                    }
                }
            }
        }
        let fences = as_list(get(&self.doc, "fences")).to_vec();
        for raw in &fences {
            self.probe(as_dict(raw), &probes)?;
        }
        let ids: HashSet<&Text> = fences.iter().filter_map(row_id).collect();
        let mut stray: Vec<&Text> = probes
            .iter()
            .map(|(stem, _)| stem)
            .filter(|stem| !ids.contains(stem))
            .collect();
        stray.sort();
        for stem in stray {
            let label = text!("fences/", stem, ".json");
            let detail = Text::from("the ledger has no fence of this name");
            self.add(Some(&label), "unexpected-receipt-file", detail);
        }
        let mut runs = std::mem::take(&mut self.runs);
        let scenarios = std::mem::take(&mut self.scenarios);
        let mut order: Vec<usize> = (0..runs.len()).filter(|&at| runs[at].usable).collect();
        order.sort_by_cached_key(|&at| str_of(&runs[at].started));
        for &at in &order {
            let run = &runs[at];
            let Some(row) = scenarios.get(&str_of(&run.scenario)) else {
                continue;
            };
            if Self::verdict(row, run) == Reading::Incomplete {
                let detail = text!(
                    "a ",
                    str_of(&run.mode),
                    " run of ",
                    str_of(&run.scenario),
                    " lacks a receipt for a listed invariant or for validity"
                );
                let id = run.id.clone();
                runs[at].usable = false;
                self.add(Some(&id), "incomplete-receipts", detail);
            }
        }
        let usable: Vec<&Run> = order
            .iter()
            .map(|&at| &runs[at])
            .filter(|run| run.usable)
            .collect();
        let mut named: HashSet<&Text> = HashSet::new();
        for (name, _) in self.invariants.iter() {
            named.extend(self.controls(name, &usable).every.iter().map(|run| &run.id));
        }
        for run in &usable {
            if is_string(&run.mode, "control") && !named.contains(&run.id) {
                let detail = text!(
                    "no invariant's control names scenario ",
                    str_of(&run.scenario),
                    " with the defect ",
                    repr_3_9(&run.defect)
                );
                self.add(Some(&run.id), "control-without-row", detail);
            }
        }
        let names: Vec<Text> = self
            .invariants
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        for name in &names {
            self.invariant_evidence(name, &usable);
        }
        for (ident, row) in scenarios.iter() {
            self.status(ident, row, &usable);
        }
        self.scenarios = scenarios;
        self.runs = runs;
        Ok(())
    }

    /// `probe` reports the first of five tests that the probe record of `fence` fails: the record
    /// exists, names the fence, records the fence's two commands, shows who ran it, and records a
    /// refusal that holds the fence's `expect` text.
    ///
    /// # Errors
    ///
    /// `probe` propagates the refusal of [`Checker::stamp`].
    pub fn probe(&mut self, fence: &Object, probes: &Rows) -> Result<(), Refusal> {
        let ident = match get(fence, "id") {
            Value::String(id) => Some(id.clone()),
            _ => None,
        };
        let wanted = as_dict(get(fence, "probe"));
        let Some(record) = probes.get(ident.as_ref().unwrap_or(&Text::new())) else {
            let detail = "no probe receipt: run scripts/probe_fence.py for this fence";
            self.add(ident.as_ref(), "probe-missing", Text::from(detail));
            return Ok(());
        };
        let identity = as_dict(get(record, "identity"));
        let named = ident.clone().map_or(Value::Null, Value::String);
        if !equal(get(record, "fence"), &named) {
            let detail = text!(
                "the probe receipt was recorded for fence ",
                repr_3_9(get(record, "fence"))
            );
            self.add(ident.as_ref(), "stale-probe", detail);
        } else if !equal(get(record, "command"), get(wanted, "command"))
            || !equal(get(identity, "command"), get(wanted, "identity"))
        {
            let detail = "the probe receipt is for another command than the row's";
            self.add(ident.as_ref(), "stale-probe", Text::from(detail));
        } else if !text(get(identity, "output")) {
            let detail = "the probe receipt does not show who the campaign ran as";
            self.add(ident.as_ref(), "probe-without-identity", Text::from(detail));
        } else if !self.refused(record, wanted)? {
            let detail = "the probe receipt does not record a refusal: a non-zero exit status, the expected text in the \
                          output and the time it ran; the fence does not hold";
            self.add(ident.as_ref(), "probe-not-refused", Text::from(detail));
        }
        Ok(())
    }

    /// `refused` calls [`Checker::stamp`] only for a record with a nonzero integer `exit_status` and
    /// `refused` set to `true`.
    fn refused(&self, record: &Object, wanted: &Object) -> Result<bool, Refusal> {
        let status = matches!(get(record, "exit_status"), Value::Integer(status) if *status != Integer::from(0u64));
        if !status || !matches!(get(record, "refused"), Value::Bool(true)) {
            return Ok(false);
        }
        if !self.stamp(get(record, "ran"))? {
            return Ok(false);
        }
        let (Value::String(output), Value::String(expect)) =
            (get(record, "output"), get(wanted, "expect"))
        else {
            return Ok(false);
        };
        Ok(text(get(wanted, "expect")) && output.contains(expect))
    }

    pub(super) fn controls<'a>(&self, name: &Text, runs: &[&'a Run]) -> Controls<'a> {
        let control = self
            .invariants
            .get(name)
            .map_or(&Value::Null, |row| get(row, "control"));
        let control = as_dict(control);
        let seeded = is_string(get(control, "kind"), "seeded-defect");
        let every: Vec<&Run> = runs
            .iter()
            .copied()
            .filter(|run| {
                is_string(&run.mode, "control")
                    && equal(&run.scenario, get(control, "scenario"))
                    && run.receipt(name).is_some()
                    && (!seeded || equal(&run.defect, get(control, "defect")))
            })
            .collect();
        let valid: Vec<&Run> = every.iter().copied().filter(|run| valid(run)).collect();
        let expect = str_3_9(get(control, "expect"));
        let met = valid
            .iter()
            .copied()
            .filter(|run| {
                run.receipt(name).is_some_and(|receipt| {
                    outcome(receipt, "broken") && detail(receipt).contains(&expect)
                })
            })
            .collect();
        Controls { every, valid, met }
    }

    /// `invariant_evidence` asks of each invariant a live run that broke it or a valid live run that
    /// held it with the witness text, and a valid control run of its scenario whose receipt for `name`
    /// reports the invariant as `broken` with detail containing the control's `expect`.
    fn invariant_evidence(&mut self, name: &Text, runs: &[&Run]) {
        let Some(invariant) = self.invariants.get(name) else {
            return;
        };
        let expect = get(as_dict(get(invariant, "witness")), "expect").clone();
        let control = as_dict(get(invariant, "control")).clone();
        let wanted = str_3_9(&expect);
        let witnessed = runs
            .iter()
            .filter(|run| is_string(&run.mode, "live"))
            .any(|run| {
                let empty = Object::new();
                let receipt = run.receipt(name).unwrap_or(&empty);
                outcome(receipt, "broken")
                    || (valid(run)
                        && outcome(receipt, "held")
                        && text(&expect)
                        && detail(receipt).contains(&wanted))
            });
        if !witnessed {
            let detail = text!(
                "no live run broke this invariant, and no valid one held it with the witness text ",
                repr_3_9(&expect)
            );
            self.add(Some(name), "witness-missing", detail);
        }
        let controls = self.controls(name, runs);
        if controls.every.is_empty() {
            let detail = text!(
                "no control run of ",
                str_3_9(get(&control, "scenario")),
                " with the row's defect has a receipt for this invariant. A run started without its defect \
                 records mode live and counts as a witness"
            );
            self.add(Some(name), "control-missing", detail);
        } else if controls.valid.is_empty() {
            let detail =
                "every control run was an invalid run of its scenario, so it rejected nothing";
            self.add(Some(name), "control-run-invalid", Text::from(detail));
        } else if controls.met.is_empty() {
            let detail = text!(
                "no valid control run was reported broken with ",
                repr_3_9(get(&control, "expect")),
                " in the detail"
            );
            self.add(Some(name), "control-not-rejected", detail);
        }
    }
}

#[cfg(test)]
#[path = "receipts_tests.rs"]
mod tests;
