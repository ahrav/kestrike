//! This module grades one loaded GD-2 evidence directory and encodes its run record.
//!
//! [`judge`] grades the eleven rules of the rule table in order over one [`reading`] of the evidence,
//! takes the run status and the verdict from the first row of the verdict table that applies, and names
//! the evidence by its package digest, the catalog's [`package_digest`] and the seal. [`encode`] writes
//! the record with its keys sorted, one space of indent, every code point from U+0020 up as itself but
//! `"` and `\`, and a final newline. [`parse_input`] reads the catalog and the fault-injection profiles
//! as UTF-8 JSON with unique keys in each object.
//!
//! [`judge`] grades a rule `outside` where the package names the observation the rule needs outside its
//! world. Permission to grade a rule and evidence for its finding are two questions. The reach and the rule's
//! row decide the first: a met reach, and for a safety rule any reach, lets the evaluator give the result, and
//! under an unmet reach every other rule reads `unobserved` and its evaluator runs only to show a guardrail its
//! condition meets. [`ReadSupport`] decides the second ahead of every evaluator that runs, and no finding and
//! no guardrail is written that it does not support: a gap in the collections turns any result but a supported
//! finding into `unobserved`.
//!
//! The caller reads the catalog, the profiles and the evidence, and writes the record.

use std::collections::BTreeSet;
use std::fmt;

use super::constants::{KINDS, PACKAGE, WITNESS};
use super::evidence::Evidence;
use super::exact::shown;
use super::facts::{Facts, Observed, Reach, RuleResult, Word, reading, roles};
use super::order::time;
use super::package::{number, shards};
use super::refusal::{Refusal, said};
use super::schema::{checked_field, checked_list, checked_member, checked_object, checked_text};
use super::version_rules::{
    changes_hands_once, changes_hands_once_over, no_generation_change, no_generation_change_over,
    one_owner_per_tenure, one_owner_per_tenure_over, others_keep_owner, others_keep_owner_over,
    records_rel, takeover,
};
use super::window::{
    no_origin_before_hit, no_origin_before_hit_over, no_replacement_receipt, no_volume_created,
    origin_load, standby_again, withheld_excesses, witness_first_hit, witness_first_hit_over,
};
use crate::decimal::Decimal;
use crate::json::{
    Object, Surrogate, UniqueError, Value, indented_unescaped, parse_unique, text_sorted,
};
use crate::python::{hexdigest, iterated, less, repr, str_of, truthy};
use crate::text::Text;

/// The GD-2 text a rule judges: a hypothesis clause or a guardrail by its index, or the witness sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    Clause(usize),
    Guardrail(usize),
    Witness,
}

/// When a rule's evaluator runs under an unmet reach: never, always, or where the stop is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unmet {
    Never,
    Any,
    Shown,
}

/// `Span` selects the [`Policy`] by which [`graded`] places the start each collection of a rule must
/// cover. `Run` and `Drain` read the run window; `Baseline` and `Throughout` read from the earlier
/// start of the baseline and run windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Span {
    Run,
    Drain,
    Baseline,
    Throughout,
}

/// `Policy` is what a [`Span`] asks of the collections a rule reads: a window that starts at the
/// earlier start of the baseline and run windows (`two_windows`); the start of a shard's records for
/// every file (`throughout`); and, for a file of the rule's own, the clock error before the stop where that
/// precedes the window's start (`from_stop`).
struct Policy {
    two_windows: bool,
    throughout: bool,
    from_stop: bool,
}

impl Span {
    const fn policy(self) -> Policy {
        let (two_windows, throughout, from_stop) = match self {
            Self::Run => (false, false, false),
            Self::Drain => (false, false, true),
            Self::Baseline => (true, false, true),
            Self::Throughout => (true, true, false),
        };
        Policy {
            two_windows,
            throughout,
            from_stop,
        }
    }
}

/// `Evaluator` pairs a rule's grading with the span its collections must cover, so a replaced grading
/// brings its own span.
#[derive(Clone, Copy)]
pub(crate) struct Evaluator {
    grade: fn(&Observed<'_>, &Facts) -> RuleResult,
    span: Span,
}

impl Evaluator {
    pub(crate) const fn new(grade: fn(&Observed<'_>, &Facts) -> RuleResult, span: Span) -> Self {
        Self { grade, span }
    }
}

/// A finding that the collected evidence proves: its detail, and whether it meets the rule's guardrail. The two
/// stand or fall together, so a finding that the evidence does not prove leaves no guardrail behind.
struct SupportedFinding {
    detail: Vec<Text>,
    guardrail: bool,
}

impl SupportedFinding {
    /// `None` where `result` is no finding.
    fn of((word, detail, guardrail): RuleResult) -> Option<Self> {
        (word == Word::Disproven).then_some(Self { detail, guardrail })
    }
}

/// Where the collections a rule reads may lack rows its findings turn on: the files whose collection starts
/// behind the start the rule requires, and the shards whose reference is not read.
#[derive(Default)]
pub(super) struct Extent {
    late: BTreeSet<Text>,
    unread: BTreeSet<Text>,
}

impl Extent {
    pub(super) fn late(&self, rel: &Text) -> bool {
        self.late.contains(rel)
    }

