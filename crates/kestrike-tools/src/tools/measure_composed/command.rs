//! `run` returns 0 after writing the full output, 1 for a file read error, file rejection, or seed outside the workload's seeds, 2 for a usage error or unsupported platform, and 3 for an error duplicating or writing to standard output.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::ops::Range;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::NAME;
use super::invalidations;
use super::member::{Member, Split, split};
use super::record::Record;
use super::tape::{self, Refusal, mutation};
use super::third::{ACKED, Composed, Phase, REFUSED, WORDS};
use crate::json;
use crate::measure::judge::{self, Line, MEASURES, Unit, Verdict};
use crate::measure::samples::{LINE_MAX_BYTES, Op, Outcome, PhaseName, Samples, Taped};
use crate::measure::tape::Tape;
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;
use crate::measure::{input, sha256};

const FILE_MAX_BYTES: u64 = 1 << 20;
const SAMPLES_MAX_BYTES: u64 = 1 << 33;
const COMPOSED_MAX_BYTES: u64 = 1 << 31;
const RECOVERED: &str = "first-recovered-hit";

pub const USAGE: &str = "usage: measure-composed tape --workload FILE --seed N
       measure-composed judge --workload FILE --samples FILE --composed FILE [--targets FILE]
       measure-composed invalidations --workload FILE --samples FILE --composed FILE --record FILE
                                      [--beside SAMPLES --beside-composed FILE --beside-record FILE]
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
revoked, it names both counts on standard error. A run is a run of a full volume where load, steady or
saturation evicted an object and steady acknowledged a replace and an invalidation of a held key, each for a
word whose share is above 0. A phase line counts as held the acknowledged invalidations whose lookup at the
row's preparation took a lease, and as absent those whose lookup ended missing or expired; one whose lookup
ended in another error is in neither count and shows no held key. For a run short of that, judge prints the
lines all the same and names on standard error what the run is short of.
invalidations reads the three files of one run as judge reads them, by judge's own code, and refuses what
judge refuses. It reads the run's record file cell-record as well, one JSON object, and refuses a record that
states another run, seed, kind or workload_sha256 than the composed file's run line, another samples_sha256
than the samples file's digest, a cut, another exit than 0 or other phases than the composed file's, and one
in which a member it reads is missing, of another form or named twice: those members, journal, commit,
executable_sha256, shape, shape_selected and shape_run. A record that states no journal is of a writer older
than the member, and the samples of a writer older than the outcome mismatched can hold error for a completed
read of other bytes, so such a run is refused. It refuses a composed file with a phase whose held and absent
keys sum to another count than the phase's acknowledged invalidations: a phase line states no count of an
acknowledged invalidation whose lookup gave neither. It prints one line for the steady phase:
  INVALIDATIONS {\"phase\": \"steady\", \"issued\": N, \"acked\": N, \"refused\": N, \"error\": N, \"held\": N,
  \"absent\": N, \"acked_a_second\": R, \"p50_ms\": T, \"p90_ms\": T, \"p99_ms\": T, \"longest_ms\": T,
  \"refusals\": {CAUSE: N, ...}, \"history\": N, \"evicted\": N, \"journal\": WORD, \"covered\": N, \"served\": N,
  \"unjudged\": N, \"unjudged_share\": R}
issued, acked, refused and error count the phase's invalidate rows, and held and absent are the phase line's
counts of the acknowledged ones. acked_a_second is the acknowledged invalidations over the phase's span, its
elapsed_us, in six decimals cut off, and null for a span of no time. The four times are milliseconds in three
decimals, from a row's intended time to its acknowledgment, its end_us, over the acknowledged invalidations of
the phase: of n such times in ascending order, p50, p90 and p99 are those at the ranks ceil(0.5 n), ceil(0.9 n)
and ceil(0.99 n), the nearest rank of measure-judge, and longest is the last; each reads null where the phase
acknowledged none. refusals holds the phase line's refused as it stands and history its history: the refused
rows of the phase by cause, where one cause counts the gets, fills, invalidations and replaces that met it.
The tool names no refusal for want of journal room, since no file states the cause of one invalidation's
refusal. evicted is the phase's evictions and journal the record's word.
covered, served and unjudged count gets of all five phases, so a hit of the restart behind an invalidation of
steady is read as well. A get is covered where it ended hit and started at or behind the end_us of an
acknowledged invalidation of its key. A covered get is served where it started at a later microsecond than the
end_us of such an invalidation and no acknowledged fill or replace of the key started from that invalidation's
start_us to the get's end_us, both included: no acknowledged write of the key explains the hit. Every other
covered get is unjudged: an acknowledged fill or replace of the key started inside those bounds, or the get
started in the acknowledgment's microsecond. The cell's refill of a key publishes version 1 again and neither
file states the version a hit returned, so the files do not tell whether an unjudged get read the publication
that the invalidation ended or a newer one. An unjudged get is no pass and no failure: it is a hit that the
files cannot judge. unjudged_share is unjudged over covered in six decimals cut off, and null where covered is
0.
invalidations exits 1 with its lines written where one of four things holds, and names each on standard error:
a served get, with the count, the first one's line of the samples file and its invalidation's line of the
composed file; a record whose journal is another word than open; a steady that acknowledged no invalidation of
a held key; and a steady that evicted nothing. Where unjudged is above 0 it names the count and the first such
get's line of the samples file on standard error, and the exit status stays what those four things give.
--beside, --beside-composed and --beside-record name the samples file, the composed file and the record of a
second run: one of the same workload file with invalidate_share at 0. The three flags are given together.
invalidations holds that run's files as it holds this run's, to the tape of this workload file with the token
of invalidate_share written as 0 or as 0. and one to nine zeros, whichever text the second samples file names
by its workload_sha256, so the two workload files differ in that token alone. It refuses a second run whose
samples name another digest, a workload file whose own share is 0, another seed than this run's by that name,
and a second record that states another commit, executable_sha256, shape, shape_selected, shape_run or journal
than this run's record, by the member's name. It compares no row of the two runs, so a second run that holds
this run's rows under another run name is taken where its own tape holds them. It then prints
  BESIDE {\"phase\": \"steady\", \"run\": RUN, \"beside_run\": RUN, \"hit_bytes_a_second\": N,
  \"beside_hit_bytes_a_second\": N, \"hit_ratio\": R, \"fill_bytes_a_second\": N,
  \"beside_fill_bytes_a_second\": N, \"fill_ratio\": R}
the run names of the two samples files' headers, and the bytes of steady's hits and of its acknowledged fills
over the phase's span in whole bytes a second, for this run and for the run beside, and this run's over the
other's in six decimals cut off; a rate reads null for a span of no time and a ratio null where it has no
value. Where a file of the second run is unread or refused, invalidations writes this run's INVALIDATIONS line
and no BESIDE line, names this run's shortfalls and then the refusal on standard error, and exits 1.
The lines show one owner over its own volume: the time from a row's intended time on the tape to the turn in
which the cell read the invalidation's acknowledgment. They show no network, no client and no second owner, and
a refused or failed invalidation stands in no time.
A workload, targets or record file is read up to 1 MiB, a samples file up to 8 GiB and a composed file up to
2 GiB, of which each line holds at most 65536 bytes. tape writes its lines as it draws them, and judge and
invalidations write their lines once they have read their files.
Exit 0 once the text is written whole. Exit 1 for a file refused or unread and for a seed outside the file's
seeds, with standard output empty, and for invalidations with its lines written as stated above. Exit 2 for a
usage fault or a target other than 64-bit Linux on x86-64 or
aarch64. Exit 3 where a write to standard output or its duplication returns an error.";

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
    Invalidations {
        workload: PathBuf,
        samples: PathBuf,
        composed: PathBuf,
        record: PathBuf,
        beside: Option<[PathBuf; 3]>,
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
        Some((word, rest)) if word == "invalidations" => {
            let names = [
                "--workload",
                "--samples",
                "--composed",
                "--record",
                "--beside",
                "--beside-composed",
                "--beside-record",
            ];
            let [workload, samples, composed, record, beside, third, recorded] =
                input::flags(rest, names)?;
            let beside = match (beside, third, recorded) {
                (None, None, None) => None,
                (Some(samples), Some(composed), Some(record)) => {
                    Some([samples, composed, record].map(PathBuf::from))
                }
                _ => {
                    let apart = "--beside, --beside-composed and --beside-record name the three files of one run and are given together";
                    return Err(apart.to_owned());
                }
            };
            Ok(Word::Invalidations {
                workload: path("--workload", workload)?,
                samples: path("--samples", samples)?,
                composed: path("--composed", composed)?,
                record: path("--record", record)?,
                beside,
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

fn short_of_full(phases: &[Phase], member: &Member) -> Vec<&'static str> {
    let mut short = Vec::new();
    if phases.iter().take(3).all(|phase| phase.evicted == 0) {
        short.push("load, steady and saturation evicted nothing");
    }
    let steady = phases.get(1);
    let acked = |word: usize| steady.map_or(0, |phase| phase.ended[word][ACKED]);
    if member.replace_share.0 > 0 && acked(3) == 0 {
        short.push("steady acknowledged no replace");
    }
    let held = steady.map_or(0, |phase| phase.held);
    if member.invalidate_share.0 > 0 && held == 0 {
        short.push("steady acknowledged no invalidation of a held key");
    }
    short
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

pub(super) enum Unread {
    Line(String),
    Digest,
    Rows(String),
}

fn stated(samples: &[u8]) -> Result<Range<usize>, Unread> {
    let bounded = &samples[..samples.len().min(LINE_MAX_BYTES + 1)];
    let Some(end) = bounded.iter().position(|&byte| byte == b'\n') else {
        let problem = match samples.len() > LINE_MAX_BYTES {
            true => format!("is longer than {LINE_MAX_BYTES} bytes"),
            false => "ends with no line feed".to_owned(),
        };
        return Err(Unread::Line(format!("line 1: {problem}")));
    };
    let header = std::str::from_utf8(&samples[..end]).map_err(|_| Unread::Digest)?;
    let members = json::member_spans(header, 0).map_err(|_| Unread::Digest)?;
    let mut named = members.iter().filter(|(key, _)| *key == "workload_sha256");
    match (named.next(), named.next()) {
        (Some((_, span)), None) => Ok(span.clone()),
        _ => Err(Unread::Digest),
    }
}

pub(super) fn named(samples: &[u8]) -> Result<&[u8], Unread> {
    let span = stated(samples)?;
    let quoted = samples[span].strip_prefix(b"\"");
    let digest = quoted.and_then(|text| text.strip_suffix(b"\""));
    digest.ok_or(Unread::Digest)
}

fn restated(samples: &mut [u8], digest: &str, read: &Workload) -> Result<Samples, Unread> {
    if named(samples)? != digest.as_bytes() {
        return Err(Unread::Digest);
    }
    let (digits, own) = (stated(samples)?.start + 1, read.sha256().as_bytes());
    samples[digits..digits + own.len()].copy_from_slice(own);
    Samples::read(samples).map_err(|why| Unread::Rows(why.to_string()))
}

/// `read` represents the workload after [`held`] extracts the `composition` member.
pub(super) struct Held {
    pub(super) read: Workload,
    pub(super) member: Member,
    pub(super) sampled: Samples,
    pub(super) third: Composed,
}

pub(super) fn held(
    workload: &[u8],
    samples: &mut [u8],
    composed: &[u8],
) -> Result<(Held, Verdict), String> {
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
    if third.phases.len() != 5 || third.phases.iter().any(|phase| phase.elapsed_us.is_none()) {
        return stated("holds fewer than five closed phases");
    }
    if third
        .phases
        .iter()
        .map(|phase| phase.open)
        .ne([0, 0, 0, 1, 2])
    {
        return stated(
            "names other opens for its phases than the first for load, steady and saturation, the second for the restart and the third for the refill",
        );
    }
    let sampled = restated(samples, &digest, &read).map_err(|unread| match unread {
        Unread::Line(problem) | Unread::Rows(problem) => format!("the samples file: {problem}"),
        Unread::Digest => "the samples file names another workload file's digest".to_owned(),
    })?;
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
    drop(bytes);
    on_tape(&read, &member, &sampled, &third)?;
    let verdict =
        judge::judge(&read, &sampled).map_err(|why| format!("the samples file: {why}"))?;
    let taken = Held {
        read,
        member,
        sampled,
        third,
    };
    Ok((taken, verdict))
}

fn recovered(taken: &Held, verdict: Verdict) -> Result<Verdict, String> {
    let Held {
        read,
        sampled,
        third,
        ..
    } = taken;
    let restart = third
        .phases
        .iter()
        .find(|phase| phase.name == PhaseName::Restart);
    let sampled_restart = sampled.phase(PhaseName::Restart);
    let timed = sampled_restart.and_then(|phase| Some((phase, phase.command_us()?)));
    let (Some(restart), Some((sampled_restart, command))) = (restart, timed) else {
        return Err("the composed file holds fewer than five closed phases".to_owned());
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
    Ok(verdict)
}

pub fn judged(
    workload: &[u8],
    samples: &mut [u8],
    composed: &[u8],
    targets: Option<&[u8]>,
) -> Result<Judged, String> {
    let (taken, verdict) = held(workload, samples, composed)?;
    let verdict = recovered(&taken, verdict)?;
    let Held {
        read,
        member,
        third,
        ..
    } = taken;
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
    let short = short_of_full(&third.phases, &member);
    if !short.is_empty() {
        let short = short.join("; ");
        notes.insert(
            0,
            format!("the run is no run of a full volume and enters no row: {short}"),
        );
    }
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
    let text: Result<(Vec<u8>, u8), String> = match &word {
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
            Ok((judged.lines.into_bytes(), 0))
        })(),
        Word::Invalidations {
            workload,
            samples,
            composed,
            record,
            beside,
        } => (|| {
            let workload = read(workload, FILE_MAX_BYTES)?;
            let composed = read(composed, COMPOSED_MAX_BYTES)?;
            let record = read(record, FILE_MAX_BYTES)?;
            let mut samples = read(samples, SAMPLES_MAX_BYTES)?;
            let (held, _) = held(&workload, &mut samples, &composed)?;
            drop((samples, composed));
            let record = Record::read(&record, &held.third)?;
            let found = invalidations::found(&held, &record)?;
            let invalidations::Found {
                mut lines,
                short: mut said,
                unjudged,
            } = found;
            let mut short = !said.is_empty();
            said.extend(unjudged);
            if let Some([samples, composed, other]) = beside {
                let line = read(samples, SAMPLES_MAX_BYTES).and_then(|mut samples| {
                    let files = invalidations::Beside {
                        composed: &read(composed, COMPOSED_MAX_BYTES)?,
                        record: &read(other, FILE_MAX_BYTES)?,
                        samples: &mut samples,
                    };
                    invalidations::beside(&held, &record, &workload, files)
                });
                match line {
                    Ok(line) => lines.push_str(&line),
                    Err(refused) => {
                        said.push(refused);
                        short = true;
                    }
                }
            }
            for said in &said {
                let _ = writeln!(err, "{NAME}: {said}");
            }
            Ok((lines.into_bytes(), u8::from(short)))
        })(),
    };
    let (text, exit) = match text {
        Ok(written) => written,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            return 1;
        }
    };
    match printed(&text) {
        Ok(()) => exit,
        Err(error) => {
            let _ = writeln!(err, "{NAME}: the text is not written whole: {error}");
            3
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
