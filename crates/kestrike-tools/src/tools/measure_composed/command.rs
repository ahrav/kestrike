//! `run` returns 0 after writing the full output, 1 for a file read error, file rejection, or seed outside the workload's seeds, 2 for a usage error or unsupported platform, and 3 for an error duplicating or writing to standard output.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::NAME;
use super::member::{MEMBER, Member, Split, YOUNG_KEYS, split};
use super::spells::spells;
use super::tape::{self, Refusal, mutation};
use super::third::{
    ACKED, Composed, ERROR, Fills, FillsName, PRESSURES, REFUSED, WORDS, counts, exactly, number,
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
       measure-composed spells --record FILE
On the measurement road this tool stands behind measure-tape and ahead of measure-symbols:
docs/agents/tools.md, section The measurement road.
FILE of --workload is a composed workload file: a workload file as measure-tape reads it whose last member is
composition, an object of retired_units (1 to 4294967295), invalidate_share and replace_share (each a
decimal from 0 to below 1 in 0 to 9 digits, the two summing to at most 1) and attach_budget_bytes (a power of
two from 268435456 to 4294967296). The member's text runs from the comma ahead of its key through its closing
brace. A file with the member at another place, with two or with none is refused.
The member may hold a fifth key, young_keys, a count from 1 to sizes.population_objects: the load's last keys,
which a policy that evicts first in, first out evicts last, because they were filled last.
tape prints the tape of measure-tape for the file with that text cut, under a header that names the SHA-256
of the whole file. Each row of the open section that is a get of a loaded key draws stream 5 at its index
against the two shares: it becomes an invalidate at version 1 with the first share's chance and a replace at
version index + 2 with the second's.
With young_keys stated, each row of the open section that names a loaded key asks the key population -
young_keys + stream 2 at its index modulo young_keys, each row of the saturation asks population - young_keys
+ stream 3 at its index modulo young_keys, and each such row holds the class of its key's load row. A get of
a new key stays as it is. With no young_keys the tape is the one this text states above, byte for byte.
judge and record refuse a workload file that states young_keys, by that name: they hold a run's rows to the
tape whose gets ask the whole population. The cell's composed measure runs such a file's tape under
KESTRIKE_CELL_ENDS=saturation, which starts no judge, and its cell-record states the count.
judge reads the samples file cell-samples and the file cell-composed of one run of the cell's composed
measure. It refuses files that name another digest than the workload file's SHA-256, another kind, run or
seed than each other, another retired_units or attach_budget_bytes than the member's, a composed file whose
last line states another SHA-256 than its bytes ahead of that line or the samples file hold, one with
fewer than five closed phases, and a phase whose rows count by word and outcome otherwise than the samples
file and the composed file hold them. It
refuses a phase that issued other counts of rows than it ended, whose refusals by cause and for history sum
otherwise than its refused rows and its restarted fills, or whose elapsed_us is another span than the samples
file holds for it, and an invalidate or replace row in load, saturation or refill. It refuses restarted fills
outside the load, a load that ended a fill unacknowledged, a refill of another count of fills than the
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
population once more, into what the evictions of fills-load freed; both judge and record refuse one that
issued or acknowledged another count of fills than the population. Such a line holds the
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
evicted, replaces (its acknowledged replaces), removals (its held keys), requests (the rows that the phase
issued, of the four words together), refused (the count of each cause by its name), failed (its rows that
ended in error), read_commands and write_commands (the record's counts for the phase), hit_bytes and
fill_bytes (the summed bytes of the phase's hit gets and of its acknowledged fills in the samples file; for a
phase of fills 0 and the line's fill_bytes) and elapsed_us. measure-host share reads requests, refused and
failed of a full side: the refusals by pressure and the other refused and failed rows, each as a share of
requests.
spells reads the cell's record file cell-record alone, and of it the member drive_seconds: for each phase a
list of the phase's seconds, counted from the timed loop's reading ahead of its first poll of the drive, each
second a list of nine members, or of the first four alone in the record of a build that counts no sizes.
writes_out_least is the least count of write commands that stood out at the driver as a poll of the second
began. write_at_drive_us is the median time of the write commands that a poll of the
second saw end, each from the loop's last reading ahead of its submission to the reading ahead of that poll,
stated as the lowest value of its step: a step holds one value below 32 and is at most a thirty-second of its
lowest value wide from there on. poll_gaps_us is the sum of the gaps between two polls that end in the second,
of those gaps alone whose step reaches past half the phase's median, the lower median of the phase's
write_at_drive_us. written_bytes is the bytes of the write commands that the drive ended whole in the second.
The other five are counts that spells checks for their form and reads no further: the payload write commands
that the driver took in the second under 131072 bytes, from there to under 258048 and from there on, the write
commands that begin below the payload, and the commands that begin elsewhere than where the command before
them ended.
A second states null for a member it lacks: the first and the third where it holds no poll, the second where
no timed write ended in it, and the third as well where no second of the phase holds a median. A second is
slow where its written_bytes are under 0.8 of the lower median of the phase's seconds. A second in which no
write command ended, its write_at_drive_us null and its written_bytes 0, is a slow second by that rule where
one write command or more stood out at each of its polls, its writes_out_least 1 or more; it shows nothing,
since its median time is missing. A second in which none ended and none stood out at one of its polls, or
that holds no poll, is no slow second: the owner of a paced phase may send no write for a second, so such a
second counts in no spell and stands among the other seconds between two stretches. Slow seconds with 30
or fewer other seconds between them are one spell, and a spell holds 3 slow seconds or more. spells prints
SPELLS and the count of the record's spells, then for each spell one SPELL line (the drive's serial as the
record's full.drive.serial states it, or null for a record with no member full; its phase; its first and last
slow second; the count of its slow seconds; the two medians; and one word) and one SECOND line for each of its
slow seconds. A record is of one owner and one drive, so a caller that reads several records tells their
spells apart by the serial. A second is shown where its writes_out_least is 4 or more, its write_at_drive_us is 1.5 times
the phase's median or more and its poll_gaps_us is under 100000; its line ends with shown, or with unshown and
the names of the members that fail. A spell's word is shown where each of its slow seconds is shown, and
unshown otherwise. spells refuses a record with no drive_seconds, one whose member is no object of lists, a
second of another form, and a member full that states no drive.serial as a text.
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
    Spells {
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
        Some((word, rest)) if word == "spells" => {
            let [record] = input::flags(rest, ["--record"])?;
            Ok(Word::Spells {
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
    let Split {
        plain,
        member,
        young_keys,
    } = split(workload).map_err(|why| format!("the workload: {why}"))?;
    if let Some(young) = young_keys {
        return Err(format!(
            "the workload: {MEMBER}.{YOUNG_KEYS}: {young}: judge and record hold a run's rows to the tape whose gets ask the whole population; the cell's composed measure under KESTRIKE_CELL_ENDS=saturation reads a run of this file, and its cell-record states the count"
        ));
    }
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
        if !load && phase.restarted != 0 {
            return stated(&format!(
                "counts restarted fills in phase {word}, and the load alone starts a refused fill again"
            ));
        }
        let fills = phase.issued[1];
        let refilled = phase.name != PhaseName::Refill || fills == read.population_objects();
        if !refilled || (load && ended[1][ACKED] != fills) {
            return stated(
                "holds a closed load that ended a fill unacknowledged, or a closed refill of another count of fills than the population",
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

struct Full<'v> {
    drive: String,
    boot: &'v str,
    span_bytes: u64,
    condition: &'v str,
    marks: &'v str,
    settings: String,
    stated: Stated<'v>,
    commands: Vec<(&'v str, [u64; 2])>,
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
    let [
        drive,
        boot,
        span_bytes,
        condition,
        marks,
        settings,
        commands,
    ] = exactly(value, keys)?;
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
    let [ends, fills, fills_s, units @ ..] = exactly(settings, keys)?;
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
        stated: Stated {
            ends,
            fills,
            fills_s,
            units: stated,
        },
        commands: commands?,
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

pub fn recorded(
    workload: &[u8],
    samples: &mut [u8],
    composed: &[u8],
    record: &[u8],
) -> Result<String, String> {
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
        let mut issued = phase.issued.iter();
        let issued = issued.try_fold(0u64, |sum, &count| sum.checked_add(count));
        let mut errors = phase.ended.iter().map(|outcomes| outcomes[ERROR]);
        let errors = errors.try_fold(0u64, |sum, count| sum.checked_add(count));
        let asked = issued.zip(errors);
        let asked = asked.ok_or_else(|| format!("the rows of phase {word} sum past 2^64 - 1"))?;
        phases.push(entry(
            word,
            [phase.open, phase.evicted, phase.ended[3][ACKED], phase.held],
            asked,
            &phase.causes,
            commanded(word)?,
            [
                summed(Op::Get, Outcome::Hit)?,
                summed(Op::Fill, Outcome::Acked)?,
            ],
            phase.elapsed_us,
        ));
        let behind = |fills: &&Fills| fills.name.behind() == phase.name;
        for fills in third.fills.iter().filter(behind) {
            phases.push(entry(
                fills.name.word(),
                [0, fills.evicted, 0, 0],
                (fills.issued, 0),
                &fills.causes,
                commanded(fills.name.word())?,
                [0, fills.fill_bytes],
                fills.elapsed_us,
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
    let line = object(&[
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
        ("phases", format!("[{}]", phases.join(","))),
    ]);
    Ok(line + "\n")
}

/// `requests` counts the rows that the phase issued and `failed` those of them that ended in error.
fn entry(
    word: &str,
    [open, evicted, replaces, removals]: [u64; 4],
    (requests, failed): (u64, u64),
    causes: &[(String, u64)],
    [reads, writes]: [u64; 2],
    [hit_bytes, fill_bytes]: [u64; 2],
    elapsed_us: Option<u64>,
) -> String {
    let causes: Vec<(&str, String)> = causes
        .iter()
        .map(|(cause, count)| (cause.as_str(), count.to_string()))
        .collect();
    object(&[
        ("phase", quoted(word)),
        ("open", open.to_string()),
        ("evicted", evicted.to_string()),
        ("replaces", replaces.to_string()),
        ("removals", removals.to_string()),
        ("requests", requests.to_string()),
        ("refused", object(&causes)),
        ("failed", failed.to_string()),
        ("read_commands", reads.to_string()),
        ("write_commands", writes.to_string()),
        ("hit_bytes", hit_bytes.to_string()),
        ("fill_bytes", fill_bytes.to_string()),
        (
            "elapsed_us",
            elapsed_us.map_or("null".to_owned(), |us| us.to_string()),
        ),
    ])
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
            let line = recorded(&workload, &mut samples, &composed, &record)?;
            Ok(line.into_bytes())
        })(),
        Word::Spells { record } => (|| {
            let record = read(record, FILE_MAX_BYTES)?;
            Ok(spells(&record)?.into_bytes())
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