    pub(super) fn unread(&self, shard: &Text) -> bool {
        self.unread.contains(shard)
    }
}

/// How a rule's findings over evidence with a gap are proved.
#[derive(Clone, Copy)]
enum Proof {
    /// The evaluator gives a finding only where the collections hold each row that could undo it, so each of
    /// its findings stands over any gap.
    Covered,
    /// The callback gives the findings that stay true whatever rows stand ahead of a collection's start, over the
    /// shards whose reference is read. It reads the evidence as the evaluator does where a collection ends early:
    /// with observation ending at the earliest such end.
    Over(fn(&Observed<'_>, &Facts, &Extent) -> RuleResult),
}

/// `Rule` is one row of the rule table.
#[derive(Clone, Copy)]
pub(crate) struct Rule {
    pub(crate) name: &'static str,
    said: Said,
    evaluator: Evaluator,
    proof: Proof,
    /// The collected files the rule reads; `records` stands for each shard's records.
    reads: &'static [&'static str],
    /// The index of the GD-2 guardrail the rule's condition can meet.
    guardrail: Option<usize>,
    /// The observation the rule needs, which a simulated world may lack.
    needs: Option<&'static str>,
    /// A safety rule's evaluator runs under any reach.
    safety: bool,
    unmet: Unmet,
    /// The rule's window can close before the run window's end.
    closes: bool,
    /// The callback returns the sentences that stand behind the gaps of an `unobserved` result, one for each
    /// finding of the collected rows that the rows a collection lacks can undo.
    withheld: Option<fn(&Observed<'_>, &Facts) -> Vec<Text>>,
}

impl Rule {
    #[cfg(test)]
    pub(crate) fn graded_by(self, evaluator: Evaluator) -> Self {
        Self {
            evaluator,
            proof: Proof::Covered,
            ..self
        }
    }

    pub(crate) fn grade(&self, seen: &Observed<'_>, facts: &Facts) -> RuleResult {
        (self.evaluator.grade)(seen, facts)
    }
}

const RECORDS: &[&str] = &["records"];

const fn rule(
    name: &'static str,
    said: Said,
    evaluator: Evaluator,
    proof: Proof,
    reads: &'static [&'static str],
) -> Rule {
    Rule {
        name,
        said,
        evaluator,
        reads,
        guardrail: None,
        needs: None,
        safety: false,
        unmet: Unmet::Never,
        closes: false,
        proof,
        withheld: None,
    }
}

pub(crate) const RULES: [Rule; 11] = [
    rule(
        "takeover",
        Said::Clause(0),
        Evaluator::new(takeover, Span::Run),
        // A met reach, under which alone the rule is graded, has each shard's records from the roles read on, and
        // the version the rule reads from is the entry of the roles mark.
        Proof::Over(|observed, facts, _| takeover(observed, facts)),
        RECORDS,
    ),
    Rule {
        guardrail: Some(3),
        unmet: Unmet::Any,
        ..rule(
            "others-keep-owner",
            Said::Clause(1),
            Evaluator::new(others_keep_owner, Span::Run),
            Proof::Over(others_keep_owner_over),
            RECORDS,
        )
    },
    Rule {
        guardrail: Some(1),
        needs: Some("provider"),
        safety: true,
        ..rule(
            "no-volume-created",
            Said::Clause(2),
            Evaluator::new(no_volume_created, Span::Run),
            Proof::Covered,
            &["provider.jsonl"],
        )
    },
    Rule {
        guardrail: Some(0),
        safety: true,
        ..rule(
            "no-generation-change",
            Said::Clause(2),
            Evaluator::new(no_generation_change, Span::Run),
            Proof::Over(no_generation_change_over),
            RECORDS,
        )
    },
    Rule {
        guardrail: Some(7),
        safety: true,
        ..rule(
            "one-owner-per-tenure",
            Said::Clause(2),
            Evaluator::new(one_owner_per_tenure, Span::Throughout),
            Proof::Over(one_owner_per_tenure_over),
            &["records", "activations.jsonl"],
        )
    },
    Rule {
        guardrail: Some(6),
        needs: Some("re-enrollment"),
        unmet: Unmet::Shown,
        closes: true,
        ..rule(
            "standby-again",
            Said::Clause(3),
            Evaluator::new(standby_again, Span::Drain),
            Proof::Covered,
            &["records", "blockers.jsonl"],
        )
    },
    Rule {
        guardrail: Some(5),
        needs: Some("origin"),
        unmet: Unmet::Any,
        withheld: Some(withheld_excesses),
        ..rule(
            "origin-load",
            Said::Clause(4),
            Evaluator::new(origin_load, Span::Baseline),
            Proof::Covered,
            &["origin.jsonl"],
        )
    },
    Rule {
        closes: true,
        ..rule(
            "witness-first-hit",
            Said::Witness,
            Evaluator::new(witness_first_hit, Span::Run),
            Proof::Over(witness_first_hit_over),
            &["records", "witness.jsonl"],
        )
    },
    Rule {
        needs: Some("origin"),
        closes: true,
        ..rule(
            "no-origin-before-hit",
            Said::Witness,
            Evaluator::new(no_origin_before_hit, Span::Run),
            Proof::Over(no_origin_before_hit_over),
            &["witness.jsonl", "origin.jsonl"],
        )
    },
    Rule {
        guardrail: Some(2),
        safety: true,
        ..rule(
            "no-replacement-receipt",
            Said::Guardrail(2),
            Evaluator::new(no_replacement_receipt, Span::Run),
            Proof::Covered,
            &["records/receipts.jsonl"],
        )
    },
    Rule {
        guardrail: Some(4),
        safety: true,
        ..rule(
            "changes-hands-once",
            Said::Guardrail(4),
            Evaluator::new(changes_hands_once, Span::Run),
            Proof::Over(changes_hands_once_over),
            RECORDS,
        )
    },
];

/// A rule's result word, its detail, and whether a supported finding meets its guardrail.
type Grade = (Outcome, Vec<Text>, bool);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Rule(Word),
    Outside,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Rule(word) => word.as_str(),
            Self::Outside => "outside",
        }
    }
}

