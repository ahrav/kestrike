//! The recovery ledger judges recovery claims from evidence rows within
//! each scope, a hypothesis or a qualified profile under one attached
//! identity: admission needs binding, payload, identity and ownership
//! facts, a recovered candidate found as a hit or an expiry needs
//! admission and no recovery-safe exclusion, a recovered expiry needs
//! portable expiry authority, and a recovered acquisition needs freshness,
//! portable expiry, serving authority and invalidation replay. A lookup's
//! cut is the latest restart in its scope that responded before the
//! lookup was invoked, and admission and every fact a recovered candidate
//! relies on were recorded before that cut.
//!
//! An admission of a mapping a recovery-safe exclusion already excluded
//! fails, so no later incarnation readmits it; exclusions are judged on
//! key and label. A qualified fact counts only when its profile is
//! qualified and its evidence observed that profile's boundary, its
//! incarnation is the one every qualified restart so far leaves writing,
//! counted across qualified scopes since the incarnation is the owner's,
//! and a fact for every predecessor command it names already counted in
//! that incarnation. A fact recorded after a lookup's cut adds nothing to
//! that lookup, and a fact that does not count adds nothing to any. An
//! exclusion binds from its record onward: an abstract one within its
//! hypothesis, and a qualified one in every qualified scope whether its
//! evidence counts or not, since it forbids rather than permits.
//!
//! [`judge_ledger`] alone says which fact rows count, and returns them, so a
//! judgment that rests on a fact asks it and repeats none of these rules.

use std::collections::{HashMap, HashSet};

use super::action::ActionKind;
use super::evidence::{DurableFact, Evidence, Qualified, Scope, fact};
use super::ids::{KeyId, Label, Ordinal};
use super::obligation::Obligation;
use super::outcome::Outcome;
use super::row::Row;
use super::verdict::{Activations, RuleText, Violation};

const ADMISSION: [DurableFact; 4] = [
    DurableFact::Binding,
    DurableFact::Payload,
    DurableFact::Identity,
    DurableFact::Ownership,
];
const ACQUISITION: [DurableFact; 4] = [
    DurableFact::Freshness,
    DurableFact::PortableExpiry,
    DurableFact::ServingAuthority,
    DurableFact::InvalidationReplayed,
];

#[derive(Debug, Default)]
struct Ledger {
    /// Each fact with the response ordinal that first recorded it.
    facts: HashMap<(KeyId, Label, DurableFact), Option<Ordinal>>,
    /// Each admitted mapping with the response ordinal that admitted it.
    admitted: HashMap<(KeyId, Label), Option<Ordinal>>,
    /// Every restart's response ordinal, in response order.
    restarts: Vec<Ordinal>,
    /// The incarnation and command of every qualified fact that counted.
    commands: HashSet<(u64, u32)>,
}

/// Whether evidence recorded at `recorded` was durable before `cut`.
fn before(recorded: Option<Ordinal>, cut: Option<Ordinal>) -> bool {
    match (recorded, cut) {
        (Some(recorded), Some(cut)) => recorded < cut,
        (_, None) => true,
        (None, Some(_)) => false,
    }
}

/// The mappings recovery-safe exclusions excluded.
type Excluded = HashSet<(KeyId, Label)>;

pub(super) const EXCLUSION_REVIVED: &str = "a recovery-safe exclusion was revived after restart";

const fn fail(row: &Row, rule: RuleText) -> Violation {
    Violation {
        obligation: Obligation::Restart,
        op: row.op,
        rule,
    }
}

impl Ledger {
    /// The latest restart that responded before `at`, or `None` before
    /// the first.
    fn cut(&self, at: Option<Ordinal>) -> Option<Ordinal> {
        let at = at?;
        self.restarts.iter().copied().rfind(|&restart| restart < at)
    }

    /// Records `row`'s fact at its first response.
    fn record(&mut self, row: &Row) {
        if let (Some(key), Some(label), Some(fact)) = (row.key(), row.label, row.fact) {
            self.facts
                .entry((key, label, fact))
                .or_insert(row.responded);
        }
    }

    /// Whether a qualified fact counts, `writer` being the owner incarnation
    /// every qualified restart so far leaves writing. Its command counts with it.
    fn qualified(&mut self, qualified: Qualified, writer: u64) -> bool {
        let counts = qualified.accepted()
            && qualified.incarnation == writer
            && qualified
                .predecessors
                .iter()
                .flatten()
                .all(|&command| self.commands.contains(&(writer, command)));
        if counts {
            self.commands.insert((writer, qualified.command));
        }
        counts
    }

    /// Whether a recovery-safe exclusion recorded so far excludes the
    /// mapping, in this scope or among the qualified `shared` ones.
    fn excluded(&self, key: KeyId, label: Label, shared: &Excluded) -> bool {
        shared.contains(&(key, label))
            || self.has(key, label, &[DurableFact::RecoveryExclusion], None)
    }

    /// Whether every fact in `facts` was recorded for the mapping before
    /// `cut`; `None` accepts facts recorded at any time.
    fn has(&self, key: KeyId, label: Label, facts: &[DurableFact], cut: Option<Ordinal>) -> bool {
        facts.iter().all(|&fact| {
            self.facts
                .get(&(key, label, fact))
                .is_some_and(|&recorded| before(recorded, cut))
        })
    }

