//! `Validity` returns `HELD` when [`sound`], `entries`, and `scenario_profiles` all succeed. The reach
//! invariant judges the sweep's reach verdict, so a sweep that carries `no_pass` or `unreached` stays
//! valid.

use super::super::ordering::storage::joined;
use crate::json::{Object, Text};
use crate::text::try_text;

use super::super::core::values::{held, member, try_named};
use super::super::core::{Code, Evidence, Family, HELD, Section, Verdict, scenario_profiles};
use super::shared::{FRAMES, SCOPE, entries, reach_keys, sound};

/// `Validity` returns `HELD` on success and propagates the failing check's `Verdict` on error.
pub struct Validity;

impl Family for Validity {
    fn section(&self) -> Section {
        Section::Scenarios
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
        let mut detail = try_text!("valid: campaign sweep exited ", sweep.code, "; ")?;
        for (at, profile) in scenario_profiles(scenario)?.into_iter().enumerate() {
            let entry = held(entries, &profile);
            let (runs, replays) = (
                try_named(member(entry, "runs"))?,
                try_named(member(entry, "replays"))?,
            );
            if at > 0 {
                detail.try_push_str("; ")?;
            }
            detail.try_push_str(&profile)?;
            detail.try_push_str(" ")?;
            detail.try_push_text(&runs)?;
            detail.try_push_str(" runs, ")?;
            detail.try_push_text(&replays)?;
            detail.try_push_str(" replays")?;
        }
        let keys = reach_keys(&sweep.status)?;
        if !keys.is_empty() {
            detail.try_push_str("; the sweep's reach verdict ")?;
            detail.try_push_str(&joined(", ", &keys)?)?;
            detail.try_push_str(" is the reach invariant's")?;
        }
        Ok((HELD, detail))
    }

    fn scope(&self) -> Option<&'static str> {
        Some(SCOPE)
    }
}

#[cfg(test)]
#[path = "validity_tests.rs"]
mod tests;
