//! The ignored case `judged` of the journal tenure: the checker of one cycle's measure run, in the form of the io2 case's. It reads the record that the case `measure` of this module published in the state directory, `cell-record`, and prints one line, `RESULT` and one JSON object of the six members the cell's `check` prints. Beside the record it reads the three samples files of the run, each for its digest, and it runs the tools' judge again, with the tools program of its own environment, over each file whose lines the record states as printed. It writes no file that stays: the tool runner's stage file is made and removed in the state directory. It reads no variable that names a device. The case compares no figure with a target: it holds each condition that the measure case held ahead of its print again from the numbers the record states, and each printed line to a judgement of its own, and `ok` is true where the record states exit 0, no cut and each of its three groups of rows as printed.
//!
//! - THE-RECORD-AND-ITS-SAMPLES: every condition is read from the record's own members, and each samples file that the record names a digest of is held to that digest ([`samples_held`]). A record of another form, run, cycle or kind, a record that lacks a member the case reads, a count that does not add up, a group that the record names withheld beside a printed line, and a samples file of other bytes than the ones the record names are each refused with words of their own, with exit 1 and no `RESULT` line.
//! - THE-CONDITIONS-AGAIN: a group stated as printed is refused where its stretch's numbers do not let it stand, and a group withheld with a word that the numbers give, `unrun`, `flight`, `unread`, `released`, `share`, `records` or `pass`, where the numbers read another word or none.
//! - MORE-THAN-IT-IS-TOLD: the stretches are held to the run's own, each once and in its order, and each to the counts that the workload of the record states for it ([`expected`]); the word `intact` of the pass is held to the proof and to the ended stage, as the io2 tenure's own rule has it, and to the stage that it encoded and paced; a group stated as printed stands beside a judge that ran over its file and refused nothing, and beside no failed seal; and a record whose exit is not 0 states by what.
//! - THE-JUDGE'S-LINES-BY-A-JUDGEMENT-OF-ITS-OWN: the lines of a group stated as printed are the ones that the judge prints for the group's samples file, by the roles and the shift that the record states for that file, value for value ([`rejudged`]). The file is read once into a sealed copy, the copy is held to the digest that the record names, and the judge reads the copy. A record whose lines no judge could print for its files, lines of another run or of another reduction, is refused.
//!
//! The record read is the one that stands at the name, whichever measure of the run and cycle published it: a run's name and a cycle name no attempt. The measure publishes its record ahead of its lines, so `ok` shows neither a normal exit of the measure nor a delivery of its lines: a caller takes `RESULT` for a measure only where that measure exited 0 and its lines were captured.

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use super::super::cell::inputs::{Inputs, Reader};
use super::super::cell::measure::{clock_us, tagged};
use super::super::cell::owner::FORM;
use super::super::cell::record::{RECORD, SAMPLES};
use super::super::cell::said;
use super::super::cell::state;
use super::super::cell::tools::{
    MEASURES, MEASURES_BYTES, Pinned, Printed, Tools, limits_as_errors, sha256_through, tool,
};
use super::super::cell::units::digest_formed;
use super::super::io2::admission::KIND;
use super::super::io2::tenure::SHARE_PERCENT;
use super::measure::{
    CAPTURE_SAMPLES, FILES, Filed, LOAD_SAMPLES, file_of, filed, id, judge_words, named, taken,
};
use super::run::Rows;

/// The reason of a run whose record states a cut, or an exit other than 0.
const CUT: &str = "judged:cut";
/// The reason of a run whose capture span's lines alone were withheld, under the 95 percent rule or for released time.
const CAPTURE_WITHHELD: &str = "judged:capture-withheld";
/// The reason of every other run that withheld a group of its rows.
const LINES: &str = "judged:lines";

/// The members of the cell's record that a run of exit 0 states as null.
const MARKS: [&str; 4] = ["teardown", "unstopped", "release", "limit"];

/// The seconds that the case gives its judge runs together: each run reads one samples file of the run, and a file of the kind's workload holds near 700,000 rows.
const JUDGE_S: u64 = 600;

const USAGE: &str = "\
judged reads cell-record, the record that the case measure of this module published in the state directory,
and the three samples files that the record names digests of, cell-samples-load, cell-samples and
cell-samples-capture, and prints one line: RESULT and one JSON object with the members ok, open, reason_code,
format_version, first_hit_ms and refill_s. It runs the tools' judge again over each samples file whose lines
the record states as printed, and holds those lines to the ones its own judge prints. Run its ignored case
behind the measure case of the same run and cycle:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::io2_journal::judged::judged --nocapture
Variables; every other variable of the measure case is left unread:
  KESTRIKE_CELL_RUN       the run's name, as the measure case reads it
  KESTRIKE_CELL_CYCLE     the cycle, a whole number
  KESTRIKE_CELL_STATE     the state directory, an absolute path with no .. component; the case reads four
                          files in it, and its tool runner makes and removes one stage file there
  KESTRIKE_CELL_TOOLS     the tools program of the case's own environment, as the measure case reads it:
                          the case runs measure-judge samples with --roles and --shift through it
  KESTRIKE_CELL_TOP       the checkout that the tools program is handed, as the measure case reads it
  KESTRIKE_CELL_WORKLOAD  the workload file of the run, which the judge holds each samples file to
