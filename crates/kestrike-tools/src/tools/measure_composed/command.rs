//! `run` returns 0 after writing the full output, 1 for a file read error, file rejection, or seed outside the workload's seeds, 2 for a usage error or unsupported platform, and 3 for an error duplicating or writing to standard output.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::NAME;
use super::member::{Member, Split, split};
use super::tape::{self, Refusal, mutation};
use super::third::{
    ACKED, CAUSES, Composed, Fills, FillsName, PRESSURES, REFUSED, WORDS, counts, exactly, number,
    text,
};
use crate::json;
use crate::measure::judge::{self, Line, MEASURES, Unit, Verdict};
use crate::measure::reader::{self, Value};
use crate::measure::samples::{LINE_MAX_BYTES, Op, Outcome, PhaseName, Row, Samples, Taped};
use crate::measure::tape::{Tape, quoted};
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;
use crate::measure::{input, sha256};

const FILE_MAX_BYTES: u64 = 1 << 20;
const SAMPLES_MAX_BYTES: u64 = 1 << 33;
const COMPOSED_MAX_BYTES: u64 = 1 << 31;
const RECOVERED: &str = "first-recovered-hit";
const RECORD_FORM: u64 = 1;
const CELL_RECORD_FORM: u64 = 1;

pub const USAGE: &str = "usage: measure-composed tape --workload FILE --seed N
       measure-composed judge --workload FILE --samples FILE --composed FILE [--targets FILE]
       measure-composed record --workload FILE --samples FILE --composed FILE --record FILE
On the measurement road this tool stands behind measure-tape and ahead of measure-symbols:
docs/agents/tools.md, section The measurement road.
FILE of --workload is a composed workload file: a workload file as measure-tape reads it whose last member is
composition, an object of exactly retired_units (1 to 4294967295), invalidate_share and replace_share (each a
decimal from 0 to below 1 in 0 to 9 digits, the two summing to at most 1) and attach_budget_bytes (a power of
two from 268435456 to 4294967296). The member's text runs from the comma ahead of its key through its closing
brace. A file with the member at another place, with two or with none is refused.
tape prints the tape of measure-tape for the file with that text cut, under a header that names the SHA-256
of the whole file. Each row of the open section that is a get of a loaded key draws stream 5 at its index
against the two shares: it becomes an invalidate at version 1 with the first share's chance and a replace at
version index + 2 with the second's.
judge reads the samples file cell-samples and the file cell-composed of one run of the cell's composed
measure. It refuses files that name another digest than the workload file's SHA-256, another kind, run or
seed than each other, another retired_units or attach_budget_bytes than the member's, a composed file whose
last line states another SHA-256 than its bytes ahead of that line or the samples file hold, one with
fewer than five closed phases, and a phase whose rows count by word and outcome otherwise than the samples
file and the composed file hold them. It
refuses a phase that issued other counts of rows than it ended, whose refusals by cause and for history sum
otherwise than its refused rows and its restarted fills, or whose elapsed_us is another span than the samples
file holds for it, and an invalidate or replace row in load, saturation or refill. It refuses restarted fills
outside the load and the refill, a load that ended a fill unacknowledged, a refill that started a fill again
and ended one unacknowledged, a refill of another count of fills than the
population, more held and absent keys together than acknowledged invalidations, more revoked writes than a
phase's refused fills and replaces or one outside steady and restart, a refill that ends at or behind
refill_cap_s from its command, and other opens than 0, 0, 0, 1 and 2 for the five phases. It refuses a phase
that the samples file ends elsewhere than at the end of the phase's last row in the two files, or for the
saturation at the later of that end and saturation_s from its begin, and a row of either file of another size
than that of the class the tape draws for its key. It then holds the rows of the two files to the tape of the
workload file and the seed, by the rules of measure-judge samples: load and refill hold one fill of each key
of the population in the tape's order; steady holds each of its open rows once, started in the tape's order,
as a get of the samples file or as an invalidate or a replace of the composed file by the word the tape gives
the row, with the tape's key and intended time, and a fill for each miss; the saturation's gets follow its
section in a cycle; and the restart holds the open rows below restart_span_s as steady holds its rows, and
none behind them, where the last rows inside the cutoff's slack may be absent. Such a refusal names a row of
the composed file by its line counted on from the samples file's last. It refuses a samples file
that holds a line longer than 4096 bytes ahead of its line feed, or a last line with no line feed; it reads
that bound on the first line ahead of parsing the samples. It
then prints the MEASURE lines of measure-judge samples for the samples file: each measure that the run's
phases give a line for, or with --targets those of them that the file's rows name for the workload's kind. Where the restart phase holds an
acknowledged replace that ends inside the restart's span, it prints first-recovered-hit over the hits that no
acknowledged fill or replace of their key ended ahead of, the span's seconds where none is left, and names the
count of such replaces on standard error. Where a phase counts failed payload write commands beside fills or replaces that count as
revoked, it names both counts on standard error. A phase line counts as held the acknowledged invalidations
whose lookup at the row's preparation took a lease, and as absent those whose lookup ended missing or expired;
one whose lookup ended in another error is in neither count and shows no held key.
A composed file holds a phase of fills as one line with no row ahead of it: fills-load directly behind the
load's phase line, fills-back directly behind fills-load and fills-reads directly behind the saturation's, each
once at most. fills-back is the phase of a run under the planned owner's turn that fills each key of the
population once more, into what the evictions of fills-load freed, in the order of the tape's last use; both
judge and record refuse one that issued or acknowledged another count of fills than the population. Such a line holds the
members of a phase line and fill_bytes, the summed body bytes of its acknowledged fills. Its open, rows,
history, held and absent are 0, and it counts fills alone, each ended acked or refused. Both judge and record
refuse a phase of fills left open, one that issued another count of fills than it ended, one whose refusals
by cause sum otherwise than its refused fills and its restarted fills, one whose fill_bytes is below its
count of acknowledged fills times the smallest body or above that count times the largest body among the
workload's classes of a weight above 0, and one that names another cause than reserve CleanReserve
(no clean reserve), reserve PayloadFull (no payload), reserve ObjectSlotsFull (no slot), reserve
RetiredPressure (retired pressure) and unrepeated (the second ask of the fill passed).
A run is void where load, steady and saturation together evicted nothing and no fills-back stands, whose own
evictions show the volume full, where a phase of fills evicted
nothing, where steady acknowledged no replace while replace_share is above 0, and where steady acknowledged no
invalidation of a held key while invalidate_share is above 0. Both judge and record refuse a void run: they
name each of these on standard error, print no line and exit 1.
record reads the three files as judge reads them and the cell's record file cell-record, one JSON object. It
takes a composed file of five closed phases, or of the three closed phases load, steady and saturation, each
with or without its phases of fills, and holds the phases of the two files to each other and to the tape by
judge's rules. It refuses a record that states another run, seed, kind or workload_sha256 than the composed
file's run line, another samples_sha256 than the samples file's digest, a cut, other phases than the composed
file's sampled phases, or commands of its member full for other phases than the composed file's phase lines,
one of another form than 1, one whose full.settings state another end, other phases of fills, a fills_s
outside 1 to 3600 beside a phase of fills or one beside none, a min_free_slots other than spare_slots plus 1,
or other retired_units, reserve_units, low_units or attach_budget_bytes than the composed file's run line,
and one in which a member it reads is missing, of another form or named twice. It refuses a run in which gets
ended mismatched, with their count. It then prints one line, a JSON object of the members form (1), kind, run,
seed, workload_sha256, commit, executable_sha256, shape, shape_selected, shape_run, shape_product, compare,
clock, clock_cause, journal, drive, boot, span_bytes, condition, marks, settings and phases. It prints shape,
shape_selected, shape_run, shape_product and clock_cause as the record states them: shape_run holds the bounds
the run attached and shape_product the product's for the kind, and the line states both where they differ. phases holds, for each phase line in the file's order, its phase, open,
evicted, replaces (its acknowledged replaces), removals (its held keys), refused (the count of each cause by
its name), read_commands and write_commands (the record's counts for the phase), hit_bytes and fill_bytes (the
summed bytes of the phase's hit gets and of its acknowledged fills in the samples file; for a phase of fills 0
and the line's fill_bytes) and elapsed_us.
record reads the record's turn, the owner's turn of the run's loops. A record that states no turn is read as a
run under the cell's own turn, which record names on standard error, and one whose turn is an object of the
word cell alone is such a run as well: either gives the line above. A turn of the word plan is an object of
word, of the whole numbers maintain, rest_us, puts, run_waiters, run_wait_us and requests, of watermarks, an
object of the whole numbers low_units, min_free_slots, retired_units, apart_units, read_units and
spare_rights, and of shape_selected. record prints it as turn ahead of phases, with the marks that each
tenure's storage held under watermarks, and prints each phase's waits, the claims of its fills that found no
free run, and its record_waits, where the lines hold one, behind the phase's elapsed_us. Where the record's
full.settings state applied, the six marks of the plan beside the workload's own, settings holds both, and
record refuses a file whose applied marks differ from its turn's watermarks.
A phase line of a planned run may hold unmeant_misses beside waits: the phase's gets that ended miss on a key
that the tape means held, one whose last acknowledged write was a fill or a replace with no accepted
invalidation since, which an eviction of the run's own fills took. record prints the count behind the
phase's record_waits. It refuses, by the phase's name, a phase that states more unmeant misses than one in a
hundred of its gets: such a phase's misses are not the ones the tape means. Both judge and record refuse a
line whose unmeant_misses are above its missed gets, and one that states them with no waits.
Where the record's full states population, record prints it ahead of turn: objects, load_evicted (a whole
number or null), unmeant_misses, each phase's count under its name, and fills_back, null or an object of
order (the words by the tape's last use), keys_no_later_row_names, evicted_behind and holds (held or could
not hold). record refuses a population under the cell's turn, one whose unmeant_misses are other phases or
other counts than the phase lines state, an order of another word, and a holds that is not held exactly
where keys_no_later_row_names is above evicted_behind.
record refuses, each by the name of what it met: a turn that is no object, a word other than cell and plan, a
member beside the word cell, a member of a planned turn that is missing, of another type or unknown; a planned
turn whose shape_selected, or the record's where the turn states none, is not true, since the turn is the
plan's that the attach did not hold and such a run is no counted form; phase lines that state waits beside
phase lines that state none; waits under the cell's turn and none under the planned turn; a record_waits on a
line with no waits; and applied marks under the cell's turn. Both judge and record refuse a phase line that
names a cause of refusal other than read, invalidate, publication, revoked, unrepeated, staged, admission,
class, run wait, puts, and lookup, begin or reserve with an error of that call.
A workload, targets or record file is read up to 1 MiB, a samples file up to 8 GiB and a composed file up to
2 GiB, of which each line holds at most 65536 bytes. tape writes its lines as it draws them, and judge and
record write theirs once they have read their files.
Exit 0 once the text is written whole. Exit 1 for a file refused or unread, for a void run and for a seed
outside the file's seeds, with standard output empty. Exit 2 for a usage fault or a target other than 64-bit
Linux on x86-64 or aarch64. Exit 3 where a write to standard output or its duplication returns an error.";

