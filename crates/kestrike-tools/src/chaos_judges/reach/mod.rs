//! The reach scenario sweeps cluster profiles under the supervisor's required-event table. Both judges
//! check sweep soundness. [`Reach`] checks the required-event invariant; [`Validity`] checks each run
//! of the scenario. Every verdict of either judge ends with [`shared::SCOPE`].

pub mod invariant;
pub mod shared;
#[cfg(test)]
pub(crate) mod sweep_support;
pub mod validity;

pub use invariant::Reach;
pub use validity::Validity;
