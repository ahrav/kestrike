//! The checker of one run of `measure`: it reads the run's record and prints the cell's result line from it.
//!
//! `RESULT` holds the six members of the cell's `check`, written in its order. The run measures no recovery, so `first_hit_ms` and `refill_s` are null. `ok` is false under `judged:lines` where the record lacks one of the two printed lines, its `BATCH` line is no single line with an object that states the record's row, seed and concurrency and that row's own count (the record's fills for row `fill`, its hits for row `hit`), that count is no count of a batch the measure sends, from 1 to 16777216, the record's concurrency is none the measure admits, from 1 to 1024, or its `WORK` line holds no digest of eight lowercase hexadecimal digits, and under `judged:open` where row `hit` opened otherwise than warm or row `fill` otherwise than cold. Where no readable record of the run and cycle stands the checker prints no line, says `judged:cut` and exits 1.
//!
//! For the record of a run with the word `each`, which holds the member `hit_keys` with that word, `RESULT` holds a seventh member, `hit_keys`, with the same word, and for every other record it holds the six alone. Such a record states its fills as its hits, whichever row it is: a run of row `hit` with the word sends one get of each filled key as its counted work, and a run of row `fill` sends them behind its counted fills, to read them back. So a record that names the word beside hits that are not its fills reads `judged:lines`, as one with no count of its row does. A record of row `fill` with the word is held to that reading too: it reads `judged:lines` where its member `blank` holds no `BLANK` line of a whole number above 0, or its member `read` no `READ` line of a digest, a count of bytes and two zeroes, where that count is whole units of 4096 bytes, one or more for each fill of the record, and `judged:open` where its member `read_open` holds another word than warm. The record holds the digest of the workload file and none of its classes, so the checker cannot sum the units that its keys take, as the run does. A record that holds another value than the word in that member is no readable record; a null in the member's place reads as no member. The checker holds the record's mode and its counts, and does not hold which keys the run read: the cases of the run hold that.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };
}

use std::io::Write;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use super::super::cell::commands::Var;
use super::super::cell::inputs::{CONCURRENCY_MAX, Reader};
use super::super::cell::measure::tagged;
use super::super::cell::owner::Opened;
use super::super::cell::said::{entered, said};
use super::super::cell::state;
use super::super::cell::tools::{Printed, limits_as_errors};
use super::given::COUNT_MAX;
use super::record::{self, Read};
use super::requests::{Hits, Row};
use crate::storage::IO_UNIT;

pub(super) const USAGE: &str = "\
batch judged: the result line of one run of the batch measure, from the run's record.
Run the ignored case by its exact name:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::batch::judged::judged --nocapture
Required variables:
  KESTRIKE_CELL_RUN          the run's name: 1 to 64 of A-Z a-z 0-9 . _ -
  KESTRIKE_CELL_CYCLE        the cycle, a whole number
  KESTRIKE_CELL_STATE        the state directory of the run, an absolute path
