//! The record of one complete run, `cell-batch.<run>.<cycle>` in the state directory: what the run was given, the open ahead of its counted work and the two lines it printed.
//!
//! `measure` publishes the record once, behind its last printed line, the frame's close and the release, and only for a run that ran whole. `judged` reads it. A run that is cut publishes none, and an admitted run first removes the record an earlier run of its run and cycle left.

use std::io;
use std::path::Path;

use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::json;

use super::super::cell::owner::OpenRecord;
use super::super::cell::shape::Record;
use super::super::cell::state;
use super::given::Given;
use super::requests::{Hits, Row};

/// Every record's name starts with `PREFIX`.
pub(super) const PREFIX: &str = "cell-batch.";

/// The member that the record of a run with the word `each` holds beside the others, with that word. A run of row `hit` with the word sent one get of each filled key, and a run of row `fill` sent no get, as with a count; the record of either states its `fills` as its `hits`. The record of a run with a count of hits holds no such member.
pub(super) const HIT_KEYS: &str = "hit_keys";

pub(super) fn name(run: &str, cycle: u64) -> String {
    format!("{PREFIX}{run}.{cycle}")
}

/// `retired` removes the record an earlier run left at `name` in `dir`, so that a run that is cut leaves none. An entry at the name that is no regular file stays and is refused. Where no entry stands at the name, `retired` unlinks nothing by it: it syncs the directory, which carries an unlink that an earlier call made and no sync followed, and hands on the sync's error.
///
/// A retirement that is refused ahead of its unlink, at an entry that is no regular file or at an unlink that fails, leaves the record standing. One that fails behind its unlink, at the directory's sync, leaves no record at the name and hands on the sync's error.
pub(super) fn retired(dir: &Path, name: &str) -> Result<(), String> {
    let failed = |error: io::Error| format!("{name}: {:?}", error.kind());
    match std::fs::symlink_metadata(dir.join(name)) {
        Ok(entry) if entry.is_file() => state::remove(dir, name).map_err(failed),
        Ok(_) => Err(format!("{name}: no regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            state::sync_directory(dir).map_err(failed)
        }
        Err(error) => Err(failed(error)),
    }
}

/// The device and inode of the entry at `name` in `dir`, read with no link followed, or `None` where no entry stands there.
fn standing(dir: &Path, name: &str) -> io::Result<Option<(u64, u64)>> {
    use std::os::unix::fs::MetadataExt;
    match std::fs::symlink_metadata(dir.join(name)) {
        Ok(entry) => Ok(Some((entry.dev(), entry.ino()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// `rolled_back` removes the file that a failed publication of `line` installed at `name` in `dir`, and no other entry. `before` is the entry that stood at the name ahead of the publication.
///
/// The entry that stood ahead of the publication stays: the publication's rename alone replaces it, so the publication failed ahead of its rename and installed nothing. Any other entry is removed only where it is the publication's file, through the cell's [`state::remove_read`]. That opens the entry once, takes it aside while the name still holds the opened file, and unlinks it at the name aside only where the file's bytes, read through that one descriptor ahead of the move and behind it, are `line`; it moves every other file back. So a file that another writer renamed to the name stays, and so does an entry that takes the name while the removal runs. Where no entry stands at the name, or the entry there is another writer's and stays, `rolled_back` syncs the directory once and hands on the sync's error. It unlinks nothing by the record's name.
///
/// The publication's file is known by its bytes. [`published`] calls the cell's [`state::publish`], which drops the file it wrote, so the rollback knows the publication's file by its bytes alone, and a file of the line's own bytes that another writer renamed to the name behind the publication's rename is taken for the publication's.
fn rolled_back(
    dir: &Path,
    name: &str,
    line: &str,
    before: Option<(u64, u64)>,
) -> Result<(), String> {
    let failed = |error: io::Error| format!("{name}: {:?}", error.kind());
    let removed = match standing(dir, name).map_err(failed)? {
        None => false,
        now if now == before => return Ok(()),
        Some(_) => {
            let own = |bytes: &[u8]| bytes == line.as_bytes();
            state::remove_read(dir, name, line.len(), own).map_err(failed)?
        }
    };
    match removed {
        true => Ok(()),
        false => state::sync_directory(dir).map_err(failed),
    }
}

/// `published` publishes `line` at `name` in `dir` through the cell's [`state::publish`]. A publication that fails is rolled back by [`rolled_back`], which removes the file that this publication installed at the name and no other entry, so no record that this run wrote stands for the checker. Another writer's entry stays: the entry that stood at the name where the publication failed ahead of its rename, an entry at the publication's staging name, and a file that the publication found at the name behind its rename.
///
/// # Errors
///
/// The kind of the error of the look at the name ahead of the publication, with nothing written; else the publication's refusal, in words where the publication found another writer's file at the name behind its rename and else as the kind of its error, and behind it the refusal of the rollback where that failed.
pub(super) fn published(dir: &Path, name: &str, line: &str) -> Result<(), String> {
    let before = standing(dir, name).map_err(|error| format!("{:?}", error.kind()))?;
    let Err(error) = state::publish(dir, name, line.as_bytes()) else {
        return Ok(());
    };
    let refused = match state::replaced(&error) {
        true => "another writer's file took the record's name behind the rename".to_owned(),
        false => format!("{:?}", error.kind()),
    };
    let another = state::replaced(&error) || state::foreign_staging(&error);
    let rolled = match another {
        true => Ok(()),
        false => rolled_back(dir, name, line, before),
    };
    Err(match rolled {
        Ok(()) => refused,
        Err(kept) => format!("{refused}; the entry's removal: {kept}"),
    })
}

/// The record's line. `open` is the record of the open ahead of the counted work, `lines` the `BATCH` and the `WORK` line as printed, and `shipped_tick` whether the storage's install run is the cell's shipped one. The record's member `hits` holds the batch's count of hits. For a run with the word `each` that count is the count of fills, and the record names the word in a further member, [`HIT_KEYS`]; the record of a run with a count of hits holds no such member. The record's member `workload` holds the kind word and the SHA-256 that `given` read of the workload file whose sizes the run took. Its member `shape` states the shape of `given`, which is the shape the frame hands every attach of the run: for a shape record the run named, the record's values and the SHA-256 of its file, and for the harness's default its six values with no digest, so a reader compares two records by their values and need not know the default.
pub(super) fn line(
    given: &Given,
    open: &OpenRecord,
    lines: (&str, &str),
    shipped_tick: bool,
) -> String {
    let opened = open.json();
    let batch = &given.batch;
    let named = batch.shape.record.as_ref().map(Record::json);
    let shape = named.unwrap_or_else(|| json!(batch.shape.values()));
    let mut record = json!({
        "row": batch.row.word(),
        "seed": batch.pattern.seed,
        "fills": batch.pattern.keys,
        "hits": batch.hits(),
        "concurrency": batch.shape.concurrency,
        "open": opened["open"],
        "reason_code": opened["reason_code"],
        "format_version": opened["format_version"],
        "batch": lines.0,
        "work": lines.1,
        "shipped_tick": shipped_tick,
        "workload": {"kind": given.kind, "sha256": given.workload_sha256},
        "shape": shape,
    });
    if batch.hits == Hits::Each {
        record[HIT_KEYS] = Hits::EACH.into();
    }
    format!("{record}\n")
}

/// What `judged` reads of a record: the row, the count of the row's own requests, the seed and the concurrency, the open ahead of the counted work, the two lines, and whether the record names the word `each` in its member [`HIT_KEYS`]. `count` is the record's `fills` for row `fill` and its `hits` for row `hit`. `count`, `seed` and `concurrency` are each `None` where the record holds no unsigned whole number for it, and a line is `None` where the record holds no string for it. A run with the word `each` states its fills as its hits, whichever row it is: row `hit` sent one get of each filled key, and row `fill` sent none. So a record that names the word beside `hits` that are not its `fills` holds no count of either row. A null in the member's place reads as no member, as a null in a count's place reads as no count.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Read {
    pub(super) row: Row,
    pub(super) count: Option<u64>,
    pub(super) seed: Option<u64>,
    pub(super) concurrency: Option<u64>,
    pub(super) open: String,
    pub(super) reason_code: String,
    pub(super) format_version: u64,
    pub(super) batch: Option<String>,
    pub(super) work: Option<String>,
    pub(super) each: bool,
}

/// A member of the record that is judged as an unsigned whole number: a JSON integer token with no sign. Any other value in its place is no number, and is not read further.
#[derive(Deserialize)]
#[serde(untagged)]
enum Whole {
    Number(u64),
    Other(IgnoredAny),
}

impl Whole {
    fn number(member: Option<Self>) -> Option<u64> {
        match member {
            Some(Self::Number(number)) => Some(number),
            Some(Self::Other(_)) | None => None,
        }
    }
}

/// A member of the record that is judged as a string. Any other value in its place is no string.
#[derive(Deserialize)]
#[serde(untagged)]
enum Text {
    Text(String),
    Other(IgnoredAny),
}

impl Text {
    fn text(member: Option<Self>) -> Option<String> {
        match member {
            Some(Self::Text(text)) => Some(text),
            Some(Self::Other(_)) | None => None,
        }
    }
}

/// The members of a record that the checker reads, decoded by their names and their types. The decoding refuses a record that repeats one of them, where a map of JSON values would keep the last, and takes no object in a number's or a string's place. The member [`HIT_KEYS`] is a string where the record holds it, and a null in its place decodes as an absent member.
#[derive(Deserialize)]
struct Stored {
    row: String,
    open: String,
    reason_code: String,
    format_version: u64,
    #[serde(default)]
    hit_keys: Option<String>,
    #[serde(default)]
    fills: Option<Whole>,
    #[serde(default)]
    hits: Option<Whole>,
    #[serde(default)]
    seed: Option<Whole>,
    #[serde(default)]
    concurrency: Option<Whole>,
    #[serde(default)]
    batch: Option<Text>,
    #[serde(default)]
    work: Option<Text>,
}

/// `read` returns `None` for a text that is no JSON object with a row of `fill` or `hit`, the open's word and reason code as strings and its format version as an unsigned whole number, for an object that repeats a member the checker reads, and for an object whose member [`HIT_KEYS`] holds another value than the word `each`. A null in that member's place is no such value: the record reads as one with no such member.
pub(super) fn read(text: &str) -> Option<Read> {
    let object = text.trim_start().starts_with('{');
    let stored: Stored = serde_json::from_str(text).ok().filter(|_| object)?;
    let row = Row::parse(&stored.row)?;
    let each = match stored.hit_keys.as_deref() {
        None => false,
        Some(Hits::EACH) => true,
        Some(_) => return None,
    };
    let (fills, hits) = (Whole::number(stored.fills), Whole::number(stored.hits));
    let counted = match row {
        Row::Fill => fills,
        Row::Hit => hits,
    };
    Some(Read {
        row,
        count: counted.filter(|_| !each || fills == hits),
        seed: Whole::number(stored.seed),
        concurrency: Whole::number(stored.concurrency),
        open: stored.open,
        reason_code: stored.reason_code,
        format_version: stored.format_version,
        batch: Text::text(stored.batch),
        work: Text::text(stored.work),
        each,
    })
}