#[derive(Debug, PartialEq, Eq)]
enum Word {
    Tape {
        workload: PathBuf,
        seed: Option<u64>,
    },
    Judge {
        workload: PathBuf,
        samples: PathBuf,
        composed: PathBuf,
        targets: Option<PathBuf>,
    },
    Record {
        workload: PathBuf,
        samples: PathBuf,
        composed: PathBuf,
        record: PathBuf,
    },
}

fn arguments(args: &[OsString]) -> Result<Word, String> {
    let path = |flag: &str, value: Option<&OsString>| {
        let missing = format!("{flag} is missing");
        value.map(PathBuf::from).ok_or(missing)
    };
    match args.split_first() {
        Some((word, rest)) if word == "tape" => {
            let [workload, seed] = input::flags(rest, ["--workload", "--seed"])?;
            let seed = seed.ok_or("--seed is missing")?;
            let digits = seed
                .to_str()
                .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
                .ok_or(format!("the seed {seed:?} is no integer"))?;
            Ok(Word::Tape {
                workload: path("--workload", workload)?,
                seed: digits.parse().ok(),
            })
        }
        Some((word, rest)) if word == "judge" => {
            let names = ["--workload", "--samples", "--composed", "--targets"];
            let [workload, samples, composed, targets] = input::flags(rest, names)?;
            Ok(Word::Judge {
                workload: path("--workload", workload)?,
                samples: path("--samples", samples)?,
                composed: path("--composed", composed)?,
                targets: targets.map(PathBuf::from),
            })
        }
        Some((word, rest)) if word == "record" => {
            let names = ["--workload", "--samples", "--composed", "--record"];
            let [workload, samples, composed, record] = input::flags(rest, names)?;
            Ok(Word::Record {
                workload: path("--workload", workload)?,
                samples: path("--samples", samples)?,
                composed: path("--composed", composed)?,
                record: path("--record", record)?,
            })
        }
        Some((word, _)) => Err(format!("unknown word {word:?}")),
        None => Err("the word is missing".to_owned()),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Judged {
    pub lines: String,
    pub notes: Vec<String>,
}

fn void(third: &Composed, member: &Member) -> Vec<String> {
    let mut parts = Vec::new();
    let back = |fills: &Fills| fills.name == FillsName::Back;
    if !third.fills.iter().any(back) && third.phases.iter().take(3).all(|phase| phase.evicted == 0)
    {
        parts.push("load, steady and saturation evicted nothing".to_owned());
    }
    for fills in third.fills.iter().filter(|fills| fills.evicted == 0) {
        parts.push(format!("phase {} evicted nothing", fills.name.word()));
    }
    let steady = third.phases.get(1);
    let acked = |word: usize| steady.map_or(0, |phase| phase.ended[word][ACKED]);
    if member.replace_share.0 > 0 && acked(3) == 0 {
        parts.push("steady acknowledged no replace".to_owned());
    }
    let held = steady.map_or(0, |phase| phase.held);
    if member.invalidate_share.0 > 0 && held == 0 {
        parts.push("steady acknowledged no invalidation of a held key".to_owned());
    }
    parts
}

fn unvoid(third: &Composed, member: &Member) -> Result<(), String> {
    let parts = void(third, member);
    match parts.is_empty() {
        true => Ok(()),
        false => Err(format!(
            "the run is void and gives no figure: {}",
            parts.join("; ")
        )),
    }
}

/// Tape mismatch diagnostics number rows as if the composed file followed the samples file. Subtract the samples file's line count from a composed row's reported line number to locate it.
fn on_tape(
    read: &Workload,
    member: &Member,
    sampled: &Samples,
    third: &Composed,
) -> Result<(), String> {
    let lines = (sampled.phases().iter()).fold(1, |lines, phase| lines + phase.rows().len() + 2);
    let beside = |name: PhaseName| {
        let of_name = third.phases.iter().filter(|phase| phase.name == name);
        let taped = of_name.flat_map(|phase| &phase.rows).map(|row| Taped {
            intended_us: row.intended_us,
            start_us: row.start_us,
            key: row.key,
            line: lines + row.line,
            word: WORDS[2 + usize::from(row.replace)],
        });
        taped.collect()
    };
    let word = |at: u64, key: u64| {
        let drawn = (key < read.population_objects()).then(|| mutation(member, third.run.seed, at));
        drawn.flatten().map_or(WORDS[0], |(word, _)| word)
    };
    sampled.taped_beside(read, &beside, &word).map_err(|departure| {
        format!(
            "the files depart from the tape, where a line past {lines} is the composed file's line of that number less {lines}: {departure}"
        )
    })
}

struct Held {
    read: Workload,
    member: Member,
    third: Composed,
    sampled: Samples,
}

/// `held` requires all five sampled phases to be present and closed. When `short` is true, it also accepts exactly the first three closed phases: load, steady, and saturation.
fn held(workload: &[u8], samples: &mut [u8], composed: &[u8], short: bool) -> Result<Held, String> {
    let Split { plain, member } = split(workload).map_err(|why| format!("the workload: {why}"))?;
    let digest = sha256::hex(workload);
    let read = Workload::read(plain.as_bytes()).map_err(|why| format!("the workload: {why}"))?;
    let third = Composed::read(composed).map_err(|why| format!("the composed file: {why}"))?;
    if sha256::hex(&composed[..third.sealed.bytes]) != third.sealed.composed_sha256 {
        return Err(
            "the composed file's last line states another digest than its bytes hold".to_owned(),
        );
    }
    if sha256::hex(samples) != third.sealed.samples_sha256 {
        return Err(
            "the composed file's last line states another samples file's digest".to_owned(),
        );
    }
    let run = &third.run;
    let stated = |what: &str| Err(format!("the composed file {what}"));
    if run.workload_sha256 != digest {
        return stated("names another workload file's digest");
    }
    let tape = Tape::of(&read, run.seed).filter(|_| run.kind == read.kind());
    let Some(bytes) = tape.map(|tape| tape.bytes()) else {
        return stated("names another kind, or a seed that is none of the workload's");
    };
    let composition = (run.retired_units, run.attach_budget_bytes);
    if composition != (member.retired_units, member.attach_budget_bytes) {
        return stated("states another retired_units or attach_budget_bytes than the workload's");
    }
    let sampled_phases = third.phases.len();
    let whole = sampled_phases == 5 || (short && sampled_phases == 3);
    if !whole || third.phases.iter().any(|phase| phase.elapsed_us.is_none()) {
        return stated(match short {
            true => {
                "holds other closed phases than load, steady and saturation, alone or with the restart and the refill"
            }
            false => "holds fewer than five closed phases",
        });
    }
    let opens = [0, 0, 0, 1, 2].into_iter().take(sampled_phases);
    if third.phases.iter().map(|phase| phase.open).ne(opens) {
        return stated(
            "names other opens for its phases than the first for load, steady and saturation, the second for the restart and the third for the refill",
        );
    }
    let bounded = &samples[..samples.len().min(LINE_MAX_BYTES + 1)];
    let Some(end) = bounded.iter().position(|&byte| byte == b'\n') else {
        let problem = match samples.len() > LINE_MAX_BYTES {
            true => format!("is longer than {LINE_MAX_BYTES} bytes"),
            false => "ends with no line feed".to_owned(),
        };
        return Err(format!("the samples file: line 1: {problem}"));
    };
    let other = || "the samples file names another workload file's digest".to_owned();
    let header = std::str::from_utf8(&samples[..end]).map_err(|_| other())?;
    let members = json::member_spans(header, 0).map_err(|_| other())?;
    let mut named = members.iter().filter(|(key, _)| *key == "workload_sha256");
    let (Some((_, span)), None) = (named.next(), named.next()) else {
        return Err(other());
    };
    if header[span.clone()] != format!("\"{digest}\"") {
        return Err(other());
    }
    let digits = span.start + 1;
    samples[digits..digits + digest.len()].copy_from_slice(read.sha256().as_bytes());
    let sampled = Samples::read(samples).map_err(|why| format!("the samples file: {why}"))?;
    let head = sampled.header();
    if (head.run(), head.kind(), head.seed()) != (run.run.as_str(), run.kind.as_str(), run.seed) {
        let two = "the samples file and the composed file name two runs, kinds or seeds";
        return Err(two.to_owned());
    }
    for phase in &third.phases {
        let word = phase.name.word();
        let known = |(cause, _): &&(String, u64)| CAUSES.contains(&cause.as_str());
        if let Some((cause, _)) = phase.causes.iter().find(|cause| !known(cause)) {
            return stated(&format!(
                "names the cause {cause:?} in phase {word}, and a phase counts these causes alone: {}",
                CAUSES.join(", ")
            ));
        }
        let held = sampled.phase(phase.name);
        let rows = held.map_or(&[][..], |phase| phase.rows());
        let mut ended = [[0u64; 6]; 4];
        for row in rows {
            let at = match row.outcome() {
                Outcome::Hit => 0,
                Outcome::Miss => 1,
                Outcome::Acked => 2,
                Outcome::Refused => 3,
                Outcome::Error => 4,
                Outcome::Mismatched => 5,
            };
            ended[usize::from(row.op() == Op::Fill)][at] += 1;
        }
        for row in &phase.rows {
            ended[2 + usize::from(row.replace)][row.outcome] += 1;
        }
        if ended != phase.ended {
            return stated(&format!(
                "counts the rows of phase {word} otherwise than the files hold them"
            ));
        }
        let sum = |counts: &[u64]| {
            counts
                .iter()
                .try_fold(0u64, |sum, &count| sum.checked_add(count))
        };
        let all_ended = (0..4).all(|at| sum(&ended[at]) == Some(phase.issued[at]));
        let rows_refused = sum(&ended.map(|outcomes| outcomes[REFUSED]));
        let turned = rows_refused.and_then(|rows| rows.checked_add(phase.restarted));
        let caused = phase.refused.checked_add(phase.history);
        if !all_ended || turned.is_none() || turned != caused {
            return stated(&format!(
                "counts the issued rows or the refusals of phase {word} otherwise than its ended rows: a closed phase ends each row it issued, and its refusals by cause and for history sum to its refused rows and its restarted fills"
            ));
        }
        let load = phase.name == PhaseName::Load;
        let refill = phase.name == PhaseName::Refill;
        if !(load || refill) && phase.restarted != 0 {
            return stated(&format!(
                "counts restarted fills in phase {word}, and the load and the refill alone start a refused fill again"
            ));
        }
        let fills = phase.issued[1];
        let refilled = !refill || fills == read.population_objects();
        let again = load || (refill && phase.restarted != 0);
        if !refilled || (again && ended[1][ACKED] != fills) {
            return stated(
                "holds a closed load that ended a fill unacknowledged, a closed refill of another count of fills than the population, or a closed refill that started a fill again and ended one unacknowledged",
            );
        }
        let looked = phase.held.checked_add(phase.absent);
        if looked.is_none_or(|keys| keys > ended[2][ACKED]) {
            return stated(&format!(
                "counts more held and absent keys in phase {word} than acknowledged invalidations"
            ));
        }
        let replays = matches!(phase.name, PhaseName::Steady | PhaseName::Restart);
        let revocable = match replays {
            true => ended[1][REFUSED].checked_add(ended[3][REFUSED]),
            false => Some(0),
        };
        if revocable.is_none_or(|writes| phase.revoked > writes) {
            return stated(&format!(
                "counts more revoked writes in phase {word} than its refused fills and replaces, or one in a phase that replays no invalidation"
            ));
        }
        if held.map(|phase| phase.end_us() - phase.begin_us()) != phase.elapsed_us {
            return stated(&format!(
                "states another elapsed_us for phase {word} than the span the samples hold"
            ));
        }
        let spanned = |from: u64, end: u64| u128::from(end.saturating_sub(from));
        let capped = phase.name == PhaseName::Refill
            && held.is_some_and(|phase| {
                let command = phase.command_us().unwrap_or(phase.begin_us());
                spanned(command, phase.end_us()) >= u128::from(read.refill_cap_s()) * 1_000_000
            });
        if capped {
            return stated(
                "holds a closed refill that ends at or behind refill_cap_s from its command, where the run is cut",
            );
        }
        if !replays && !phase.rows.is_empty() {
            return stated(&format!(
                "holds an invalidate or a replace row in phase {word}, which replays no open row"
            ));
        }
        let ends = rows.iter().map(|row| row.end_us());
        let last = ends.chain(phase.rows.iter().map(|row| row.end_us)).max();
        let saturated = held.filter(|_| phase.name == PhaseName::Saturation);
        let cutoff = saturated
            .map(|held| u128::from(held.begin_us()) + u128::from(read.saturation_s()) * 1_000_000);
        if held.map(|held| u128::from(held.end_us())) != last.map(u128::from).max(cutoff) {
            return Err(format!(
                "the samples file ends phase {word} elsewhere than at the end of the phase's last row in the two files, or for the saturation at the later of that end and saturation_s from its begin"
            ));
        }
        let sizes = rows.iter().map(|row| (row.key(), row.bytes()));
        let mut sizes = sizes.chain(phase.rows.iter().map(|row| (row.key, row.bytes)));
        if !sizes.all(|(key, size)| bytes(key) == size) {
            return Err(format!(
                "the files hold a row of phase {word} of another size than that of the class the tape draws for its key"
            ));
        }
    }
    for fills in &third.fills {
        let word = fills.name.word();
        if fills.elapsed_us.is_none() {
            return stated(&format!("holds the phase {word} left open"));
        }
        let ended = fills.acked.checked_add(fills.refused);
        let turned = fills.refused.checked_add(fills.restarted);
        if ended != Some(fills.issued) || turned != Some(fills.caused) {
            return stated(&format!(
                "counts the issued fills or the refusals of phase {word} otherwise than its ended fills: a closed phase of fills ends each fill it issued acknowledged or refused, and its refusals by cause sum to its refused fills and its restarted fills"
            ));
        }
        let population = read.population_objects();
        if fills.name == FillsName::Back && [fills.issued, fills.acked] != [population; 2] {
            return stated(&format!(
                "holds a phase {word} of another count of acknowledged fills than the population of {population}"
            ));
        }
        let known = |(cause, _): &&(String, u64)| PRESSURES.contains(&cause.as_str());
        if let Some((cause, _)) = fills.causes.iter().find(|cause| !known(cause)) {
            return stated(&format!(
                "names the cause {cause:?} in phase {word}, and a phase of fills counts these causes alone: {}",
                PRESSURES.join(", ")
            ));
        }
        let weighted = read.object_bytes().iter().zip(read.weights());
        let bodies = weighted
            .filter(|&(_, &weight)| weight > 0)
            .map(|(&body, _)| body);
        let least = u128::from(bodies.clone().min().unwrap_or(0)) * u128::from(fills.acked);
        let most = u128::from(bodies.max().unwrap_or(0)) * u128::from(fills.acked);
        if !(least..=most).contains(&u128::from(fills.fill_bytes)) {
            return stated(&format!(
                "states a fill_bytes for phase {word} outside the {least} to {most} bytes that its acknowledged fills hold in the workload's classes"
            ));
        }
    }
    if sampled.phases().len() != sampled_phases {
        return Err(
            "the samples file holds other phases than the composed file's sampled phases"
                .to_owned(),
        );
    }
    on_tape(&read, &member, &sampled, &third)?;
    drop(bytes);
    Ok(Held {
        read,
        member,
        third,
        sampled,
    })
}

pub fn judged(
    workload: &[u8],
    samples: &mut [u8],
    composed: &[u8],
    targets: Option<&[u8]>,
) -> Result<Judged, String> {
    let held = held(workload, samples, composed, false)?;
    let (read, member, third, sampled) = (held.read, held.member, held.third, held.sampled);
    unvoid(&third, &member)?;
    let stated = |what: &str| Err(format!("the composed file {what}"));
    let verdict =
        judge::judge(&read, &sampled).map_err(|why| format!("the samples file: {why}"))?;
    let restart = third
        .phases
        .iter()
        .find(|phase| phase.name == PhaseName::Restart);
    let sampled_restart = sampled.phase(PhaseName::Restart);
    let timed = sampled_restart.and_then(|phase| Some((phase, phase.command_us()?)));
    let (Some(restart), Some((sampled_restart, command))) = (restart, timed) else {
        return stated("holds fewer than five closed phases");
    };
    let span_us = u128::from(read.restart_span_s()) * 1_000_000;
    let span_end = u128::from(command) + span_us;
    let inside = |end_us: u64| u128::from(end_us) <= span_end;
    let population = read.population_objects();
    let replaces = restart
        .rows
        .iter()
        .filter(|row| row.replace && row.outcome == ACKED);
    let replaces = replaces.map(|row| (row.key, row.end_us));
    let replaced = replaces
        .clone()
        .filter(|&(_, end_us)| inside(end_us))
        .count();
    let verdict = match replaced {
        0 => verdict,
        _ => {
            let fills = sampled_restart.rows().iter().filter(|row| {
                row.op() == Op::Fill && row.outcome() == Outcome::Acked && row.key() < population
            });
            let fills = fills.map(|row| (row.key(), row.end_us()));
            let mut own: HashMap<u64, u64> = HashMap::new();
            for (key, end_us) in fills.chain(replaces).filter(|&(_, end_us)| inside(end_us)) {
                let least = own.entry(key).or_insert(end_us);
                *least = (*least).min(end_us);
            }
            let hits = sampled_restart.rows().iter().filter(|row| {
                row.op() == Op::Get && row.outcome() == Outcome::Hit && row.key() < population
            });
            let recovered = hits
                .filter(|hit| inside(hit.end_us()))
                .filter(|hit| {
                    own.get(&hit.key())
                        .is_none_or(|&end_us| end_us >= hit.end_us())
                })
                .map(|hit| u128::from(hit.end_us().saturating_sub(command)))
                .min();
            let mut notes = verdict.notes().to_vec();
            notes.push(format!(
                "{RECOVERED}: the restart acknowledged {replaced} replaces inside its span; a hit that ends behind such a replace of its key is no recovered hit{}",
                match recovered {
                    Some(_) => "",
                    None => ", and none is left: the line reads restart_span_s",
                }
            ));
            let value = recovered.unwrap_or(span_us);
            let lines = verdict
                .lines()
                .iter()
                .map(|line| match line.name() == RECOVERED {
                    true => Line::clamped(RECOVERED, Unit::MicrosAsSeconds, value, value, value),
                    false => line.clone(),
                });
            Verdict::new(read.kind(), &MEASURES, lines.collect(), notes)
        }
    };
    let verdict = match targets {
        Some(targets) => {
            let targets = Targets::read(targets, read.kind());
            let targets = targets.map_err(|why| format!("the targets file: {why}"))?;
            let selected = verdict.select(&targets);
            selected.map_err(|why| format!("the targets file: {why}"))?
        }
        None => verdict,
    };
    let mut notes = verdict.notes().to_vec();
    for phase in &third.phases {
        if phase.writes_failed > 0 && phase.revoked > 0 {
            notes.push(format!(
                "phase {}: {} payload write commands failed and {} fills or replaces count as revoked; a failed write of a fill behind an accepted invalidation of its key reads as revoked",
                phase.name.word(),
                phase.writes_failed,
                phase.revoked
            ));
        }
    }
    let lines = verdict.text();
    Ok(Judged { lines, notes })
}

fn object(members: &[(&str, String)]) -> String {
    let members: Vec<String> = members
        .iter()
        .map(|(key, value)| format!("{}:{value}", quoted(key)))
        .collect();
    format!("{{{}}}", members.join(","))
}

fn written(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Integer(number) => number.to_string(),
        Value::Decimal(number) => number.clone(),
        Value::Text(text) => quoted(text),
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(written).collect();
            format!("[{}]", items.join(","))
        }
        Value::Object(members) => {
            let members: Vec<(&str, String)> = members
                .iter()
                .map(|(name, value)| (name.as_str(), written(value)))
                .collect();
            object(&members)
        }
    }
}