ok is true where the record states exit 0, no cut and each of its three groups of rows as printed: the load's
rate, the two rows of the span journal and the two rows of the span journal-capture. Otherwise reason_code
reads judged:cut where the record states a cut or an exit other than 0, judged:capture-withheld where the
capture span's rows alone were withheld with the word share or released, and judged:lines for every other
group that was withheld. open, format_version, first_hit_ms and refill_s are null: the run makes no restart.
No figure is compared with a target.
Exit 0 where the line was printed, whether ok reads true or false. Exit 1 with no RESULT line:
where the state directory holds no cell-record or the record cannot be read;
where the record is of another form, run, cycle or kind, or is not, byte for byte, the text the measure case
writes for the value it parses to, with at most one line feed behind it;
where the record lacks a member this case reads, the member journal_run among them, which the record of
another entry's measure does not state;
where a count does not add up: a stretch whose records, sealed or written blocks are not the difference of its
two readings of the log, whose log reads fewer at its close than at its opening or more blocks written than
sealed, whose rows are not the mix that a stretch which closed held (a get or a fill refused or failed, a hit
in the load, another count of completed rows than the load's acknowledged fills, or than a span's hits and two
rows for each acknowledged fill), whose microseconds in flight and released pass its length, which states a
microsecond under a word beside no poll that read that word or more such polls than its polls and one closing
read, or whose most sealed blocks read unwritten lie below either of its two readings, or which states blocks
sealed at its boundary with no pass's start there, or with one neither a count nor the word unread; and a
member measures
that differs from the count of the ids its three groups state;
where the stretches are not the run's own, the load, the span journal and the span journal-capture, each once
and in that order as far as the run closed them, or where a stretch holds other counts than its workload's:
a load of another count of acknowledged fills than the population, a span whose hits and acknowledged fills
are together another count than the rate's rows of the steady seconds, or whose fills are another count than
the shift of the third samples file's miss keys;
where the pass's word intact is not what its proof, its ended stage and its early end state together, as the
io2 tenure's rule has it: intact beside no proof, beside a stage that did not end or beside what ended it
early, and not intact beside all three; or where it reads intact beside no unit, pace or encode of its stage;
where the record names two digests of the samples file at the cell's name, the span journal's;
where a group is named withheld beside a printed line, or is stated as printed with a word of why not, as
withheld with none, or as printed beside other ids than its rows', or states other lines than one of each of
its ids, in their order;
where a group is stated as printed beside a judge of its samples file that refused it or that did not run,
or beside other roles or another shift of that file than the run's own; and where any id is stated beside a
seal of the record that failed;
where a group is stated as printed and the numbers of its stretch do not let it stand: no stretch of its name,
for the span journal a poll or a microsecond in flight or released, a poll that could not read the storage's
word or another count of records than its acknowledged fills, for the span journal-capture a released poll or
microsecond, less than 95 percent of its length in flight, a
length of 0, another count of records than its acknowledged fills or a pass that did not run intact, and for
each printed group a log that the record does not state as open, or a samples digest of its file that is no
text of 64 lowercase hexadecimal digits;
where a group is withheld with one of the words unrun, flight, unread, released, share, records and pass and
the numbers read another word or none, or with the word cut beside no cut of the record;
where the record's exit contradicts its lines: exit 0 with no id stated, another exit with one, or exit 0
beside a teardown, unstopped, release or limit that is not null; where its exit is not 0 and its cut states
nothing;
and where a samples file that the record names a digest of is absent, is no regular file at its name or
holds other bytes than the ones of that digest;
and where the lines of a group stated as printed are not, value for value, the ones that the case's own judge
prints for the group's samples file by the roles and the shift that the record states: where that judge
refuses the file, cannot be run or does not end inside 600 seconds for the three files together, prints no
line of a row that the record states, or prints another value, low or high than the record's line.
Exit 1 as well where standard output refuses the line. Exit 2 with this text for a variable that is refused,
a tools program that cannot be pinned among them, and where the case cannot set the process to ignore
SIGXFSZ.";

fn usage(why: &str) -> i32 {
    said::said(format_args!("judged: {why}\n{USAGE}"));
    2
}

fn failed(why: &str) -> i32 {
    said::said(format_args!("judged: {why}"));
    1
}

/// The member `name` of `object`, or the refusal of an object that lacks it: a member that the record states as null is read as null, and one that it lacks is not.
fn stated<'r>(object: &'r Value, name: &str) -> Result<&'r Value, String> {
    (object.get(name)).ok_or_else(|| format!("the record states no {name}"))
}

/// The member `name` of `object` as an unsigned whole number, or the refusal of an object that lacks it or states another value there.
fn counted(object: &Value, name: &str) -> Result<u64, String> {
    let value = stated(object, name)?;
    (value.as_u64()).ok_or_else(|| format!("the record's {name} is no unsigned whole number"))
}

