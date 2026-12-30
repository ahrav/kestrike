//! The selector returns an input file's text, a `--list` listing's targets with their test names, and a
//! libtest run's summary counts and case names, or a refusal with its code and reason, and the reasons
//! the fleet catalog's run lines disagree with their row. It returns the ignore registry's rows by key,
//! the policy gaps of its `flaky-quarantine` rows on a given [`Day`], and the judgment of an `--ignored`
//! listing's tests against the rows, or an error: a refusal with its code and reason, or a fault with
//! its sentence. [`Pattern`] compiles a test inventory row's pattern and searches one output line with
//! it. [`form_problem`] gives the first reason the obligation catalog's text stands outside its form:
//! its records in the order of their ids, in the one layout of the crate's in-order writer.
//!
//! [`read`] reads one file, [`load_registry`] reads the registry's file through [`read`], and
//! [`load_inventory`] and [`read_committed`] read the inventory's, the registry's and the catalog's
//! files through [`read`].
//! [`run`] and [`serve`] read the checkout under the supplied root, standard input for `summaries`
//! without `--output`, the clock for a default `--today`, and, for `check`, the output of
//! `git ls-files`; [`judged_through`] reads the committed inventory, registry and catalog under the
//! supplied root and the clock for a default `--today`, and takes the texts of its three inputs, and of
//! each record under `--outcomes`, from its caller; [`read_stream`] reads one stream; [`custom_harnesses`], [`libtest_lane`] and
//! [`judge_rows`] read a crate's manifest under the supplied root, and [`harnesses_at`] the manifest it
//! is given; [`recorded`] and [`record_names`] list the directory they are given, and [`recorded`] reads
//! each record through its caller's `Inputs`. Each other function computes its result from its
//! arguments alone.
//! `check` uses the local date to evaluate policy gaps.

mod catalog_form;
mod check;
mod command;
mod day;
mod documents;
mod fleet_scenarios;
mod input;
mod inventory;
mod judges;
mod lane;
mod listing;
mod outcomes;
mod pattern;
mod registry;
mod report;
mod rows;
mod samples;
mod sections;
mod summaries;

pub use catalog_form::form_problem;
pub(crate) use check::{Keepers, Kept};
pub(crate) use check::{WRAPPER, wrapper_call, wrapper_definitions};
pub use command::{CATALOG, INVENTORY, REGISTRY, run, serve};
pub use day::Day;
pub use documents::judged_through;
pub use fleet_scenarios::judge_fleet_scenarios;
#[cfg(target_os = "linux")]
pub(crate) use input::read_within;
pub use input::{Inputs, READ_BYTES, read, read_bytes, read_stream};
#[cfg(any(target_os = "linux", test))]
pub(crate) use inventory::WORKSPACE;
pub use inventory::{
    Committed, FLEET_JUDGE_IDS, FUZZ_TARGETS, ISA_ARCHES, Lanes, TEST_KINDS, check_inventory,
    cited_tests, declare, load_inventory, qualified_lanes, read_committed,
};
#[cfg(target_os = "linux")]
pub(crate) use judges::share_of;
pub use judges::{
    MIRI_SELECTIONS, SCOPED, check_scoped_filter, judge_asan, judge_loom, judge_miri,
    judge_ordinary, judge_qualified, judge_run, judge_scoped, judge_sweep, loom_summaries,
};
pub use lane::{members_of, selection_of, unbuilt};
pub use listing::parse_listing;
pub use outcomes::{record_names, recorded};
pub use pattern::{
    GrammarRefusal, Group, MAX_COUNT, MAX_COUNT_DIGITS, MAX_NESTING, MAX_STEPS, Match, Pattern,
    StepsExceeded,
};
pub use registry::{
    CLASSES, Key, MAX_QUARANTINE_DAYS, MAX_REGISTRY_DEPTH, QUARANTINE_FIELDS, Registry, Row,
    judge_registry, load_registry, policy_gaps,
};
pub use report::{
    CREDITED, Identities, Identity, Listing, Reported, ZERO_SELECTION, count, identity_of,
};
pub use rows::{
    FLEET_CYCLE_RECONCILERS, FLEET_CYCLE_ROUNDS, FLEET_CYCLE_ZONES, FLEET_JUDGES,
    FLEET_LINK_ROUNDS, custom_harnesses, harnesses_at, judge_fleet_cycle_set, judge_fleet_cycles,
    judge_rows, libtest_lane, runs_custom_harness, test_outputs,
};
pub use summaries::{
    EXECUTION_MISMATCH, Error, INVENTORY_MISMATCH, Refusal, Summary, TOOL_FAILURE, executable_of,
    new_summary, parse_summaries, target_of,
};
pub(crate) use summaries::{Line, STARTED};

#[cfg(test)]
pub(crate) use fleet_scenarios::tests::head_inventory;
#[cfg(test)]
#[path = "lane_build_tests.rs"]
mod lane_build_tests;
#[cfg(test)]
#[path = "other_crate_tests.rs"]
pub(crate) mod other_crate_tests;
