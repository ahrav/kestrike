//! The ignored case `judged` of the kind `io2`: the checker of one cycle's measure run. It reads the record that the case `measure` published in the state directory, `cell-record`, and prints one line, `RESULT` and one JSON object of the six members the cell's `check` prints: `ok`, `open`, `reason_code`, `format_version`, `first_hit_ms` and `refill_s`. It reads no samples, starts no tool and writes no file, and it reads no variable that names a device. In the state directory it opens `cell-record` and, for a record of exit 0, its receipt `cell-receipt`, each with no link followed at the name, and it reads bytes only where the opened entry is a regular file. The open comes ahead of that check, so a directory, a FIFO or a device node at either name is opened and refused unread. The case compares no figure with a target: `ok` is true where the record states exit 0, no cut and, for each arm, a relayed line of every row it owes, and both arms printed one line or more, whatever they owe: an arm withheld with the word `lines` beside an empty `owed`, whose sealed copy of the targets file holds no row, reads `judged:lines`. A cut and a capture arm withheld with the word `share`, `judged:cut` and `judged:capture-withheld`, are read ahead of `judged:lines`. A record of exit 0 and no cut whose capture arm's word is `share` is refused unless its `capture` states a `cut`, a `cut_span`, a `judge` and a `pass.ended` of null, a `samples_sha256` of 64 lowercase hexadecimal digits, a `pass.intact` of true and the spans `steady` and `saturation` with one or both short of the printed arm's rule; one that states its arm "none" as printed is refused beside a `samples_sha256` of its own that is no such text; and at every exit a `capture.pass.ended` that is a text beside a `capture.cut` of null is refused, and so is a `capture.cut_span` that is not null and states no `hits_from_draining` as an unsigned whole number, and so is a capture arm stated as printed, or as withheld with the word `share`, unless its `capture.open` states the word `cold`, an `owner_file` of false and a `fallback` of null. At every exit a `seen.first_recovered_hit` of true is refused beside a `restart` entry of the record's `spans` that does not state `hits` of 1 or more and a `completed` at or above its `hits`, `refused` and `failed` together, each an unsigned whole number: the judge reads a recovered hit from a get of the restart span that hit, and the measure case counts that row under the entry's `hits` and, as every row, under its `completed`. At every exit a `seen.refill_time` of true is refused beside a `refill` entry of `spans` that does not state a `completed` of 1 or more and a `hits`, a `refused`, a `failed`, a `fills_refused` and a `fills_failed` of 0, and unless exactly one entry of `spans` is of the phase `load` and states the same, with a `completed` equal to the refill entry's: the judge prints the refill's time only where acknowledged fills hold every key of the population, and the refill fills each key below the population once and issues no get, as the load does, so a refused or a failed fill, which the measure case counts under `fills_refused` or `fills_failed` beside `completed`, leaves a key that no acknowledgment holds, and a load that closed and a refill that was seen count the same acknowledged fills and no other row. At every exit a flag of `seen` that is true is refused unless exactly one entry of `spans` is of its phase, `restart` for the first recovered hit and `refill` for the refill, and states a `length_us` at or above the flag's figure in whole microseconds. At every exit a `seen.first_recovered_hit` of false is refused beside the id of its line and a figure that is no whole number of seconds, 1 or more. At every exit, and whatever `seen` states, a `first_recovered_hit` or a `refill_time` that is a number is refused unless it is a whole count of microseconds from 0 to 2^32 seconds: the measure case states no figure of more than six places behind its point. The record states under `arms`, for each arm, the target ids it relayed and the ids it owes. At every exit an arm's relayed id that is not the kind's word, a dot and a name of lower-case letters, digits and hyphens is refused, and so is an id that stands twice in its arm's list: the measure case takes a judge's lines only where each names a measure of the kind and no name stands twice. At every exit an arm's relayed row of the kind is refused beside no entry of the row's phase, beside two, or beside one that counts no row the judge can have measured: for the arm "none", among the record's `spans`, a `steady` entry with `hits` of 1 or more for `hit-latency-p50` and `hit-latency-p99`, a `saturation` entry with `hits` of 1 or more for `hit-throughput`, and for `fill-latency-p99` a `steady` entry whose `completed` is at or above its `hits`, `refused` and `failed`, twice its `fills_refused` and `fills_failed`, and 2, together, room for one acknowledged fill and the get that missed and that it answers, and for `fill-throughput` a `load` entry with a `completed` of 1 or more and 0 for its five other counts, since a load span that closed holds acknowledged fills alone; for the capture arm, among `capture.spans`, a `steady` entry with `hits` of 1 or more for its two latencies and a `saturation` entry with `hits` of 1 or more for its throughput. An entry that is held to `hits` of 1 or more states a `completed` at or above its `hits`, `refused` and `failed` together as well: the measure case counts every row of an entry under `completed` and a get under at most one of the three. An entry behind a relayed rate, `hit-throughput` and `fill-throughput` of the arm "none" and `hit-throughput-capture`, states a `length_us` above 0 as well: the judge divides a rate by the time of its span and prints none for a span of no time. At every exit an arm that states a relayed id, and a flag of `seen` that is true, is refused beside a list of spans that is not whole: for the arm "none" the record's `spans`, exactly one entry for each of the five phases in their order, and for the capture arm `capture.spans`, exactly `steady` then `saturation`; an arm that relayed no line is held to no list. The case reads the record that stands at the name, whichever measure of the run and cycle published it, and it takes one of exit 0 only beside its receipt, which the measure lodges behind the delivery of its last output line: where the entry at `cell-receipt` is none, is refused by the read or is another text than the one the record gives ([`receipt`]), the case ends with exit 1. A record of another exit is asked for no receipt. A measure that ends ahead of the retirement of an earlier run's files, and a run that an admission with the identity left unsynced ends in a directory that is not read as the run's, which retires none of them, leaves an earlier record of the same run and cycle in place with its receipt; a measure whose retirement of them was refused in its own directory replaces a regular earlier record that stood unchanged by its own record of exit 1 only where it ends with the owner lock held and its pins of the four output names, its identity record and its identity claim still stand under that lock, and leaves the earlier record in place where one of them does not; a measure that retired it and then ended ahead of its own publication leaves no record at the name, and the case then ends with exit 1. So a caller takes `RESULT` for a measure only where that measure exited 0 and its `MEASURE` and `RECORD` lines were captured: the receipt shows that its measure wrote and flushed every line, and not that the measure exited 0, since an error behind the link of the receipt ends the command with exit 1.

use std::io::Write;
use std::path::{Component, Path};

use serde_json::{Value, json};

use super::super::cell::inputs::{CLASSES, Reader};
use super::super::cell::measure::tagged;
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::phases::PHASES;
use super::super::cell::record::RECORD;
use super::super::cell::said;
use super::super::cell::state;
use super::super::cell::tools::{Printed, limits_as_errors};
use super::super::cell::units::digest_formed;
use super::admission::KIND;
use super::measure::{COMPLETION_RECEIPT, class_admitted, receipt};
use super::relay::{CAPTURED, NONE, SUFFIX};
use super::tenure::SHARE_PERCENT;

/// The reason of a run whose record states a cut, or an exit other than 0.
const CUT: &str = "judged:cut";
/// The reason of a run whose capture lines were withheld under the 95 percent rule.
const CAPTURE_WITHHELD: &str = "judged:capture-withheld";
/// `judged:lines` applies when the record reports withheld arm lines, or an arm that relayed no line of a row it owes, and both higher-priority checks ([`CUT`] and [`CAPTURE_WITHHELD`]) fall through.
const LINES: &str = "judged:lines";
/// For exit 0, the checker requires every failure mark in [`MARKS`] to be null; it treats a missing `unsynced` as null.
const MARKS: [&str; 6] = [
    "teardown",
    "unstopped",
    "release",
    "judge",
    "limit",
    "unsynced",
];

const USAGE: &str = "\
judged reads cell-record, the record that the case measure of this module published in the state directory, and
prints one line: RESULT and one JSON object with the members ok, open, reason_code, format_version, first_hit_ms
and refill_s. Run its ignored case behind the measure case of the same run and cycle:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::io2::judged::judged --nocapture
Variables; every other variable of the measure case is left unread:
  KESTRIKE_CELL_RUN    the run's name, as the measure case reads it
  KESTRIKE_CELL_CYCLE  the cycle, a whole number
  KESTRIKE_CELL_STATE  the state directory, an absolute path with no .. component; the case reads two files in
                       it and holds the path to no other rule of the measure case
