//! Admission uses one owner's planned budgets for all `config.owners` owners.

use std::path::Path;

use super::config::Config;
use super::plan::Plan;
use crate::bind::{Host, OwnerBudgets, OwnerPlace, Seating};
use crate::storage::CpuSet;

/// # Errors
///
/// `fits` returns the refusal's text when `config.state` fails to resolve or resolves to another directory than
/// `place.root`, and when [`Plan::of_owner`], [`Plan::backing`], [`OwnerBudgets::nameable`] or
/// [`OwnerBudgets::admits`] refuses.
pub fn fits(
    host: &Host,
    locks: &Path,
    config: &Config,
    place: &OwnerPlace<'_>,
    (recovery, standing): (CpuSet, u32),
) -> Result<(), String> {
    let state = config.state.display();
    let led = std::fs::canonicalize(&config.state);
    let led = led.map_err(|error| format!("the file's state {state}: {error}"))?;
    if led != place.root {
        let root = place.root.display();
        return Err(format!(
            "the file's state {state} is another directory than {root}, the root of this owner's drive"
        ));
    }
    let mut permitted: Vec<u32> = recovery.cpus().map(|cpu| cpu as u32).collect();
    permitted.push(standing);
    let drive = place.drive.nvme.as_ref();
    let plan = Plan::of_owner(config, recovery, drive, place.index);
    let plan = plan.map_err(|refused| refused.to_string())?;
    let seating = Seating {
        permitted: &permitted,
        standing,
        controller: drive.map(|drive| drive.bdf.as_str()),
        arena: plan.backing()?,
        checks: plan.body_checkers(),
        bind: &|_| Ok(None),
    };
    let own = config.owner(place.index);
    let own = own.ok_or_else(|| format!("the file names no owner {}", place.index))?;
    OwnerBudgets::nameable(locks, &own.state, plan.budgets())
        .and_then(|_| OwnerBudgets::admits(host, locks, config.owners, plan.budgets(), &seating))
        .map_err(|refused| refused.to_string())
}

#[cfg(test)]
#[path = "owners_fit_tests.rs"]
mod tests;
