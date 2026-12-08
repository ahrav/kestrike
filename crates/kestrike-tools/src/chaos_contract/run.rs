//! One run of a scenario read from its receipts: whether its receipts agree, whether each still
//! describes the ledger and the tree, and the run's verdict for its scenario.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::chaos_contract::Checker;
use crate::chaos_contract::reads::Refusal;
use crate::chaos_contract::values::{as_dict, as_list, digests, get, inside, names, text};
use crate::chaos_judges::core::{row_digest, stamp};
use crate::json::{Object, Text, Value};
use crate::python::{equal, repr, str_of};
use crate::text::text;

/// The seconds since the Unix epoch, rounded down.
pub type Clock = fn() -> i64;

pub fn system_clock() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
        Err(before) => {
            let before = before.duration();
            let whole = i64::try_from(before.as_secs()).unwrap_or(i64::MAX);
            if before.subsec_nanos() > 0 {
                whole.saturating_neg().saturating_sub(1)
            } else {
                whole.saturating_neg()
            }
        }
    }
}

/// `seconds` converts `time` to seconds since the Unix epoch; the caller has checked its form with
/// [`stamp`].
fn seconds(time: &str) -> i64 {
    let field =
        |range: std::ops::Range<usize>| -> i64 { time[range].parse().expect("padded digits") };
    let (year, month, day) = (field(0..4), field(5..7), field(8..10));
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = era * 146_097 + of_era_days - 719_468;
    days * 86_400 + field(11..13) * 3_600 + field(14..16) * 60 + field(17..19)
}

/// One run: the members its first receipt gives, and its receipts by the stem of their files, in the
/// order given.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub(super) id: Text,
    pub(super) receipts: Vec<(Text, Object)>,
    pub(super) usable: bool,
    pub(super) records: Text,
    pub(super) evidence: Value,
    pub(super) scenario: Value,
    pub(super) mode: Value,
    pub(super) defect: Value,
    pub(super) system_build: Value,
    pub(super) started: Value,
}

impl Run {
    pub fn id(&self) -> &Text {
        &self.id
    }

    pub fn usable(&self) -> bool {
        self.usable
    }

    pub fn receipt(&self, stem: &Text) -> Option<&Object> {
        self.receipts
            .iter()
            .find(|(name, _)| name == stem)
            .map(|(_, receipt)| receipt)
    }
}

const SHARED: [&str; 7] = [
    "scenario",
    "mode",
    "defect",
    "system_build",
    "harness",
    "evidence",
    "started",
];

fn is_string(value: &Value, wanted: &str) -> bool {
    matches!(value, Value::String(found) if *found == wanted)
}

impl Checker {
    /// `set_clock` replaces the source the validator's [`Checker::stamp`] reads.
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    /// `stamp` holds for a padded time at most 86,400 seconds ahead of the clock, read once at each call
    /// whose value passed the form.
    pub fn stamp(&self, value: &Value) -> bool {
        let Value::String(time) = value else {
            return false;
        };
        let Some(time) = time.to_str().filter(|_| stamp(value)) else {
            return false;
        };
        seconds(time) <= (self.clock)().saturating_add(86_400)
    }

    /// `run_of` builds the run `name` from its receipts and adds at most one finding of its receipts'
    /// agreement and form; a run that passes both is usable unless a receipt is stale.
    ///
    /// # Errors
    ///
    /// `run_of` stops and returns the first [`Refusal`] from [`Checker::stale`].
    pub fn run_of(&mut self, name: &Text, receipts: Vec<(Text, Object)>) -> Result<Run, Refusal> {
        let first = receipts
            .first()
            .map(|(_, receipt)| receipt.clone())
            .unwrap_or_default();
        let member = |key: &str| get(&first, key).clone();
        let mut run = Run {
            id: name.clone(),
            usable: true,
            records: Text::new(),
            evidence: member("evidence"),
            scenario: member("scenario"),
            mode: member("mode"),
            defect: member("defect"),
            system_build: member("system_build"),
            started: member("started"),
            receipts,
        };
        let mut problem = None;
        for (stem, receipt) in &run.receipts {
            let (row, run_id) = (get(receipt, "row"), get(receipt, "run_id"));
            if !equal(row, &Value::String(stem.clone()))
                || !equal(run_id, &Value::String(name.clone()))
            {
                problem = Some(text!(
                    "receipt ",
                    stem,
                    ".json names row ",
                    repr(row),
                    " of run ",
                    repr(run_id)
                ));
            } else if SHARED
                .iter()
                .any(|key| !equal(get(receipt, key), get(&first, key)))
            {
                problem = Some(text!(
                    "receipt ",
                    stem,
                    ".json disagrees with the run's other receipts on its scenario, mode, build, harness or evidence"
                ));
            }
        }
        let started = match &run.started {
            Value::String(started) => Some(started.clone()),
            _ => None,
        };
        let formed = one_of(&run.mode, &["live", "control"])
            && text(&run.scenario)
            && text(&run.system_build)
            && self.stamp(&run.started)
            && matches!(&run.defect, Value::String(defect) if !(is_string(&run.mode, "live") && !defect.is_empty()))
            && run.receipts.iter().all(|(_, receipt)| {
                let judged = get(receipt, "judged");
                self.stamp(judged)
                    && matches!((judged, &started), (Value::String(judged), Some(started)) if judged >= started)
            });
        let evidence = as_dict(&run.evidence);
        let digested = run.receipts.iter().all(|(_, receipt)| {
            ["judge", "harness", "evidence"]
                .iter()
                .all(|kind| digests(get(receipt, kind)))
        }) && evidence.get("run.json").is_some()
            && (evidence.len() >= 2
                || run
                    .receipts
                    .iter()
                    .all(|(_, receipt)| is_string(get(receipt, "outcome"), "incomplete")));
        if run.receipts.is_empty() {
            let detail = "the run has a receipt directory and no receipt; judge its evidence";
            self.add(Some(name), "incomplete-receipts", Text::from(detail));
        } else if let Some(problem) = problem {
            self.add(Some(name), "inconsistent-receipts", problem);
        } else if !formed {
            let detail = "the receipts need mode live or control, no seeded defect for a live run, a scenario, a build, and a \
                          start time before each judgement, each time written as 2026-11-20T22:58:00Z and no later than this clock";
            self.add(Some(name), "malformed-run", Text::from(detail));
        } else if !digested {
            let detail = "each receipt needs the SHA-256 digests of its judge files, of the harness files and of the evidence \
                          files, run.json among them and a record file beside it for any verdict but incomplete, so that the \
                          verdict is bound to the code and the records that produced it";
            self.add(Some(name), "malformed-run", Text::from(detail));
        } else {
            for (stem, receipt) in run.receipts.clone() {
                if let Some(reason) = self.stale(&stem, &receipt)? {
                    self.add(Some(name), "stale-receipt", text!(stem, ": ", reason));
                    run.usable = false;
                }
            }
            return Ok(run);
        }
        run.usable = false;
        Ok(run)
    }