const DISPROVEN: Outcome = Outcome::Rule(Word::Disproven);
const UNOBSERVED: Outcome = Outcome::Rule(Word::Unobserved);

/// `Low` is the start a collection must cover from. A gap's sentence writes a `Stated` start as the
/// evidence writes the number and a `Computed` start through [`shown`].
#[derive(Clone)]
enum Low<'v> {
    Stated(&'v Value),
    Computed(Decimal),
}

impl<'v> Low<'v> {
    /// Equal starts retain `stated` so `Low::written` preserves the evidence's spelling.
    fn earliest(stated: &'v Value, computed: Decimal) -> Self {
        if computed < number(stated) {
            Self::Computed(computed)
        } else {
            Self::Stated(stated)
        }
    }

    fn exact(&self) -> Decimal {
        match self {
            Self::Stated(value) => number(value),
            Self::Computed(decimal) => decimal.clone(),
        }
    }

    fn written(&self) -> Text {
        match self {
            Self::Stated(value) => str_of(value),
            Self::Computed(decimal) => Text::from(shown(decimal)),
        }
    }
}

fn earlier<'v>(first: &'v Value, second: &'v Value) -> &'v Value {
    if number(second) < number(first) {
        second
    } else {
        first
    }
}

/// What the evidence supports of one rule. `gaps` holds the reasons for which it falls short of what the rule
/// reads, and is empty where it covers that whole.
struct ReadSupport<'a> {
    gaps: Vec<Text>,
    extent: Extent,
    /// The evidence as it stands where observation ends at the earliest end of a collection, or where the
    /// target is not read stopped to the end of observation; `None` where neither holds. The rows stay cut at
    /// the end of observation itself.
    cut: Option<Observed<'a>>,
}