/// The six members of the plan's watermarks, as a record states them under `turn.watermarks` and under `full.settings.applied`.
const MARKS: [&str; 6] = [
    "low_units",
    "min_free_slots",
    "retired_units",
    "apart_units",
    "read_units",
    "spare_rights",
];

/// The whole numbers of a planned turn, as a record states them under `turn`.
const TURN_COUNTS: [&str; 6] = [
    "maintain",
    "rest_us",
    "puts",
    "run_waiters",
    "run_wait_us",
    "requests",
];

/// The record's `turn` as `record` prints it: `None` for the cell's own turn, which a record with no `turn` and one whose `turn` holds the word `cell` alone state, and the planned turn's members otherwise. `selected` is the record's own `shape_selected`, which a planned turn that states none of its own is held to.
///
/// # Errors
///
/// Each refusal names the member `turn`: a value that is no object, a word other than `cell` and `plan`, a member beside the word `cell`, a member of a planned turn that is missing, of another type or unknown, and a planned turn whose attach was not `shape_selected`.
fn turned(turn: Option<&Value>, selected: Option<&Value>) -> Result<Option<String>, String> {
    let named = |form: &str| format!("the record: the member turn {form}");
    let Some(turn) = turn else {
        return Ok(None);
    };
    let Value::Object(members) = turn else {
        return Err(named(
            "is no object: a record states its turn as an object of its word and, under plan, the plan's members",
        ));
    };
    let member = |key: &str| {
        let found = members.iter().find(|(name, _)| name == key);
        found.map(|(_, value)| value)
    };
    match member("word").and_then(text) {
        Some("cell") if members.len() == 1 => return Ok(None),
        Some("cell") => return Err(named("states a member beside the word cell")),
        Some("plan") => {}
        Some(other) => return Err(named(&format!("states the word {other:?}: cell or plan"))),
        None => return Err(named("states no word")),
    }
    for key in TURN_COUNTS {
        if member(key).and_then(number).is_none() {
            return Err(named(&format!("states no whole number under {key}")));
        }
    }
    if member("watermarks")
        .and_then(|marks| counts(marks, MARKS))
        .is_none()
    {
        return Err(named(&format!(
            "states its watermarks otherwise than as the whole numbers {}",
            MARKS.join(", ")
        )));
    }
    let known = |key: &str| {
        let fixed = ["word", "watermarks", "shape_selected"];
        fixed.contains(&key) || TURN_COUNTS.contains(&key)
    };
    if let Some((key, _)) = members.iter().find(|(key, _)| !known(key)) {
        return Err(named(&format!("states the unknown member {key}")));
    }
    if let (Some(own), Some(record)) = (member("shape_selected"), selected)
        && own != record
    {
        return Err(named(
            "states another shape_selected than the record: where both state one they agree",
        ));
    }
    match member("shape_selected").or(selected) {
        Some(Value::Bool(true)) => Ok(Some(written(turn))),
        Some(Value::Bool(false) | Value::Null) => Err(named(
            "states the planned turn beside an attach that was not shape_selected: the turn is the plan's that the attach did not hold, and such a run is no counted form",
        )),
        _ => Err(named(
            "states the planned turn and no shape_selected of true, false or null, in the turn or in the record",
        )),
    }
}

