//! Cases that hold the committed runbooks and guides to their read roles, effects, gate states,
//! escalation parameters, `aws` profiles, index entries and the README's parameter list, with cases
//! that hold each rule of [`scans`] to texts written for it.

#![cfg(target_os = "linux")]

mod committed;
mod reported;
pub(crate) mod scans;