/// One stretch as the record states it: the counts the case holds its conditions to.
struct Stretch {
    phase: String,
    length_us: u64,
    hits: u64,
    fills: u64,
    records: u64,
    in_flight_us: u64,
    released_us: u64,
    /// The stretch's polls and closing read that read a pass in flight, that read one released and that could not read the storage's word.
    seen: [u64; 3],
}

/// The refusal of a stretch whose count `of` does not add up.
fn unsummed(phase: &str, of: &str) -> String {
    format!("{phase}: its count of {of} does not add up")
}

/// Reads one stretch of the record's `stretches` and holds its counts to each other: `records`, `sealed` and `written` are the differences of the log's two readings, neither reading of the log states more blocks written than sealed and the closing one states no less than the opening one, the rows are the mix that a stretch which closed held, the microseconds in flight and released are no more than the length, a microsecond under a word stands beside a poll that read that word, the polls by their word are no more than the stretch's polls and its one closing read, the most sealed blocks that a reading found unwritten lie at or above each of the two readings, and the boundary is stated by the capture span alone, as a count or as the word of a reading that failed. The mix: a stretch closes only where no get was refused or failed and no fill refused or failed; the load's rows are its acknowledged fills and no hit; and a span's rows are its hits and two rows for each acknowledged fill, the get that missed and the fill it queued.
fn stretch(value: &Value) -> Result<Stretch, String> {
    let phase = stated(value, "phase")?.as_str();
    let phase = phase.ok_or("the record's phase is no text")?.to_owned();
    let log = stated(value, "log")?;
    let (opened, closed) = (stated(log, "opened")?, stated(log, "closed")?);
    let mut behind = [0, 0];
    for name in ["records", "sealed", "written"] {
        let (from, to) = (counted(opened, name)?, counted(closed, name)?);
        if to.checked_sub(from) != Some(counted(value, name)?) {
            return Err(unsummed(&phase, name));
        }
    }
    for (at, read) in [opened, closed].into_iter().enumerate() {
        let unwritten = counted(read, "sealed")?.checked_sub(counted(read, "written")?);
        behind[at] = unwritten.ok_or_else(|| unsummed(&phase, "written"))?;
    }
    if counted(value, "sealed_unwritten_sampled_most")? < behind[0].max(behind[1]) {
        return Err(unsummed(&phase, "sealed_unwritten_sampled_most"));
    }
    // The load and the span "journal" have no pass's start at their boundary and state none; the capture span has one, and states the blocks that it sealed or that a reading beside it failed.
    let started = phase == "journal-capture";
    let bounded = match stated(value, "boundary_sealed")? {
        Value::Null => !started,
        Value::String(word) => started && word == "unread",
        blocks => started && blocks.as_u64().is_some(),
    };
    if !bounded {
        return Err(unsummed(&phase, "boundary_sealed"));
    }
    let mut unmet = 0u64;
    for name in ["refused", "failed", "fills_refused", "fills_failed"] {
        unmet = unmet.saturating_add(counted(value, name)?);
    }
    let (hits, fills) = (counted(value, "hits")?, counted(value, "fills")?);
    let rows = match phase.as_str() {
        "load" if hits == 0 => Some(fills),
        "load" => None,
        _ => fills
            .checked_mul(2)
            .and_then(|pairs| pairs.checked_add(hits)),
    };
    if unmet > 0 || rows != Some(counted(value, "completed")?) {
        return Err(unsummed(&phase, "completed"));
    }
    let (length_us, in_flight_us, released_us) = (
        counted(value, "length_us")?,
        counted(value, "in_flight_us")?,
        counted(value, "released_us")?,
    );
    if in_flight_us.saturating_add(released_us) > length_us {
        return Err(unsummed(&phase, "in_flight_us"));
    }
    let polls = counted(value, "polls")?;
    let seen = [
        counted(value, "polls_in_flight")?,
        counted(value, "polls_released")?,
        counted(value, "polls_unread")?,
    ];
    let read = seen
        .iter()
        .fold(0u64, |sum, count| sum.saturating_add(*count));
    let unseen = (in_flight_us > 0 && seen[0] == 0) || (released_us > 0 && seen[1] == 0);
    if unseen || read > polls.saturating_add(1) {
        return Err(unsummed(&phase, "polls"));
    }
    Ok(Stretch {
        phase,
        length_us,
        hits,
        fills,
        records: counted(value, "records")?,
        in_flight_us,
        released_us,
        seen,
    })
}

