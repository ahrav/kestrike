//! [`Quint`] is the arm of `row` for the Quint lane. It judges a row over one record of the job
//! `quint` from the evidence of a stored lane run, and gives the row's mutant its verdict by the
//! one control of the record that declares the mutant's replacement.
//!
//! The entry of a case in a credited detail line is `<case>: <declared outcome>`: `ok` or
//! `violation`, and for a case that TLC checks that word, a space and the case's property,
//! which is the text the catalog holds the violation of a control of such a case to. For a
//! control whose case TLC does not check, the catalog's text is that word, a space and the
//! case's property, or `None` where it names none, and the entry holds the word alone. The entry is formatted from
//! the one case that the listing of the command's own image holds under the name, and the arm
//! reads no file of expected outcomes. That outcome is the one the lane pins for the case
//! where the live judgment credited the record: a credited judgment is what holds the
//! checkout's pin to the image's outcome. The arm runs no recipe of its lane, so a row of the
//! lane names its lane run's evidence with `EVIDENCE`. The read-only path of `credit` starts
//! the lane's judge in the caller's environment, so a lane run that is a join of shards is
//! judged as the run that environment names, which is the join's own run where the caller
//! states it as the join did. The lane's judge takes a join only where its shard directories
//! carry the names of the run that its environment names, and with no run named it refuses.
//! With another run or none the derived report differs from the saved one, the read-only
//! path returns its refusal of an unbound input, whose sentence names the differing report or
//! receipt and not the run, and the command ends at exit 2 with no receipt and no credit, for
//! a live and a mutant judgment alike. The arm takes no run from the saved receipt: a caller
//! away from the producing run gives that run's values in its environment, which stand in the
//! shard directories' names and in the saved receipt's `ci`, or in its `host` for a host run.
//!
//! The image that runs the command lists the Quint cases from the declarations compiled into
//! it, over the checkout's models, as the admission and `credit` read them. From that one
//! listing, each case through the pointer rule's reading of a record's case, the arm gives
//! each entry of a detail line and chooses the mutant's control, and the read-only path of
//! `credit` derives the stored run's lane receipt by the judge compiled into the same image.
//! The checkout supplies the models, which the compiled declarations read to make their
//! cases, the catalog and the evidence; it supplies no declaration of a case. So a row is
//! judged at a commit whose Quint lane sources are the
//! image's: the judge's hashed files under `crates/kestrike-tools/src/judge_quint/` and the
//! runner's declarations under `crates/kestrike-tools/src/quint_check/`. The commit the image
//! was built from is one such commit. At a commit where they conflict in what the lane's
//! judge checks, a changed roster of cases, a case's command, the bytes of an input or the
//! judge's digest, the command ends at exit 2, writes no receipt and credits nothing. That
//! exit is the tool's refusal and no verdict on the row or on the evidence, and an exit 0
//! shows that those checks passed, not that every source of the lane is the image's.
//!
//! Beside the models and the catalog, the checkout supplies the lane's pins: the file in which
//! the lane declares the outcome each case is held to and the cases an external gate withholds
//! from credit, `verification/quint/expected.json`, is no part of the image. The admission,
//! the lane's judge that the read-only path of `credit` starts and `credit` itself read it by
//! its path in the checkout. The arm names that file by [`Arm::declared`], under the path by
//! which the lane's checker holds it, so the command holds it to the judged commit with its
//! own declared inputs: a row of the lane is refused at a commit that lacks the file or holds
//! a link there, and a copy in the checkout that no commit holds supplies the pins of no row.
//!
//! A stored run states the commit it was made at in the `results.json` that the lane's runner
//! writes at its end, and the lane's judge holds a run of every ending to the judged commit by
//! that file: a run of one job by its own, and a join by each one that stands under its
//! `shards`, ahead of an incomplete ending and of a mismatch. A shard's results state the
//! run and the attempt they were made in as well, and the judge holds each shard's to the
//! join's, a shard that failed, one that was interrupted and one that the judgment did not
//! reach among them: a join's ending that earns a receipt rests on no results of another
//! attempt. A run that was stopped ahead of
//! it states no revision, and the judge ends it as incomplete at any commit whose bound files
//! are the run's, so the arm refuses such a run, a join one of whose shards holds no results
//! and a join whose `shards` lists no shard among them: no receipt of a row names a commit
//! for it. A join that lacks the directory of a shard is incomplete by the lane's judge, and
//! each result it holds states the judged commit.
//!
//! When a first-shard mismatch ends a join, the receipt omits shard tool provenance, and
//! `credit` reports `missing-provenance` ahead of the record's case. [`Arm::passed_over`]
//! returns `true` for that refusal, so the row reports the mismatch. Under `--mutant` that
//! mismatch is a tool failure, as every live mismatch is there: the mutant's verdict stands
//! behind a credited judgment alone.
//!
//! The lane's own run is the mutant's run: a control of a Quint record whose case declares
//! replacements is run by the lane on a copy of its model with those replacements made, and
//! its declared outcome is what they cause: a violation of the property they break or, for a
//! check of what the model reaches, a search that ends with the witness unreached. Behind a
//! live judgment that credited the record, the lane's run gave every control of the record its
//! declared outcome. So the arm reruns nothing: it names the control whose case is the row's
//! mutant. Which outcome of a control rejects its replacements is the record's own statement,
//! which the admission holds to the runner's declaration; the arm takes it as the catalog
//! holds it.
//!
//! Invariants: the arm starts no child but the listing of the runner's cases and makes no
//! copy. The controls of the row's record that the arm counts are the distinct ones whose case
//! the runner lists once, declares the row's replacement and no other, and makes it in the
//! file at the mutant's path: with none of them, or with two, the row is refused, and the arm
//! guesses at no control. The one such control is the rejection only where the row's expected
//! text ends its line and holds its declared outcome whole, so a rejection states the
//! outcome the row expects of its mutant, and the expected text chooses among no controls.

