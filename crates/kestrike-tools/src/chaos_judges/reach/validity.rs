//! `Validity` returns `HELD` when [`sound`], `entries`, and `scenario_profiles` all succeed. The reach
//! invariant judges the sweep's reach verdict, so a sweep that carries `no_pass` or `unreached` stays
//! valid.

use crate::json::{Object, Text};
use crate::python::str_3_9 as named;

use super::super::core::values::{held, member};
use super::super::core::{Code, Evidence, Family, HELD, Section, Verdict, scenario_profiles};
use super::shared::{FRAMES, SCOPE, entries, reach_keys, sound};

/// `Validity` returns `HELD` on success and propagates the failing check's `Verdict` on error.
pub struct Validity;

impl Family for Validity {
    fn section(&self) -> Section {
        Section::Scenarios
    }

    fn footprint(&self) -> crate::chaos_judges::core::interpreter::Footprint {
        crate::chaos_judges::core::interpreter::REACH_VALIDITY
    }

    fn frames(&self) -> super::super::core::Frames {
        FRAMES
    }

    fn decide(
        &mut self,
        _: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        let sweep = sound(scenario, evidence)?;
        let entries = entries(&sweep.status)?;
        let mut parts = Vec::new();
        for profile in scenario_profiles(scenario)? {
            let entry = held(entries, &profile);
            let (runs, replays) = (
                named(member(entry, "runs")),
                named(member(entry, "replays")),
            );
            parts.push(format!("{profile} {runs} runs, {replays} replays"));
        }
        let keys = reach_keys(&sweep.status);
        let verdict = match keys.is_empty() {
            true => String::new(),
            false => format!(
                "; the sweep's reach verdict {} is the reach invariant's",
                keys.join(", ")
            ),
        };
        let (code, parts) = (sweep.code, parts.join("; "));
        let detail = format!("valid: campaign sweep exited {code}; {parts}{verdict}");
        Ok((HELD, Text::from(detail)))
    }

    fn scope(&self) -> Option<&'static str> {
        Some(SCOPE)
    }
}

#[cfg(test)]
#[path = "validity_tests.rs"]
mod tests;
