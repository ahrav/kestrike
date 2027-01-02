//! The record of one complete run, `cell-batch.<run>.<cycle>` in the state directory: what the run was given, the open ahead of its counted work and the lines it printed, and for a run that reads its fills back its second open.
//!
//! `measure` publishes the record once, behind its last printed line, the frame's close and the release, and only for a run that ran whole. `judged` reads it. A run that is cut publishes none, and an admitted run first removes the record an earlier run of its run and cycle left.

use std::fs::File;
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

/// The member that the record of a run with the word `each` holds beside the others, with that word. A run of row `hit` with the word sent one get of each filled key as its counted work, and a run of row `fill` sent them behind its counted fills, to read them back; the record of either states its `fills` as its `hits`. The record of a run with a count of hits holds no such member.
pub(super) const HIT_KEYS: &str = "hit_keys";

pub(super) fn name(run: &str, cycle: u64) -> String {
    format!("{PREFIX}{run}.{cycle}")
}

/// `retired` removes the record an earlier run left at `name` in `dir`, so that a run that is cut leaves none. Ahead of it, it removes the entry at the record's name aside of this process ([`state::aside_name`]), where an earlier batch of this process number that stopped inside a rollback left one: that entry would refuse this run's own rollback. An entry at either name that is no regular file stays and is refused, with nothing removed. Where no entry stands at the record's name, `retired` unlinks nothing by it: it syncs the directory, which carries an unlink that an earlier call made and no sync followed, and hands on the sync's error.
///
/// A retirement that is refused ahead of its unlink of the record, at an entry that is no regular file, at the name aside or at an unlink that fails, leaves the record standing. One that fails behind that unlink, at the directory's sync, leaves no record at the name and hands on the sync's error.
pub(super) fn retired(dir: &Path, name: &str) -> Result<(), String> {
    let failed = |name: &str, error: io::Error| format!("{name}: {:?}", error.kind());
    let stands = |name: &str| match std::fs::symlink_metadata(dir.join(name)) {
        Ok(entry) if entry.is_file() => Ok(true),
        Ok(_) => Err(format!("{name}: no regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(failed(name, error)),
    };
    let aside = state::aside_name(name);
    let (left_aside, recorded) = (stands(&aside)?, stands(name)?);
    if left_aside {
        state::remove(dir, &aside).map_err(|error| failed(&aside, error))?;
    }
    let retired = match recorded {
        true => state::remove(dir, name),
        false => state::sync_directory(dir),
    };
    retired.map_err(|error| failed(name, error))
}

/// `rolled_back` removes `wrote`, the file that a failed publication handed back, from `name` in `dir`, and no other entry. It removes through the cell's [`state::unlinked`], which takes the entry aside only while the name holds `wrote` by device and inode, compares it there again and unlinks the name aside, under the limit that its doc states. So an entry of another file stays, one of the same bytes included. An entry that takes the name between the comparison and the removal is not seen: where that is a further link of `wrote`, the record stands and `rolled_back` returns no error. Where the name is vacant or holds another file, `rolled_back` unlinks nothing, makes one further sync of the directory and hands on that sync's error; a sync that passes there does not prove the changes of an earlier failed sync durable.
fn rolled_back(dir: &Path, name: &str, wrote: &File) -> Result<(), String> {
    let failed = |error: io::Error| format!("{name}: {:?}", error.kind());
    match state::unlinked(dir, name, wrote) {
        Ok(true) => Ok(()),
        Err(error) if !state::replaced(&error) => Err(failed(error)),
        Ok(false) | Err(_) => state::sync_directory(dir).map_err(failed),
    }
}

/// `published` publishes `line` at `name` in `dir` through the cell's [`state::published`]. Where the publication fails and hands back the file it wrote, [`rolled_back`] removes that file from the name. Where it hands no file back, nothing is removed. So the record that this run wrote stands for the checker behind a refusal where that removal fails ahead of its rename aside or does not see it, and where the publication's unlock of the written file failed behind its rename, which hands no file back. Another writer's entry stays: the entry at the name where the publication failed ahead of its rename, an entry at the publication's staging name, and a file that the publication or the rollback found at the name behind the rename. Such a file can be a record that the checker reads.
///
/// # Errors
///
/// The publication's refusal, in words where a look behind the publication's rename found another file at the name than the one it wrote, and else as the kind of its error, and behind it the refusal of the rollback where that failed. Those words name no instant at which the other file came: it can have stood at the staging name, where the publication's own rename installed it.
pub(super) fn published(dir: &Path, name: &str, line: &str) -> Result<(), String> {
    let (wrote, published) = state::published(dir, name, line.as_bytes());
    let Err(error) = published else {
        return Ok(());
    };
    let refused = match state::replaced(&error) {
        true => "a look behind the rename found another file at the record's name".to_owned(),
        false => format!("{:?}", error.kind()),
    };
    let rolled = wrote.map_or(Ok(()), |wrote| rolled_back(dir, name, &wrote));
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

/// The record's line for a run that read its fills back: the members of [`line`] over the cold open `open` of its fills, with the `BLANK` and the `READ` line as printed in the members `blank` and `read` and the word of the warm open `reopened` ahead of its gets in `read_open`, which no other record holds.
pub(super) fn line_read_back(
    given: &Given,
    (open, reopened): (&OpenRecord, &OpenRecord),
    [blank, batch, work, read]: [&str; 4],
    shipped_tick: bool,
) -> String {
    let line = line(given, open, (batch, work), shipped_tick);
    let mut record: serde_json::Value = serde_json::from_str(&line).expect("a record's line");
    record["blank"] = blank.into();
    record["read"] = read.into();
    record["read_open"] = reopened.open.word().into();
    format!("{record}\n")
}

/// What `judged` reads of a record: the row, the count of the row's own requests, the seed and the concurrency, the open ahead of the counted work, the two lines, and whether the record names the word `each` in its member [`HIT_KEYS`]. `count` is the record's `fills` for row `fill` and its `hits` for row `hit`. `count`, `seed` and `concurrency` are each `None` where the record holds no unsigned whole number for it, and a line is `None` where the record holds no string for it. A run with the word `each` states its fills as its hits, whichever row it is: each sent one get of each filled key, row `hit` as its counted work and row `fill` behind it. So a record that names the word beside `hits` that are not its `fills` holds no count of either row. A null in the member's place reads as no member, as a null in a count's place reads as no count. `read` and `read_open` are the `READ` line and the word of the open ahead of its gets, and `blank` is the `BLANK` line, each `None` where the record holds no string for it.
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
    pub(super) blank: Option<String>,
    pub(super) read: Option<String>,
    pub(super) read_open: Option<String>,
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
    #[serde(default)]
    blank: Option<Text>,
    #[serde(default)]
    read: Option<Text>,
    #[serde(default)]
    read_open: Option<Text>,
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
        blank: Text::text(stored.blank),
        read: Text::text(stored.read),
        read_open: Text::text(stored.read_open),
    })
}
