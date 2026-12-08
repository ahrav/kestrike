//! The checker compares each scenario's status with its live runs and writes the scenario's summary.
//! Each other build that broke sets a bar from its readings, and the largest bar names its build in the
//! summary. The status `fixed` asks for held runs at the latest build that number at least the larger of
//! `runs_required` and that bar, and for no broken run there.

use std::collections::{HashMap, HashSet};

use crate::chaos_contract::Checker;
use crate::chaos_contract::checker::given;
use crate::chaos_contract::receipts::{detail, valid};
use crate::chaos_contract::run::{Reading, Run};
use crate::chaos_contract::values::{as_dict, get, is_string, names, one_of, text};
use crate::json::{self, Integer, Object, Text, Value};
use crate::python::{equal, repr_3_9, str_3_9, str_of};
use crate::text::text;

fn first(value: &Text, count: usize) -> Text {
    Text::from_code_points(value.code_points().take(count)).expect("the code points of a text")
}

fn count(group: &[Reading], wanted: Reading) -> usize {
    group.iter().filter(|&&reading| reading == wanted).count()
}

/// `bar` returns the minimum held-run count a fix needs: the ceiling of three times the broken build's
/// decided-run count divided by its broken-run count. Held and broken runs count as decided.
fn bar(group: &[Reading]) -> usize {
    let broken = count(group, Reading::Broken);
    let decided = count(group, Reading::Held) + broken;
    (3 * decided).div_ceil(broken)
}

