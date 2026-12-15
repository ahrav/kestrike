//! The routing scans hold each alarm row of the committed catalog to the runbook index and the route
//! guides: every row is routed, a paging row reaches a procedure, a guide names its counter rows,
//! reads the journal first for the reconciler's store alarm, says what a row under the warm-up hold
//! does and marks a first read of a sealed field blocked.
//!
//! The cases over the tree read their expected words from the word table `routing` of the reader in
//! `crate::readiness_words`; the planted cases write their own texts. The six log-step rows of the
//! store runbook case are word rows of `routing`, and the reader's walking cases under
//! `readiness_words::` check those six rows.

#![cfg(target_os = "linux")]

mod controls;
mod planted;
mod planted_cells;
mod scans;
mod tree;
mod tree_controls;
