//! The Kani subject list, `verification/kani/subjects.json`, keys every harness file of the
//! checkout and references only tracked files.
//!
//! [`rule`] checks the list text against the harness and tracked files, parses Git's index
//! listing, scans file text for harnesses, and compares check results with
//! `faults_recorded.json`. [`checkout`] reads those inputs from a tree and compiles on Linux
//! alone, so on another target only the cases of [`rule`] run. Every `.rs` file of this
//! directory falls within the census, so the source keeps the proof attribute and its path in
//! fragments. For row requirements, see "The Kani subject list" in `docs/agents/ci.md`.

#[cfg(target_os = "linux")]
mod checkout;
mod rule;