judged reads the cell-record that stands for the run and cycle, whichever measure published it, and one of
exit 0 only beside its receipt: cell-receipt, which states the record's attempt and the SHA-256 of its bytes
and which the measure writes behind the write and the flush of its last line. A record of another exit is asked
for no receipt. A measure that exits 1 or 2 ahead of the retirement of an earlier run's files,
and a run cut as identity-unsynced in a directory that is not read as the run's, which retires none of them,
leaves an earlier record of the same run and cycle in place with its receipt; one whose retirement of them was
refused in its own directory replaces a regular earlier record that stood unchanged by its own record of exit 1
only where it ends with the owner lock held and its pins of the four output names, its identity record and
its identity claim still stand under that lock, and leaves the earlier record in place where one of them
does not; one that
retired it and then ended ahead of its own publication leaves no record, and judged then exits 1.
So a caller takes RESULT for a measure only where that measure exited 0 and
its MEASURE and RECORD lines were captured.
ok is true where the record states exit 0, no cut and, for each arm, a relayed line of every row it owes, and
both arms printed one line or more, whatever they owe: an arm withheld with the word lines beside an empty
owed, whose sealed copy of the targets file holds no row, reads judged:lines. judged:cut and
judged:capture-withheld are read ahead of judged:lines. The
record states under arms, for each arm, the target ids it relayed and the ids it owes. A run with no targets
file, whose record states a targets_sha256 of null, owes the rows of its kind: for the arm none the kind's
hit-latency-p50, hit-latency-p99, hit-throughput, fill-latency-p99 and fill-throughput, and for the capture arm
the first three of them with -capture behind each.
Otherwise reason_code reads judged:cut where the record states a cut or an exit other than 0,
judged:capture-withheld where the capture arm's lines were withheld with the word share, the 95 percent rule,
and judged:lines where the record states an arm's lines as withheld for another cause, or an arm that relayed
no line of a row it owes. Where ok is true,
reason_code is the reason code of the open named next.
open and format_version are the word and the format version of the record's second open, the restart's, which
follows the run's clean stop: warm, cold or refused. Where the record holds no second open both are null, and
so is reason_code where ok is true. ok reads the record's exit, its cut and its arms' rows and the word of no
open: it is true beside an open of refused where those three hold, and the reader of RESULT reads open.
first_hit_ms is the record's first_recovered_hit in whole milliseconds, and refill_s its refill_time in seconds,
each null where the record states null, as it does for a run with a targets file. first_recovered_hit reads the
restart span where no hit was recovered inside it: that span is the workload's restart_span_s, counted
from the restart's command, and no span that the record states. So first_hit_ms is null unless the record
states the
recovered hit as seen, under seen, and refill_s is null unless it states the refill as seen. Both are null for
a record whose exit is not 0, whatever its seen states: a run that ended so delivered no whole output. A
figure equal to restart_span_s means that no hit was recovered inside that span, a hit that ends exactly
at its end among them, and reads as not seen. refill_time is the refill
phase's time from its cold-start command to its last acknowledged fill: it ends at an acknowledgment and
stands beside any word of open. Neither figure is the event that the cell's check prints under the same name.
No figure is compared with a target.
Exit 1 as well, at every exit and whatever seen states, for a record whose first_recovered_hit or refill_time
is a number that is no time from 0 to 4294967296 seconds, the most the measure case states, or is no whole
count of microseconds: the measure case states a figure of at most six places behind its point, and a figure
of more places would be rounded into the next millisecond of first_hit_ms or the next second of refill_s.
Exit 0 where the line was printed, whether ok reads true or false. Exit 1 with no RESULT line where the state
directory holds no cell-record, where the record cannot be read or lacks a member this case reads, where it is
of another form, run, cycle or kind, or where its text is not, byte for byte, the text the measure case writes
for the value the record parses to, with at most one line feed behind it. That rule refuses a record that
states a member twice, at any depth, and one with a space between its members or a second line feed. Exit 1 as
well for a record whose targets_sha256 is neither null nor a digest, for one whose class is no text or is none
of baseline, noise and candidate, the classes the measure case runs under, for one that states the class
candidate beside a targets_sha256 of null or another class beside a digest there, for one that states a
targets_sha256 of null and, for either arm, another owed than the rows a run with no targets file owes, and
for one that states a digest there and, for either arm, an owed row that is none of the rows that arm owes
with no targets file, or one row twice. Exit 1 as well, at every exit, for a capture arm that states an owed
list and relays a target that is none of its ids, and for an arm none that does so in a record whose
targets_sha256 is a digest. With no targets file the arm none relays every line its judge prints, the two
recovery lines among them, beside the rows it owes, and is held to no list, since the judge prints every line
of the kind for such a run. Exit 1 as well, at every exit, for an arm that relays a target that is not the
kind's word, a dot and a name of lower-case letters, digits and hyphens, or that relays one target twice: the
measure case takes a judge's lines only where each names a measure of the kind and no name stands twice.
Exit 1 as well, at every exit, for an arm that relays a row of the kind beside no entry of the row's phase,
beside two, or beside one that counts no row the judge can have measured. For the arm none the entries are
those of the record's spans: hit-latency-p50 and hit-latency-p99 stand beside a steady entry with hits of 1
or more, hit-throughput beside a saturation entry with hits of 1 or more, fill-latency-p99 beside a steady
entry whose completed is at or above its hits, refused and failed, twice its fills_refused and fills_failed,
and 2, together, and
fill-throughput beside a load entry with a completed of 1 or more and a hits, a refused, a failed, a
fills_refused and a fills_failed of 0. For the capture arm the entries are those of capture.spans:
hit-latency-p50-capture and hit-latency-p99-capture stand beside a steady entry with hits of 1 or more, and
hit-throughput-capture beside a saturation entry with hits of 1 or more. Each count is an unsigned whole
number. An entry that is asked for hits of 1 or more states a completed at or above its hits, refused and
failed together as well: the measure counts every row of an entry under completed and a get under at most
one of hits, refused and failed too, so an entry of more such gets than rows, or of hits beside no completed,
no refused or no failed, ends with exit 1. A capture span states no count of fills
and is asked for none. An entry behind a relayed rate, hit-throughput, fill-throughput or
hit-throughput-capture, states a length_us above 0 as well, an unsigned whole number: the judge divides a
rate by the time from its span's opening reading to its closing one, which the measure states as the
entry's length_us, and prints no rate for a span of no time. The judge prints a line of these measures only from a counting row of that phase, a hit or an
acknowledged fill, and the measure counts each arm's entries from the rows its judge read. The record states
no count of acknowledged fills. Each fill of a steady span answers a get of that span that missed, and the
measure counts the get and the fill under completed, a refused or a failed fill under its own count as
well. So the steady fill row is held to room for one acknowledged fill and the get it answers, two rows of
completed alone, beside two rows for each refused or failed fill: a count that an acknowledged fill needs,
and not the count of them. A load issues fills alone and is cut at
its first fill that is not acknowledged, so a load entry that closed counts acknowledged fills and no other
row. Another id of the kind is held to no entry.
Exit 1 as
well for a record whose own members contradict its exit 0: a teardown, unstopped, release, judge, limit or
unsynced that is not null, where an absent unsynced reads as null; a measures, the record's count of lines,
that is no unsigned whole number or is another number than the target ids its two arms state as relayed,
since each relayed line states one id; a
verdict that is not null beside such an arm; a kernel_read that is not a text; or, under
gets_reported_from_draining, a phase with a hit or with no count of them. A record of another exit is held
to none of these contradictions of exit 0 and, where no other rule of this text refuses it, reads judged:cut:
it states itself that its run did not pass.
Exit 1 as well for a record of exit 0 whose attempt is no text or is not stated, and for one whose receipt does
not stand: no entry at cell-receipt, one that is no regular file or cannot be read, or another text than the one
that this record gives. A record with no such receipt reads no judged:cut, since it states no cut: its measure
ended ahead of the receipt, did not deliver its output or left a record whose publication it had not confirmed,
or a later measure has retired the receipt. The case says in one line on its error stream that this is a failed
run and not an absent one. A record of another exit can state in the place of its attempt an undelivered of
null or a text, as a build ahead of the receipt wrote it, and reads judged:cut. Exit 1 as well for one that
states neither, both, or one of the two in another form.
Exit 1 as well, at every exit, for an arm of the record that is stated as printed with a word of why not or as
withheld with none, and for an arm stated as printed with no relayed target or with an owed that is null or an
empty list, and for an arm stated as withheld that lists a relayed target. An arm stated as withheld can state
an owed of null.
ok reads the published record. The receipt beside it shows that the measure wrote and flushed every line, and
not that the measure exited 0: an error behind the link of the receipt ends the measure with exit 1.
Exit 1 as well for a record of exit 0 that states its capture arm as printed beside a capture that does not
agree: no capture, a cut, a cut_span or a judge there that is not null, a samples_sha256 that is no digest, a
pass.intact that is not true, or other spans than steady and saturation, in that order, each with a length_us
above 0, a released_us of 0 and an in_flight_us of 95 percent of its length_us or more and of no more than its
length_us. This rule reads the capture of a printed capture arm alone. A digest is a text of 64 lowercase
hexadecimal digits.
Exit 1 as well for a record of exit 0 and no cut that states its capture arm as withheld with the word share
beside a capture that does not agree: no capture, a cut, a cut_span or a judge there that is not null, a
samples_sha256 that is no digest, a pass.intact that is not true, or other spans than steady and saturation, in
that order and each with its length_us, in_flight_us and released_us as unsigned whole numbers and its
in_flight_us and released_us together no more than its length_us, of which one span or both fall short of the
printed arm's rule.
Exit 1 as well, at every exit, for a record whose capture states a pass.ended that is a text beside a cut of
its own that is null, a pair no run writes, and at exit 0 for a capture arm stated as printed, or as withheld
with the word share beside no cut of the record, whose capture states a pass.ended that is not null.
Exit 1 as well, at every exit, for a record whose capture states a cut_span that is not null and that states
no hits_from_draining as an unsigned whole number: the measure states there, for a capture span that did not
close, the count of its hits that reported from the draining state.
Exit 1 as well, at every exit, for a record that states its capture arm as printed, or as withheld with the
word share, beside a capture whose open does not state the word cold, an owner_file of false and a fallback of
null, each stated: a record with no capture, a capture with no open, an open whose word is warm, refused or
another value, an open that read an owner file, an open behind the harness's fallback, and an open that lacks
one of the two members. The capture tenure cuts a tenure whose open is not a cold one that read no owner file
and took no fallback, ahead of its load, and the arm of a cut tenure states the word cut.
Exit 1 as well for a record of exit 0 that states its arm none as printed beside a samples_sha256 of the
record's own, outside capture, that is no digest: that arm's judge reads a sealed copy of the samples alone.
Exit 1 as well, at every exit, for a record whose seen contradicts its own members: a flag of true beside a
targets_sha256 that is not null, beside a figure that is null, or with the id of its line, first-recovered-hit
or refill-time behind the kind's word and a dot, absent from arms.none.targets; a flag of false beside a
targets_sha256 that is not null; where targets_sha256 is null, a refill_time that is a number beside the
id of its line in arms.none.targets and a seen.refill_time that is not true, and a seen.first_recovered_hit
of false beside the id of its line in arms.none.targets and a first_recovered_hit that is no whole number of
seconds, 1 or more, since the measure states a hit as not seen only where the figure equals the restart span,
the workload's restart_span_s,
which the record does not state; and a seen.first_recovered_hit of
true beside an entry of the record's spans whose phase is restart and that does not state hits of 1 or
more and a completed at or above its hits, refused and failed together, each an unsigned whole
number, and a seen.refill_time of true beside an entry whose phase is refill and that does not state a
completed of 1 or more and a hits, a refused, a failed, a fills_refused and a fills_failed of 0, each an
unsigned whole number, or beside no entry whose phase is load, beside two, or beside a load entry that does
not state the same counts with a completed equal to the refill entry's. The judge
reads a recovered hit from a get of the restart span that hit, and the measure counts that row under the
entry's hits; it prints the refill's time only where acknowledged fills hold every key of the population, and
the refill fills each key below the population once and issues no get, as the load does, whose first fill
that is not acknowledged cuts the run, so a closed load and a seen refill count the same acknowledged fills
and no other row, and a refused or a failed fill, which the measure counts
under fills_refused or fills_failed beside completed, leaves a key that no acknowledgment holds. A flag of
true stands beside exactly one entry of its phase, restart for seen.first_recovered_hit and refill for
seen.refill_time, and that entry states a length_us, an unsigned whole number, at or above the flag's figure
in whole microseconds: a record with no entry of the phase, with two, or with one that is shorter than the
figure or states no length ends with exit 1. The judge takes each figure from its phase's command to the end
of a row of that phase, and the measure counts spans from the samples whose sealed copy the judge read. The
length_us of the restart entry is a bound that this case holds the first figure to and no second deadline:
the deadline of a recovered hit is restart_span_s behind the restart's command, and a hit that ends at the
entry's own end, inside that deadline, reads as seen. A flag
of false or null asks for no entry. At every exit the record states spans as a list: one with no spans, or
with another value there, ends with exit 1. Exit 1 as well, at every exit, for a record whose arm none
states a relayed target, or whose seen states a flag of true, beside spans that are not exactly one entry
for each of the five phases, load, steady, saturation, restart and refill, in that order, and for a record
whose capture arm states a relayed target beside capture.spans that are not exactly steady then saturation:
the judge prints no line unless the samples hold every phase, and the measure states one entry for each
closed span, in the phases' order. An arm that states no relayed target is held to no such list, since a
run cut ahead of its samples states an empty or a partial one. The record states
targets_sha256, as null or a digest.
Exit 1 as
well where standard output refuses the line. Exit 2 with this text for a variable that is refused, and where
the case cannot set the process to ignore SIGXFSZ, the signal of a write that meets the process's file size
limit.";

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