use std::fs;
use std::path::Path;

use super::admit::{CATALOG, Checkout};
use super::checker::{Checker, QUINT};
use super::command::Judged;
use super::credit::Refused;
use super::fault::Fault;
use super::pointer::family_model;
use super::pointer_items::listed_case;
use super::pointer_links::record;
use super::quint_cases::Listed;
use super::row::{Arm, Run, Verdict};
use super::row_copy::Scratch;
use super::row_receipt::{Outcome, refusal};
use crate::json::Value;
use crate::judge_tlc;
use crate::text::Text;

#[cfg(test)]
#[path = "row_quint_tests.rs"]
mod tests;

/// The arm of the Quint lane.
pub(super) struct Quint;

/// The file in which a run of the lane's runner states its revision, written at the run's end.
const RESULTS: &str = "results.json";
/// The directory of a join's evidence that holds one directory for each of its shards' runs.
const SHARDS: &str = "shards";
const UNNAMED_TOOLS: &str = "missing-provenance";
/// A join's receipt binds the record of its shards under this input name.
const SHARD_RECORD: &str = "quint-shards.json";
const COMPLETED: &str = "completed";
const STORED: &str = "the arm of the job quint runs no recipe of its lane: name the evidence directory of a stored lane run with EVIDENCE";

/// `rejection` is the line by which the lane's run rejects the row's mutant: `control <case>:
/// <declared outcome>`, for the one control of the row's record that is the mutant. A control
/// is the mutant where its case declares one replacement, of the mutant's old text by its new
/// text, and the model file its family names is the mutant's path. A case that declares a
/// further replacement is another mutant than the row's one line, and a control that the
/// record names twice is one control. The control's declared outcome is the rejection
/// whatever its word: a control of a check of what the model reaches declares `ok`, the
/// search that ends with its witness unreached. The row's expected text states that outcome:
/// it ends the line and is no shorter than the declared outcome, which ends the line as well,
/// so it holds that outcome whole. A text that the control's name or a part of its outcome
/// alone holds, which the line of another control or of another property would hold as well,
/// is no rejection.
///
/// # Errors
///
/// The judge selects no record, or the catalog holds none of that id; a control of the record
/// names no case, or a case that the runner lists not once; no control is the mutant, or two
/// are; and the row's expected text does not stand in the line, or does not end it with the
/// control's declared outcome whole.
fn rejection(run: &Run<'_>) -> Result<String, Fault> {
    let (path, old, new) = (run.mutant.path, run.mutant.old, run.mutant.new);
    let Some(id) = run.judge.record() else {
        let exact = "the arm of the job quint judges a record, and the judge selects exact tests";
        return Err(refusal(exact));
    };
    let Some(Value::Object(held)) = record(&run.checkout.catalog, id)? else {
        return Err(refusal(format!("{CATALOG} holds no record {id}")));
    };
    let controls = match held.get("controls") {
        Some(Value::Array(controls)) => controls.as_slice(),
        _ => &[],
    };
    let listed = run.checkout.quint.cases()?;
    let mut mutants: Vec<&Listed> = Vec::new();
    for control in controls {
        let case = match control {
            Value::Object(control) => control.get("test"),
            _ => None,
        };
        let Some(Value::String(case)) = case else {
            return Err(refusal(format!(
                "a control of the record {id} names no case, so the arm reads no replacement of it"
            )));
        };
        let found = listed_case(listed, case).map_err(|reason| {
            refusal(format!(
                "the arm reads a control of the record {id} of no one case: {reason}"
            ))
        })?;
        let declares = matches!(
            found.replacements.as_slice(),
            [(was, now)] if was == old && now == new
        );
        let named = mutants.iter().any(|mutant| mutant.name == found.name);
        if declares && !named && family_model(&found.family) == path {
            mutants.push(found);
        }
    }
    let found = match mutants[..] {
        [found] => found,
        [] => {
            return Err(refusal(format!(
                "no control of the record {id} declares the replacement of the mutant's old text by its new text, and no other, in {path}"
            )));
        }
        [first, second, ..] => {
            return Err(refusal(format!(
                "{} controls of the record {id} declare the mutant's replacement in {path}, {} and {} among them, where one control is the row's mutant",
                mutants.len(),
                first.name,
                second.name
            )));
        }
    };
    let (outcome, expect) = (found.outcome.as_str(), run.mutant.expect);
    let line = format!("control {}: {outcome}", found.name);
    if !line.contains(expect) {
        return Err(refusal(format!(
            "the row's expected text, its mutant.expect, does not stand in the line by which the lane's run rejects the mutant: {line}"
        )));
    }
    if !line.ends_with(expect) || expect.len() < outcome.len() {
        return Err(refusal(format!(
            "the row's expected text, its mutant.expect, does not hold the declared outcome of the mutant's control whole, so it does not state the outcome by which the lane's run rejects the mutant: {line}"
        )));
    }
    Ok(line)
}

