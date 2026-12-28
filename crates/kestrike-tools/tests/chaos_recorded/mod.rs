#![cfg(target_os = "linux")]
//! Replays of the chaos library entries on recorded documents. Each `*_recorded.json` of this
//! directory holds a corpus of inputs with the output, exit code and written files of the Python
//! script that ran on it; the cases run `chaos_contract::entry::run`, `chaos_judges::core::judge`,
//! `chaos_harness::reach::probe` and `chaos_harness::run::run_scenario` on the same inputs and
//! compare. `command` starts the built tools through the launcher on the rows of the command files,
//! and `terminal` starts the validator's tool with standard output on a pseudoterminal of each
//! width its rows name. `whole` runs the harness's recorded whole runs through the built tool under a
//! delegated cgroup and through `chaos_harness::run::run_under` in a process of its own. `named`
//! names the judge tools in the tree of a validator's row whose `judges` member says `tools`.
//! `contract_host` starts the validator's tool under the locale, on the chain of links, on the
//! nonblocking pipe and on the terminal that each of its rows names.
//! `contract_child` starts the validator's tool under an address space limit and under an ignored
//! SIGCHLD.
//! `locale_host` starts the validator's tool, the harness, the probe and one judge under the
//! locales of its rows: three whose codecs in Python differ from the C library's tables, three
//! whose codesets Python reports as unknown encodings at its start, and those of the argument
//! rows.
//! `limits` starts the built judge tools under the address space limits of their recorded rows,
//! each moved by the size of the built image.
//! A case reads the checkout and writes under a scratch directory of its own.
//!
//! Each row holds a rule of a frozen script. A change that departs from such a rule by intent
//! retires the affected rows and records the reason for each retirement.
//!
//! One text of the validator departs from its script's by intent and retires no row, since no
//! rule changes with it: the detail of `probe-missing` names the command of the tool
//! `probe-fence`, where the script's names `scripts/probe_fence.py`, which the tree does not
//! hold. A row of `contract_recorded.json`, `contract_host_rows.json` or `locale_host_rows.json`
//! whose output holds that finding holds the validator's detail there, and where the row keeps
//! its output as a length and a SHA-256, those of the script's output with that detail. The
//! finding's code, the exit code and every other byte of such a row are the script's.

mod command;
mod contract;
mod contract_child;
mod contract_freeze;
mod contract_host;
mod harness;
mod judges;
mod limit_streams;
mod limits;
mod locale_host;
mod named;
mod panel_cases;
mod provenance;
mod roots;
mod stopper;
mod support;
mod terminal;
mod whole;