/// One arm's member of the record's `arms`, as the case reads it.
struct Arm<'r> {
    /// Whether the arm's lines were printed.
    printed: bool,
    /// The word of why its lines were withheld.
    withheld: Option<&'r str>,
    /// Whether the arm relayed a line of every row it owes: each id of its `owed` stands among its `targets`. False for an arm whose `owed` is null.
    whole: bool,
    /// The ids the arm states as owed, in the record's order, or `None` for an `owed` of null.
    owed: Option<Vec<&'r str>>,
    /// True where the arm states an `owed` list and a relayed id outside it.
    beyond: bool,
    relayed: u64,
}

/// A `candidate` record states under `targets_sha256` the sealed targets file's digest, a text that [`digest`] takes, and reports each arm's `owed` ids or null. Each list is held to the rows its arm can owe: every id is one of the arm's ids of [`Owed::plain`](super::relay::Owed::plain) for `kind`, and none stands twice, since a targets file's copy for an arm holds rows of that arm's measures alone and no id twice. Every other class uses null for `targets_sha256` and reports both arms' `owed` ids in the order [`Owed::plain`](super::relay::Owed::plain) defines for `kind`. The class is held to the classes the measure case runs under: a text among the cell's classes that [`class_admitted`](super::measure::class_admitted) takes, so `baseline`, `noise` and `candidate` stand and `characterization`, the raw volume's class, another text and a value that is no text are refused. At every exit, each id the capture arm relays is one of its `owed` ids, and each id the arm "none" relays under a `targets_sha256` digest is one of its own: the measure case keeps the capture arm's lines by its rows' names, and a judge handed a targets copy prints lines of that copy's rows alone. Under a null `targets_sha256` the arm "none" relays every line its judge prints, the two recovery lines among them, beside the rows it owes.
fn owing(record: &Value, kind: &str, none: &Arm, capture: &Arm) -> Result<(), String> {
    let sealed = match stated(record, "targets_sha256")? {
        Value::Null => false,
        text if digest(text) => true,
        _ => return Err("the record's targets_sha256 is neither null nor a digest".to_owned()),
    };
    let class = (stated(record, "class")?.as_str())
        .filter(|class| CLASSES.contains(class) && class_admitted(class).is_ok())
        .ok_or("the record's class is none the measure case runs under")?;
    if sealed != (class == "candidate") {
        return Err("the record's class and its targets_sha256 are not of one run".to_owned());
    }
    if capture.beyond || (sealed && none.beyond) {
        return Err(
            "the record states for an arm a relayed target that is none of the rows it owes"
                .to_owned(),
        );
    }
    let plain = super::relay::Owed::plain(kind);
    if sealed {
        let own = |arm: &Arm, plain: Option<Vec<String>>| {
            let (Some(owed), Some(plain)) = (&arm.owed, plain) else {
                return arm.owed.is_none();
            };
            let once = |(at, id): (usize, &&str)| {
                plain.iter().any(|own| own == id) && !owed[..at].contains(id)
            };
            owed.iter().enumerate().all(once)
        };
        return match own(none, plain.none) && own(capture, plain.capture) {
            true => Ok(()),
            false => Err(
                "the record states a targets file and, for an arm, an owed row that is none of that arm's or stands twice"
                    .to_owned(),
            ),
        };
    }
    let fixed = |arm: &Arm, fixed: Option<Vec<String>>| match (&arm.owed, fixed) {
        (Some(stated), Some(fixed)) => *stated == fixed,
        _ => false,
    };
    if fixed(none, plain.none) && fixed(capture, plain.capture) {
        return Ok(());
    }
    Err("the record states no targets file and owed rows other than its kind's own".to_owned())
}