The checker runs as a user that reads the state directory: root, for a directory the batch measure admitted.
It reads the record that stands at the name. A measure that is admitted removes the earlier record of its run and
cycle. One that exits 2 ahead of that removal leaves it, and one whose removal fails behind its unlink, at the
directory's sync, exits 2 with the record gone, so a caller takes a result for a measure only where that measure
exited 0.
Exit 0: RESULT was printed, an object of ok, open, reason_code, format_version, first_hit_ms and refill_s. ok is
false with the reason code judged:lines where the record lacks a printed line, its BATCH line is no single line
with an object that states, each once, the record's row, seed and concurrency and that row's own count (the
record's fills for row fill, its hits for row hit), that count is no whole number from 1 to 16777216, the
record's concurrency is no whole number from 1 to 1024, or its
WORK line holds no digest of eight lowercase
hexadecimal digits, and with judged:open where row hit opened
otherwise than warm or row fill otherwise than cold; else reason_code is the open's. For the record of a run
with KESTRIKE_CELL_HITS=each, which holds the member hit_keys with the word each, the object holds a seventh
member, hit_keys, with that word, and for every other record the six alone. Such a record states its fills as
its hits. A record that
names the word beside hits that are not its fills reads judged:lines. For row fill with the word the checker
also holds what read the fills back: ok is false with judged:lines where the record's member blank holds no line
BLANK of a whole number above 0, or its member read no line READ of a digest, a count of bytes that is whole units
of 4096 bytes, one or more for each fill, and two zeroes, and with judged:open where its member read_open is
not warm; the members open, reason_code and format_version are those of the cold open ahead of the fills. The
checker holds the record's mode and its counts, and not which keys the run read. Exit 1: no readable record
cell-batch.<run>.<cycle> stands (judged:cut, with the kind of the read's error where the read failed), as where
the record's hit_keys holds another value than the word each, a null apart, which reads as no member, or standard
output refused the line. Exit 2: this text.";

/// The word a row's open ahead of its counted work reads.
fn asked(row: Row) -> Opened {
    match row {
        Row::Fill => Opened::Cold,
        Row::Hit => Opened::Warm,
    }
}

/// The members of a `BATCH` line, decoded by their names and their types: the row's word and three unsigned whole numbers, each a JSON integer token with no sign, fraction or exponent. The decoding refuses an object that lacks one of them or repeats one, where a map of JSON values would keep the last, and takes no object in a number's place.
#[derive(Deserialize)]
struct Line {
    row: String,
    seed: u64,
    count: u64,
    concurrency: u64,
}

/// Whether `line` is the `BATCH` line of a run of `row` with the seed, the count of requests and the concurrency of `stated`, as `measure` prints one: on one line, the tag, a space and a JSON object whose `row` is the row's word and whose `seed`, `count` and `concurrency` are those numbers. A text that holds a carriage return or a line feed is no such line, whatever stands on its lines, and neither is one whose object does not start directly behind the tag's space, one that holds an array in the object's place, or one whose object lacks a member, repeats one or states another value.
fn batch_of(line: &str, row: Row, stated: (u64, u64, u64)) -> bool {
    let body = line.strip_prefix("BATCH ");
    let body = body.filter(|body| body.starts_with('{') && !line.contains(['\r', '\n']));
    let object = body.and_then(|body| serde_json::from_str::<Line>(body).ok());
    object.is_some_and(|object| {
        let numbers = (object.seed, object.count, object.concurrency);
        object.row == row.word() && numbers == stated
    })
}

/// Whether `digest` is eight lowercase hexadecimal digits. The digits' value is not judged.
fn digest_of(digest: &str) -> bool {
    let digit = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    digest.len() == 8 && digest.bytes().all(digit)
}

/// Whether `line` is a `WORK` line as `measure` prints one: the tag, a space and the digest.
fn work_of(line: &str) -> bool {
    line.strip_prefix("WORK ").is_some_and(digest_of)
}

/// The number that `digits` states, as a run prints one: in digits with no sign and no leading zero.
fn number_of(digits: &str) -> Option<u64> {
    let number = digits.parse::<u64>().ok()?;
    (number.to_string() == digits).then_some(number)
}

/// Whether `line` is a `BLANK` line as `measure` prints one: the tag, a space and a depth above 0.
fn blank_of(line: &str) -> bool {
    let depth = line.strip_prefix("BLANK ").and_then(number_of);
    depth.is_some_and(|depth| depth > 0)
}

/// Whether `line` is a `READ` line as `measure` prints one for `fills` fills: the tag and, each behind one space, the digest of the gets, the bytes that the fills wrote into the payload, and a 0 each for the bytes they wrote below it and for their reads. The bytes are whole units, and each fill's record takes one or more.
fn read_of(line: &str, fills: u64) -> bool {
    let fields: Vec<&str> = line.split(' ').collect();
    let ["READ", digest, payload, "0", "0"] = fields[..] else {
        return false;
    };
    let unit = IO_UNIT as u64;
    let whole = |bytes: u64| bytes.is_multiple_of(unit) && bytes / unit >= fills;
    digest_of(digest) && number_of(payload).is_some_and(whole)
}

/// The result object of `read`, with the members of the cell's `check` in the order it writes them, and for a record that names the word `each` the member [`record::HIT_KEYS`] with that word beside them. The `BATCH` line is held to the record's seed and concurrency and to the count of the record's own row, and a record that holds no number for one of the three reads as one that lacks the line. So does a record whose count of its own row is 0 or above [`COUNT_MAX`], the most requests a batch counts, and a record whose concurrency is 0 or above [`CONCURRENCY_MAX`], the most requests in flight the measure admits of a workload file: the measure sends no such batch, so no whole run left that record, also where its line states the same number. A record of row `fill` that names the word is held to its `BLANK` and its `READ` line and to the warm open ahead of its gets as well.
pub(super) fn result(read: &Read) -> Value {
    let count = read.count.filter(|count| (1..=COUNT_MAX).contains(count));
    let admitted = 1..=u64::from(CONCURRENCY_MAX);
    let concurrency = read.concurrency.filter(|flight| admitted.contains(flight));
    let numbers = (read.seed.zip(count)).zip(concurrency);
    let stated = read.batch.as_deref().zip(numbers);
    let batch = stated.is_some_and(|(line, ((seed, count), concurrency))| {
        batch_of(line, read.row, (seed, count, concurrency))
    });
    // A run of row `fill` with the word read its fills back behind a warm open.
    let back = read.row == Row::Fill && read.each;
    let blanked = read.blank.as_deref().is_some_and(blank_of);
    let read_whole = |line| count.is_some_and(|fills| read_of(line, fills));
    let whole = !back || blanked && read.read.as_deref().is_some_and(read_whole);
    let reopened = !back || read.read_open.as_deref() == Some(Opened::Warm.word());
    let lines = batch && whole && read.work.as_deref().is_some_and(work_of);
    let opened = reopened && read.open == asked(read.row).word();
    let failed = match (lines, opened) {
        (false, _) => Some("judged:lines"),
        (true, false) => Some("judged:open"),
        (true, true) => None,
    };
    let mut result = json!({
        "ok": failed.is_none(),
        "open": read.open,
        "reason_code": failed.unwrap_or(&read.reason_code),
        "format_version": read.format_version,
        "first_hit_ms": null,
        "refill_s": null,
    });
    if read.each {
        result[record::HIT_KEYS] = Hits::EACH.into();
    }
    result
}

/// The record `name` of the state directory `dir` as `judged` reads it, or the words of `judged:cut` where no readable record stands there. A read that failed adds the kind of its error to the words.
pub(super) fn stood(dir: &Path, name: &str) -> Result<Read, String> {
    let cut = format!("judged:cut: no readable {name} stands");
    let text = match state::read(dir, name) {
        Ok(text) => text,
        Err(error) => return Err(format!("{cut}: {:?}", error.kind())),
    };
    text.as_deref().and_then(record::read).ok_or(cut)
}

thread_local! {
    /// The words the calling thread's last run of the checker said beside a status other than 0, for a case that holds them: the cut, or the output's refusal.
    pub(super) static SAID: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Says `words` as the checker's reason for a status other than 0, and keeps them for the calling thread's case.
fn refused(words: String) {
    said(format_args!("{words}"));
    SAID.set(Some(words));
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
            refused(cut);
            return 1;
        }
    };
    match tagged(out, "RESULT", &result(&read).to_string()) {
        Ok(()) => 0,
        Err(error) => {
            let kind = error.kind();
            refused(format!("judged: standard output: {kind:?}"));
            1
        }
    }
}

/// `command` sets the signal of a file-size limit to ignored and then runs the checker on standard output. A standard output that is a file and reaches its size limit at the checker's line, behind the case's entry, then refuses the line with an error, which `judging` returns as status 1; under the signal's default disposition that write would end the process. The harness writes its own header ahead of the case's entry, under the disposition the executable was started with, so an output that stands at its limit when the executable starts ends the process by the signal ahead of `command`, as it does for the cell's own commands. A disposition that cannot be set returns 2 under the usage text. The change of the process's dispositions stands here, outside `judging`, which the cases of the library's harness call.
fn command(var: Var<'_>) -> i32 {
    match limits_as_errors() {
        Ok(()) => judging(var, &mut Printed),
        Err(reason) => {
            said(format_args!("judged: {reason}\n{USAGE}"));
            2
        }
    }
}

/// The checker of a batch measure's record; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell's run: the state directory of a batch measure and KESTRIKE_CELL_RUN, KESTRIKE_CELL_CYCLE and KESTRIKE_CELL_STATE"]
fn judged() {
    entered();
    std::process::exit(command(&|name| std::env::var_os(name)));
}