struct Full<'v> {
    drive: String,
    boot: &'v str,
    span_bytes: u64,
    condition: &'v str,
    marks: &'v str,
    settings: String,
    /// The settings' `applied`, where they state it: the watermarks a run under the planned turn held in the place of the member's.
    applied: Option<[u64; 6]>,
    stated: Stated<'v>,
    commands: Vec<(&'v str, [u64; 2])>,
    /// The record's `full.population`, which a run under the planned turn states.
    population: Option<Population<'v>>,
}

/// The record's `full.population`: the population's objects, the evictions of the load, each phase's unmeant misses under its name, and what `fills-back` laid, `None` where the run held no such phase.
struct Population<'v> {
    objects: u64,
    load_evicted: Option<u64>,
    unmeant: Vec<(&'v str, u64)>,
    laid: Option<Laid>,
}

/// The order of `fills-back` as a record states it: the keys that no later row names, the evictions of the phases behind the phase, and whether the record says the order held.
struct Laid {
    unnamed: u64,
    evicted: u64,
    held: bool,
}

/// The record's word for the order of `fills-back`.
const LAID_ORDER: &str = "by the tape's last use";

/// `populated` reads `full.population`. It refuses an order of another word, and a `holds` that is neither `held` nor `could not hold` or that states another answer than the two counts give: the order held where the keys that no later row names are more than the evictions behind the phase.
fn populated(value: &Value) -> Option<Population<'_>> {
    let keys = ["objects", "load_evicted", "unmeant_misses", "fills_back"];
    let [objects, load_evicted, unmeant, laid] = exactly(value, keys)?;
    let load_evicted = match load_evicted {
        Value::Null => None,
        evicted => Some(number(evicted)?),
    };
    let Value::Object(unmeant) = unmeant else {
        return None;
    };
    let unmeant: Option<Vec<(&str, u64)>> = unmeant
        .iter()
        .map(|(phase, misses)| Some((phase.as_str(), number(misses)?)))
        .collect();
    let laid = match laid {
        Value::Null => None,
        laid => {
            let keys = [
                "order",
                "keys_no_later_row_names",
                "evicted_behind",
                "holds",
            ];
            let [order, unnamed, evicted, holds] = exactly(laid, keys)?;
            let (unnamed, evicted) = (number(unnamed)?, number(evicted)?);
            let held = match text(holds)? {
                "held" => true,
                "could not hold" => false,
                _ => return None,
            };
            (text(order)? == LAID_ORDER && held == (unnamed > evicted)).then_some(())?;
            Some(Laid {
                unnamed,
                evicted,
                held,
            })
        }
    };
    Some(Population {
        objects: number(objects)?,
        load_evicted,
        unmeant: unmeant?,
        laid,
    })
}

