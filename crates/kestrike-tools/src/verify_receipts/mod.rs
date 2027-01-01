//! Judge each CI job by the `result` member of its entry in a JSON object keyed by job name.
//! The caller supplies the arguments after the tool name, the bytes of `RESULTS` (or `None`
//! for an unset variable), and the two output streams. The caller handles startup failures
//! before submitting those inputs.

#[cfg(target_os = "linux")]
mod admit;
#[cfg(target_os = "linux")]
mod aggregate;
#[cfg(target_os = "linux")]
mod aggregate_command;
mod arguments;
#[cfg(target_os = "linux")]
mod barrier;
#[cfg(target_os = "linux")]
mod catalog;
#[cfg(target_os = "linux")]
mod census;
#[cfg(target_os = "linux")]
mod checker;
#[cfg(target_os = "linux")]
mod children;
#[cfg(target_os = "linux")]
mod command;
mod completion;
#[cfg(target_os = "linux")]
mod contained;
mod contract;
mod controls;
#[cfg(target_os = "linux")]
mod credit;
#[cfg(target_os = "linux")]
mod domains;
mod entry;
#[cfg(target_os = "linux")]
mod envelope;
mod evidence;
mod fault;
mod fuzz;
mod gate;
mod histories;
#[cfg(target_os = "linux")]
mod ingest;
mod intake;
mod items;
mod lane;
#[cfg(target_os = "linux")]
mod lane_end;
#[cfg(target_os = "linux")]
mod lane_evidence;
mod lane_listings;
#[cfg(target_os = "linux")]
mod models;
mod module_walk;
#[cfg(target_os = "linux")]
mod peak;
#[cfg(target_os = "linux")]
mod placement;
#[cfg(target_os = "linux")]
mod pointer;
#[cfg(target_os = "linux")]
mod pointer_frozen;
#[cfg(target_os = "linux")]
mod pointer_items;
#[cfg(target_os = "linux")]
mod pointer_ledgers;
#[cfg(target_os = "linux")]
mod pointer_links;
#[cfg(target_os = "linux")]
mod pointer_sides;
#[cfg(target_os = "linux")]
mod pointer_standing;
mod policy;
#[cfg(target_os = "linux")]
mod quint_cases;
#[cfg(target_os = "linux")]
mod quint_declaration;
mod ratchet;
#[cfg(target_os = "linux")]
mod receipt;
mod records;
mod register;
mod regression;
#[cfg(target_os = "linux")]
mod rejudge;
mod report;
mod results;
mod rooting;
#[cfg(target_os = "linux")]
mod row;
#[cfg(target_os = "linux")]
mod row_copy;
#[cfg(target_os = "linux")]
mod row_long_run;
#[cfg(target_os = "linux")]
mod row_loom;
#[cfg(target_os = "linux")]
mod row_quint;
#[cfg(target_os = "linux")]
mod row_receipt;
#[cfg(target_os = "linux")]
mod row_search_nightly;
#[cfg(target_os = "linux")]
mod row_tlc;
#[cfg(target_os = "linux")]
mod row_workspace;
mod rows;
#[cfg(target_os = "linux")]
mod saved;
mod shapes;
mod shared;
mod source;
#[cfg(target_os = "linux")]
mod starts;
#[cfg(target_os = "linux")]
mod terminations;
mod unheld;
mod values;
mod views;
pub(crate) mod walk;
mod witnesses;
mod workspace;
mod world_rules;