/// Holds the record's stretches to the run's own: the load, the span "journal" and the span "journal-capture", each once and in that order, as far as the run closed them, and each with the counts that the run's workload states for it. `working` states the workload's population, its rate and its steady seconds, and the record states under `samples_held` the count by which the second samples file's miss keys are raised, which is the first span's count of misses. A load that closed acknowledged one fill for each object of the population; a span that closed played the tape's steady rows, so its hits and its acknowledged fills are together the rate's rows of the steady seconds, and its fills are that count of misses, in both spans, since the second plays the first's rows. A record that states a stretch twice, out of its order or under another name, and one whose stretch holds other counts, is no record of a run of this case.
fn expected(journal: &Value, stretches: &[Stretch]) -> Result<(), String> {
    let order = ["load", "journal", "journal-capture"];
    let named = stretches.iter().map(|span| span.phase.as_str());
    if !named.eq(order.iter().copied().take(stretches.len())) {
        return Err(
            "the record's stretches are not the run's, each once and in its order".to_owned(),
        );
    }
    let working = stated(journal, "working")?;
    let population = counted(working, "population")?;
    let rate = counted(working, "requests_per_second")?;
    let rows = rate.checked_mul(counted(working, "steady_s")?);
    let misses = match stated(journal, "samples_held")? {
        Value::Null => None,
        held => Some(counted(stated(held, "capture")?, "shift")?),
    };
    for span in stretches {
        let held = match span.phase.as_str() {
            "load" => span.fills == population,
            _ => span.hits.checked_add(span.fills) == rows && Some(span.fills) == misses,
        };
        if !held {
            return Err(unsummed(&span.phase, "rows against its workload's"));
        }
    }
    Ok(())
}

/// The word that the numbers of `stretches` give for the lines of `rows`, or `None` where they let the lines stand: the measure case's own conditions, read again from what the record states. `unrun` where no stretch of the group's name closed; for the span "journal" `flight` for a poll or a microsecond in flight or released, `unread` for a poll that could not read the storage's word, and `records` for another count of records than its acknowledged fills; for the span "journal-capture" `released` for a released poll or microsecond, `share` for less than 95 percent of its length in flight or a length of 0, `records` as for the other span, and `pass` for a pass that did not run intact. The load's line is held to its stretch alone.
fn read(rows: Rows, stretches: &[Stretch], intact: bool) -> Option<&'static str> {
    let Some(span) = stretches.iter().find(|span| span.phase == rows.stretch()) else {
        return Some("unrun");
    };
    let held = span.length_us > 0
        && u128::from(span.in_flight_us) * 100
            >= u128::from(span.length_us) * u128::from(SHARE_PERCENT);
    let [in_flight, released, unread] = span.seen;
    let flown = span.in_flight_us > 0 || in_flight > 0;
    let freed = span.released_us > 0 || released > 0;
    match rows {
        Rows::Rate => None,
        Rows::Journal if flown || freed => Some("flight"),
        Rows::Journal if unread > 0 => Some("unread"),
        Rows::Capture if freed => Some("released"),
        Rows::Capture if !held => Some("share"),
        _ if span.records != span.fills => Some("records"),
        Rows::Capture if !intact => Some("pass"),
        _ => None,
    }
}

/// The name of a group of rows in the record, and of its stretch's samples file under `samples_sha256`.
fn named_in(rows: Rows) -> (&'static str, &'static str) {
    match rows {
        Rows::Journal => ("journal", "journal"),
        Rows::Capture => ("capture", "capture"),
        Rows::Rate => ("rate", "load"),
    }
}

/// What the samples file of the group `rows` holds of the tape, as the record `run` states it under `samples_held`, held to the run's own form of that file: the load's file holds the load rows, each span's file the steady rows, and the miss keys of the second span's file alone are raised, by the count that the record states for it, which [`expected`] holds to the first span's fills. The judge of the file was told these words, and the case tells its own judge the same.
fn formed(run: &Value, rows: Rows) -> Result<Filed, String> {
    let (name, file) = named_in(rows);
    let held = stated(run, "samples_held")?;
    let shift = |file: &str| counted(stated(held, file)?, "shift");
    let own = filed(shift("capture")?)[file_of(rows)];
    let roles = stated(stated(held, file)?, "roles")?.as_str();
    match roles == Some(own.roles) && shift(file)? == own.shift {
        true => Ok(own),
        false => Err(format!(
            "{name}: its samples file is held by other roles or another shift than the run's own"
        )),
    }
}