impl Checker {
    /// `status` compares the status of the scenario `ident` with its live runs among `runs` and keeps
    /// the scenario's summary on the checker unless two builds share the latest start. `runs` is the
    /// usable list of [`Checker::receipts`]: runs with a receipt for their scenario and each listed
    /// invariant, ordered by `started`, control runs included.
    pub(super) fn status(&mut self, ident: &Text, row: &Object, runs: &[&Run]) {
        let status = get(row, "status").clone();
        let scenario = Value::String(ident.clone());
        let live: Vec<&Run> = runs
            .iter()
            .copied()
            .filter(|run| is_string(&run.mode, "live") && equal(&run.scenario, &scenario))
            .collect();
        let mut latest: HashSet<Text> = HashSet::new();
        if let Some(last) = live.last() {
            for run in &live {
                if equal(&run.started, &last.started) {
                    latest.insert(str_of(&run.system_build));
                }
            }
        }
        if latest.len() > 1 {
            let last = live.last().expect("a run");
            let detail = text!(
                "live runs of ",
                latest.len(),
                " builds started at ",
                str_of(&last.started),
                ", the latest start, so no build is the latest and no status stands"
            );
            self.add(Some(ident), "latest-build-ambiguous", detail);
            return;
        }
        let readings: Vec<Reading> = live.iter().map(|run| Self::verdict(row, run)).collect();
        let build = live.last().map(|run| &run.system_build);
        let mut verdicts: Vec<Reading> = Vec::new();
        let mut counted: Vec<&Run> = Vec::new();
        let mut others: Vec<(Text, Vec<Reading>)> = Vec::new();
        let mut places: HashMap<Text, usize> = HashMap::new();
        for (run, &reading) in live.iter().zip(&readings) {
            if build.is_some_and(|build| equal(&run.system_build, build)) {
                verdicts.push(reading);
                if reading == Reading::Held {
                    counted.push(run);
                }
                continue;
            }
            let name = str_of(&run.system_build);
            match places.get(&name) {
                Some(&at) => others[at].1.push(reading),
                None => {
                    places.insert(name.clone(), others.len());
                    others.push((name, vec![reading]));
                }
            }
        }
        let (held, broken) = (
            count(&verdicts, Reading::Held),
            count(&verdicts, Reading::Broken),
        );
        let (mut broke_before, mut decided_before) = (0, 0);
        let mut most: Option<(&Text, usize, usize, usize)> = None;
        for (name, group) in &others {
            let broke = count(group, Reading::Broken);
            if broke == 0 {
                continue;
            }
            let decided = count(group, Reading::Held) + broke;
            broke_before += broke;
            decided_before += decided;
            let needed = bar(group);
            // A later build replaces the one named only with a larger bar, so of two equal bars the
            // build that stands first in `others` is named.
            if most.is_none_or(|(.., best)| needed > best) {
                most = Some((name, broke, decided, needed));
            }
        }
        let mut unsound = live
            .iter()
            .zip(&readings)
            .filter(|(run, reading)| **reading == Reading::Broken && !valid(run))
            .map(|(run, _)| run);
        let on_invalid = match unsound.next() {
            Some(run) => {
                let why = run
                    .receipt(ident)
                    .and_then(|receipt| receipt.get("detail"))
                    .map_or_else(|| Text::from("no validity detail"), str_3_9);
                text!(
                    "; ",
                    1 + unsound.count(),
                    " of the broken runs were no valid run of the scenario, the first because: ",
                    first(&why, 160)
                )
            }
            None => Text::new(),
        };
        let summary = match build {
            None => Text::from("no live run"),
            Some(build) => {
                let mut summary = text!(
                    held,
                    " held, ",
                    broken,
                    " broken and ",
                    verdicts.len() - held - broken,
                    " without a verdict of ",
                    verdicts.len(),
                    " live runs of build ",
                    first(&str_of(build), 12)
                );
                if let Some((name, broke, decided, _)) = most {
                    summary = text!(
                        summary,
                        "; build ",
                        first(name, 12),
                        " broke ",
                        broke,
                        " of ",
                        decided,
                        " runs, the most a fix has to outweigh"
                    );
                }
                text!(summary, on_invalid)
            }
        };
        match self.summaries.iter_mut().find(|(name, _)| name == ident) {
            Some(slot) => slot.1 = summary,
            None => self.summaries.push((ident.clone(), summary)),
        }
        let shown_status = str_of(&status);
        if !one_of(&status, &["held", "broken", "fixed"]) {
            if broken > 0 {
                let detail = text!(
                    broken,
                    " of ",
                    verdicts.len(),
                    " live runs of the latest build broke an invariant; the status is broken",
                    on_invalid
                );
                self.add(Some(ident), "broken-run-not-recorded", detail);
            } else if broke_before > 0 {
                let detail = text!(
                    broke_before,
                    " of ",
                    decided_before,
                    " live runs of another build broke an invariant; the status is broken until the latest \
                     build has the held runs that fixed needs",
                    on_invalid
                );
                self.add(Some(ident), "broken-run-not-recorded", detail);
            }
            return;
        }
        let Some(build) = build.filter(|_| !verdicts.is_empty()) else {
            let detail = text!("status ", shown_status, " has no usable live run");
            self.add(Some(ident), "status-without-receipts", detail);
            return;
        };
        let holds = one_of(&status, &["held", "fixed"]);
        let build_text = str_of(build);
        if let Some(wanted) = given(&self.args.build) {
            if build_text != *wanted && !is_string(&status, "broken") {
                let detail = text!(
                    "the latest live run is of build ",
                    first(&build_text, 12),
                    "; no status stands for build ",
                    first(wanted, 12)
                );
                self.add(Some(ident), "build-without-runs", detail);
            }
        } else if holds {
            let detail = text!(
                "status ",
                shown_status,
                " was not compared with the build on the copy; pass --build with the digest the harness \
                 records for it"
            );
            self.add(Some(ident), "build-unchecked", detail);
        }
        if holds && given(&self.args.root).is_none() {
            let detail = text!(
                "status ",
                shown_status,
                " was not compared with the tree; pass --root so that each receipt's judge and harness \
                 digests are checked against the files"
            );
            self.add(Some(ident), "root-unchecked", detail);
        }
        if holds && given(&self.args.freeze_commit).is_none() {
            let detail = text!(
                "status ",
                shown_status,
                " was not compared with the files of the freeze; pass --freeze-commit with the full id the \
                 owner named, which a session other than the owner's asks the owner for"
            );
            self.add(Some(ident), "freeze-unchecked", detail);
        }
        if is_string(&status, "broken") {
            if broken == 0 && broke_before == 0 {
                let detail = "no live run has a broken invariant receipt";
                self.add(Some(ident), "broken-without-receipt", Text::from(detail));
            }
            return;
        }
        if broken > 0 {
            let detail = text!(
                broken,
                " of ",
                verdicts.len(),
                " runs of the same build broke an invariant; a scenario that breaks in some runs is broken",
                on_invalid
            );
            self.add(Some(ident), "held-with-broken-run", detail);
        }
        let required = match get(row, "runs_required") {
            Value::Integer(stated) => stated.clone(),
            _ => Integer::from(2u64),
        };
        let held_count = Integer::from(held);
        if is_string(&status, "held") && broke_before > 0 {
            let detail = text!(
                broke_before,
                " of ",
                decided_before,
                " live runs of another build broke an invariant; a hold after a break is the status fixed, \
                 which needs more held runs"
            );
            self.add(Some(ident), "held-after-broken-build", detail);
        }
        if is_string(&status, "fixed") {
            match most {
                None => {
                    let detail = "fixed needs a broken run at another build and held runs at the latest one; \
                                  no other build has a broken receipt";
                    self.add(Some(ident), "fixed-without-broken", Text::from(detail));
                }
                Some((name, broke, decided, needed)) => {
                    let needed = required.clone().max(Integer::from(needed));
                    if held_count < needed {
                        let detail = text!(
                            broke,
                            " of ",
                            decided,
                            " runs of build ",
                            first(name, 12),
                            " were broken, so a fix needs ",
                            needed,
                            " held runs and no broken one; there are ",
                            held
                        );
                        self.add(Some(ident), "too-few-held-runs-for-fix", detail);
                    }
                }
            }
        }
        if held_count < required {
            let detail = text!(
                held,
                " valid held runs of the latest build; the row requires ",
                required
            );
            self.add(Some(ident), "too-few-held-runs", detail);
        }
        self.held_runs(ident, row, runs, &counted);
    }

