//! The checker compares each scenario's status with its live runs and writes the scenario's summary. A
//! build's break stays on record until a later build has at least `bar` held runs, with `bar` computed
//! from the broken build's readings.

use crate::chaos_contract::Checker;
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
    /// `status` compares the status of the scenario `ident` with the usable live runs of `runs`, in
    /// their order, and keeps the scenario's summary on the checker unless two builds share the latest
    /// start.
    pub fn status(&mut self, ident: &Text, row: &Object, runs: &[Run]) {
        let status = get(row, "status").clone();
        let scenario = Value::String(ident.clone());
        let live: Vec<&Run> = runs
            .iter()
            .filter(|run| is_string(&run.mode, "live") && equal(&run.scenario, &scenario))
            .collect();
        let mut latest: Vec<Text> = Vec::new();
        if let Some(last) = live.last() {
            for run in &live {
                let build = str_of(&run.system_build);
                if equal(&run.started, &last.started) && !latest.contains(&build) {
                    latest.push(build);
                }
            }
        }
        if latest.len() > 1 {
            let last = live.last().expect("a run");
            let detail = text!(
                "live runs of ",
                latest.len().to_string(),
                " builds started at ",
                str_of(&last.started),
                ", the latest start, so no build is the latest and no status stands"
            );
            self.add(Some(ident), "latest-build-ambiguous", detail);
            return;
        }
        let build = live.last().map(|run| run.system_build.clone());
        let at_build = |run: &&&Run| {
            build
                .as_ref()
                .is_some_and(|build| equal(&run.system_build, build))
        };
        let current: Vec<&Run> = live.iter().filter(at_build).copied().collect();
        let verdicts: Vec<Reading> = current.iter().map(|run| Self::verdict(row, run)).collect();
        let mut others: Vec<(Text, Vec<Reading>)> = Vec::new();
        for run in live.iter().filter(|run| !at_build(run)) {
            let name = str_of(&run.system_build);
            let reading = Self::verdict(row, run);
            match others.iter_mut().find(|(other, _)| *other == name) {
                Some((_, group)) => group.push(reading),
                None => others.push((name, vec![reading])),
            }
        }
        let broke: Vec<&(Text, Vec<Reading>)> = others
            .iter()
            .filter(|(_, group)| group.contains(&Reading::Broken))
            .collect();
        let (held, broken) = (
            count(&verdicts, Reading::Held),
            count(&verdicts, Reading::Broken),
        );
        let past: Vec<Reading> = broke
            .iter()
            .flat_map(|(_, group)| group.iter().copied())
            .collect();
        let broke_before = count(&past, Reading::Broken);
        let decided_before = count(&past, Reading::Held) + broke_before;
        let mut most: Option<(&Text, &Vec<Reading>, usize)> = None;
        for (name, group) in &broke {
            let needed = bar(group);
            if most.is_none_or(|(_, _, best)| needed > best) {
                most = Some((name, group, needed));
            }
        }
        let unsound: Vec<Object> = live
            .iter()
            .filter(|run| Self::verdict(row, run) == Reading::Broken && !valid(run))
            .map(|run| run.receipt(ident).cloned().unwrap_or_default())
            .collect();
        let on_invalid = match unsound.first() {
            Some(receipt) => {
                let why = receipt
                    .get("detail")
                    .map_or_else(|| Text::from("no validity detail"), str_3_9);
                text!(
                    "; ",
                    unsound.len().to_string(),
                    " of the broken runs were no valid run of the scenario, the first because: ",
                    first(&why, 160)
                )
            }
            None => Text::new(),
        };
        let summary = if live.is_empty() {
            Text::from("no live run")
        } else {
            let mut summary = text!(
                held.to_string(),
                " held, ",
                broken.to_string(),
                " broken and ",
                (verdicts.len() - held - broken).to_string(),
                " without a verdict of ",
                verdicts.len().to_string(),
                " live runs of build ",
                first(&build.as_ref().map(str_of).unwrap_or_default(), 12)
            );
            if let Some((name, group, _)) = most {
                let decided = count(group, Reading::Held) + count(group, Reading::Broken);
                summary = text!(
                    summary,
                    "; build ",
                    first(name, 12),
                    " broke ",
                    count(group, Reading::Broken).to_string(),
                    " of ",
                    decided.to_string(),
                    " runs, the most a fix has to outweigh"
                );
            }
            text!(summary, on_invalid)
        };
        match self.summaries.iter_mut().find(|(name, _)| name == ident) {
            Some(slot) => slot.1 = summary,
            None => self.summaries.push((ident.clone(), summary)),
        }
        let shown_status = str_of(&status);
        if !one_of(&status, &["held", "broken", "fixed"]) {
            if broken > 0 {
                let detail = text!(
                    broken.to_string(),
                    " of ",
                    verdicts.len().to_string(),
                    " live runs of the latest build broke an invariant; the status is broken",
                    on_invalid
                );
                self.add(Some(ident), "broken-run-not-recorded", detail);
            } else if broke_before > 0 {
                let detail = text!(
                    broke_before.to_string(),
                    " of ",
                    decided_before.to_string(),
                    " live runs of another build broke an invariant; the status is broken until the latest \
                     build has the held runs that fixed needs",
                    on_invalid
                );
                self.add(Some(ident), "broken-run-not-recorded", detail);
            }
            return;
        }
        if current.is_empty() {
            let detail = text!("status ", shown_status, " has no usable live run");
            self.add(Some(ident), "status-without-receipts", detail);
            return;
        }
        let holds = one_of(&status, &["held", "fixed"]);
        let given = |value: &Option<Text>| value.clone().filter(|value| !value.is_empty());
        let build_text = build.as_ref().map(str_of).unwrap_or_default();
        if let Some(wanted) = given(&self.args.build) {
            if build_text != wanted && !is_string(&status, "broken") {
                let detail = text!(
                    "the latest live run is of build ",
                    first(&build_text, 12),
                    "; no status stands for build ",
                    first(&wanted, 12)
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
                broken.to_string(),
                " of ",
                verdicts.len().to_string(),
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
                broke_before.to_string(),
                " of ",
                decided_before.to_string(),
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
                Some((name, group, needed)) => {
                    let needed = required.clone().max(Integer::from(needed));
                    if held_count < needed {
                        let decided = count(group, Reading::Held) + count(group, Reading::Broken);
                        let detail = text!(
                            count(group, Reading::Broken).to_string(),
                            " of ",
                            decided.to_string(),
                            " runs of build ",
                            first(name, 12),
                            " were broken, so a fix needs ",
                            needed,
                            " held runs and no broken one; there are ",
                            held.to_string()
                        );
                        self.add(Some(ident), "too-few-held-runs-for-fix", detail);
                    }
                }
            }
        }
        if held_count < required {
            let detail = text!(
                held.to_string(),
                " valid held runs of the latest build; the row requires ",
                required
            );
            self.add(Some(ident), "too-few-held-runs", detail);
        }
        self.held_runs(ident, row, runs, &current, &verdicts);
    }

    /// `held_runs` holds the held runs of the latest build to one judge and harness map, each listed
    /// invariant's witness text, and, for an invariant whose control was rejected, one control run under
    /// the same judge and harness digests as a held run for that invariant.
    fn held_runs(
        &mut self,
        ident: &Text,
        row: &Object,
        runs: &[Run],
        current: &[&Run],
        verdicts: &[Reading],
    ) {
        let counted: Vec<&Run> = current
            .iter()
            .zip(verdicts)
            .filter(|(_, reading)| **reading == Reading::Held)
            .map(|(run, _)| *run)
            .collect();
        let mut signatures: Vec<String> = Vec::new();
        for run in &counted {
            let mut maps = Object::new();
            for (stem, receipt) in run.receipts.iter() {
                let pair = vec![
                    get(receipt, "judge").clone(),
                    get(receipt, "harness").clone(),
                ];
                maps.insert(stem.clone(), Value::Array(pair));
            }
            let signature = json::line_sorted(&Value::Object(maps));
            if !signatures.contains(&signature) {
                signatures.push(signature);
            }
        }
        if signatures.len() > 1 {
            let detail = "the held runs were produced under different judge or harness digests";
            self.add(Some(ident), "receipts-differ", Text::from(detail));
        }
        let code = |run: &Run, name: &Text| {
            let receipt = run.receipt(name).cloned().unwrap_or_default();
            let pair = vec![
                get(&receipt, "judge").clone(),
                get(&receipt, "harness").clone(),
            ];
            json::line_sorted(&Value::Array(pair))
        };
        for name in names(get(row, "invariants")) {
            let expect =
                self.invariants
                    .get(name)
                    .map_or(Value::String(Text::new()), |invariant| {
                        let witness = as_dict(get(invariant, "witness"));
                        witness
                            .get("expect")
                            .cloned()
                            .unwrap_or(Value::String(Text::new()))
                    });
            let missing = text(&expect)
                && counted.iter().any(|run| {
                    let receipt = run.receipt(name).cloned().unwrap_or_default();
                    !detail(&receipt).contains(&str_3_9(&expect))
                });
            if missing {
                let detail = text!(
                    "a held receipt for ",
                    name,
                    " lacks the witness text ",
                    repr_3_9(&expect)
                );
                self.add(Some(ident), "witness-not-in-receipt", detail);
            }
            let met: Vec<&Run> = if self.invariants.contains(name) {
                self.controls(name, runs).met
            } else {
                Vec::new()
            };
            let held: Vec<String> = counted.iter().map(|run| code(run, name)).collect();
            let controls: Vec<String> = met.iter().map(|run| code(run, name)).collect();
            if !met.is_empty()
                && !held.is_empty()
                && !held.iter().any(|code| controls.contains(code))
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