impl<'a> ReadSupport<'a> {
    /// `seen` and `facts` come from one reading.
    ///
    /// Each collection the rule reads requires coverage from its required start through the end of observation.
    /// A shard's records, and every file under a `throughout` [`Policy`], start at the earliest of the window's
    /// start, the roles read and [`Facts::mark`] less the clock error. Any other file starts at the window's
    /// start, or, under a `from_stop` policy and for a `Said::Witness` rule, at the stop less the clock error
    /// where a stop is reported and that is earlier. A read that falls short of the required coverage is a gap.
    /// A restoration at the observation end also counts as a gap when `rule.closes` is false, and so does each
    /// sentence of [`Facts::unread_reference`] for a rule that reads the records.
    fn for_rule(seen: &Observed<'a>, facts: &Facts, rule: &Rule) -> Self {
        let p = seen.package();
        let policy = rule.evaluator.span.policy();
        let run_start = checked_field(checked_member(p, "run"), "start");
        let start = if policy.two_windows {
            let baseline_start = checked_field(checked_member(p, "baseline"), "start");
            earlier(baseline_start, run_start)
        } else {
            run_start
        };
        let read = checked_field(roles(seen.evidence()), "time");
        // A version or an activation stamped within the clock error before the reference's stamp can follow
        // the reference.
        let ahead = &number(facts.mark()) - facts.error();
        let since = Low::earliest(earlier(start, read), ahead);
        // The witness rules, origin-load and standby-again read each row of their own files stamped from the
        // clock error before the stop on.
        let from_stop = policy.from_stop || rule.said == Said::Witness;
        let own = match facts.stop().filter(|_| from_stop) {
            Some(stop) => Low::earliest(start, &number(stop) - facts.error()),
            None => Low::Stated(start),
        };
        let mut rels: Vec<(Text, Low<'_>)> = Vec::new();
        for name in rule.reads {
            if *name == "records" {
                rels.extend(shards(p).map(|shard| (records_rel(shard), since.clone())));
            } else if policy.throughout {
                rels.push((Text::from(*name), since.clone()));
            } else {
                rels.push((Text::from(*name), own.clone()));
            }
        }
        let coverage = checked_object(seen.file("coverage.json").expect("the layout requires it"));
        let (end, short) = (seen.end(), seen.short());
        let (mut gaps, mut extent) = (Vec::new(), Extent::default());
        for (rel, low) in &rels {
            let covered = coverage
                .get_text(rel)
                .expect("the layout covers each collected file");
            let (from, to) = (checked_field(covered, "from"), checked_field(covered, "to"));
            let late = number(from) > low.exact();
            if late {
                extent.late.insert(rel.clone());
            }
            if late || short.get_text(rel).is_some() {
                gaps.push(said!(
                    "the collection of ",
                    rel,
                    " spans [",
                    str_of(from),
                    ", ",
                    str_of(to),
                    "], short of [",
                    low.written(),
                    ", ",
                    shown(end),
                    ")"
                ));
            }
        }
        if seen.restored() && !rule.closes {
            gaps.push(said!("observation ends on the restoration at ", shown(end)));
        }
        let unwatched = if seen.restored() || rule.closes {
            None
        } else {
            unwatched(seen, facts)
        };
        let blind = unwatched.is_some();
        gaps.extend(unwatched);
        if rule.reads.contains(&"records") {
            // Behind a read ahead of the stop the reference is the entry of the roles mark itself. A shard's
            // records can then leave open whether a further version follows the read, which undoes no finding.
            let at_the_stop = facts
                .stop()
                .is_some_and(|stop| number(read) >= number(stop));
            for shard in shards(p) {
                if let Some(reason) = facts.unread_reference(seen, shard) {
                    gaps.push(reason);
                    if at_the_stop {
                        extent.unread.insert(shard.clone());
                    }
                }
            }
        }
        let earliest = rels
            .iter()
            .filter_map(|(rel, _)| short.get_text(rel))
            .map(number)
            .min();
        let cut = earliest
            .or_else(|| blind.then(|| seen.end().clone()))
            .map(|end| seen.ending_at(end));
        Self { gaps, extent, cut }
    }

    /// The result of the rule's evaluator, and the finding that the evidence supports, if one stands.
    fn evaluated(
        &self,
        seen: &Observed<'_>,
        facts: &Facts,
        rule: &Rule,
    ) -> (RuleResult, Option<SupportedFinding>) {
        let (seen, over) = match rule.proof {
            Proof::Over(over) if !self.gaps.is_empty() => {
                (self.cut.as_ref().unwrap_or(seen), Some(over))
            }
            _ => (seen, None),
        };
        let result = rule.grade(seen, facts);
        let supported = over.map_or_else(|| result.clone(), |over| over(seen, facts, &self.extent));
        (result, SupportedFinding::of(supported))
    }

    /// The detail of a rule that the gaps leave unobserved.
    fn reasons(self, seen: &Observed<'_>, facts: &Facts, rule: &Rule) -> Vec<Text> {
        let mut reasons = self.gaps;
        reasons.extend(
            rule.withheld
                .map_or_else(Vec::new, |withheld| withheld(seen, facts)),
        );
        reasons
    }
}

/// `seen` and `facts` come from one reading.
///
/// After the `outside` check, `graded` evaluates a safety rule under any reach and every other rule under a met
/// reach. A supported finding disproves the rule and brings its own guardrail decision. With none, a gap leaves
/// the rule `unobserved` with the gaps as its detail and the sentences of `rule.withheld` behind them, and
/// over evidence with no gap the evaluator's result stands.
///
/// Under an unmet reach every other rule reads `unobserved`, and its evaluator runs for [`Unmet::Any`], or for
/// [`Unmet::Shown`] under a shown stop, for its guardrail alone. A supported finding that meets the guardrail
/// adds its detail. Where none does, and the evaluator meets the guardrail or leaves the rule undecided, the gaps
/// add theirs.
fn graded(seen: &Observed<'_>, facts: &Facts, rule: &Rule, reach: &Reach) -> Grade {
    let outside = checked_object(checked_member(seen.package(), "outside"));
    if let Some((needs, reason)) = rule
        .needs
        .and_then(|needs| Some((needs, outside.get(needs)?)))
    {
        let detail = said!(
            "the package names ",
            needs,
            " outside its world: ",
            str_of(reason)
        );
        return (Outcome::Outside, vec![detail], false);
    }
    let judged = rule.safety || reach.unmet().is_empty();
    let runs = match rule.unmet {
        Unmet::Never => false,
        Unmet::Any => true,
        Unmet::Shown => reach.shown(),
    };
    let mut detail = vec![said!(
        "the reach oracle is unmet, so the phase grades none of its clauses"
    )];
    if !judged && !runs {
        return (UNOBSERVED, detail, false);
    }
    let support = ReadSupport::for_rule(seen, facts, rule);
    let ((word, evaluated, met), finding) = support.evaluated(seen, facts, rule);
    match finding {
        Some(finding) if judged => (DISPROVEN, finding.detail, finding.guardrail),
        None if judged && support.gaps.is_empty() => (Outcome::Rule(word), evaluated, false),
        None if judged => (UNOBSERVED, support.reasons(seen, facts, rule), false),
        Some(finding) if finding.guardrail => {
            detail.extend(finding.detail);
            (UNOBSERVED, detail, true)
        }
        _ => {
            if met || word == Word::Unobserved {
                detail.extend(support.reasons(seen, facts, rule));
            }
            (UNOBSERVED, detail, false)
        }
    }
}

/// For a staging day with a recorded stop, the watch mark covers the end of observation when its
/// last target read, adjusted for clock error, reaches that end.
fn unwatched(seen: &Observed<'_>, facts: &Facts) -> Option<Text> {
    let end = seen.end();
    let stopped = facts.stop().is_some_and(|stop| number(stop) < *end);
    if !(stopped && is(checked_member(seen.package(), "kind"), "staging")) {
        return None;
    }
    let Some(watch) = seen.file("injection/watch.json") else {
        return Some(said!(
            "no injection/watch.json reads the target stopped to the end of observation ",
            shown(end)
        ));
    };
    let to = checked_field(watch, "to");
    (&number(to) - facts.error() < *end).then(|| {
        said!(
            "injection/watch.json reads the target stopped to ",
            str_of(to),
            ", which less the clock error ",
            shown(facts.error()),
            " is short of the end of observation ",
            shown(end)
        )
    })
}

struct Graded<'r> {
    rule: &'r Rule,
    word: Outcome,
    guardrail: Option<Text>,
    past: bool,
}

