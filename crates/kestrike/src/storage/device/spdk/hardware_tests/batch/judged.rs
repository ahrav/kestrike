//! The checker of one run of `measure`: it reads the run's record and prints the cell's result line from it.
//!
//! `RESULT` holds the six members of the cell's `check`, written in its order. The run measures no recovery, so `first_hit_ms` and `refill_s` are null. `ok` is false under `judged:lines` where the record lacks one of the two printed lines or its `WORK` line holds no digest, and under `judged:open` where row `hit` opened otherwise than warm or row `fill` otherwise than cold. Where no readable record of the run and cycle stands the checker prints no line, says `judged:cut` and exits 1.

use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::commands::Var;
use super::super::cell::inputs::Reader;
use super::super::cell::measure::tagged;
use super::super::cell::owner::Opened;
use super::super::cell::said::{entered, said};
use super::super::cell::state;
use super::super::cell::tools::Printed;
use super::record::{self, Read};
use super::requests::Row;

pub(super) const USAGE: &str = "\
batch judged: the result line of one run of the batch measure, from the run's record.
Run the ignored case by its exact name:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::batch::judged::judged --nocapture
Required variables:
  KESTRIKE_CELL_RUN          the run's name: 1 to 64 of A-Z a-z 0-9 . _ -
  KESTRIKE_CELL_CYCLE        the cycle, a whole number
  KESTRIKE_CELL_STATE        the state directory of the run, an absolute path
Exit 0: RESULT was printed, an object of ok, open, reason_code, format_version, first_hit_ms and refill_s. ok is
false with the reason code judged:lines where the record lacks a printed line or a work digest, and with
judged:open where row hit opened otherwise than warm or row fill otherwise than cold; else reason_code is the
open's. Exit 1: no readable record cell-batch.<run>.<cycle> stands (judged:cut), or standard output refused the
line. Exit 2: this text.";

/// The word a row's open ahead of its counted work reads.
fn asked(row: Row) -> Opened {
    match row {
        Row::Fill => Opened::Cold,
        Row::Hit => Opened::Warm,
    }
}

/// The result object of `read`, with the members of the cell's `check` in the order it writes them.
pub(super) fn result(read: &Read) -> Value {
    let batch = (read.batch.as_deref()).is_some_and(|line| line.starts_with("BATCH "));
    let digest = (read.work.as_deref()).and_then(|line| line.strip_prefix("WORK "));
    let lines = batch && digest.is_some_and(|digest| !digest.is_empty());
    let failed = match (lines, read.open == asked(read.row).word()) {
        (false, _) => Some("judged:lines"),
        (true, false) => Some("judged:open"),
        (true, true) => None,
    };
    json!({
        "ok": failed.is_none(),
        "open": read.open,
        "reason_code": failed.unwrap_or(&read.reason_code),
        "format_version": read.format_version,
        "first_hit_ms": null,
        "refill_s": null,
    })
}

/// The record `name` of the state directory `dir` as `judged` reads it, or the words of `judged:cut` where no readable record stands there.
pub(super) fn stood(dir: &Path, name: &str) -> Result<Read, String> {
    let text = state::read(dir, name).ok().flatten();
    let read = text.as_deref().and_then(record::read);
    read.ok_or_else(|| format!("judged:cut: no readable {name} stands"))
}

/// `judging` reads the run, the cycle and the state directory from `var`, and prints `RESULT` to `out` from the record `measure` published for them. It returns the command's status.
pub(super) fn judging(var: Var<'_>, out: &mut impl Write) -> i32 {
    let reader = Reader(var);
    let given =
        (reader.run()).and_then(|run| Ok((run, reader.number("CYCLE")?, reader.path("STATE")?)));
    let (run, cycle, dir) = match given {
        Ok(given) => given,
        Err(reason) => {
            said(format_args!("judged: {reason}\n{USAGE}"));
            return 2;
        }
    };
    let read = match stood(&dir, &record::name(&run, cycle)) {
        Ok(read) => read,
        Err(cut) => {
            said(format_args!("{cut}"));
            return 1;
        }
    };
    match tagged(out, "RESULT", &result(&read).to_string()) {
        Ok(()) => 0,
        Err(error) => {
            let kind = error.kind();
            said(format_args!("judged: standard output: {kind:?}"));
            1
        }
    }
}

/// The checker of a batch measure's record; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell's run: the state directory of a batch measure and KESTRIKE_CELL_RUN, KESTRIKE_CELL_CYCLE and KESTRIKE_CELL_STATE"]
fn judged() {
    entered();
    std::process::exit(judging(&|name| std::env::var_os(name), &mut Printed));
}
