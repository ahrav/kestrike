//! A test-only history oracle: plain-data history rows, the eight
//! obligations they are judged against, and verdicts that satisfy a gate
//! only as `Pass` with every declared obligation activated.
//! `preservation` judges a passing history's retained sets for the stronger
//! claim that every member was served or lies on a damaged unit.
//! `ownership` judges one volume's ownership steps, which are separate from the
//! history rows, and returns a pass or a `Restart` violation or a malformed
//! verdict; its verdicts pass through no ledger and activate no obligation.
//!
//! Expected values come from the oracle's own keys, labels, byte copies and
//! counts. The module imports only the standard library and its own
//! submodules, which `guard_tests` enforces. The guard admits one import
//! outside them: `use unicode_ident::{is_xid_continue, is_xid_start};` in
//! `guard_tests.rs`.

mod action;
mod attempt;
mod attempts;
mod bounds;
mod candidates;
mod checker;
mod clients;
mod command;
mod content;
mod continuation;
mod coverage;
mod custody;
mod delivery;
mod domain;
mod evidence;
mod history;
mod ids;
mod key_model;
mod ledger;
mod memo_hash;
mod obligation;
mod outcome;
pub(crate) mod ownership;
mod preservation;
mod recorder;
mod retention;
mod row;
mod rules;
mod script;
mod search;
mod tenure;
mod verdict;

crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod continuation_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod corrupted_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod custody_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod delivery_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod domain_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod drop_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod enumeration_tests;
}
}
}
}
mod golden;
pub(crate) mod guard_tests;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod history_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod obligation_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod ownership_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod qualified_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod reach_guard_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod recovery_tests;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod tenure_golden;
}
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod vocabulary_tests;
}
}
}
}

pub(crate) use self::action::ActionKind;
pub(crate) use self::attempt::{PutOutcome, Serial};
pub(crate) use self::bounds::{MAX_KEYS, SearchBudget};
pub(crate) use self::checker::{check, check_clients, check_within};
pub(crate) use self::clients::Acceptance;
pub(crate) use self::command::{BoundaryEvent, CommandEvidence, census};
pub(crate) use self::content::Geometry;
pub(crate) use self::continuation::{Continuation, Entry, LIMITS, Limits, Pending};
pub(crate) use self::custody::{Checkpoint, Custodian};
pub(crate) use self::evidence::{Decision, DurableFact, Hypothesis};
pub(crate) use self::golden::BOUNDARY as QUALIFIED_BOUNDARY;
pub(crate) use self::history::History;
pub(crate) use self::ids::{
    ClientId, ClockSample, CutId, Episode, Incarnation, KeyId, Label, OpId, Ordinal, Owner,
    ResourceKind, SessionId, Tenure, WideOp,
};
pub(crate) use self::obligation::{EvidenceLabel, OBLIGATIONS, Obligation};
pub(crate) use self::outcome::{Failure, LoadCause, NoInformation, Outcome, VisibilityCause};
pub(crate) use self::preservation::{NEVER_SERVED, Preserved, preserved};
pub(crate) use self::recorder::Recorder;
pub(crate) use self::row::{ReportKind, ReportState, Row};
pub(crate) use self::script::Script;
pub(crate) use self::verdict::{Inconclusive, Verdict, Violation};