    /// `held_runs` holds the held runs of the latest build to one judge and harness map, each listed
    /// invariant's witness text, and, for an invariant whose control was rejected, one control run under
    /// the same judge and harness digests as a held run for that invariant.
    fn held_runs(&mut self, ident: &Text, row: &Object, runs: &[&Run], counted: &[&Run]) {
        let signature = |run: &Run| {
            let mut maps = Object::new();
            for (stem, receipt) in run.receipts.iter() {
                let pair = vec![
                    get(receipt, "judge").clone(),
                    get(receipt, "harness").clone(),
                ];
                maps.insert(stem.clone(), Value::Array(pair));
            }
            json::line_sorted(&Value::Object(maps))
        };
        let mut signatures = counted.iter().map(|run| signature(run));
        if let Some(head) = signatures.next()
            && signatures.any(|other| other != head)
        {
            let detail = "the held runs were produced under different judge or harness digests";
            self.add(Some(ident), "receipts-differ", Text::from(detail));
        }
        let empty = Object::new();
        let code = |run: &Run, name: &Text| {
            let receipt = run.receipt(name).unwrap_or(&empty);
            let pair = vec![
                get(receipt, "judge").clone(),
                get(receipt, "harness").clone(),
            ];
            json::line_sorted(&Value::Array(pair))
        };
        for name in names(get(row, "invariants")) {
            let Some(invariant) = self.invariants.get(name) else {
                continue;
            };
            let expect = get(as_dict(get(invariant, "witness")), "expect").clone();
            if text(&expect) {
                let wanted = str_3_9(&expect);
                let missing = counted
                    .iter()
                    .any(|run| !detail(run.receipt(name).unwrap_or(&empty)).contains(&wanted));
                if missing {
                    let detail = text!(
                        "a held receipt for ",
                        name,
                        " lacks the witness text ",
                        repr_3_9(&expect)
                    );
                    self.add(Some(ident), "witness-not-in-receipt", detail);
                }
            }
            let met = self.controls(name, runs).met;
            if met.is_empty() || counted.is_empty() {
                continue;
            }
            let controls: HashSet<String> = met.iter().map(|run| code(run, name)).collect();
            if !counted
                .iter()
                .any(|run| controls.contains(&code(run, name)))
            {
                let detail = text!(
                    "the control for ",
                    name,
                    " ran under another judge or harness than the held runs"
                );
                self.add(Some(ident), "stale-control", detail);
            }
        }
    }
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