#[cfg(target_os = "linux")]
pub use aggregate::{AGGREGATE, Children, Entry, Held, Report, Verdict, aggregate};
#[cfg(target_os = "linux")]
pub use barrier::{Callers, barrier_judgment, barrier_receipt, callers_gaps};
#[cfg(target_os = "linux")]
pub use checker::{
    CHECKERS, Checker, CheckerJudges, Derived, PROFILED, Run, TAG_COMPARE, checker_declaration,
    checker_inputs, derive_checker_receipt, kani_declaration,
};
#[cfg(target_os = "linux")]
pub use children::{JUDGE, READ, Started, is_child, serve_child};
#[cfg(target_os = "linux")]
pub use command::child;
pub use completion::Completion;
#[cfg(target_os = "linux")]
pub use contained::{child_document, child_value, ran_past, returned_more};
#[cfg(target_os = "linux")]
pub use contract::contract_command;
pub use contract::{
    Base, Change, Compared, UNCOMPARED, base_contract, contract_judgment, names_record,
};
pub use controls::{control_gaps, control_runs};
#[cfg(target_os = "linux")]
pub use credit::{
    CasesGap, CheckerAnswers, Lane, Refused, Workspace, blocked_lines, credit, credited_modules,
};
#[cfg(target_os = "linux")]
pub use domains::{Domain, LaneKey, lane_domains};
pub use entry::{run, serve};
#[cfg(target_os = "linux")]
pub use envelope::{
    Enveloped, basis_gaps, console_gaps, envelope_gaps, enveloped_fields, guest_gaps, lineage_gaps,
    namespace_ids, qualification_gaps, required_controls,
};
pub(crate) use evidence::open_named;
pub use fault::Fault;
pub use fuzz::fuzz_completion;
pub use histories::history_names;
#[cfg(target_os = "linux")]
pub use ingest::{Artifact, Reading, ingest};
pub use intake::{Lookups, intake_judgment};
pub use items::{Item, Items, Kind};
pub use lane::{
    Arch, LaneRoot, ScopeViews, WITNESS_SCOPES, attributes_hold, cfg_holds, no_scope, unweighed,
};
#[cfg(target_os = "linux")]
pub use lane_evidence::lane_evidence;
pub use lane_listings::{LaneJudge, libtest_roots};
pub use module_walk::{CFG_ATOMS, ModuleWalk, Read, WALK_NAMES, Walked, cfg_met};
#[cfg(target_os = "linux")]
pub use peak::{peak_gap, run_gap};
#[cfg(target_os = "linux")]
pub(crate) use pointer_sides::{Departure, Stands, departure};
pub use policy::PENDING_JOBS;
pub use ratchet::ratchet_judgment;
#[cfg(target_os = "linux")]
pub(crate) use receipt::COMMIT_RECORD;
#[cfg(target_os = "linux")]
pub use receipt::{LaneRun, build_receipt, ci_of, declared_lanes, selection_args};
pub use records::unlisted;
#[cfg(target_os = "linux")]
pub(crate) use register::{
    DESCRIPTORS, Unreopened, on_procfs, open_at, open_followed, reopened, reopened_within,
};
pub use register::{Files, REGISTER_BYTES, Sink, register_rows};
pub use regression::Regressions;
#[cfg(target_os = "linux")]
pub use rejudge::{Expectation, LaneJudges, recredit};
pub use report::Refusal;
pub use rows::{
    Target, cause_gaps, cited_sources, covered_ids, disagreement_gaps, exclusion_gaps,
    regression_target, repeats, repo_file, repo_relative, site_gaps, tally_gaps,
};
#[cfg(target_os = "linux")]
pub use saved::{open_evidence, receipt_report, save_receipt};
pub use shapes::{Expected, ID_CHARS, check_shape, identity_gap, receipt_shape_gap};
pub use shared::{
    Crash, Link, PINS_BYTES, PINS_LINES, QUOTED, READ_DEPTH, READ_LIMIT, Unread, bounded_read, cut,
    cut_note, dict_of, nonblank, open_nowait, pin_lines, positive, read_json, same_json,
};
pub use source::{Source, bounded_text, crate_source};
#[cfg(target_os = "linux")]
pub use starts::{Ended, Limit, REJUDGE, SLACK, Starts, Variable};
pub use unheld::{
    LANE_SCRIPT, MOUNT_CASE, case_lines, listed_cases, passed_once, repeated, stands_once,
};
pub use views::{Views, rust_views};
pub use witnesses::{LibtestRoot, compiled_ignores, libtest_root, witness_sources};
pub use workspace::{GATE, Job, bound_bytes, contract_passed, raw_gaps, structure_gaps};
pub use world_rules::rule_texts;

#[cfg(all(test, target_os = "linux"))]
mod catalog_tests;
#[cfg(all(test, target_os = "linux"))]
mod census_tests;
#[cfg(all(test, target_os = "linux"))]
mod checker_inputs_tests;
#[cfg(all(test, target_os = "linux"))]
mod checker_tests;
#[cfg(all(test, target_os = "linux"))]
mod contract_tests;
#[cfg(test)]
mod controls_tests;
#[cfg(all(test, target_os = "linux"))]
mod credit_tests;
#[cfg(test)]
mod delivery_tests;
#[cfg(test)]
mod entry_tests;
#[cfg(all(test, target_os = "linux"))]
mod envelope_tests;
#[cfg(test)]
mod evidence_tests;
#[cfg(test)]
mod fault_tests;
#[cfg(test)]
mod fuzz_tests;
#[cfg(test)]
mod histories_tests;
#[cfg(test)]
mod intake_tests;
#[cfg(test)]
mod items_tests;
#[cfg(test)]
mod lane_listings_tests;
#[cfg(all(test, target_os = "linux"))]
mod lane_tests;
#[cfg(all(test, target_os = "linux"))]
mod models_tests;
#[cfg(test)]
mod module_walk_tests;
#[cfg(test)]
mod parsed_tree_tests;
#[cfg(all(test, target_os = "linux"))]
mod peak_tests;
#[cfg(all(test, target_os = "linux"))]
mod pointer_sides_tests;
#[cfg(all(test, target_os = "linux"))]
mod pointer_tests;
#[cfg(test)]
mod policy_tests;
#[cfg(all(test, target_os = "linux"))]
mod quint_cases_tests;
#[cfg(test)]
mod ratchet_tests;
#[cfg(test)]
mod register_tests;
#[cfg(test)]
mod regression_tests;
#[cfg(all(test, target_os = "linux"))]
mod replay_tests;
#[cfg(all(test, target_os = "linux"))]
mod row_copy_tests;
#[cfg(all(test, target_os = "linux"))]
mod row_receipt_tests;
#[cfg(test)]
mod rows_tests;
#[cfg(test)]
mod shapes_tests;
#[cfg(test)]
mod shared_tests;
#[cfg(test)]
mod source_tests;
#[cfg(all(test, target_os = "linux"))]
mod starts_tests;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod views_tests;
#[cfg(test)]
mod witnesses_tests;
#[cfg(test)]
mod workspace_tests;
