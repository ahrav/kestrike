//! After [`sound`] accepts the sweep, `Validity` returns `HELD` if `entries` and `scenario_profiles`
//! succeed and `count` reads `runs` and `replays` for each profile. The sweep's `no_pass` and
//! `unreached`, the row's fault, its reach minimums and the covered-pass floor are the required-event
//! invariant's to judge, so a run that misses them stays valid.

use crate::json::{Object, Text};
use crate::text::text;

use super::super::core::values::{count, held};
use super::super::core::{Code, Evidence, Family, HELD, Section, Verdict, scenario_profiles};
use super::shared::{REACH_KEYS, SCOPE, entries, sound};

/// `Validity` returns `HELD` on success and propagates the failing check's `Verdict` on error.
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
        let sweep = sound(scenario, evidence)?;
        let entries = entries(&sweep.status)?;
        let mut parts = Vec::new();
        for profile in scenario_profiles(scenario)? {
            let (entry, what) = (held(entries, &profile), text!("profile ", profile));
            let (runs, replays) = (
                count(entry, "runs", &what)?,
                count(entry, "replays", &what)?,
            );
            parts.push(format!("{profile} {runs} runs, {replays} replays"));
        }
        let keys: Vec<&str> = REACH_KEYS
            .into_iter()
            .filter(|key| sweep.status.get(key).is_some())
            .collect();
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