/// One arm's member of the record's `arms`: whether its lines were printed, the word of why not, and whether each target id it owes stands among those it relayed. An arm stated as printed with a word, or as withheld with none, is refused, and so is an arm stated as printed with no relayed target or with an `owed` that is null or an empty list, and an arm stated as withheld that lists a relayed target: the measure case states the ids of the lines an arm relayed, and an arm whose lines were withheld relayed none. A member that states no `targets` as a list of texts, or no `owed` as such a list or as null, lacks a member this case reads and is refused as well. The refusal of an arm's member names the arm.
///
/// Each relayed id is held to the form of a line the relay takes, at every exit and ahead of the counts: `kind`, a dot and a name that is not empty and holds lower-case ASCII letters, digits and hyphens alone, and no id stands twice in the arm's list. The rule comes from the cell's `relayed` of `cell/tools.rs`, which takes a judge's output only where each line names a measure of the kind in that alphabet and no name stands twice, ahead of the relay; the capture arm's ids are the names of such lines with [`SUFFIX`](super::relay::SUFFIX) behind them. So a list with an id twice, or with an id of another kind, was written by no run, and the count of the relayed lines would take it as it stands.
fn arm<'r>(arms: &'r Value, name: &str, kind: &str) -> Result<Arm<'r>, String> {
    let arm = stated(arms, name)?;
    let unread = || format!("the record's arms.{name} states no printed and withheld");
    let printed = (arm.get("printed").and_then(Value::as_bool)).ok_or_else(unread)?;
    let withheld = match arm.get("withheld") {
        Some(Value::Null) => None,
        Some(Value::String(word)) => Some(word.as_str()),
        _ => return Err(unread()),
    };
    if printed != withheld.is_none() {
        return Err(unread());
    }
    let unlisted = || format!("the record's arms.{name} states no targets and owed");
    let ids = |listed: &'r Value| -> Option<Vec<&'r str>> {
        listed.as_array()?.iter().map(Value::as_str).collect()
    };
    let targets = arm.get("targets").and_then(ids).ok_or_else(unlisted)?;
    let owed = match arm.get("owed") {
        Some(Value::Null) => None,
        Some(listed) => Some(ids(listed).ok_or_else(unlisted)?),
        None => return Err(unlisted()),
    };
    if printed && (targets.is_empty() || owed.as_ref().is_none_or(Vec::is_empty)) {
        return Err(format!(
            "the record's arms.{name} is stated as printed with no relayed target or with no owed row"
        ));
    }
    if !printed && !targets.is_empty() {
        return Err(format!(
            "the record's arms.{name} is stated as withheld with a relayed target"
        ));
    }
    let word = |byte: u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-');
    let measured = |id: &&str| {
        let named = id
            .strip_prefix(kind)
            .and_then(|name| name.strip_prefix('.'));
        named.is_some_and(|name| !name.is_empty() && name.bytes().all(word))
    };
    if !targets.iter().all(measured) {
        return Err(format!(
            "the record's arms.{name} states a relayed target that is no id of a measure of its kind"
        ));
    }
    let twice = |(at, id): (usize, &&str)| targets[..at].contains(id);
    if targets.iter().enumerate().any(twice) {
        return Err(format!(
            "the record's arms.{name} states a relayed target twice"
        ));
    }
    let whole = owed
        .as_ref()
        .is_some_and(|owed| owed.iter().all(|id| targets.contains(id)));
    let beyond = owed
        .as_ref()
        .is_some_and(|owed| targets.iter().any(|id| !owed.contains(id)));
    Ok(Arm {
        printed,
        withheld,
        whole,
        owed,
        beyond,
        relayed: targets.len() as u64,
    })
}

/// The checker shares the cell's digest format through [`digest_formed`].
fn digest(value: &Value) -> bool {
    value.as_str().is_some_and(digest_formed)
}

/// For exit 0, `consistent` requires null failure marks in [`MARKS`], a string `kernel_read`, and an unsigned integer `measures` equal to `relayed`, the count of the target ids the two arms state as relayed: the measure case counts the lines it relays, each relayed line states one id, and no road of a run that ends with exit 0 states another count. A printed arm states one id or more, so the count is no less than the number of printed arms. If `printed > 0`, `verdict` must be null. Under `gets_reported_from_draining`, each of the five phases must have 0 hits. An arm "none" stated as printed requires at the record's top level a `samples_sha256` that [`digest`] takes.
fn consistent(record: &Value, printed: u64, relayed: u64) -> Result<(), String> {
    for mark in MARKS {
        let value = match mark {
            "unsynced" => record.get(mark).unwrap_or(&Value::Null),
            _ => stated(record, mark)?,
        };
        if !value.is_null() {
            return Err(format!("the record states exit 0 beside its {mark}"));
        }
    }
    let lines = (stated(record, "measures")?.as_u64())
        .ok_or("the record's measures is no count of lines")?;
    if lines != relayed {
        let other = format!("is not the count of the {relayed} ids its arms state as relayed");
        return Err(format!("the record's measures, {lines}, {other}"));
    }
    if printed > 0 && !stated(record, "verdict")?.is_null() {
        return Err("the record states exit 0 and a verdict beside a printed arm".to_owned());
    }
    // The cell's merge refuses an exit of 0 beside two more of the record's members: a null read of the kernel node behind the release, and a hit that a phase reported from draining.
    if !stated(record, "kernel_read")?.is_string() {
        return Err("the record states exit 0 with a kernel_read that is no text".to_owned());
    }
    // The judge of the arm "none" reads a sealed copy of the run's samples, and the record's top-level `samples_sha256` is that copy's digest.
    let none = record["arms"]["none"]["printed"] == true;
    if none && !digest(stated(record, "samples_sha256")?) {
        let digest = "a samples_sha256 that is no digest";
        return Err(format!(
            "the record states exit 0 and its arm none as printed beside {digest}"
        ));
    }
    let drained = stated(record, "gets_reported_from_draining")?;
    for phase in ["load", "steady", "saturation", "restart", "refill"] {
        let hits = drained.get(phase).and_then(|counts| counts.get("hit"));
        if hits.and_then(Value::as_u64) != Some(0) {
            return Err(format!(
                "the record states exit 0 beside a hit of {phase} reported from draining, or no count of them"
            ));
        }
    }
    Ok(())
}

/// The seconds the record states under `member`, as whole microseconds: `None` for null, and the refusal of a value that is no number of seconds from 0 to 2^32, the bound the measure case's relay states a figure under ([`MOST_S`](super::relay::MOST_S)): the relay states no figure above it, so this refusal meets no record a run writes. The judge writes a time in seconds with six decimals, so the nearest microsecond is the figure it wrote. A figure that its nearest microsecond does not give back is refused as well: the whole microseconds over 10^6, as a double, are the stated number, or the figure holds more places than the relay states and a whole millisecond or second of `RESULT` would round it. The relay states a decimal of at most six places or an integer, inside the bound, and each is the double nearest to a whole count of microseconds, which that count over 10^6 rounds to: this refusal meets no record a run writes either. Both refusals hold at every exit and whatever the record's `seen` states.
fn micros(record: &Value, member: &str) -> Result<Option<u64>, String> {
    const MOST_S: f64 = super::relay::MOST_S as f64;
    let seconds = match stated(record, member)? {
        Value::Null => return Ok(None),
        seconds => (seconds.as_f64())
            .filter(|seconds| (0.0..=MOST_S).contains(seconds))
            .ok_or_else(|| format!("the record's {member} is no time in seconds"))?,
    };
    let us = (seconds * 1e6).round() as u64;
    if us as f64 / 1e6 != seconds {
        return Err(format!(
            "the record's {member} is no whole count of microseconds"
        ));
    }
    Ok(Some(us))
}

/// Whether the record states the event of the figure `member` as seen, under its `seen`: the truth it states, or `None` for null. A record that states no `seen`, no such member of it, or another value there than null, true or false, is refused.
fn seen(record: &Value, member: &str) -> Result<Option<bool>, String> {
    match stated(stated(record, "seen")?, member)? {
        Value::Null => Ok(None),
        Value::Bool(seen) => Ok(Some(*seen)),
        _ => Err(format!(
            "the record's seen.{member} is neither null nor true or false"
        )),
    }
}