    /// `stale` gives the first reason that `receipt`, filed under `stem`, no longer describes the ledger
    /// and the tree: its rows, its scenario's members, its command, its judge map and, with a root, the
    /// digest of each file its judge and harness maps name.
    ///
    /// # Errors
    ///
    /// `stale` returns `Err` if a mapped path contains a NUL or an unencodable surrogate, or if a mapped
    /// file exceeds [`EVIDENCE_BOUND`](crate::chaos_contract::EVIDENCE_BOUND).
    pub fn stale(&mut self, stem: &Text, receipt: &Object) -> Result<Option<Text>, Refusal> {
        let named = str_of(get(receipt, "scenario"));
        let scenario = self.scenarios.get(&named).cloned();
        let row = self
            .scenarios
            .get(stem)
            .or_else(|| self.invariants.get(stem))
            .cloned();
        let (Some(scenario), Some(row)) = (scenario, row) else {
            return Ok(Some(Text::from("its row or scenario is not in the ledger")));
        };
        let mut expected = Object::new();
        expected.insert(stem.clone(), Value::String(Text::from(row_digest(&row))));
        expected.insert(named, Value::String(Text::from(row_digest(&scenario))));
        if !equal(get(receipt, "rows"), &Value::Object(expected)) {
            return Ok(Some(Text::from(
                "the row or its scenario changed since the judgement",
            )));
        }
        let own = matches!(get(&scenario, "id"), Value::String(id) if id == stem);
        if !own && !names(get(&scenario, "invariants")).contains(&stem) {
            return Ok(Some(Text::from("its scenario does not judge this row")));
        }
        let words = row
            .get("judge")
            .map(str_of)
            .unwrap_or_default()
            .split()
            .into_iter()
            .map(Value::String)
            .collect();
        if !equal(get(receipt, "command"), &Value::Array(words)) {
            return Ok(Some(Text::from(
                "it was judged by another command than the row's judge",
            )));
        }
        let command = as_list(get(receipt, "command"));
        let mapped = match command.first() {
            Some(Value::String(script)) => {
                as_dict(get(receipt, "judge")).get_text(script).is_some()
            }
            _ => false,
        };
        if !mapped {
            return Ok(Some(Text::from(
                "its judge digests leave out the script that judged it",
            )));
        }
        let Some(root) = self.root.clone() else {
            return Ok(None);
        };
        for kind in ["judge", "harness"] {
            for (path, digest) in as_dict(get(receipt, kind)).iter() {
                let differs = if inside(&Value::String(path.clone())) {
                    let Some(name) = path.to_os() else {
                        return Err(Refusal::failed(Text::from(
                            "UnicodeEncodeError: the path holds a surrogate that no file name encodes",
                        )));
                    };
                    let found = self.files.sha256_file(&root.join(name))?;
                    !matches!((found, digest), (Some(found), Value::String(digest)) if *digest == found.as_str())
                } else {
                    true
                };
                if differs {
                    return Ok(Some(text!(path, " differs from the file that produced it")));
                }
            }
        }
        Ok(None)
    }

    /// `verdict` reads one run of the scenario `row`: `incomplete` where a receipt of the scenario or of
    /// a listed invariant is missing, then `broken`, `held` or `none`.
    pub fn verdict(row: &Object, run: &Run) -> &'static str {
        let listed = names(get(row, "invariants"));
        let Some(scenario) = (match get(row, "id") {
            Value::String(id) => run.receipt(id),
            _ => None,
        }) else {
            return "incomplete";
        };
        let Some(outcomes) = listed
            .iter()
            .map(|name| run.receipt(name).map(|receipt| get(receipt, "outcome")))
            .collect::<Option<Vec<&Value>>>()
        else {
            return "incomplete";
        };
        if outcomes.iter().any(|outcome| is_string(outcome, "broken")) {
            "broken"
        } else if is_string(get(scenario, "outcome"), "held")
            && outcomes.iter().all(|outcome| is_string(outcome, "held"))
        {
            "held"
        } else {
            "none"
        }
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;

fn one_of(value: &Value, words: &[&str]) -> bool {
    words.iter().any(|word| is_string(value, word))
}