impl Arm for Quint {
    fn jobs(&self) -> &'static [&'static str] {
        &[QUINT]
    }

    /// The first file is the lane's declaration of pins and blocked cases, by the path under
    /// which the lane's checker reads it: the outcome that the lane's judge holds each case
    /// to, and the cases that `credit` withholds, stand in it. The second declares the TLA+ tools
    /// jar that the judge holds each temporal case to.
    fn declared(&self) -> Vec<&'static str> {
        // The table of the checkers is a constant with an item for the job this arm serves,
        // so the lookup finds that item in every build.
        let checker = Checker::of(QUINT).expect("the Quint lane has a checker");
        vec![checker.declaration(), judge_tlc::REGISTRY]
    }

    /// The entry is `<case>: <declared outcome>`, the outcome that the lane pins for the case:
    /// its expected word, and for a case that TLC checks that word with the case's property.
    /// The case is read from the listing of the image that runs the command, which the
    /// module's text holds to the commits it judges.
    ///
    /// # Errors
    ///
    /// The image's cases cannot be listed, or its listing holds `name` not once: a detail
    /// holds the declared outcome of one case, and of no one of two under a name.
    fn entry(&self, checkout: &Checkout<'_>, name: &str) -> Result<String, Fault> {
        match listed_case(checkout.quint.cases()?, &Text::from(name)) {
            Ok(found) => Ok(format!("{name}: {}", found.outcome)),
            Err(reason) => Err(refusal(format!(
                "a detail holds no declared outcome of a case of the row's record: {reason}"
            ))),
        }
    }

    /// A stored run of the lane states its revision in the `results.json` of its evidence, one
    /// for a run of one job and one in each shard's directory of a join. The arm reads none of
    /// it: the lane's judge compares it with the judged commit wherever it stands. Evidence
    /// whose `shards` is no directory is a run of one job, as the lane's judge reads it. Of a
    /// join, each entry of `shards` is tested as the directory lists it and the listing is
    /// not kept: an entry that is a regular file is no shard's directory and is left to the
    /// lane's judge, which takes no join whose entries are not its two shards, and of the
    /// entries with no results the least name alone is kept, so the refusal names the same
    /// shard in whatever order a file system lists them. The command holds the evidence to
    /// its structural check ahead of this reading, so no entry is a link and the listing is
    /// within that check's count.
    ///
    /// # Errors
    ///
    /// The evidence, or an entry of its `shards` other than a regular file, holds no regular
    /// file `results.json`: the run states no revision there, as a run that was stopped ahead
    /// of its results does. A
    /// `shards` that lists no such entry is a join with no shard's results, which states none
    /// either, and a `shards` that cannot be listed is refused as well.
    fn bound(&self, _commit: &str, evidence: &Path) -> Result<Option<String>, Fault> {
        let unstated = |place: &str| {
            refusal(format!(
                "the stored lane run states no revision{place}: it holds no regular file {RESULTS} there, in which the lane's runner states its revision at its end, so no receipt names a commit for it; a run that was stopped ahead of its results leaves none"
            ))
        };
        let shards = evidence.join(SHARDS);
        if !shards.is_dir() {
            return match evidence.join(RESULTS).is_file() {
                true => Ok(None),
                false => Err(unstated("")),
            };
        }
        let unlisted = |error| {
            refusal(format!(
                "the shards of the stored lane run cannot be listed: {error}"
            ))
        };
        let (mut listed, mut least) = (false, None);
        for entry in fs::read_dir(&shards).map_err(unlisted)? {
            let entry = entry.map_err(unlisted)?;
            if entry.file_type().map_err(unlisted)?.is_file() {
                continue;
            }
            listed = true;
            let name = entry.file_name();
            if !entry.path().join(RESULTS).is_file()
                && least.as_ref().is_none_or(|least| name < *least)
            {
                least = Some(name);
            }
        }
        match (listed, least) {
            (false, _) => Err(refusal(format!(
                "the stored lane run states no revision: its {SHARDS} lists no directory of a shard, so no {RESULTS} of the join states one and no receipt names a commit for it"
            ))),
            (true, None) => Ok(None),
            (true, Some(name)) => Err(unstated(&format!(
                " in its shard {}",
                name.to_string_lossy()
            ))),
        }
    }

    fn passed_over(&self, lane: &Judged, refused: &Refused) -> Result<bool, Fault> {
        let Value::Object(receipt) = &lane.receipt else {
            return Ok(false);
        };
        if refused.code != UNNAMED_TOOLS {
            return Ok(false);
        }
        let completed = matches!(
            receipt.get("completion"),
            Some(Value::String(word)) if word.to_str() == Some(COMPLETED)
        );
        let joined = matches!(
            receipt.get("inputs"),
            Some(Value::Object(inputs)) if inputs.get(SHARD_RECORD).is_some()
        );
        let unnamed = match receipt.get("tool") {
            Some(Value::Object(tool)) => {
                matches!(tool.get("provenance"), Some(Value::Array(lines)) if lines.is_empty())
            }
            _ => false,
        };
        Ok(completed && joined && unnamed)
    }

    fn unstored(&self) -> Result<(), Fault> {
        Err(refusal(STORED))
    }

    /// The arm runs no recipe: the Quint lane's run needs the lane's pinned tools, and no row
    /// is judged by a clean-tree run of it. The command refuses a row with no stored lane run
    /// by [`Arm::unstored`], ahead of the scratch copy, so no run of the command reaches this
    /// method; it refuses in the same words.
    ///
    /// # Errors
    ///
    /// Every call: a row of the Quint lane is judged from a stored lane run's evidence.
    fn recipe(
        &self,
        _run: &Run<'_>,
        _copy: &Scratch<'_>,
        _evidence: &Path,
    ) -> Result<Option<String>, Fault> {
        Err(refusal(STORED))
    }

    /// Under `mutant` the plan stands where one control of the row's record is the row's
    /// mutant, by [`rejection`]; a row of the lane names a record, so the plan returns no
    /// target's name. It reads the checkout's catalog and the runner's listing, no copy of the
    /// judged commit, so no signal interrupts it.
    fn planned(
        &self,
        run: &Run<'_>,
        mutant: bool,
    ) -> Result<Result<Option<String>, String>, Fault> {
        if mutant {
            rejection(run)?;
        }
        Ok(Ok(None))
    }

    /// The verdict is a mismatch with [`rejection`]'s line: the live judgment credited the
    /// record, so the lane's run gave the mutant's control its declared outcome. The arm applies
    /// no line and reruns nothing. [`rejection`] reads the catalog and the runner's listing; in
    /// a run of the command the plan's call under `mutant` has taken that listing, which the
    /// runner keeps, so no child starts here and no signal interrupts the arm ahead of a
    /// mutant's line: the inner result is `Ok`.
    fn mutant(&self, run: &Run<'_>) -> Result<Result<Verdict, String>, Fault> {
        Ok(Ok(Verdict {
            outcome: Outcome::Mismatch,
            detail: rejection(run)?,
            said: String::new(),
        }))
    }
}