impl Population<'_> {
    fn written(&self) -> String {
        let unmeant: Vec<(&str, String)> = (self.unmeant.iter())
            .map(|(phase, misses)| (*phase, misses.to_string()))
            .collect();
        let laid = self.laid.as_ref().map_or("null".to_owned(), |laid| {
            let holds = match laid.held {
                true => "held",
                false => "could not hold",
            };
            object(&[
                ("order", quoted(LAID_ORDER)),
                ("keys_no_later_row_names", laid.unnamed.to_string()),
                ("evicted_behind", laid.evicted.to_string()),
                ("holds", quoted(holds)),
            ])
        });
        let evicted = self.load_evicted;
        object(&[
            ("objects", self.objects.to_string()),
            (
                "load_evicted",
                evicted.map_or("null".to_owned(), |evicted| evicted.to_string()),
            ),
            ("unmeant_misses", object(&unmeant)),
            ("fills_back", laid),
        ])
    }
}

struct Stated<'v> {
    ends: &'v str,
    fills: Vec<&'v str>,
    fills_s: Option<u64>,
    units: [u64; 6],
}

fn full(value: &Value) -> Option<Full<'_>> {
    let keys = [
        "drive",
        "boot",
        "span_bytes",
        "condition",
        "marks",
        "settings",
        "commands",
    ];
    let Value::Object(members) = value else {
        return None;
    };
    let of_full = |key: &str| {
        let found = members.iter().find(|(name, _)| name == key);
        found.map(|(_, value)| value)
    };
    let population = match of_full("population") {
        Some(population) => Some(populated(population)?),
        None => None,
    };
    if members.len() != keys.len() + usize::from(population.is_some()) {
        return None;
    }
    let mut found = [&Value::Null; 7];
    for (held, key) in found.iter_mut().zip(keys) {
        *held = of_full(key)?;
    }
    let [
        drive,
        boot,
        span_bytes,
        condition,
        marks,
        settings,
        commands,
    ] = found;
    let [serial, namespace] = exactly(drive, ["serial", "namespace"])?;
    let drive = [
        ("serial", quoted(text(serial)?)),
        ("namespace", quoted(text(namespace)?)),
    ];
    let keys = [
        "ends",
        "fills",
        "fills_s",
        "spare_slots",
        "min_free_slots",
        "retired_units",
        "reserve_units",
        "low_units",
        "attach_budget_bytes",
    ];
    let Value::Object(stated_settings) = settings else {
        return None;
    };
    let member = |key: &str| {
        let found = stated_settings.iter().find(|(name, _)| name == key);
        found.map(|(_, value)| value)
    };
    let applied = match member("applied") {
        Some(marks) => Some(counts(marks, MARKS)?),
        None => None,
    };
    if stated_settings.len() != keys.len() + usize::from(applied.is_some()) {
        return None;
    }
    let mut found = [&Value::Null; 9];
    for (held, key) in found.iter_mut().zip(keys) {
        *held = member(key)?;
    }
    let [ends, fills, fills_s, units @ ..] = found;
    let Value::Array(fills) = fills else {
        return None;
    };
    let fills: Vec<&str> = fills.iter().map(text).collect::<Option<_>>()?;
    let fills_s = match fills_s {
        Value::Null => None,
        seconds => Some(number(seconds)?),
    };
    let ends = text(ends)?;
    let quoted_fills: Vec<String> = fills.iter().map(|fill| quoted(fill)).collect();
    let mut settings = vec![
        ("ends", quoted(ends)),
        ("fills", format!("[{}]", quoted_fills.join(","))),
        (
            "fills_s",
            fills_s.map_or("null".to_owned(), |seconds| seconds.to_string()),
        ),
    ];
    let mut stated = [0u64; 6];
    for ((key, units), stated) in keys[3..].iter().zip(units).zip(&mut stated) {
        *stated = number(units)?;
        settings.push((*key, stated.to_string()));
    }
    if let Some(applied) = applied {
        let marks: Vec<(&str, String)> = MARKS
            .iter()
            .zip(applied)
            .map(|(key, units)| (*key, units.to_string()))
            .collect();
        settings.push(("applied", object(&marks)));
    }
    let Value::Object(commands) = commands else {
        return None;
    };
    let commands: Option<Vec<(&str, [u64; 2])>> = commands
        .iter()
        .map(|(phase, held)| Some((phase.as_str(), counts(held, ["reads", "writes"])?)))
        .collect();
    Some(Full {
        drive: object(&drive),
        boot: text(boot)?,
        span_bytes: number(span_bytes)?,
        condition: text(condition)?,
        marks: text(marks)?,
        settings: object(&settings),
        applied,
        stated: Stated {
            ends,
            fills,
            fills_s,
            units: stated,
        },
        commands: commands?,
        population,
    })
}