/// `spans_held` requires `spans` to list `steady` then `saturation`, each with `u64` values for `length_us`, `in_flight_us` and `released_us` and with `in_flight_us` and `released_us` together at most `length_us`, and returns `None` for any other `spans`: the pass's time in flight and its time released are disjoint parts of one span, so a span that states more of the two than its length was written by no run, and the sum is taken in `u128`, which no two `u64` values overflow. Otherwise it returns whether both spans satisfy [`Spanned::held`](super::tenure::Spanned::held): `length_us` above 0, `released_us` 0 and `in_flight_us` at or above [`SHARE_PERCENT`] of `length_us`. Cross-multiplication in `u128` keeps the inclusive threshold exact across the full `u64` range. A capture tenure with a null `cut` closed both spans, so the measure case writes both for a printed arm and for an arm withheld as `share`.
fn spans_held(capture: &Value) -> Option<bool> {
    let held = |span: &Value, phase: &str| {
        let us = |member: &str| span[member].as_u64();
        let (length, flight) = (us("length_us")?, us("in_flight_us")?);
        let released = us("released_us")?;
        let inside = u128::from(flight) + u128::from(released) <= u128::from(length);
        let share = u128::from(flight) * 100;
        let whole = share >= u128::from(length) * u128::from(SHARE_PERCENT);
        (span["phase"] == phase && inside).then_some(length > 0 && released == 0 && whole)
    };
    match capture["spans"].as_array().map(Vec::as_slice) {
        Some([steady, saturation]) => {
            let (steady, saturation) = (held(steady, "steady")?, held(saturation, "saturation")?);
            Some(steady && saturation)
        }
        _ => None,
    }
}

/// For exit 0, `capture_stands` validates a capture arm stated as printed and, when the record's top-level `cut` is null (`cut` is false), an arm withheld as `share`. Both require a `capture` object with null `cut`, `cut_span`, `judge` and `pass.ended`, a `samples_sha256` that [`digest`] takes and `pass.intact` set to true: [`capture_withheld`](super::relay::capture_withheld) gives `cut`, `pass` and `samples` precedence over `share`, the capture tenure states a `cut_span` only for a span that ended in a cut, and the measure case runs the capture judge only for an arm that stands. [`spans_held`] must return `Some(true)` for a printed arm and `Some(false)` for `share`. The check returns `Ok` for an arm withheld with another word, whose `capture` states what kept its lines back, and for `share` beside a top-level cut, where `resulted` reports [`CUT`].
fn capture_stands(record: &Value, cut: bool) -> Result<(), String> {
    let arm = &record["arms"]["capture"];
    let (held, stated) = match (arm["printed"] == true, arm["withheld"] == "share") {
        (true, _) => (true, "as printed"),
        (false, true) if !cut => (false, "as withheld with the word share"),
        _ => return Ok(()),
    };
    let refused = |what: &str| {
        Err(format!(
            "the record states its capture arm {stated} beside {what}"
        ))
    };
    let Some(capture) = record.get("capture").filter(|capture| capture.is_object()) else {
        return refused("no capture");
    };
    for mark in ["cut", "cut_span", "judge"] {
        if capture.get(mark) != Some(&Value::Null) {
            return refused(&format!("a capture.{mark} that is not null"));
        }
    }
    if capture["pass"].get("ended") != Some(&Value::Null) {
        return refused("a capture.pass.ended that is not null");
    }
    if !digest(&capture["samples_sha256"]) {
        return refused("no digest of its samples");
    }
    if capture["pass"]["intact"] != true {
        return refused("a pass that did not end intact");
    }
    match (spans_held(capture) == Some(held), held) {
        (true, _) => Ok(()),
        (false, true) => refused("spans that are not its two, each held by the pass"),
        (false, false) => refused("spans that are not its two, one or both short of the share"),
    }
}

/// At every exit, `ended_stands` requires a present, non-null `capture.cut` when `capture.pass.ended` is a string. The capture tenure states as its cut the cut that ended its run or, where none did, the pass's own early end, so no run writes an early end beside a cut of null.
fn ended_stands(record: &Value) -> Result<(), String> {
    let capture = &record["capture"];
    if capture["pass"]["ended"].is_string() && capture["cut"].is_null() {
        return Err("the record's capture states a pass.ended beside a cut of null".to_owned());
    }
    Ok(())
}

/// At every exit, `cut_span_stands` requires a `capture.cut_span` that is not null to state `hits_from_draining` as an unsigned whole number. The measure case states there, for a capture span that did not close, the count of the span's hits that reported from the draining state, beside the span's phase and the four counts of its rows, so a record whose `cut_span` lacks the member was written by no run of this form. A record with no `capture`, or with a `cut_span` of null, states no such span.
fn cut_span_stands(record: &Value) -> Result<(), String> {
    match record["capture"].get("cut_span") {
        None | Some(Value::Null) => Ok(()),
        Some(span) if span["hits_from_draining"].is_u64() => Ok(()),
        Some(_) => Err(
            "the record's capture.cut_span states no count of its hits reported from draining"
                .to_owned(),
        ),
    }
}

/// At every exit, `arms.capture.printed == true` or `arms.capture.withheld == "share"` requires a `capture.open` that states `open` as `cold`, `owner_file` as false and `fallback` as null, each stated and none absent. This is the capture tenure's own rule of a fresh open (`fresh` of `tenure::Arm::opened`): a `warm` or `refused` open, a cold open that read an owner file and a cold open behind the harness's fallback each cut the tenure ahead of its load, and [`capture_withheld`](super::relay::capture_withheld) marks the arm `cut`. Both forms of the cell state the two members in an open's record, `owner_file` as a truth and `fallback` as null or the word of the harness.
fn open_stands(record: &Value) -> Result<(), String> {
    let arm = &record["arms"]["capture"];
    let stated = match (arm["printed"] == true, arm["withheld"] == "share") {
        (true, _) => "as printed",
        (false, true) => "as withheld with the word share",
        _ => return Ok(()),
    };
    let open = &record["capture"]["open"];
    let fresh = open["open"] == Opened::Cold.word()
        && open.get("owner_file") == Some(&Value::Bool(false))
        && open.get("fallback") == Some(&Value::Null);
    if fresh {
        return Ok(());
    }
    Err(format!(
        "the record states its capture arm {stated} beside a capture.open that is not a cold one with no owner file and no fallback"
    ))
}