fn verdict_of(rules: &[Graded<'_>], unmet: bool, aborted: bool) -> (&'static str, &'static str) {
    if unmet {
        let kept = rules
            .iter()
            .any(|graded| graded.rule.safety && graded.word == DISPROVEN);
        return if kept {
            ("HALTED", "DISPROVEN")
        } else {
            ("FAILED_TO_INJECT", "INCONCLUSIVE")
        };
    }
    let status = if aborted { "HALTED" } else { "COMPLETED" };
    let reads = |word: Outcome| rules.iter().any(|graded| graded.word == word);
    let verdict = if reads(DISPROVEN) {
        "DISPROVEN"
    } else if reads(UNOBSERVED) || aborted {
        "INCONCLUSIVE"
    } else {
        "HELD"
    };
    (status, verdict)
}

fn summary(rules: &[Graded<'_>], simulation: bool) -> Text {
    let count = |word: Outcome| rules.iter().filter(|graded| graded.word == word).count();
    let mut line = said!("held on ", count(Outcome::Rule(Word::Held)), " rules");
    if simulation {
        line.push_text(&said!(", ", count(Outcome::Outside), " outside its world"));
    }
    for word in [DISPROVEN, UNOBSERVED] {
        let named: Vec<Text> = rules
            .iter()
            .filter(|graded| graded.word == word)
            .map(|graded| match &graded.guardrail {
                Some(guardrail) => said!(
                    graded.rule.name,
                    " (guardrail \"",
                    guardrail,
                    "\"",
                    if graded.past {
                        ", past its stop condition"
                    } else {
                        ""
                    },
                    ")"
                ),
                None => Text::from(graded.rule.name),
            })
            .collect();
        if !named.is_empty() {
            line.push_text(&said!("; ", word.as_str(), ": ", Text::join(", ", &named)));
        }
    }
    line
}

/// `judge` returns the run record of `evidence` under the decoded game-day catalog `catalog` and the
/// decoded fault-injection profiles `profiles`, as a JSON object.
///
/// # Errors
///
/// In order: each refusal of [`gd2_entry`](super::gd2_entry); each refusal of [`reading`]; and, once the
/// rules are graded, `the catalog or the fault-injection profiles lack a field the package digest reads:
/// <lookup>`, where `<lookup>` names the field [`package_digest`] reports as missing.
///
/// # Panics
///
/// `judge` propagates panics from [`reading`] and panics if the package's `kind` has no matching entry in
/// `KINDS`.
pub fn judge(evidence: &Evidence, catalog: &Value, profiles: &Value) -> Result<Value, Refusal> {
    judged_by(&RULES, evidence, catalog, profiles)
}

pub(crate) fn judged_by(
    rules: &[Rule],
    evidence: &Evidence,
    catalog: &Value,
    profiles: &Value,
) -> Result<Value, Refusal> {
    let gd2 = super::gd2_entry(catalog)?;
    let catalog = checked_object(catalog);
    let budgets = checked_object(checked_member(catalog, "budgets"));
    let read = reading(evidence, budgets)?;
    let (seen, facts, reach) = (read.observed(), read.facts(), read.reach());
    let p = evidence.package();
    let abort = evidence.file("injection/abort.json");
    let abort_guardrail = abort
        .filter(|mark| is(checked_field(mark, "cause"), "guardrail"))
        .map(|mark| checked_field(mark, "guardrail"));
    let guardrails = checked_list(checked_member(gd2, "guardrail"));
    let mut grades = Vec::new();
    let mut named = Object::new();
    for rule in rules {
        let (word, detail, met) = graded(seen, facts, rule, reach);
        let guardrail = met.then(|| {
            let at = rule
                .guardrail
                .expect("a rule that meets a guardrail names it");
            checked_text(&guardrails[at]).clone()
        });
        let stopped_for = matches!((abort_guardrail, &guardrail),
            (Some(Value::String(stopped)), Some(met)) if stopped == met);
        let past = guardrail.is_some() && !stopped_for;
        let mut entry = Object::new();
        entry.insert("result", Value::String(Text::from(word.as_str())));
        entry.insert("text", Value::String(rule_text(gd2, rule.said)));
        entry.insert(
            "guardrail",
            guardrail.clone().map_or(Value::Null, Value::String),
        );
        entry.insert("past_stop_condition", Value::Bool(past));
        entry.insert("detail", texts(detail));
        named.insert(rule.name, Value::Object(entry));
        grades.push(Graded {
            rule,
            word,
            guardrail,
            past,
        });
    }
    let unmet = reach.unmet();
    let (status, verdict) = verdict_of(&grades, !unmet.is_empty(), abort.is_some());
    let stop = evidence.file("injection/stop.json");
    let early = match (abort, stop) {
        (Some(abort), Some(stop)) => time(abort) < time(stop),
        _ => false,
    };
    let run_rule = checked_member(catalog, "run_rule");
    let digest = package_digest(gd2, run_rule, budgets, profiles).map_err(|gap| {
        Refusal::new(said!(
            "the catalog or the fault-injection profiles lack a field the package digest reads: ",
            gap.0
        ))
    })?;
    let kind = checked_member(p, "kind");
    let (_, mode) = KINDS
        .iter()
        .find(|(name, _)| is(kind, name))
        .expect("the package schema names a kind of KINDS");
    let mut result = summary(&grades, is(kind, "simulation"));
    if early {
        result.push_str("; the abort mark precedes the stop request");
    }
    let mut record = Object::new();
    record.insert("id", Value::String(Text::from(PACKAGE)));
    record.insert("mode", Value::String(Text::from(*mode)));
    for key in ["kind", "revision", "date"] {
        record.insert(key, checked_member(p, key).clone());
    }
    record.insert("run_status", Value::String(Text::from(status)));
    record.insert("verdict", Value::String(Text::from(verdict)));
    let package_sha256 = Text::from(evidence.package_sha256());
    record.insert("package_sha256", Value::String(package_sha256));
    record.insert("catalog_sha256", Value::String(Text::from(digest)));
    let mut reached = Object::new();
    reached.insert("met", Value::Bool(unmet.is_empty()));
    reached.insert("detail", texts(unmet.to_vec()));
    record.insert("reach", Value::Object(reached));
    let abort_member = abort.map_or(Value::Null, |mark| {
        let mut member = Object::new();
        member.insert("cause", checked_field(mark, "cause").clone());
        member.insert("guardrail", checked_field(mark, "guardrail").clone());
        member.insert("before_stop", Value::Bool(early));
        Value::Object(member)
    });
    record.insert("abort", abort_member);
    record.insert("rules", Value::Object(named));
    let mut used = Object::new();
    for (name, budget) in read.budgets() {
        let mut entry = Object::new();
        entry.insert("value", budget.value().cloned().unwrap_or(Value::Null));
        let source = budget
            .source()
            .map(|source| Value::String(Text::from(source)));
        entry.insert("source", source.unwrap_or(Value::Null));
        used.insert(*name, Value::Object(entry));
    }
    record.insert("budgets", Value::Object(used));
    let sealed = evidence
        .file("injection/collected.json")
        .expect("the layout requires the seal");
    let mut seal = Object::new();
    seal.insert("sha256", Value::String(Text::from(evidence.seal_sha256())));
    seal.insert("time", checked_field(sealed, "time").clone());
    record.insert("seal", Value::Object(seal));
    record.insert("result", Value::String(result));
    Ok(Value::Object(record))
}

fn is(value: &Value, text: &str) -> bool {
    matches!(value, Value::String(found) if *found == text)
}

fn texts(items: Vec<Text>) -> Value {
    Value::Array(items.into_iter().map(Value::String).collect())
}

fn rule_text(gd2: &Object, said: Said) -> Text {
    let at = |key: &str, i: usize| checked_list(checked_member(gd2, key))[i].clone();
    match said {
        Said::Clause(i) => checked_text(checked_field(&at("hypothesis", i), "clause")).clone(),
        Said::Guardrail(i) => checked_text(&at("guardrail", i)).clone(),
        Said::Witness => Text::from(WITNESS),
    }
}

/// `Unfound` reports a missing required member or an unexpected value type in [`package_digest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfound(Text);

impl fmt::Display for Unfound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Unfound {}

/// `package_digest` builds its input from four members: `entry` without its `judge` member,
/// `run_rule`, the member of `budgets` for each bound the entry's hypothesis names, and `profile`.
/// When [`truthy`] accepts the `profiles` row named by `injection.profile`, `profile` holds that row,
/// the `eligible_types` of its action, and the profiles' `production_timeout_io_us` and `bounds`;
/// otherwise `profile` holds the row, or null for a name the table lacks. Callers must pass an `entry`
/// that [`gd2_entry`](super::gd2_entry) or [`check_gameday_catalog`](crate::readiness::check_gameday_catalog) admitted.
///
/// The digest is the hexadecimal SHA-256 of the bytes of [`text_sorted`] of the object of those four
/// members.
///
/// # Errors
///
/// `package_digest` returns [`Unfound`] when a required member is missing or a value has an unexpected
/// type.
pub fn package_digest(
    entry: &Object,
    run_rule: &Value,
    budgets: &Object,
    profiles: &Value,
) -> Result<String, Unfound> {
    let hypothesis = member(entry, "hypothesis", "the entry")?;
    let clauses =
        iterated(hypothesis).ok_or_else(|| unfound("the entry's hypothesis is no list"))?;
    let (mut bounds, mut numbers) = (BTreeSet::new(), Vec::new());
    for clause in clauses.iter() {
        let Value::Object(clause) = clause else {
            return Err(unfound("a clause of the entry's hypothesis is no object"));
        };
        match member(clause, "bound", "a clause of the entry's hypothesis")? {
            Value::Null => {}
            Value::String(bound) => {
                bounds.insert(bound.clone());
            }
            Value::Array(_) | Value::Object(_) => {
                return Err(unfound(
                    "a bound of the entry's hypothesis is a list or an object",
                ));
            }
            bound => numbers.push(bound),
        }
    }
    if !numbers.is_empty() && !bounds.is_empty() {
        return Err(unfound(
            "the bounds of the entry's hypothesis mix texts and numbers",
        ));
    }
    let Value::Object(fis) = profiles else {
        return Err(unfound("the fault-injection profiles are no object"));
    };
    let Value::Object(table) = member(fis, "profiles", "the fault-injection profiles")? else {
        return Err(unfound("the profiles' table profiles is no object"));
    };
    let Value::Object(injection) = member(entry, "injection", "the entry")? else {
        return Err(unfound("the entry's injection is no object"));
    };
    let row = keyed(
        table,
        member(injection, "profile", "the entry's injection")?,
    )?;
    let profile = if truthy(&row) {
        let Value::Object(types) = member(fis, "eligible_types", "the fault-injection profiles")?
        else {
            return Err(unfound("the profiles' eligible_types is no object"));
        };
        let Value::Object(fields) = &row else {
            return Err(unfound("the profile's row is no object"));
        };
        let eligible = keyed(types, member(fields, "action", "the profile's row")?)?;
        let read = |key: &str| fis.get(key).cloned().unwrap_or(Value::Null);
        let mut profile = Object::new();
        profile.insert("row", row.clone());
        profile.insert("eligible_types", eligible);
        profile.insert("production_timeout_io_us", read("production_timeout_io_us"));
        profile.insert("bounds", read("bounds"));
        Value::Object(profile)
    } else {
        row
    };
    let least = numbers.iter().copied().reduce(|least, bound| {
        if less(bound, least) == Some(true) {
            bound
        } else {
            least
        }
    });
    if let Some(bound) = least {
        return Err(Unfound(said!(
            "the catalog's budgets hold no bound ",
            repr(bound)
        )));
    }
    let mut used = Object::new();
    for bound in &bounds {
        let budget = budgets
            .get_text(bound)
            .ok_or_else(|| Unfound(said!("the catalog's budgets hold no bound ", bound.repr())))?;
        used.insert(bound.clone(), budget.clone());
    }
    let mut document = Object::new();
    document.insert("entry", Value::Object(entry.without("judge")));
    document.insert("run_rule", run_rule.clone());
    document.insert("budgets", Value::Object(used));
    document.insert("profile", profile);
    Ok(hexdigest(text_sorted(&Value::Object(document)).as_bytes()))
}

fn unfound(words: &str) -> Unfound {
    Unfound(Text::from(words))
}

fn member<'v>(object: &'v Object, key: &str, what: &str) -> Result<&'v Value, Unfound> {
    object
        .get(key)
        .ok_or_else(|| Unfound(said!("no member ", key, " in ", what)))
}

