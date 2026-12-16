//! The record of one complete run, `cell-batch.<run>.<cycle>` in the state directory: what the run was given, the open ahead of its counted work and the two lines it printed.
//!
//! `measure` publishes the record once, behind its last printed line, the frame's close and the release, and only for a run that ran whole. `judged` reads it. A run that is cut publishes none, and an admitted run first removes the record an earlier run of its run and cycle left.

use std::io;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::owner::OpenRecord;
use super::super::cell::state;
use super::given::Given;
use super::requests::Row;

/// Every record's name starts with `PREFIX`.
pub(super) const PREFIX: &str = "cell-batch.";

pub(super) fn name(run: &str, cycle: u64) -> String {
    format!("{PREFIX}{run}.{cycle}")
}

/// `retired` removes the record an earlier run left at `name` in `dir`, so that a run that is cut leaves none. An entry at the name that is no regular file stays and is refused.
pub(super) fn retired(dir: &Path, name: &str) -> Result<(), String> {
    let failed = |error: io::Error| format!("{name}: {:?}", error.kind());
    match std::fs::symlink_metadata(dir.join(name)) {
        Ok(entry) if entry.is_file() => state::remove(dir, name).map_err(failed),
        Ok(_) => Err(format!("{name}: no regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(failed(error)),
    }
}

/// `published` publishes `line` at `name` in `dir` through the cell's [`state::publish`]. Behind a failed publication it retires the record at the name as [`retired`] does, so no record of this run and cycle stands for the checker: a regular file at the name is removed, and an entry that is no regular file stays. Another writer's file that the publication found at the name stays as well.
///
/// # Errors
///
/// The kind of the publication's error, and behind it the refusal of the entry's retirement where an entry stays at the name.
pub(super) fn published(dir: &Path, name: &str, line: &str) -> Result<(), String> {
    let Err(error) = state::publish(dir, name, line.as_bytes()) else {
        return Ok(());
    };
    let refused = format!("{:?}", error.kind());
    let removed = match state::replaced(&error) {
        true => Ok(()),
        false => retired(dir, name),
    };
    Err(match removed {
        Ok(()) => refused,
        Err(kept) => format!("{refused}; the entry's removal: {kept}"),
    })
}

/// The record's line. `open` is the record of the open ahead of the counted work, `lines` the `BATCH` and the `WORK` line as printed, and `shipped_tick` whether the storage's install run is the cell's shipped one. The record's member `workload` holds the kind word and the SHA-256 that `given` read of the workload file whose sizes the run took.
pub(super) fn line(
    given: &Given,
    open: &OpenRecord,
    lines: (&str, &str),
    shipped_tick: bool,
) -> String {
    let opened = open.json();
    let batch = &given.batch;
    let record = json!({
        "row": batch.row.word(),
        "seed": batch.pattern.seed,
        "fills": batch.fills,
        "hits": batch.hits,
        "concurrency": batch.shape.concurrency,
        "open": opened["open"],
        "reason_code": opened["reason_code"],
        "format_version": opened["format_version"],
        "batch": lines.0,
        "work": lines.1,
        "shipped_tick": shipped_tick,
        "workload": {"kind": given.kind, "sha256": given.workload_sha256},
    });
    format!("{record}\n")
}

/// What `judged` reads of a record: the row, the count of the row's own requests, the open ahead of the counted work and the two lines. `count` is the record's `fills` for row `fill` and its `hits` for row `hit`, and `None` where the record holds no unsigned whole number for it. A line is `None` where the record holds no string for it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Read {
    pub(super) row: Row,
    pub(super) count: Option<u64>,
    pub(super) open: String,
    pub(super) reason_code: String,
    pub(super) format_version: u64,
    pub(super) batch: Option<String>,
    pub(super) work: Option<String>,
}

/// `read` returns `None` for a text that is no JSON object with a row of `fill` or `hit`, the open's word and reason code as strings and its format version as an unsigned whole number.
pub(super) fn read(text: &str) -> Option<Read> {
    let value: Value = serde_json::from_str(text).ok()?;
    let record = value.as_object()?;
    let word = |name: &str| record.get(name).and_then(Value::as_str).map(str::to_owned);
    let number = |name: &str| record.get(name).and_then(Value::as_u64);
    let row = Row::parse(&word("row")?)?;
    let counted = match row {
        Row::Fill => "fills",
        Row::Hit => "hits",
    };
    Some(Read {
        row,
        count: number(counted),
        open: word("open")?,
        reason_code: word("reason_code")?,
        format_version: number("format_version")?,
        batch: word("batch"),
        work: word("work"),
    })
}