/// At every exit, a non-null `targets_sha256` requires both `seen` flags to be null. With `targets_sha256` null, a true flag requires a numeric figure and its `<kind>.<line>` ID in `arms.none.targets`. Those conditions require `seen.refill_time` to be true but permit `seen.first_recovered_hit` to be true or null, and to be false only beside a figure that is a whole number of seconds, 1 or more: the measure case states a recovered hit as not seen only where the figure equals the plan's restart span, the workload's `restart_span_s` counted from the restart's command, which is such a number. The record states no restart span, so a false flag's figure is held to that form and to no span. A `restart` entry of the record's `spans` requires a true `seen.first_recovered_hit` to stand beside `hits` that are an unsigned whole number, 1 or more, and beside a `completed`, an unsigned whole number at or above those `hits` and the entry's `refused` and `failed` together ([`hit_counted`]): the judge prints a figure below the restart span only for a get of that span's rows that hit, and the measure case counts the same samples text's rows under the entry's `hits`. A `refill` entry requires a true `seen.refill_time` to stand beside fills that were all acknowledged and beside no other row: a `completed` of 1 or more and a `hits`, a `refused`, a `failed`, a `fills_refused` and a `fills_failed` of 0, each an unsigned whole number ([`acked_alone`]). The judge prints the refill's time only where the acknowledged fills of the refill phase hold every key of the population, one key or more, and it reads the sealed copy of the samples text whose rows the measure case counts: every row of the refill span is a fill, counted under `completed`, and a refused or a failed one under `fills_refused` or `fills_failed` as well. The refill replays the tape's load in both forms of the cell, which fills each key below the population once and holds no get, so a refused or a failed fill leaves a key that no acknowledgment holds, and the judge then prints no refill time. A true `seen.refill_time` also stands beside exactly one entry of the phase `load`, which states the same six counts with a `completed` equal to the refill entry's: the load issues the same rows of the tape, each once, the cell's timed loop cuts it at its first fill that is not acknowledged, so a load span that closed holds an acknowledged fill for each of those rows and no other row, and the judge prints no line unless all five phases stand. So a seen refill beside no `load` entry, beside two, or beside one of another count was written by no run; the equal counts show that the two phases agree and do not show which keys were acknowledged. A flag of true stands beside exactly one entry of its phase, `restart` for the first recovered hit and `refill` for the refill, and that entry states a `length_us`, an unsigned whole number, at or above the flag's figure in whole microseconds ([`micros`]). For the first recovered hit that length is a bound the figure is held to and no second deadline: the deadline of a recovered hit is `restart_span_s` behind the restart's command, which the judge applies and this case does not compute again, and a hit that ends at the entry's own end, inside that deadline, reads as seen. The judge takes each figure from its phase's command to the end of a row of that phase; its reader of the samples refuses a command ahead of the phase's opening reading and a row's end behind its closing one, and it prints no line unless all five phases stand; and the measure case counts `spans` from the samples text whose sealed copy the judge read, one entry for each closed phase. So a flag of true beside no entry of its phase, beside two, or beside a shorter one was written by no run. A flag of false or null asks for no entry. At every exit `spans` is required as a list, which the measure case writes in every record that states `arms`, empty where its samples closed no span.
fn seen_stands(record: &Value, kind: &str) -> Result<(), String> {
    let targeted = !stated(record, "targets_sha256")?.is_null();
    let relayed = record["arms"]["none"]["targets"].as_array();
    for (member, line) in [
        ("first_recovered_hit", "first-recovered-hit"),
        ("refill_time", "refill-time"),
    ] {
        let id = format!("{kind}.{line}");
        let listed = relayed.is_some_and(|ids| ids.iter().any(|relayed| *relayed == id));
        let figure = stated(record, member)?;
        let shown = !targeted && listed && figure.is_number();
        let owed = shown && member == "refill_time";
        // The relay states a recovered hit as not seen only where its figure equals the restart span, a whole number of seconds, 1 or more.
        let whole = |seconds: f64| seconds >= 1.0 && seconds.fract() == 0.0;
        let spanned = figure.as_f64().is_some_and(whole);
        let unspanned = !targeted && listed && member == "first_recovered_hit" && !spanned;
        let contradicted = match seen(record, member)? {
            Some(true) => !shown,
            Some(false) => targeted || owed || unspanned,
            None => owed,
        };
        if contradicted {
            return Err(format!(
                "the record's seen.{member} contradicts its targets_sha256, its {member} or the ids of its arms.none.targets"
            ));
        }
    }
    let closed = (stated(record, "spans")?.as_array()).ok_or("the record's spans are no list")?;
    let of = |phase: &'static str| {
        let named = move |span: &&Value| span["phase"] == phase;
        closed.iter().filter(named)
    };
    let hit = seen(record, "first_recovered_hit")? == Some(true);
    if hit && of("restart").any(|span| !hit_counted(span)) {
        let span = "a restart span of its spans with no hit, with more hits, refused and failed gets than rows, or with no count of them";
        return Err(format!(
            "the record's seen.first_recovered_hit is true beside {span}"
        ));
    }
    let refilled = seen(record, "refill_time")? == Some(true);
    if refilled && of("refill").any(|span| acked_alone(span).is_none()) {
        let span = "a refill span of its spans with a get, with a refused or a failed fill, with no fill, or with no count of its rows";
        return Err(format!(
            "the record's seen.refill_time is true beside {span}"
        ));
    }
    // A flag of true stands beside exactly one entry of its phase, whose length covers the flag's figure.
    for (flag, member, phase) in [
        (hit, "first_recovered_hit", "restart"),
        (refilled, "refill_time", "refill"),
    ] {
        if !flag {
            continue;
        }
        let mut named = of(phase);
        let (Some(span), None) = (named.next(), named.next()) else {
            return Err(format!(
                "the record's seen.{member} is true beside no {phase} span of its spans, or beside more than one"
            ));
        };
        let figure_us = micros(record, member)?;
        let covered = (span["length_us"].as_u64().zip(figure_us))
            .is_some_and(|(length_us, figure_us)| length_us >= figure_us);
        if !covered {
            return Err(format!(
                "the record's seen.{member} is true beside a {phase} span of its spans that is shorter than the figure, or that states no length"
            ));
        }
    }
    // A seen refill acknowledged the load's fills once more: one load entry of the same count and of no other row.
    if refilled {
        let filled = of("refill").next().and_then(acked_alone);
        let mut loads = of("load");
        let loaded = match (loads.next(), loads.next()) {
            (Some(load), None) => acked_alone(load),
            _ => None,
        };
        if loaded.is_none() || loaded != filled {
            let span = "no load span of its spans, beside more than one, or beside one that does not state the refill's count of acknowledged fills and no other row";
            return Err(format!(
                "the record's seen.refill_time is true beside {span}"
            ));
        }
    }
    Ok(())
}

/// The `completed` of an entry whose rows are acknowledged fills alone: a `completed` of 1 or more beside `hits`, `refused`, `failed`, `fills_refused` and `fills_failed` of 0, each an unsigned whole number; `None` for an entry that states another count or lacks one of the six. A closed `load` span and the `refill` span of a refill that was seen are such entries ([`seen_stands`]).
fn acked_alone(span: &Value) -> Option<u64> {
    let count = |member: &str| span[member].as_u64();
    let others = ["hits", "refused", "failed", "fills_refused", "fills_failed"];
    let none = others.iter().all(|member| count(member) == Some(0));
    count("completed").filter(|&completed| completed >= 1 && none)
}

/// At every exit, an arm that states one or more relayed ids stands beside the whole list of its spans. For the arm "none", and for a flag of `seen` that is true, the record's `spans` is exactly one entry for each of the cell's [`PHASES`], in their order; for the capture arm, `capture.spans` is exactly `steady` then `saturation`. An entry is read by its `phase` alone here, and the counts and the length of an entry are held by [`seen_stands`] and [`rows_stand`].
///
/// No run's record is refused. The arm "none" relays the lines that its judge printed, with a targets file and without, and the judge refuses a samples file that lacks one of the five phases ahead of every line; the measure case states under `spans` one entry for each closed span of those samples, in the phases' order (`measure::phased`). The capture arm relays ids only for a tenure that stands, whose spans are its two, `steady` and then `saturation`, as it closed them. An arm that states no relayed id is held to no list: a run cut ahead of its samples, or inside them, states an empty or a partial one. This is a rule on the list alone and shows no delivery of a run's output.
fn lists_stand(record: &Value) -> Result<(), String> {
    let relays = |arm: &str| {
        let ids = record["arms"][arm]["targets"].as_array();
        ids.is_some_and(|ids| !ids.is_empty())
    };
    let listed = |spans: &Value, phases: &[&str]| {
        spans.as_array().is_some_and(|entries| {
            let named = |(entry, phase): (&Value, &&str)| entry["phase"] == **phase;
            entries.len() == phases.len() && entries.iter().zip(phases).all(named)
        })
    };
    let seen = ["first_recovered_hit", "refill_time"]
        .iter()
        .any(|member| record["seen"][member] == true);
    if (relays("none") || seen) && !listed(&record["spans"], &PHASES) {
        return Err(
            "the record's arms.none states a relayed target, or its seen a flag of true, beside spans that are not one entry for each of the five phases, in their order"
                .to_owned(),
        );
    }
    if relays("capture") && !listed(&record["capture"]["spans"], &["steady", "saturation"]) {
        return Err(
            "the record's arms.capture states a relayed target beside capture.spans that are not steady and then saturation"
                .to_owned(),
        );
    }
    Ok(())
}

/// Whether `span` counts a hit among its rows: `hits` of 1 or more, and `hits`, `refused` and `failed` that are together at or below a `completed`, each stated as an unsigned whole number and the three summed in `u128`. The measure case counts every sampled row under `completed` and a get under at most one of the three as well ([`Counted::row`](super::tenure::Counted::row)), for the arm "none"'s entries and for a capture span alike, so an entry of more such gets than `completed`, or of `hits` beside no `completed`, no `refused` or no `failed`, was written by no run. The comparison is "at or below" for every entry: a get that missed and a fill count under `completed` alone. The rule reads no count of fills, which a capture span does not state.
fn hit_counted(span: &Value) -> bool {
    let count = |member: &str| span[member].as_u64().map(u128::from);
    let gets = (count("hits").zip(count("refused"))).zip(count("failed"));
    (gets.zip(count("completed"))).is_some_and(|(((hits, refused), failed), completed)| {
        1 <= hits && hits + refused + failed <= completed
    })
}

/// What the entry behind a relayed row is held to ([`rows_stand`]): a hit, the rows of the steady span that an acknowledged fill and the get it answers can be, or the acknowledged fills of a load and no other row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Counts {
    Hit,
    SteadyFill,
    LoadFill,
}

/// The phase whose entry a relayed row of the judge's measure `measure` is held to ([`rows_stand`]), and what that entry is held to ([`Counts`]); `None` for a measure that is held to no entry. This is the judge's own table for the rows of the kind: its hit latencies read the hits of `steady`, its `fill-latency-p99` the acknowledged fills of `steady`, its `hit-throughput` the hits of `saturation` and its `fill-throughput` the acknowledged fills of `load`.
pub(super) fn counting(measure: &str) -> Option<(&'static str, Counts)> {
    Some(match measure {
        "hit-latency-p50" | "hit-latency-p99" => ("steady", Counts::Hit),
        "hit-throughput" => ("saturation", Counts::Hit),
        "fill-latency-p99" => ("steady", Counts::SteadyFill),
        "fill-throughput" => ("load", Counts::LoadFill),
        _ => return None,
    })
}