fn keyed(table: &Object, key: &Value) -> Result<Value, Unfound> {
    match key {
        Value::String(key) => Ok(table.get_text(key).cloned().unwrap_or(Value::Null)),
        Value::Array(_) | Value::Object(_) => Err(Unfound(said!(
            "a list or an object names no member: ",
            repr(key)
        ))),
        _ => Ok(Value::Null),
    }
}

/// `InputRefusal` messages begin with [`parse_input`]'s `what` label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputRefusal(Text);

impl InputRefusal {
    pub fn message(&self) -> &Text {
        &self.0
    }
}

impl fmt::Display for InputRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for InputRefusal {}

/// `parse_input` decodes `data` as UTF-8 JSON with unique keys in each object.
///
/// # Errors
///
/// `parse_input` returns `<what> repeats an object key` when [`parse_unique`] reports a repeated key,
/// and `<what> is not JSON: <reason>` for bytes outside UTF-8 and for every other refusal of
/// [`parse_unique`].
pub fn parse_input(data: &[u8], what: &str) -> Result<Value, InputRefusal> {
    let text = std::str::from_utf8(data)
        .map_err(|error| InputRefusal(said!(what, " is not JSON: ", error.to_string())))?;
    parse_unique(text).map_err(|error| match error {
        UniqueError::Repeated(..) => InputRefusal(said!(what, " repeats an object key")),
        UniqueError::Syntax(error) => {
            InputRefusal(said!(what, " is not JSON: ", error.to_string()))
        }
    })
}

pub fn encode(record: &Value) -> Result<Vec<u8>, Surrogate> {
    let mut text = indented_unescaped(record, 1)?;
    text.push('\n');
    Ok(text.into_bytes())
}

#[cfg(test)]
#[path = "coverage_tests.rs"]
mod coverage_tests;

#[cfg(test)]
#[path = "edges_tests.rs"]
mod edges_tests;

#[cfg(test)]
#[path = "held_tests.rs"]
mod held_tests;

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "record_tests.rs"]
mod record_tests;

#[cfg(test)]
#[path = "recorded_tests.rs"]
mod recorded_tests;
