//! A storage closes in bounded, resumable steps: it closes admission, runs the close service until a pass
//! clears, then finalizes until every extent is released.
//!
//! [`CloseOut::step`] gives one close-service or finalization call a fresh budget of [`CLOSE_STEP`] work
//! steps. A caller can publish between two steps. [`Storage::close_out`] steps to the end.
//!
//! A call that ends on its budget has moved cursors the storage keeps, and the next step resumes at them.
//! The exclusive borrow keeps every other caller from those cursors, so no pass starts over. Such a call is
//! progress when it spent at least half of its budget. One that left more than half unspent faces an action
//! that half a budget cannot pay, and the close ends there: [`CloseRefusal::Unpaid`] for the close service,
//! [`FinalizeError::BudgetExhausted`] for finalization.
//!
//! Each step that goes on either spent half a budget on the finite work of a pass or ended a whole pass of
//! the close service. A whole pass ends hindered when it names a blocker or meets a busy or poisoned gate.
//! The close ends refused at the [`CLOSE_PASSES`]-th hindered pass, with that pass's blockers.
//!
//! A refusal leaves the storage as the refusing call left it, with every mapping it still owns mapped.

use std::fmt;

use super::budget::WorkBudget;
use super::closing::{CloseBlockers, CloseError};
use super::finalize::{Finalization, FinalizeError};
use super::mapping::Mapping;
use super::os::Platform;
use super::owner::{Storage, mappings};

/// The budget of one step, in work steps.
pub const CLOSE_STEP: usize = 1 << 20;

/// The hindered pass of the close service that ends the close refused.
pub const CLOSE_PASSES: usize = 64;

/// Why the close stopped short of a drained storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseRefusal {
    /// The close service returned its error ahead of every observation.
    Service(CloseError),
    /// [`CLOSE_PASSES`] whole passes of the close service ended hindered; the blockers are the last pass's.
    Held(CloseBlockers),
    /// A call of the close service ended on its budget with more than half of it unspent.
    Unpaid,
    /// Finalization stopped short of drained: its inspection named blockers, or the kernel refused a release.
    Stopped(Finalization),
    /// Finalization returned its error ahead of a decision.
    Finalize(FinalizeError),
}

impl fmt::Display for CloseRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Service(error) => write!(f, "close service: {error:?}"),
            Self::Held(blockers) => write!(f, "close service: {blockers:?}"),
            Self::Unpaid => write!(
                f,
                "close service: a step's budget cannot pay the next action"
            ),
            Self::Stopped(outcome) => write!(f, "finalize: {outcome:?}"),
            Self::Finalize(error) => write!(f, "finalize: {error:?}"),
        }
    }
}

/// Where one storage's close stands between two steps.
#[derive(Debug)]
pub struct CloseOut {
    /// The budget of each step, in work steps.
    budget: usize,
    /// Whole passes of the close service that ended hindered.
    hindered: usize,
    /// A whole pass of the close service ended clear and unhindered, so each later step finalizes.
    clear: bool,
}

impl Default for CloseOut {
    fn default() -> Self {
        Self {
            budget: CLOSE_STEP,
            hindered: 0,
            clear: false,
        }
    }
}

#[cfg(test)]
impl CloseOut {
    pub(super) fn under(budget: usize) -> Self {
        Self {
            budget,
            ..Self::default()
        }
    }
}

impl CloseOut {
    /// One step of `storage`'s close: `Ok(true)` once every extent is released, `Ok(false)` while the close
    /// goes on.
    ///
    /// # Errors
    ///
    /// [`CloseRefusal`]; the storage keeps every mapping it still owns.
    pub fn step<P: Platform>(&mut self, storage: &mut Storage<P>) -> Result<bool, CloseRefusal> {
        let mut budget = WorkBudget::new(self.budget);
        let half = self.budget / 2;
        let spent_half = |budget: &WorkBudget| budget.remaining() <= half;
        if !self.clear {
            storage.close();
            let report = storage
                .close_service(&mut budget)
                .map_err(CloseRefusal::Service)?;
            if report.budget_exhausted {
                return match spent_half(&budget) {
                    true => Ok(false),
                    false => Err(CloseRefusal::Unpaid),
                };
            }
            self.clear = report.complete && report.blockers == CloseBlockers::default();
            if !self.clear {
                self.hindered += 1;
                if self.hindered >= CLOSE_PASSES {
                    return Err(CloseRefusal::Held(report.blockers));
                }
            }
            return Ok(false);
        }
        match storage.finalize(&mut budget) {
            Ok(Finalization::Drained) => Ok(true),
            Ok(Finalization::Closing(progress)) if progress.retained == 0 => Ok(false),
            Ok(outcome) => Err(CloseRefusal::Stopped(outcome)),
            Err(FinalizeError::BudgetExhausted) if spent_half(&budget) => Ok(false),
            Err(error) => Err(CloseRefusal::Finalize(error)),
        }
    }
}

impl<P: Platform> Storage<P> {
    /// Steps the storage's close to its end.
    ///
    /// # Errors
    ///
    /// [`CloseRefusal`]; the storage keeps every mapping it still owns.
    pub fn close_out(&mut self) -> Result<(), CloseRefusal> {
        let mut close = CloseOut::default();
        while !close.step(self)? {}
        Ok(())
    }

    pub fn mapped_bytes(&self) -> usize {
        let index = self.index.as_ref().map(|index| &index.mapping);
        mappings(&self.root, &self.pool, index)
            .filter(|mapping| mapping.is_owned() || mapping.retained().is_some())
            .map(Mapping::len)
            .sum()
    }
}