/// Whether the judge's measure `measure` is a rate, which the judge divides by the time of its phase's span: the two throughputs of [`counting`]'s table. The capture arm's `hit-throughput` is the same measure of its own samples.
pub(super) fn rate(measure: &str) -> bool {
    matches!(measure, "hit-throughput" | "fill-throughput")
}

/// At every exit, each id that an arm states as relayed and that names a row of the kind stands beside exactly one entry of the row's phase ([`counting`]) that counts a row the judge can have measured. The rows are those of [`NONE`] for the arm "none", whose entries are the record's `spans`, and those of [`CAPTURED`] under [`SUFFIX`] for the capture arm, whose entries are those of `capture.spans`. A hit row is held to `hits` of 1 or more and to `hits`, `refused` and `failed` that are together at or below the entry's `completed` ([`hit_counted`]), for the arm "none"'s entries and for a capture span, which states no count of fills and is asked for none. The steady fill row, `fill-latency-p99`, is held to a `completed` at or above `hits + refused + failed + 2 * (fills_refused + fills_failed) + 2`, summed in `u128`. The steady span plays the tape's open rows, which are gets alone, and the cell's timed loop starts a fill there only as the answer to a get of the same span that missed and that the samples already hold, in both forms of the cell. The measure case counts that get and its fill under `completed`, and a refused or a failed fill under its own count as well. So each refused or failed fill takes two rows of `completed`, and one acknowledged fill takes two rows that no other count holds: itself and the get it answers. The record states no count of acknowledged fills and none of the gets that missed, so this is a count that an acknowledged fill needs and not the count of them: it shows neither that a row was acknowledged nor that the rows suffice for the percentile. The load fill row, `fill-throughput`, is held to a `load` entry of acknowledged fills alone ([`acked_alone`]): a `completed` of 1 or more and 0 for the five other counts. The tape's load section holds fills alone, the samples take no get under `load`, and the cell's timed loop cuts a load at its first fill that is not acknowledged, in both forms of the cell, so a load span that closed counts an acknowledged fill for each row and no other row. An entry behind a relayed rate ([`rate`]) states a `length_us` above 0 as well, an unsigned whole number: the judge divides a rate by the time from its phase's opening reading to its closing one and prints none for a span of no time, and the measure case states that time as the entry's `length_us`, for the arm "none" from the two readings of its samples' span and for a capture span from the two readings the tenure handed the capture samples. A relayed percentile is held to one counting row of its phase; the least count of values that the judge needs before it prints a percentile is the judge's own rule and is not held a second time here. Each count is an unsigned whole number, and an entry that states none is refused. An id of the kind that [`counting`] does not name is held to no entry.
///
/// No run's record is refused: the judge prints a line of these measures only where the row's phase holds a counting row, a hit or an acknowledged fill, and no line unless all five phases stand. The measure case counts the arm "none"'s entries from the samples text whose sealed copy that judge read, one entry for each closed phase, and the capture tenure counts each row of a capture span where it hands the row to the capture samples, and relays the capture arm's ids only for a tenure with no cut, whose two spans closed.
fn rows_stand(record: &Value, kind: &str) -> Result<(), String> {
    let hit = hit_counted;
    // Each fill of a steady span answers a get of that span that missed, and both are rows of `completed`: a refused or a failed fill takes two rows, one of them a row of no other count, and an acknowledged fill two rows of `completed` alone.
    let filled = |span: &Value| {
        let count = |member: &str| span[member].as_u64().map(u128::from);
        let sum =
            |members: &[&str]| -> Option<u128> { members.iter().map(|member| count(member)).sum() };
        let gets = sum(&["hits", "refused", "failed"]);
        let unacked = sum(&["fills_refused", "fills_failed"]);
        (count("completed").zip(gets).zip(unacked))
            .is_some_and(|((completed, gets), unacked)| completed >= gets + 2 * unacked + 2)
    };
    let arms = [
        ("none", &NONE[..], "", &record["spans"], "spans"),
        (
            "capture",
            &CAPTURED[..],
            SUFFIX,
            &record["capture"]["spans"],
            "capture.spans",
        ),
    ];
    for (arm, measures, suffix, spans, place) in arms {
        let relayed = record["arms"][arm]["targets"].as_array();
        for measure in measures {
            let id = format!("{kind}.{measure}{suffix}");
            let listed = relayed.is_some_and(|ids| ids.iter().any(|relayed| *relayed == id));
            let Some((phase, counts)) = counting(measure).filter(|_| listed) else {
                continue;
            };
            let entries = spans.as_array().into_iter().flatten();
            let mut named = entries.filter(|span| span["phase"] == phase);
            let (Some(span), None) = (named.next(), named.next()) else {
                return Err(format!(
                    "the record's arms.{arm} states the relayed row {id} beside no {phase} entry of its {place}, or beside more than one"
                ));
            };
            let (counted, row) = match counts {
                Counts::Hit => (
                    hit(span),
                    "no hit, or more hits, refused and failed gets than rows",
                ),
                Counts::SteadyFill => (
                    filled(span),
                    "no rows that an acknowledged fill and the get it answers can be",
                ),
                Counts::LoadFill => (
                    acked_alone(span).is_some(),
                    "no fill, a fill that was not acknowledged or a get",
                ),
            };
            if !counted {
                return Err(format!(
                    "the record's arms.{arm} states the relayed row {id} beside a {phase} entry of its {place} that counts {row}, or that states no count"
                ));
            }
            // The judge divides a rate by the time between the span's two readings and prints none for a span of no time.
            let timed = span["length_us"].as_u64().is_some_and(|us| us > 0);
            if rate(measure) && !timed {
                return Err(format!(
                    "the record's arms.{arm} states the relayed rate {id} beside a {phase} entry of its {place} that states no length above 0"
                ));
            }
        }
    }
    Ok(())
}

/// The restart's open of the record's `opens`, the second one, which follows the run's clean stop: its word, its reason code and its format version, a `u16` as the cell's `check` prints one, or `None` where the record holds fewer than two opens.
fn restart(record: &Value) -> Result<Option<(&str, &str, u16)>, String> {
    let unread = || "the record's opens are no list of opens".to_owned();
    let opens = stated(record, "opens")?.as_array().ok_or_else(unread)?;
    let Some(open) = opens.get(1) else {
        return Ok(None);
    };
    let words = [Opened::Warm, Opened::Cold, Opened::Refused].map(Opened::word);
    let word = (stated(open, "open")?.as_str()).filter(|word| words.contains(word));
    let code = stated(open, "reason_code")?.as_str();
    let version = (stated(open, "format_version")?.as_u64())
        .and_then(|version| u16::try_from(version).ok())
        .ok_or("the record's second open states no format version of 16 bits")?;
    match (word, code) {
        (Some(word), Some(code)) => Ok(Some((word, code, version))),
        _ => Err(unread()),
    }
}