/// One group of the record's `rows`, held to the record's own numbers: whether it is stated as printed, with the word that withheld it and the count of the ids it states. A group is stated as printed with no word, the ids of its rows, each once and in their order, and one whole line under each id, or as withheld with a word, no id and no line. A printed group's stretch lets it stand by the numbers ([`read`]), the record states that the tenure's log read open, its samples file states a digest, a judge ran over that file and refused nothing, and the file's roles and shift are the run's own for it ([`formed`]); a group withheld with a word that the numbers give reads that word by them, and one withheld as `cut` stands beside a cut of the record. A stretch of the record states the log's reading at both of its ends, and the measure case cuts a stretch whose log reads not open at either, so a stretch that states both readings met the open-log condition of its rows.
fn group(
    record: &Value,
    (rows, kind): (Rows, &str),
    (stretches, intact): (&[Stretch], bool),
) -> Result<(bool, Option<String>, u64), String> {
    let run = stated(record, "journal_run")?;
    let (name, file) = named_in(rows);
    let stated_rows = stated(stated(run, "rows")?, name)?;
    let printed = stated(stated_rows, "printed")?.as_bool();
    let printed = printed.ok_or_else(|| format!("{name}: printed is neither true nor false"))?;
    let withheld = match stated(stated_rows, "withheld")? {
        Value::Null => None,
        Value::String(word) => Some(word.clone()),
        _ => return Err(format!("{name}: withheld is neither null nor a text")),
    };
    let targets = stated(stated_rows, "targets")?.as_array();
    let targets = targets.ok_or_else(|| format!("{name}: targets is no list"))?;
    let lines = stated(stated_rows, "lines")?.as_array();
    let lines = lines.ok_or_else(|| format!("{name}: lines is no list"))?;
    let (measures, suffix) = named(rows);
    let own: Vec<Value> = (measures.iter())
        .map(|measure| Value::from(id(kind, measure, suffix)))
        .collect();
    let by_numbers = read(rows, stretches, intact);
    match (printed, &withheld) {
        (false, Some(_)) if !targets.is_empty() || !lines.is_empty() => {
            return Err(format!("{name}: named withheld beside a printed line"));
        }
        (true, Some(_)) | (false, None) => {
            return Err(format!(
                "{name}: stated as printed with a word of why not, or as withheld with none"
            ));
        }
        (true, None) => {
            if targets != &own {
                return Err(format!(
                    "{name}: stated as printed beside other ids than its rows'"
                ));
            }
            let headed = |(line, id): (&Value, &Value)| {
                let head = id
                    .as_str()
                    .map(|id| format!("MEASURE {{\"target\": \"{id}\", "));
                (line.as_str().zip(head)).is_some_and(|(line, head)| line.starts_with(&head))
            };
            if lines.len() != own.len() || !lines.iter().zip(&own).all(headed) {
                return Err(format!(
                    "{name}: stated as printed beside other lines than one of each of its ids"
                ));
            }
            if let Some(word) = by_numbers {
                return Err(format!(
                    "{name}: stated as printed beside a stretch that reads {word}"
                ));
            }
            if stated(run, "log_open")? != &Value::Bool(true) {
                return Err(format!(
                    "{name}: stated as printed beside a log that did not read open"
                ));
            }
            let digest = stated(stated(run, "samples_sha256")?, file)?.as_str();
            if !digest.is_some_and(digest_formed) {
                return Err(format!(
                    "{name}: stated as printed beside no digest of its samples"
                ));
            }
            let ran = stated(stated(run, "judged")?, file)? == &Value::Bool(true);
            if !ran || !stated(stated(run, "judge")?, file)?.is_null() {
                return Err(format!(
                    "{name}: stated as printed beside a judge of its samples that refused them or did not run"
                ));
            }
            formed(run, rows)?;
        }
        (false, Some(word)) => {
            let numbered = [
                "unrun", "flight", "unread", "released", "share", "records", "pass",
            ];
            if numbered.contains(&word.as_str()) && by_numbers != Some(word.as_str()) {
                return Err(format!(
                    "{name}: withheld as {word} beside a stretch that reads {by_numbers:?}"
                ));
            }
            if word == "cut" && stated(record, "cut")?.is_null() {
                return Err(format!(
                    "{name}: withheld as cut beside no cut of the record"
                ));
            }
        }
    }
    Ok((printed, withheld, targets.len() as u64))
}