fn settled(stated: &Stated<'_>, third: &Composed) -> Result<(), String> {
    let ends = match third.phases.len() {
        3 => "saturation",
        _ => "refill",
    };
    let fills = third.fills.iter().filter_map(|fills| match fills.name {
        FillsName::Load => Some("load"),
        FillsName::Back => None,
        FillsName::Reads => Some("reads"),
    });
    let seconds = match (third.fills.is_empty(), stated.fills_s) {
        (true, None) => true,
        (false, Some(seconds)) => (1..=3600).contains(&seconds),
        _ => false,
    };
    let [spare, free, retired, reserve, low, budget] = stated.units;
    let run = &third.run;
    let run_line = [
        run.retired_units,
        run.reserve_units,
        run.low_units,
        run.attach_budget_bytes,
    ];
    let same = stated.ends == ends
        && fills.eq(stated.fills.iter().copied())
        && seconds
        && spare.checked_add(1) == Some(free)
        && [retired, reserve, low, budget] == run_line;
    match same {
        true => Ok(()),
        false => Err(
            "the record's full.settings state another end, other phases of fills or other units than the composed file holds"
                .to_owned(),
        ),
    }
}

#[cfg(test)]
pub fn recorded(
    workload: &[u8],
    samples: &mut [u8],
    composed: &[u8],
    record: &[u8],
) -> Result<String, String> {
    recorded_noted(workload, samples, composed, record).map(|(line, _)| line)
}

/// The cell's turn of a record that states no `turn`.
pub const UNTURNED: &str =
    "the record states no turn: it is read as a run under the cell's own turn";