/// The `RESULT` object of the measure run whose record is `text`, where that record is of the cell's form and of `run`, `cycle` and `kind`; otherwise what kept the record from being read as that run's. `text` must match the measure case's serialized form, with an optional trailing line feed. Comparing the parsed value's serialization with `text` detects a member stated twice at any depth, because the parser keeps only the last value of each name. `ok` is true where the record states exit 0, no cut and, for each arm, a relayed line of every row it owes, and both arms printed one line or more, whatever they owe: an arm withheld with the word `lines` beside an empty `owed`, whose sealed copy of the targets file holds no row, reads [`LINES`]. The record states under `arms`, for each arm, the target ids it relayed and the ids it owes. A record of exit 0 that [`consistent`] refuses is refused here. The record's `attempt` is held to a text. A record of another exit can state in its place an `undelivered` of null or a text, as a build ahead of the receipt wrote it, and reads [`CUT`]; a record of exit 0 that does is refused. A record of exit 0 shows no delivery of its measure's lines: [`stood`] takes it only beside its receipt, which this function does not read. The reasons stand in this order: [`CUT`] where the record states a cut or an exit other than 0, [`CAPTURE_WITHHELD`] where the capture arm's word is `share`, and [`LINES`] for every other word of either arm and for an arm that relayed no line of a row it owes. Where `ok` is true, `reason_code` is the restart open's own code. For a record with no second open, `open` and `format_version` are null, and so is `reason_code` where `ok` is true. `first_hit_ms` restates the record's `first_recovered_hit`, which reads the restart span, the workload's `restart_span_s` counted from the restart's command, where no hit was recovered inside it, and `refill_s` its `refill_time`, the refill phase's time from its cold-start command to its last acknowledged fill: `first_hit_ms` is null unless the record states the recovered hit as seen, under `seen`, and `refill_s` is null unless it states the refill as seen; both are null for a record whose exit is not 0, whatever its `seen` states, since a run that ended so delivered no whole output, as the record of a run whose lines were not delivered, which a build ahead of the receipt left with its `arms` and its `seen` beside an exit of 1; a figure equal to `restart_span_s` means that no hit was recovered inside that span, a hit that ends exactly at its end among them, and reads as not seen, and the `length_us` of the record's `restart` entry is a bound that [`seen_stands`] holds the figure to and no second deadline; and neither figure is the event that the cell's `check` prints under the same name. The object holds the six members of the cell's `check` and is built by one `json!` expression, as that command builds its own, so both print their members in one order. A record of exit 0 that states its capture arm as printed, or as withheld with the word `share` beside no cut of the record, is checked against its own `capture` member by [`capture_stands`] and refused where the two disagree, and one that states its arm "none" as printed is refused by [`consistent`] where its own `samples_sha256` is no text of 64 lowercase hexadecimal digits. At every exit, [`ended_stands`] refuses a record whose `capture.pass.ended` is a text beside a `capture.cut` of null, and [`cut_span_stands`] one whose `capture.cut_span` is not null and states no `hits_from_draining` as an unsigned whole number, and [`open_stands`] one that states its capture arm as printed, or as withheld with the word `share`, unless its `capture.open` states the word `cold`, an `owner_file` of false and a `fallback` of null. At every exit, [`lists_stand`] refuses a record whose arm "none" states a relayed id, or whose `seen` states a flag of true, beside `spans` that are not one entry for each of the five phases in their order, and one whose capture arm states a relayed id beside `capture.spans` that are not `steady` then `saturation`. At every exit, [`rows_stand`] refuses an arm's relayed row of the kind beside no entry of the row's phase, beside two, or beside one that counts no row the judge can have measured. At every exit, [`seen_stands`] checks each flag of `seen` against the record's `targets_sha256`, its figure and the ids of `arms.none.targets` ahead of the restating, and a record whose flag contradicts them is refused, as is a `seen.first_recovered_hit` of true beside a `restart` entry of the record's `spans` that states 0 `hits`, more `hits` than its `completed`, or no count of either, a `seen.refill_time` of true beside a `refill` entry that states a get, a refused or a failed fill or no fill, or beside no `load` entry, beside two, or beside one that does not state the refill entry's count of acknowledged fills and no other row, a flag of true beside no entry of its phase, beside two, or beside one whose `length_us` is below the flag's figure or is not stated, and a `seen.first_recovered_hit` of false beside the id of its line and a figure that is no whole number of seconds, 1 or more. The record read is the one that stands at the name, whichever measure of the run and cycle published it: a measure that ended ahead of the retirement of an earlier run's files, or that was cut as identity-unsynced in a directory not read as its own and so retired none, leaves an earlier record in place, one whose retirement was refused in its own directory replaces a regular earlier record that stood unchanged by its own record of exit 1 only where it ends with the owner lock held and its pins of the four output names, its identity record and its identity claim still stand under that lock (`measure::resealed` and `measure::publishing_as`), and leaves the earlier record in place where one of them does not, and one that retired it and then ended ahead of its own publication leaves none, so the object is a measure's result only for a caller that saw that measure exit 0 and captured its lines.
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
    let exit = (stated(&record, "exit")?.as_i64()).ok_or("the record's exit is no whole number")?;
    let cut = match stated(&record, "cut")? {
        Value::Null => false,
        Value::String(_) => true,
        _ => return Err("the record's cut is neither null nor a text".to_owned()),
    };
    // A record of another exit that a build ahead of the receipt wrote states `undelivered` in the place of `attempt`. No build writes both.
    match (record.get("attempt"), record.get("undelivered")) {
        (Some(Value::String(_)), None) => {}
        (None, _) if exit == 0 => return Err("the record states no attempt".to_owned()),
        (None, Some(Value::Null | Value::String(_))) => {}
        (None, _) => {
            return Err(
                "the record states no attempt, and no undelivered of null or a text".to_owned(),
            );
        }
        _ => {
            return Err(
                "the record's attempt is no text or stands beside an undelivered".to_owned(),
            );
        }
    }
    let arms = stated(&record, "arms")?;
    let (none, capture) = (arm(arms, "none", kind)?, arm(arms, "capture", kind)?);
    owing(&record, kind, &none, &capture)?;
    if exit == 0 {
        consistent(
            &record,
            u64::from(none.printed) + u64::from(capture.printed),
            none.relayed + capture.relayed,
        )?;
    }
    let whole = none.printed && capture.printed && none.whole && capture.whole;
    let reason = match (cut || exit != 0, capture.withheld, whole) {
        (true, _, _) => Some(CUT),
        (false, Some("share"), _) => Some(CAPTURE_WITHHELD),
        (false, _, false) => Some(LINES),
        (false, _, true) => None,
    };
    let open = restart(&record)?;
    if exit == 0 {
        capture_stands(&record, cut)?;
    }
    seen_stands(&record, kind)?;
    lists_stand(&record)?;
    rows_stand(&record, kind)?;
    ended_stands(&record)?;
    cut_span_stands(&record)?;
    open_stands(&record)?;
    // A figure is restated only where the record states exit 0 and its event as seen; the figure itself is held to a time in seconds either way.
    let hit = seen(&record, "first_recovered_hit")? == Some(true) && exit == 0;
    let refilled = seen(&record, "refill_time")? == Some(true) && exit == 0;
    let first_us = micros(&record, "first_recovered_hit")?.filter(|_| hit);
    let refill_us = micros(&record, "refill_time")?.filter(|_| refilled);
    Ok(json!({
        "ok": reason.is_none(),
        "open": open.map(|(word, _, _)| word),
        "reason_code": reason.or(open.map(|(_, code, _)| code)),
        "format_version": open.map(|(_, _, version)| version),
        "first_hit_ms": first_us.map(|us| us / 1_000),
        "refill_s": refill_us.map(|us| us as f64 / 1e6),
    }))
}

/// The `RESULT` object of the record that stands in `state`, by [`resulted`], or the line that refuses it. The record is read once, as a regular file of at most the cell's bound of a state text, with no link followed at its name. A record of exit 0 is taken only beside its receipt: the entry at [`COMPLETION_RECEIPT`], read as the record is, holds the text that [`receipt`] gives for this record. One line refuses every other answer of that read and says that the run failed and is not absent, and no `RESULT` states it as a cut, since the record states none. A record of another exit is asked for no receipt.
pub(super) fn stood(state: &Path, scope: (&str, u64), kind: &str) -> Result<Value, String> {
    let text = state::read(state, RECORD)
        .map_err(|error| format!("{RECORD}: {:?}", error.kind()))?
        .ok_or_else(|| format!("the state directory holds no {RECORD}"))?;
    let unread = |why: String| format!("{RECORD}: {why}");
    let result = resulted(&text, scope, kind).map_err(unread)?;
    let record: Value = serde_json::from_str(&text).map_err(|error| unread(error.to_string()))?;
    let own = || {
        let held = state::read(state, COMPLETION_RECEIPT).ok().flatten();
        held == Some(receipt(&record))
    };
    if record["exit"] == 0 && !own() {
        return Err(unread(format!(
            "the record states exit 0 and no receipt of its own stands at {COMPLETION_RECEIPT}: its measure did not end well, or a later one took the receipt away and failed. This is a failed run and not an absent one"
        )));
    }
    Ok(result)
}

/// The case over `var`, for a record of `kind`, with `out` as its standard output: exit 0 behind the `RESULT` line, exit 1 and no line where [`stood`] refuses the state directory, which holds no record of the cell's form and of this run, cycle and `kind` that the case can read, or one of exit 0 without its receipt, exit 1 as well where `out` refuses the line, and exit 2 with the usage text for a refused variable. [`resulted`] says what a caller may take from its line.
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
    let result = match stood(&state, (&run, cycle), kind) {
        Ok(result) => result,
        Err(why) => return failed(&why),
    };
    match tagged(out, "RESULT", &result.to_string()) {
        Ok(()) => 0,
        Err(error) => failed(&format!("standard output: {:?}", error.kind())),
    }
}

/// The checker of a measure run of the kind `io2`; it ends the process with the command's status, since libtest's own failure status is 101. It ignores `SIGXFSZ` ahead of the case, so a write of the line that meets the process's file size limit returns an error and the case ends with exit 1.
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
