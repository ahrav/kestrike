//! A run of an ordering-figure scenario is valid on each control's own counts: the core's `trusted`
//! accepts the sweep's records; the totals carry no flag; the swept profiles are the scenario's
//! controls; and each control has the row's minimum of runs, a replay, no suspect, no miss and a
//! delivered link fault.
//!
//! A control run's defect is a label of the worker's build. The judge reads the records as a live
//! run's, using an empty `defect` during validation and reporting the label in a valid run's detail.

use crate::chaos_judges::core::values::{count, held, member, object, try_cut, try_named};
use crate::chaos_judges::core::{
    Code, Evidence, Family, HELD, INVALID, Section, Verdict, minimum, trusted,
};
use crate::json::{Object, Text, Value};

use super::records::{self, listed};
use super::storage::{formatted, put, run_override, write};
use crate::text::try_text;

/// The judge of a run's validity for an ordering-figure scenario row. It gives held for a valid run,
/// invalid for a run whose records or counts fail a rule, and incomplete where the recorded sweep exit
/// says the sweep stopped early.
pub struct Validity;

impl Family for Validity {
    fn section(&self) -> Section {
        Section::Scenarios
    }

    fn decide(
        &mut self,
        _: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        let mut live = run_override(evidence)?;
        put(&mut live, "mode", Value::String(try_text!("live")?))?;
        put(&mut live, "defect", Value::String(Text::new()))?;
        let status = evidence.judged_as(live, None, |evidence| trusted(scenario, evidence))?;
        let flags = records::flags(&status)?;
        if !flags.is_empty() {
            let flags = records::flag_detail(&flags)?;
            let tail = ", and the sweep of a valid run exits 0 with none";
            return Err(Verdict::new(
                INVALID,
                try_text!("the totals carry the flags ", flags, tail)?,
            ));
        }
        let need = minimum(scenario, "load_delivery", "min_runs_per_profile")?;
        let controls = records::controls(scenario, evidence, &status)?;
        records::ranges(evidence, &status)?;
        records::totals(&status)?;
        let mut parts = formatted(format_args!("valid: "))?;
        for (at, profile) in controls.iter().enumerate() {
            let entry = member(held(&status, "profiles"), profile);
            let what = try_text!("control ", profile)?;
            let runs = count(entry, "runs", &what)?;
            let replays = count(entry, "replays", &what)?;
            let suspects = count(entry, "suspects", &what)?;
            let faults = count(entry, "faults_delivered", &what)?;
            let missed = count(entry, "missed", &what)?;
            let refused = |detail: String| Err(Verdict::new(INVALID, detail));
            if runs < need {
                return refused(formatted(format_args!(
                    "minimum unmet: {profile} has {runs} runs, and the row requires {need}"
                ))?);
            }
            if replays == 0 {
                let tail = "so no run of it was shown to replay in a fresh process";
                return refused(formatted(format_args!("{profile} has no replay, {tail}"))?);
            }
            let keys = object(member(entry, "suspect_keys")).filter(|keys| !keys.is_empty());
            if suspects > 0 || keys.is_some() {
                let key = keys.and_then(|keys| keys.iter().map(|(key, _)| key).min());
                let first = listed(key)?;
                let head = formatted(format_args!("{profile} lists {suspects} suspects: "))?;
                return Err(Verdict::new(
                    INVALID,
                    try_cut(&try_text!(head, first)?, 300)?,
                ));
            }
            if missed > 0 {
                let tail = "so a check let its planted defect through";
                return refused(formatted(format_args!(
                    "{profile} missed {missed} runs, {tail}"
                ))?);
            }
            if faults == 0 {
                let tail = "so the row's injection oracle saw no fault";
                return refused(formatted(format_args!(
                    "{profile} delivered no link fault, {tail}"
                ))?);
            }
            let separator = if at == 0 { "" } else { "; " };
            write(
                &mut parts,
                format_args!(
                    "{separator}{profile} {runs} runs of {need} required, {replays} replays, {faults} link faults"
                ),
            )?;
        }
        records::alarmed(&status)?;
        let mut detail = Text::from(parts);
        if !evidence.live() {
            let build = try_named(evidence.field("system_build")?)?;
            let defect = evidence.try_defect()?;
            detail = try_text!(detail, "; control ", defect, " on build ", build)?;
        }
        Ok((HELD, detail))
    }
}

#[cfg(test)]
#[path = "validity_tests.rs"]
mod tests;