/// The `RESULT` object of the measure run whose record is `text`, where that record is the journal case's, of the cell's form and of `run`, `cycle` and `kind`; otherwise what kept the record from being read as that run's. `text` is the measure case's serialized form of the value it parses to, with at most one line feed behind it: the comparison refuses a member stated twice at any depth, since the parser keeps the last value of a name. The record's stretches are each held to their own counts ([`stretch`]) and together to the run's own stretches and their workload's counts ([`expected`]), its pass where it reads intact to no early end and a stage that it encoded and paced, its two digests of the samples file at the cell's name to each other, its three groups to the stretches' numbers ([`group`]), its `measures` to the ids the groups state, and its exit to its lines: exit 0 stands beside one id or more and the cell's marks of an end that is not clean as null, another exit beside no id, and an exit other than 0 beside a cut that states by what. `ok` is true where the record states exit 0, no cut and each group as printed. The reasons stand in this order: [`CUT`] for a cut or an exit other than 0, [`CAPTURE_WITHHELD`] where the capture span's group alone is withheld, with the word `share` or `released`, and [`LINES`] for every other group withheld. The object holds the six members of the cell's `check`, four of them null: the run makes no restart.
pub(super) fn resulted(text: &str, (run, cycle): (&str, u64), kind: &str) -> Result<Value, String> {
    let record: Value =
        serde_json::from_str(text).map_err(|_| "the record is no JSON text".to_owned())?;
    let written = record.to_string();
    if written != text.strip_suffix('\n').unwrap_or(text) {
        return Err("the record is not the text the measure case writes".to_owned());
    }
    let own = record["form"] == FORM
        && record["run"] == run
        && record["cycle"] == cycle
        && record["kind"] == kind;
    if !own {
        return Err("the record is of another form, run, cycle or kind".to_owned());
    }
    let journal = stated(&record, "journal_run")?;
    let exit = (stated(&record, "exit")?.as_i64()).ok_or("the record's exit is no whole number")?;
    let cut = match stated(&record, "cut")? {
        Value::Null => false,
        Value::String(_) => true,
        _ => return Err("the record's cut is neither null nor a text".to_owned()),
    };
    let listed = stated(journal, "stretches")?.as_array();
    let listed = listed.ok_or("the record's stretches is no list")?;
    let stretches = listed.iter().map(stretch).collect::<Result<Vec<_>, _>>()?;
    expected(journal, &stretches)?;
    let intact = match stated(journal, "pass")? {
        Value::Null => false,
        pass => {
            let intact = stated(pass, "intact")? == &Value::Bool(true);
            let early = !stated(pass, "ended")?.is_null();
            let proven = stated(pass, "proven")? == &Value::Bool(true);
            let stage_ended = stated(pass, "stage_ended")? == &Value::Bool(true);
            let staged = counted(pass, "units")? > 0
                && counted(pass, "pace_us")? > 0
                && !stated(pass, "encode_us")?.is_null();
            // The io2 tenure's rule of the word: a pass reads intact where the storage proved its cut, it reached its ended stage and nothing ended it early, and nowhere else.
            if intact != (proven && stage_ended && !early) {
                return Err("the record's pass reads intact beside no proof, a stage that did not end or what ended it early, or reads not intact beside all three".to_owned());
            }
            // A pass reads intact only behind a stage of one unit or more that it encoded and paced.
            if intact && !staged {
                return Err(
                    "the record's pass reads intact beside no unit, pace or encode of its stage"
                        .to_owned(),
                );
            }
            intact
        }
    };
    let samples = stated(journal, "samples_sha256")?;
    if stated(&record, "samples_sha256")? != stated(samples, "journal")? {
        return Err(
            "the record names two digests of the samples file at the cell's name".to_owned(),
        );
    }
    let numbers = (stretches.as_slice(), intact);
    let mut ids = 0u64;
    let mut groups = Vec::new();
    for rows in [Rows::Journal, Rows::Capture, Rows::Rate] {
        let (printed, withheld, stated_ids) = group(&record, (rows, kind), numbers)?;
        ids += stated_ids;
        groups.push((rows, printed, withheld));
    }
    if counted(&record, "measures")? != ids {
        return Err("the record's measures does not add up to the ids its rows state".to_owned());
    }
    // The cell's seal states its failure under `unsynced`, a member that a sealed record does not hold; no line of such a run was printed.
    let unsealed = record.get("unsynced").is_some_and(|kind| !kind.is_null());
    if unsealed && ids > 0 {
        return Err("the record states an id beside a seal that failed".to_owned());
    }
    let mut marked = false;
    for mark in MARKS {
        marked |= !stated(&record, mark)?.is_null();
    }
    if (exit == 0) != (ids > 0) || (exit == 0 && marked) {
        return Err("the record's exit contradicts its lines or its end".to_owned());
    }
    // A run that printed no line states by what: the step that cut it, what refused it, or what withheld each of its groups.
    if exit != 0 && !cut {
        return Err("the record's exit is not 0 and its cut states nothing".to_owned());
    }
    let printed = |of: Rows| {
        groups
            .iter()
            .any(|(rows, printed, _)| *rows == of && *printed)
    };
    let capture_alone = printed(Rows::Journal) && printed(Rows::Rate) && {
        let word = |(rows, _, word): &(Rows, bool, Option<String>)| {
            (*rows == Rows::Capture).then(|| word.clone()).flatten()
        };
        let word = groups.iter().find_map(word);
        matches!(word.as_deref(), Some("share" | "released"))
    };
    let whole = groups.iter().all(|(_, printed, _)| *printed);
    let reason = match (cut || exit != 0, capture_alone, whole) {
        (true, _, _) => Some(CUT),
        (false, true, _) => Some(CAPTURE_WITHHELD),
        (false, false, false) => Some(LINES),
        (false, false, true) => None,
    };
    Ok(json!({
        "ok": reason.is_none(),
        "open": null,
        "reason_code": reason,
        "format_version": null,
        "first_hit_ms": null,
        "refill_s": null,
    }))
}

