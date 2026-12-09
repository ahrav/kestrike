#![cfg(target_os = "linux")]
//! Replays of the chaos library entries on recorded documents. Each `*_recorded.json` of this
//! directory holds a corpus of inputs with the output, exit code and written files of the Python
//! script that ran on it; the cases run `chaos_contract::entry::run`, `chaos_judges::core::judge`,
//! `chaos_harness::reach::probe` and `chaos_harness::run::run_scenario` on the same inputs and
//! compare. `command` starts the built tools through the launcher on the rows of the command files,
//! and `terminal` starts the validator's tool with standard output on a pseudoterminal of each
//! width its rows name. `contract_host` starts the validator's tool under the locale, on the chain
//! of links, on the nonblocking pipe and on the terminal that each of its rows names.
//! `contract_child` starts the validator's tool under an address space limit and under an ignored
//! SIGCHLD.
//! A case reads the checkout and writes under a scratch directory of its own.
//!
//! Each row holds a rule of a frozen script. A change that departs from such a rule by intent
//! retires the affected rows and records the reason for each retirement.

mod command;
mod contract;
mod contract_child;
mod contract_host;
mod harness;
mod judges;
mod provenance;
mod support;
mod terminal;