/// [`recorded`] with the notes for standard error: [`UNTURNED`] for a record that states no `turn`.
///
/// # Errors
///
/// Those of [`recorded`].
pub fn recorded_noted(
    workload: &[u8],
    samples: &mut [u8],
    composed: &[u8],
    record: &[u8],
) -> Result<(String, Vec<&'static str>), String> {
    let held = held(workload, samples, composed, true)?;
    let (member, third, sampled) = (held.member, held.third, held.sampled);
    let record = reader::parse(record).map_err(|fault| format!("the record: {fault}"))?;
    let Value::Object(members) = &record else {
        return Err("the record is no JSON object".to_owned());
    };
    let field = |key: &str| {
        let found = members.iter().find(|(name, _)| name == key);
        found.map(|(_, value)| value)
    };
    let other = |key: &str| format!("the record: the member {key} is missing or of another form");
    let texted = |key: &str| field(key).and_then(text).ok_or_else(|| other(key));
    let optional = |key: &str| match field(key) {
        Some(Value::Null) => Ok(None),
        Some(Value::Text(text)) => Ok(Some(text.as_str())),
        _ => Err(other(key)),
    };
    if field("form").and_then(number) != Some(CELL_RECORD_FORM) {
        return Err(format!(
            "the record states another form than {CELL_RECORD_FORM}"
        ));
    }
    let notes: Vec<&'static str> = match field("turn") {
        None => vec![UNTURNED],
        Some(_) => Vec::new(),
    };
    let turn = turned(field("turn"), field("shape_selected"))?;
    match (turn.is_some(), third.waited()) {
        (false, true) => {
            return Err(
                "the composed file's phase lines state waits under the cell's turn of the record"
                    .to_owned(),
            );
        }
        (true, false) => {
            return Err(
                "the composed file's phase lines state no waits under the planned turn of the record"
                    .to_owned(),
            );
        }
        _ => {}
    }
    let run = &third.run;
    let seed = field("seed")
        .and_then(number)
        .ok_or_else(|| other("seed"))?;
    for (key, same) in [
        ("run", texted("run")? == run.run),
        ("seed", seed == run.seed),
        ("kind", texted("kind")? == run.kind),
        (
            "workload_sha256",
            texted("workload_sha256")? == run.workload_sha256,
        ),
    ] {
        if !same {
            return Err(format!(
                "the record states another {key} than the composed file's run line"
            ));
        }
    }
    if optional("samples_sha256")? != Some(third.sealed.samples_sha256.as_str()) {
        let digest = "the record states another samples_sha256 than the samples file's digest";
        return Err(digest.to_owned());
    }
    if let Some(cut) = optional("cut")? {
        return Err(format!("the record states the cut {cut:?}"));
    }
    let phases = third.phases.iter();
    let again = phases.filter(|phase| phase.name == PhaseName::Refill && phase.restarted != 0);
    if texted("journal")? == "closed" && again.count() != 0 {
        let closed = "the record states the journal closed beside a refill that started fills again: a refill starts a refused fill again under an open journal alone";
        return Err(closed.to_owned());
    }
    let closed = match field("phases") {
        Some(Value::Array(phases)) => phases.iter().map(text).collect::<Option<Vec<&str>>>(),
        _ => None,
    };
    let closed = closed.ok_or_else(|| other("phases"))?;
    if !closed
        .into_iter()
        .eq(third.phases.iter().map(|phase| phase.name.word()))
    {
        return Err(
            "the record's phases are other phases than the composed file's sampled phases"
                .to_owned(),
        );
    }
    let shape = match field("shape") {
        Some(shape @ (Value::Null | Value::Object(_))) => written(shape),
        _ => return Err(other("shape")),
    };
    let selected = match field("shape_selected") {
        Some(Value::Null) => "null",
        Some(Value::Bool(true)) => "true",
        Some(Value::Bool(false)) => "false",
        _ => return Err(other("shape_selected")),
    };
    let bounds = |key: &str| match field(key) {
        Some(bounds @ (Value::Null | Value::Object(_))) => Ok(written(bounds)),
        _ => Err(other(key)),
    };
    let (shape_run, shape_product) = (bounds("shape_run")?, bounds("shape_product")?);
    let clock_cause = optional("clock_cause")?.map_or("null".to_owned(), quoted);
    let executable = optional("executable_sha256")?.map_or("null".to_owned(), quoted);
    let full = field("full").and_then(full).ok_or_else(|| other("full"))?;
    if full.applied.is_some() && turn.is_none() {
        return Err(
            "the record's full.settings state applied marks under the cell's turn, whose marks are the settings' own"
                .to_owned(),
        );
    }
    let planned = match field("turn") {
        Some(Value::Object(members)) => members.iter().find(|(name, _)| name == "watermarks"),
        _ => None,
    };
    let planned = planned.and_then(|(_, marks)| counts(marks, MARKS));
    if let (Some(planned), Some(applied)) = (planned, full.applied)
        && planned != applied
    {
        return Err(
            "the record's turn.watermarks and full.settings.applied state two sets of marks: the storage held other marks than the plan's"
                .to_owned(),
        );
    }
    if full.population.is_some() && turn.is_none() {
        return Err(
            "the record's full states a population under the cell's turn, whose runs count no unmeant miss"
                .to_owned(),
        );
    }
    unmeant(&third, full.population.as_ref())?;
    let lines = third.phases.len() + third.fills.len();
    let unnamed = || {
        "the record's full.commands names other phases than the composed file's phase lines"
            .to_owned()
    };
    let commanded = |word: &str| {
        let found = full.commands.iter().find(|(phase, _)| *phase == word);
        found.map(|(_, counts)| *counts).ok_or_else(unnamed)
    };
    let mut phases = Vec::with_capacity(lines);
    for phase in &third.phases {
        let word = phase.name.word();
        let held = sampled.phase(phase.name);
        let rows = held.map_or(&[][..], |phase| phase.rows());
        let summed = |op: Op, outcome: Outcome| {
            let ended = |row: &&Row| row.op() == op && row.outcome() == outcome;
            let mut bytes = rows.iter().filter(ended).map(|row| row.bytes());
            let sum = bytes.try_fold(0u64, |sum, bytes| sum.checked_add(bytes));
            sum.ok_or_else(|| format!("the bytes of phase {word} sum past 2^64 - 1"))
        };
        phases.push(entry(
            word,
            [phase.open, phase.evicted, phase.ended[3][ACKED], phase.held],
            &phase.causes,
            commanded(word)?,
            [
                summed(Op::Get, Outcome::Hit)?,
                summed(Op::Fill, Outcome::Acked)?,
            ],
            (phase.elapsed_us, phase.waits),
        ));
        let behind = |fills: &&Fills| fills.name.behind() == phase.name;
        for fills in third.fills.iter().filter(behind) {
            phases.push(entry(
                fills.name.word(),
                [0, fills.evicted, 0, 0],
                &fills.causes,
                commanded(fills.name.word())?,
                [0, fills.fill_bytes],
                (fills.elapsed_us, fills.waits),
            ));
        }
    }
    if full.commands.len() != lines {
        return Err(unnamed());
    }
    settled(&full.stated, &third)?;
    unvoid(&third, &member)?;
    let gets = sampled.phases().iter().flat_map(|phase| phase.rows());
    let mismatched = |row: &&Row| row.op() == Op::Get && row.outcome() == Outcome::Mismatched;
    match gets.filter(mismatched).count() {
        0 => {}
        gets => return Err(format!("{gets} gets ended mismatched")),
    }
    let mut line = vec![
        ("form", RECORD_FORM.to_string()),
        ("kind", quoted(&run.kind)),
        ("run", quoted(&run.run)),
        ("seed", run.seed.to_string()),
        ("workload_sha256", quoted(&run.workload_sha256)),
        ("commit", quoted(texted("commit")?)),
        ("executable_sha256", executable),
        ("shape", shape),
        ("shape_selected", selected.to_owned()),
        ("shape_run", shape_run),
        ("shape_product", shape_product),
        ("compare", quoted(texted("compare")?)),
        ("clock", quoted(texted("clock")?)),
        ("clock_cause", clock_cause),
        ("journal", quoted(texted("journal")?)),
        ("drive", full.drive),
        ("boot", quoted(full.boot)),
        ("span_bytes", full.span_bytes.to_string()),
        ("condition", quoted(full.condition)),
        ("marks", quoted(full.marks)),
        ("settings", full.settings),
    ];
    let population = full.population.as_ref().map(Population::written);
    line.extend(population.map(|population| ("population", population)));
    line.extend(turn.map(|turn| ("turn", turn)));
    line.push(("phases", format!("[{}]", phases.join(","))));
    Ok((object(&line) + "\n", notes))
}

