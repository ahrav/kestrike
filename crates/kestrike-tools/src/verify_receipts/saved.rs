//! A lane's receipt is written as `receipt.json` in the lane's evidence directory, after the
//! walk that accepts a tree of directories and regular files alone. The barrier lane's receipt
//! comes from its scan's judgment and every other lane's from [`build_receipt`], so the file
//! holds the receipt the evidence derives.

use std::path::Path;

use super::barrier::{Callers, barrier_judgment};
use super::credit::Refused;
use super::evidence::named;
use super::fault::Fault;
use super::receipt::{LaneRun, build_receipt};
use super::shapes::receipt_shape_gap;
use super::shared::spelled;
use super::values::member;
use crate::hit_gate;
use crate::json::{self, Object, Text, Value};
use crate::ownership;
use crate::text::text;

const RECEIPT: &str = "receipt.json";

fn refusal(refusal: &hit_gate::Refusal) -> Fault {
    Fault::new("Refusal", refusal.sentence().clone())
}

/// `open_evidence` makes the directory `evidence`, with each missing directory above it, where
/// `create` holds, and then walks a directory that stands there with [`hit_gate::plain_tree`].
/// The walk's sentences name the directory as `lane evidence <evidence>`, the path as given.
///
/// # Errors
///
/// `open_evidence` returns a system fault where the directory cannot be made or its status
/// cannot be read, and a `Refusal` fault with the walk's sentence for a tree the walk refuses.
pub fn open_evidence(evidence: &Path, create: bool) -> Result<(), Fault> {
    let path = spelled(evidence);
    if create {
        std::fs::create_dir_all(&path).map_err(|error| Fault::system(&path, &error))?;
    }
    if ownership::status(&path)?.is_none() {
        return Ok(());
    }
    let shown = Text::from_os(evidence.as_os_str()).repr();
    hit_gate::plain_tree(evidence, &text!("lane evidence ", shown))
        .map_err(|unsafe_tree| refusal(&unsafe_tree))
}

/// `save_receipt` derives the receipt of `lane` from `evidence`, writes it as `receipt.json`
/// there with its keys sorted, two spaces a level and a final line feed, and returns it with
/// the refusals of the barrier lane's scan, which are empty for every other lane. `callers`
/// reads the barrier lane's run of the declared callers.
///
/// # Errors
///
/// `save_receipt` returns the faults of [`barrier_judgment`] and [`build_receipt`], a `Crash`
/// fault for a barrier receipt that fails [`receipt_shape_gap`], and a `Refusal` fault where
/// [`hit_gate::write_receipt`] refuses the file or fails to write it.
pub fn save_receipt(
    lane: &LaneRun<'_>,
    evidence: &Path,
    callers: &Callers<'_>,
) -> Result<(Value, Vec<Refused>), Fault> {
    let (receipt, scanned) = if *lane.job == "barriers" {
        let judged = barrier_judgment(lane.top, evidence, lane.revision, None, callers)?;
        if let Some(gap) = receipt_shape_gap(&judged.0) {
            return Err(Fault::new(
                "Crash",
                text!(
                    "the receipt derived from the barrier lane's evidence: ",
                    gap
                ),
            ));
        }
        judged
    } else {
        (build_receipt(lane, evidence)?, Vec::new())
    };
    let text = json::indented_by_nonfinite(&receipt, 2) + "\n";
    hit_gate::write_receipt(&named(evidence, RECEIPT), &text)
        .map_err(|unwritten| refusal(&unwritten))?;
    Ok((receipt, scanned))
}

/// `receipt_report` returns what the `receipt` command reports beside its verdict: the path of
/// the written `receipt.json` and the receipt's completion.
///
/// # Errors
///
/// `receipt_report` returns a fault for a `receipt` that is no object or holds no `completion`.
pub fn receipt_report(evidence: &Path, receipt: &Value) -> Result<Object, Fault> {
    let mut extra = Object::new();
    let path = Text::from_os(named(evidence, RECEIPT).as_os_str());
    extra.insert("receipt", Value::String(path));
    extra.insert("completion", member(receipt, "completion")?.clone());
    Ok(extra)
}

#[cfg(test)]
#[path = "saved_tests.rs"]
mod tests;