    fn admit(&mut self, row: &Row, rows: &[&Row], shared: &Excluded) -> Result<(), Violation> {
        let (Some(key), Some(label)) = (row.key(), row.label) else {
            return Err(fail(row, rule!("admission has no key or label")));
        };
        if self.excluded(key, label, shared) {
            return Err(fail(row, rule!("a recovery-safe exclusion was readmitted")));
        }
        if !self.has(key, label, &ADMISSION, None) {
            let completed = rows.iter().any(|written| {
                written.kind == ActionKind::WriteCompleted
                    && written.key() == Some(key)
                    && written.label == Some(label)
            });
            let payload_only = ADMISSION
                .iter()
                .all(|&f| f == DurableFact::Payload || self.has(key, label, &[f], None));
            return Err(fail(
                row,
                if completed && payload_only {
                    rule!("a write completion was taken as durable payload evidence")
                } else {
                    rule!("admission lacked binding, payload, identity or ownership evidence")
                },
            ));
        }
        self.admitted.entry((key, label)).or_insert(row.responded);
        Ok(())
    }

    fn lookup(&self, row: &Row, shared: &Excluded) -> Result<(), Violation> {
        let Some(restarted) = self.cut(row.invoked) else {
            return Err(fail(row, rule!("recovered acquisition precedes restart")));
        };
        if !matches!(row.outcome, Some(Outcome::Hit | Outcome::Expired)) {
            return Ok(());
        }
        let (Some(key), Some(label)) = (row.acquired_key(), row.label) else {
            return Err(fail(
                row,
                rule!("recovered acquisition has no key or label"),
            ));
        };
        if self.excluded(key, label, shared) {
            return Err(fail(row, rule!(EXCLUSION_REVIVED)));
        }
        if !self
            .admitted
            .get(&(key, label))
            .is_some_and(|&admitted| before(admitted, Some(restarted)))
        {
            return Err(fail(
                row,
                rule!("a recovered candidate was found without admission"),
            ));
        }
        if row.outcome == Some(Outcome::Expired) {
            if !self.has(key, label, &[DurableFact::PortableExpiry], Some(restarted)) {
                return Err(fail(
                    row,
                    rule!("a recovered expiry without portable expiry authority"),
                ));
            }
            return Ok(());
        }
        if !self.has(key, label, &ACQUISITION, Some(restarted)) {
            return Err(fail(
                row,
                rule!(
                    "a recovered candidate was served without freshness, expiry, serving or replay authority"
                ),
            ));
        }
        Ok(())
    }
}

/// Judges each scope's ledger over `rows` and returns the fact rows that count, in
/// the order of their response ordinals.
pub(crate) fn judge_ledger<'r>(
    rows: &[&'r Row],
    activations: &mut Activations,
) -> Result<Vec<&'r Row>, Violation> {
    let mut ordered: Vec<(Scope, &Row)> = rows
        .iter()
        .filter_map(|&row| Some((row.evidence.scope()?, row)))
        .collect();
    ordered.sort_by_key(|(_, row)| row.responded);
    let mut ledgers: HashMap<Scope, Ledger> = HashMap::new();
    let mut qualified_exclusions = Excluded::new();
    let mut counted = Vec::new();
    let none = Excluded::new();
    let mut writer = 0;
    for (scope, row) in ordered {
        if row.kind != ActionKind::Lookup && !row.records_event() {
            continue;
        }
        let shared = match scope {
            Scope::Profile(..) => &qualified_exclusions,
            Scope::Hypothesis(_) => &none,
        };
        let ledger = ledgers.entry(scope).or_default();
        match row.kind {
            ActionKind::Persistence => {
                let counts = match row.evidence {
                    Evidence::Qualified(qualified) => {
                        if row.fact == Some(DurableFact::RecoveryExclusion) {
                            qualified_exclusions.extend(row.key().zip(row.label));
                        }
                        ledger.qualified(qualified, writer)
                    }
                    _ => fact(row).is_some(),
                };
                if counts {
                    ledger.record(row);
                    counted.push(row);
                }
            }
            ActionKind::Admission => ledger.admit(row, rows, shared)?,
            ActionKind::Restart => {
                ledger.restarts.extend(row.responded);
                writer += u64::from(matches!(scope, Scope::Profile(..)));
            }
            ActionKind::Lookup => {
                ledger.lookup(row, shared)?;
                if row
                    .outcome
                    .is_some_and(|outcome| outcome.carries_information())
                {
                    activations.activate(Obligation::Restart);
                }
            }
            ActionKind::Fill
            | ActionKind::Receive
            | ActionKind::WriteCompleted
            | ActionKind::Publish
            | ActionKind::Replace
            | ActionKind::Invalidate
            | ActionKind::Captured
            | ActionKind::Damaged
            | ActionKind::CutRecorded
            | ActionKind::Dropped
            | ActionKind::LoadRefused => {}
            _ => {
                return Err(fail(
                    row,
                    rule!("abstract action lacks declared recovery semantics"),
                ));
            }
        }
    }
    Ok(counted)
}