/// `unmeant` holds the unmeant misses of a run's phase lines to the record's `full.population` and to the gets of their phase.
///
/// # Errors
///
/// `unmeant` names a phase whose line states more unmeant misses than one in a hundred of its gets: the run's own evictions took keys that the tape still reads, so the phase's misses are not the ones the tape means. It refuses a record whose population names other phases than the lines that state the count, or another count for a phase than its line.
fn unmeant(third: &Composed, population: Option<&Population<'_>>) -> Result<(), String> {
    let mut stated = Vec::new();
    for phase in &third.phases {
        let Some(misses) = phase.waits[2] else {
            continue;
        };
        let word = phase.name.word();
        let gets = phase.ended[0]
            .iter()
            .fold(0u64, |sum, count| sum.saturating_add(*count));
        if misses.saturating_mul(100) > gets {
            return Err(format!(
                "phase {word} states {misses} unmeant misses, more than one in a hundred of its {gets} gets: the run's own evictions took keys that the tape still reads, and the phase's misses are not the ones the tape means"
            ));
        }
        stated.push((word, misses));
        let behind = |fills: &&Fills| fills.name.behind() == phase.name;
        for fills in third.fills.iter().filter(behind) {
            stated.extend(fills.waits[2].map(|misses| (fills.name.word(), misses)));
        }
    }
    let Some(population) = population else {
        return Ok(());
    };
    let mut recorded = population.unmeant.clone();
    recorded.sort_unstable();
    stated.sort_unstable();
    match recorded == stated {
        true => Ok(()),
        false => Err(
            "the record's full.population states other unmeant misses than the composed file's phase lines"
                .to_owned(),
        ),
    }
}

fn entry(
    word: &str,
    [open, evicted, replaces, removals]: [u64; 4],
    causes: &[(String, u64)],
    [reads, writes]: [u64; 2],
    [hit_bytes, fill_bytes]: [u64; 2],
    (elapsed_us, waits): (Option<u64>, [Option<u64>; 3]),
) -> String {
    let causes: Vec<(&str, String)> = causes
        .iter()
        .map(|(cause, count)| (cause.as_str(), count.to_string()))
        .collect();
    let mut members = vec![
        ("phase", quoted(word)),
        ("open", open.to_string()),
        ("evicted", evicted.to_string()),
        ("replaces", replaces.to_string()),
        ("removals", removals.to_string()),
        ("refused", object(&causes)),
        ("read_commands", reads.to_string()),
        ("write_commands", writes.to_string()),
        ("hit_bytes", hit_bytes.to_string()),
        ("fill_bytes", fill_bytes.to_string()),
        (
            "elapsed_us",
            elapsed_us.map_or("null".to_owned(), |us| us.to_string()),
        ),
    ];
    let keys = ["waits", "record_waits", "unmeant_misses"];
    for (key, waits) in keys.into_iter().zip(waits) {
        members.extend(waits.map(|waits| (key, waits.to_string())));
    }
    object(&members)
}

fn printed(text: &[u8]) -> io::Result<()> {
    let out = io::stdout().as_fd().try_clone_to_owned()?;
    File::from(out).write_all(text)
}

fn taped(workload: &Path, seed: Option<u64>) -> Result<(), (u8, String)> {
    let read = input::file(workload, FILE_MAX_BYTES);
    let bytes = read.map_err(|reason| (1, format!("{workload:?}: {reason}")))?;
    let unwritten = |error: io::Error| (3, format!("the tape is not written whole: {error}"));
    let out = io::stdout().as_fd().try_clone_to_owned();
    let mut out = io::BufWriter::new(File::from(out.map_err(unwritten)?));
    let seed = seed.ok_or(Refusal::Seed);
    seed.and_then(|seed| tape::write(&bytes, seed, &mut out))
        .map_err(|refusal| match refusal {
            Refusal::File(reason) => (1, format!("{workload:?}: {reason}")),
            Refusal::Seed => (
                1,
                "the seed is none of the workload file's seeds".to_owned(),
            ),
            Refusal::Form(line) => (1, format!("line {line} of the inner tape has another form")),
            Refusal::Write(error) => unwritten(error),
        })
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let word = match input::admit(os, arch, args, arguments) {
        Ok(word) => word,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}\n{USAGE}");
            return 2;
        }
    };
    let read = |path: &Path, limit: u64| {
        input::file(path, limit).map_err(|reason| format!("{path:?}: {reason}"))
    };
    let text: Result<Vec<u8>, String> = match &word {
        Word::Tape { workload, seed } => {
            return match taped(workload, *seed) {
                Ok(()) => 0,
                Err((exit, reason)) => {
                    let _ = writeln!(err, "{NAME}: {reason}");
                    exit
                }
            };
        }
        Word::Judge {
            workload,
            samples,
            composed,
            targets,
        } => (|| {
            let workload = read(workload, FILE_MAX_BYTES)?;
            let composed = read(composed, COMPOSED_MAX_BYTES)?;
            let targets = targets.as_deref().map(|path| read(path, FILE_MAX_BYTES));
            let targets = targets.transpose()?;
            let mut samples = read(samples, SAMPLES_MAX_BYTES)?;
            let judged = judged(&workload, &mut samples, &composed, targets.as_deref())?;
            for note in &judged.notes {
                let _ = writeln!(err, "{NAME}: {note}");
            }
            Ok(judged.lines.into_bytes())
        })(),
        Word::Record {
            workload,
            samples,
            composed,
            record,
        } => (|| {
            let workload = read(workload, FILE_MAX_BYTES)?;
            let composed = read(composed, COMPOSED_MAX_BYTES)?;
            let record = read(record, FILE_MAX_BYTES)?;
            let mut samples = read(samples, SAMPLES_MAX_BYTES)?;
            let (line, notes) = recorded_noted(&workload, &mut samples, &composed, &record)?;
            for note in notes {
                let _ = writeln!(err, "{NAME}: {note}");
            }
            Ok(line.into_bytes())
        })(),
    };
    let text = match text {
        Ok(text) => text,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            return 1;
        }
    };
    match printed(&text) {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(err, "{NAME}: the text is not written whole: {error}");
            3
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