/// The digests that the record `text` names for the run's three samples files, the load's, the span "journal"'s and the capture span's, by the files' names in the state directory: `None` for a file the run did not publish. `text` is a record that [`resulted`] read.
fn named_samples(text: &str) -> Result<[(&'static str, Option<String>); 3], String> {
    let record: Value =
        serde_json::from_str(text).map_err(|_| "the record is no JSON text".to_owned())?;
    let samples = stated(stated(&record, "journal_run")?, "samples_sha256")?;
    let named = |member: &str| match stated(samples, member)? {
        Value::Null => Ok(None),
        Value::String(digest) if digest_formed(digest) => Ok(Some(digest.clone())),
        _ => Err(format!(
            "the record's digest of its {member} samples is no digest"
        )),
    };
    Ok([
        (LOAD_SAMPLES, named("load")?),
        (SAMPLES, named("journal")?),
        (CAPTURE_SAMPLES, named("capture")?),
    ])
}

/// Holds each samples file that the record names a digest of to that digest: the file at its name in the state directory `state`, a regular file opened with no link followed, whose bytes are hashed through. A file that the record names no digest of is not read. A record can state a digest beside a file that another writer replaced behind the run's end, and a row read from the record then rests on samples that the directory no longer holds.
///
/// # Errors
///
/// The file's name with what kept it from being read, or with the refusal of bytes that are not the ones the record names.
pub(super) fn samples_held(
    state: &std::path::Path,
    named: &[(&'static str, Option<String>); 3],
) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    for (name, digest) in named {
        let Some(digest) = digest else { continue };
        let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
        let mut options = std::fs::OpenOptions::new();
        let opened = options
            .read(true)
            .custom_flags(flags)
            .open(state.join(name));
        let file = opened.map_err(|error| format!("{name}: {:?}", error.kind()))?;
        let regular = file.metadata().is_ok_and(|meta| meta.is_file());
        if !regular {
            return Err(format!("{name}: no regular file"));
        }
        let found = sha256_through(&file).map_err(|error| format!("{name}: {:?}", error.kind()))?;
        if &found != digest {
            return Err(format!(
                "{name}: its bytes are not the ones whose digest the record names"
            ));
        }
    }
    Ok(())
}

/// The judge's line behind `printed`, a line as the run printed it: the judge's text with the io2 case's member set behind it. `None` for a line of another form.
fn unmembered(printed: &str) -> Option<String> {
    let (body, member) = printed.split_once(", \"members\": {\"warm_install_run\": ")?;
    let tick = member.strip_suffix("}}")?;
    let digits = !tick.is_empty() && tick.bytes().all(|byte| byte.is_ascii_digit());
    digits.then(|| format!("{body}}}"))
}

/// A judge run of the case's own over one samples file of the state directory: the file's name there, the digest that the record names for it and what the file holds of the tape, to the judge's exit code and what it printed, or to what kept the judge from running over the bytes of that digest.
pub(super) type Rejudge<'j> = &'j dyn Fn(&str, &str, Filed) -> Result<(i32, String), String>;

/// Holds the lines of each group that the record `text` states as printed to a judgement of the case's own: `judge` runs over the group's samples file, by the roles and the shift that the record states for it ([`formed`]), and the lines it prints for the group's measures, each under its row's id, are the record's lines, value for value, each with its member taken off ([`unmembered`]). `text` is a record that [`resulted`] read. A record states its lines beside the digest of a file, and a file is what a judge reduces: lines that no judge prints for the file of that digest, by those roles and that shift, are lines of another file, of another reduction or of no run.
///
/// # Errors
///
/// The group's name with what kept the judge from running, with the judge's refusal of the file, or with the refusal of lines that are not the judge's.
pub(super) fn rejudged(text: &str, kind: &str, judge: Rejudge<'_>) -> Result<(), String> {
    let record: Value =
        serde_json::from_str(text).map_err(|_| "the record is no JSON text".to_owned())?;
    let run = stated(&record, "journal_run")?;
    for rows in [Rows::Rate, Rows::Journal, Rows::Capture] {
        let (name, file) = named_in(rows);
        let stated_rows = stated(stated(run, "rows")?, name)?;
        if stated(stated_rows, "printed")? != &Value::Bool(true) {
            continue;
        }
        let unjudged = |why: String| format!("{name}: the judge of its samples file: {why}");
        let digest = stated(stated(run, "samples_sha256")?, file)?.as_str();
        let digest = digest.ok_or_else(|| unjudged("the record names no digest".to_owned()))?;
        let ran = judge(FILES[file_of(rows)], digest, formed(run, rows)?).map_err(unjudged)?;
        let printed = taken((ran.0, &ran.1), kind, named(rows)).map_err(unjudged)?;
        let (measures, suffix) = named(rows);
        let own = |measure: &&str| {
            let head = format!("MEASURE {{\"target\": \"{}\", ", id(kind, measure, suffix));
            printed.iter().find(|line| line.starts_with(&head)).cloned()
        };
        let own: Vec<Option<String>> = measures.iter().map(own).collect();
        let lines = stated(stated_rows, "lines")?.as_array();
        let lines = lines.ok_or_else(|| format!("{name}: lines is no list"))?;
        let recorded = lines.iter().map(|line| line.as_str().and_then(unmembered));
        let recorded: Vec<Option<String>> = recorded.collect();
        if own.contains(&None) || own != recorded {
            return Err(format!(
                "{name}: its lines are not the ones that the judge prints for its samples file by the roles and the shift the record states"
            ));
        }
    }
    Ok(())
}

/// The case's own judge over the state directory `state`, with the tools program `tools` of `inputs`, under the reading `limit_us` of the machine's clock: the samples file at `name` is opened with no link followed and read once into a sealed copy, the copy is held to `digest`, and `measure-judge samples` runs over the copy by the words of the measure case's judge ([`judge_words`]), through the cell's tool runner.
fn judge_of(
    (inputs, tools): (&Inputs, &Tools),
    limit_us: u64,
    (name, digest, filed): (&str, &str, Filed),
) -> Result<(i32, String), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let unread = |error: std::io::Error| format!("{name}: {:?}", error.kind());
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut options = std::fs::OpenOptions::new();
    let opened = options.read(true).custom_flags(flags);
    let mut file = opened.open(inputs.state.join(name)).map_err(unread)?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(format!("{name}: no regular file"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(unread)?;
    let copy = Pinned::of(&bytes).map_err(unread)?;
    drop(bytes);
    if copy.sha256() != digest {
        return Err(format!(
            "{name}: its bytes are not the ones whose digest the record names"
        ));
    }
    let words = judge_words(&inputs.workload, &copy.path(), filed);
    let words: Vec<&OsStr> = words.iter().map(OsString::as_os_str).collect();
    let mut now = clock_us;
    let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
    tool((inputs, tools), &words, (MEASURES, MEASURES_BYTES), clock)
}

/// What the case's judge runs stand on, read from `var` beside the run, the cycle and the state directory `state`: the tools program, pinned as the measure case pins it, the checkout it is handed and the workload file. The cell's tool runner reads three members of the cell's inputs, the state directory for its stage file, the checkout and the tools' path for a refused start, and the judge's words a fourth, the workload; every other member is the measure run's and is left as nothing here.
fn judging(
    reader: &Reader<'_>,
    (run, cycle): (&str, u64),
    state: &Path,
) -> Result<(Inputs, Tools), String> {
    let (tools, top) = (reader.path("TOOLS")?, reader.path("TOP")?);
    let workload = reader.path("WORKLOAD")?;
    let pinned = Tools::pinned(&tools).map_err(|_| Reader::name("TOOLS"))?;
    let inputs = Inputs {
        run: run.to_owned(),
        cycle,
        device: PathBuf::new(),
        bytes: 0,
        state: state.to_owned(),
        limit_s: JUDGE_S,
        wc_manifest: PathBuf::new(),
        workload,
        seed: 0,
        commit: String::new(),
        tools,
        top,
        class: String::new(),
        targets: None,
        shape: None,
        step: None,
        hugepages: None,
        admitted_serial: None,
        volume_rates: None,
        composed: false,
    };
    Ok((inputs, pinned))
}

/// The case over `var`, for a record of `kind`, with `out` as its standard output: exit 0 behind the `RESULT` line, exit 1 and no line where the state directory holds no record that [`resulted`] reads as this run's, holds a samples file that is not the one the record names ([`samples_held`]), or holds a file whose judge, run by the case with the tools program of its own environment, prints other lines than the record states ([`rejudged`]), exit 1 as well where `out` refuses the line, and exit 2 with the usage text for a refused variable. The record is read once, as a regular file of at most the cell's bound of a state text, with no link followed at its name.
pub(super) fn judged_as(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    kind: &str,
    out: &mut impl Write,
) -> i32 {
    let reader = Reader(var);
    let read = (reader.run()).and_then(|run| Ok((run, reader.number("CYCLE")?)));
    let (run, cycle) = match read {
        Ok(scope) => scope,
        Err(name) => return usage(&name),
    };
    let state = match reader.path("STATE") {
        Ok(state) if !state.components().any(|part| part == Component::ParentDir) => state,
        _ => return usage(&Reader::name("STATE")),
    };
    let (inputs, tools) = match judging(&reader, (&run, cycle), &state) {
        Ok(judging) => judging,
        Err(name) => return usage(&name),
    };
    let text = match state::read(&state, RECORD) {
        Ok(Some(text)) => text,
        Ok(None) => return failed(&format!("the state directory holds no {RECORD}")),
        Err(error) => return failed(&format!("{RECORD}: {:?}", error.kind())),
    };
    let result = match resulted(&text, (&run, cycle), kind) {
        Ok(result) => result,
        Err(why) => return failed(&format!("{RECORD}: {why}")),
    };
    if let Err(why) = named_samples(&text).and_then(|named| samples_held(&state, &named)) {
        return failed(&why);
    }
    let limit_us = clock_us().map_or(0, |now| now.saturating_add(JUDGE_S * 1_000_000));
    let judge = |name: &str, digest: &str, filed: Filed| {
        judge_of((&inputs, &tools), limit_us, (name, digest, filed))
    };
    if let Err(why) = rejudged(&text, kind, &judge) {
        return failed(&why);
    }
    match tagged(out, "RESULT", &result.to_string()) {
        Ok(()) => 0,
        Err(error) => failed(&format!("standard output: {:?}", error.kind())),
    }
}

/// The checker of a measure run of the journal tenure; it ends the process with the command's status, since libtest's own failure status is 101. It ignores `SIGXFSZ` ahead of the case, so a write of the line that meets the process's file size limit returns an error and the case ends with exit 1.
#[test]
#[ignore = "needs a cell: the state directory of a run of this module's measure case, and KESTRIKE_CELL_RUN, KESTRIKE_CELL_CYCLE and KESTRIKE_CELL_STATE as that run had them"]
fn judged() {
    said::entered();
    let status = match limits_as_errors() {
        Ok(()) => judged_as(&|name| std::env::var_os(name), KIND, &mut Printed),
        Err(reason) => usage(&reason),
    };
    std::process::exit(status);
}
