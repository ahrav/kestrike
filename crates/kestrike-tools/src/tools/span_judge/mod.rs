//! `span-judge --workload FILE --samples FILE --roles ROLES --shift N` judges one samples file of
//! a run that writes a file a span, and prints the `MEASURE` lines of the phases that ROLES names.
//!
//! Such a file holds the header and all five phases, and rows in the phases of its roles alone:
//! the tape's load rows under `load`, its steady rows under `steady`. `measure-judge samples`
//! holds a file to every phase of the tape, so it refuses each such file. This tool reads one
//! through the public parts of `crate::measure` and changes none of them: [`Samples::read`] reads
//! the file, [`judge::judge`] gives its lines, and [`Samples::taped`] holds to the tape a second
//! text, which [`named`] makes of the named phases alone with the shift taken off each key.
//!
//! `run` returns the exit status: 0 behind the lines, 1 for a file that is unread or refused, 2
//! for a usage fault, and 3 where the lines or the usage text are not written whole. A run that
//! exits 1 or 2 leaves standard output empty.

use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use crate::measure::bounds::COUNT_MAX;
use crate::measure::input;
use crate::measure::judge::{self, Line, MEASURES, Verdict};
use crate::measure::samples::{
    self, Departure, Op, Outcome, PHASES, Phase, PhaseName, Row, Samples,
};
use crate::measure::tape::{Tape, quoted};
use crate::measure::workload::Workload;

pub const NAME: &str = "span-judge";

const FILE_MAX_BYTES: u64 = 1 << 20;
const SAMPLES_MAX_BYTES: u64 = 1 << 33;

const USAGE: &str = "usage: span-judge --workload FILE --samples FILE --roles ROLES --shift N
       span-judge --help
--help prints this text on standard output and exits 0, or 3 where that write returns an error.
A usage fault prints its cause and the usage lines on standard error.
span-judge judges one samples file of a run that writes a file a span, where measure-judge
samples takes the one file of a run that made all five phases and refuses each file of a span.
It is no step of the measurement road of docs/agents/tools.md: the measure case of a journal
tenure starts it.
ROLES names the rows of the tape that the file holds: load, steady or load,steady. N is the count
that the key of each steady miss stands above the tape's, digits alone: 0 for a span that plays
the tape's own keys, and above 0 beside the role steady alone. The file holds the header and all
five phases, as the file of a whole run does.
Each phase that ROLES names is held to the tape of the workload and the file's seed by the rule of
measure-judge samples, with N taken off the key of each steady miss and of its fill: a load of one
fill of each key in the tape's order, and a steady of each of its open rows of the tape once with
a fill for each miss. A steady key that stands at or above population_objects and less than N
above it is no key of the tape under N, and the file is refused at its line. So is each file under
an N that raises a steady miss key of the tape past 18446744073709551615: N is taken off the keys
that the file states, and no key of a file stands that far. Each phase that ROLES does not name
holds no row, and a row there is refused at its line.
The body size of each row of a named phase is the size of the class of its tape's key, which for
a steady miss and its fill is the row's key less N; a row of another size is refused at its line.
measure-judge samples holds a row's key and not its size.
The MEASURE lines are those that measure-judge samples prints for the rows of the named phases:
fill-throughput of load, and hit-latency-p50, hit-latency-p90, hit-latency-p99,
hit-latency-large-p99 and fill-latency-p99 of steady. A line of another phase's measure is not
printed, and standard error holds the notes of the named phases and their measures alone. A file
in which a GET ended mismatched is refused, as measure-judge samples refuses it.
For the role steady without load the tool holds the steady rows behind a load that it makes of the
tape itself, since the tape's rule takes a file's phases from its first; those rows enter no line.
A workload whose population_objects stands above 33554432, the most rows of one measure, is
refused for that role.
A workload file is read up to 1 MiB and a samples file up to 8 GiB; a larger file is refused.
Exit 0 behind the lines, which may be none. Exit 1 for a file that is unread or refused, with
standard output empty. Exit 2 for a usage fault or a target other than 64-bit Linux on x86-64 or
aarch64, with standard output empty. Exit 3 where a write of the lines returns an error; standard
output may then hold a part of them.";

/// `Roles` names the rows of the tape that one samples file holds: the tape's load rows under
/// `load`, its steady rows under `steady`, or both. `shift` is the count that the key of each
/// steady miss stands above the tape's key, which is 0 for a span that plays the tape's own keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Roles {
    load: bool,
    steady: bool,
    shift: u64,
}

impl Roles {
    fn holds(&self, phase: PhaseName) -> bool {
        match phase {
            PhaseName::Load => self.load,
            PhaseName::Steady => self.steady,
            PhaseName::Saturation | PhaseName::Restart | PhaseName::Refill => false,
        }
    }
}

/// Why a file of roles is refused behind the judge. Each `line` is a line of the samples file.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Departed {
    Unheld { line: usize },
    Unshifted { line: usize },
    Populous { population: u64 },
    Unread(samples::Refusal),
    Taped(Departure),
    Sized { line: usize },
}

impl fmt::Display for Departed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Departed::Unheld { line } => write!(
                f,
                "line {line}: is a row of a phase that the file's roles do not name, and such a \
                 phase holds no row"
            ),
            Departed::Unshifted { line } => write!(
                f,
                "line {line}: states a key at or above population_objects and less than the \
                 shift above it, which is no key of the tape under that shift"
            ),
            Departed::Populous { population } => write!(
                f,
                "the workload's load holds {population} rows, above the {COUNT_MAX} of one \
                 measure, and a file of the role steady alone is held behind a load of that many"
            ),
            Departed::Unread(refusal) => write!(
                f,
                "the rows of the file's roles do not read as a samples file of their own: {refusal}"
            ),
            Departed::Taped(departure) => write!(f, "{departure}"),
            Departed::Sized { line } => write!(
                f,
                "line {line}: states another body size than the class of its tape's key holds, \
                 and a file of roles holds each row to that size"
            ),
        }
    }
}

/// `held` holds a samples file of `roles` to the tape, behind [`judge::judge`], which admits a
/// file of all five phases alone. Each phase that `roles` does not name holds no row
/// ([`Departed::Unheld`]). The named phases are held by [`Samples::taped`] over the text of
/// [`named`], and its refusal names the lines of `samples` ([`Departed::Taped`]). The body size
/// of each row of a named phase is the size of the class of its tape's key
/// ([`Departed::Sized`]): `taped` holds a row's key and not its size, so a file whose fills state
/// other sizes passes it and gives another rate.
fn held(workload: &Workload, samples: &Samples, roles: Roles) -> Result<(), Departed> {
    let mut opening = 2;
    for phase in samples.phases() {
        if !roles.holds(phase.name()) && !phase.rows().is_empty() {
            return Err(Departed::Unheld { line: opening + 1 });
        }
        opening += phase.rows().len() + 2;
    }
    let seed = samples.header().seed();
    let tape = Tape::of(workload, seed).ok_or(Departed::Taped(Departure::Seed))?;
    let (text, made) = named(workload, samples, roles, &tape)?;
    let of_roles = Samples::read(text.as_bytes()).map_err(Departed::Unread)?;
    drop(text);
    let taped = of_roles.taped(workload);
    taped.map_err(|departure| Departed::Taped(moved(departure, made)))?;
    let sized = tape.bytes();
    let mut opening = 2;
    for phase in of_roles.phases() {
        let other = |row: &Row| sized(row.key()) != row.bytes();
        if roles.holds(phase.name())
            && let Some(at) = phase.rows().iter().position(other)
        {
            let line = opening + 1 + at - made;
            return Err(Departed::Sized { line });
        }
        opening += phase.rows().len() + 2;
    }
    Ok(())
}

/// `moved` states the lines of `departure`, which are lines of the text of [`named`], as lines of
/// the samples file: `made` lines lower, the rows of the made load that stand ahead of the steady
/// rows in that text and not in the file.
fn moved(departure: Departure, made: usize) -> Departure {
    let at = |line: usize| line.saturating_sub(made);
    match departure {
        Departure::Seed | Departure::Missing { .. } => departure,
        Departure::Twice { line, first } => Departure::Twice {
            line: at(line),
            first: at(first),
        },
        Departure::Early { line, after } => Departure::Early {
            line: at(line),
            after: at(after),
        },
        Departure::Untaped { line } => Departure::Untaped { line: at(line) },
        Departure::Cycle { line, key, taped } => Departure::Cycle {
            line: at(line),
            key,
            taped,
        },
        Departure::Unfilled { line } => Departure::Unfilled { line: at(line) },
    }
}

/// `named` returns the text of a samples file that holds the phases of `roles` alone, and the
/// count of load rows that it made. [`Samples::taped`] holds the phases of a file from its first,
/// so the text opens with a load in every case and ends behind the last named phase. Under the
/// role `load` the load's rows are the file's own. Otherwise they are made here of the tape
/// itself, one acknowledged fill of each of its keys at the load's opening time: they stand in
/// for a load that another file of the run holds, and they enter no printed line. Each steady key
/// at or above `population_objects` is written `roles.shift` lower, which is the tape's key of a
/// miss that the span raised; a key less than the shift above `population_objects` is one that
/// the shift gives no row ([`Departed::Unshifted`]). The header names the workload's kind and
/// digest, which the judge held the file's to, the file's seed and no run: `taped` reads the seed
/// alone.
fn named(
    workload: &Workload,
    samples: &Samples,
    roles: Roles,
    tape: &Tape<'_>,
) -> Result<(String, usize), Departed> {
    let population = workload.population_objects();
    let admitted = "the judge admits a file of all five phases alone";
    let phase = |name: PhaseName| samples.phase(name).expect(admitted);
    let (load, steady) = (phase(PhaseName::Load), phase(PhaseName::Steady));
    let mut text = format!(
        "{{\"form\":{},\"kind\":{},\"seed\":{},\"workload_sha256\":\"{}\",\"run\":\"\"}}\n",
        samples::FORM,
        quoted(workload.kind()),
        samples.header().seed(),
        workload.sha256()
    );
    text.push_str(&bounded(load, "begin_us", load.begin_us()));
    let mut made = 0;
    if roles.load {
        for row in load.rows() {
            text.push_str(&written(row, row.key()));
        }
    } else {
        if population > COUNT_MAX {
            return Err(Departed::Populous { population });
        }
        let (at, sized) = (load.begin_us(), tape.bytes());
        for key in tape.load() {
            let bytes = sized(key);
            text.push_str(&format!(
                "[{at},{at},{at},\"fill\",{key},{bytes},\"acked\"]\n"
            ));
            made += 1;
        }
    }
    text.push_str(&bounded(load, "end_us", load.end_us()));
    if roles.steady {
        text.push_str(&bounded(steady, "begin_us", steady.begin_us()));
        let opening = 2 + load.rows().len() + 2;
        for (at, row) in steady.rows().iter().enumerate() {
            let taped = match row.key() < population {
                true => Some(row.key()),
                false => (row.key().checked_sub(roles.shift)).filter(|key| *key >= population),
            };
            let line = opening + 1 + at;
            text.push_str(&written(row, taped.ok_or(Departed::Unshifted { line })?));
        }
        text.push_str(&bounded(steady, "end_us", steady.end_us()));
    }
    Ok((text, made))
}

/// The line that opens or closes `phase` in a samples file, with its time `at` under `key`.
fn bounded(phase: &Phase, key: &str, at: u64) -> String {
    format!("{{\"phase\":\"{}\",\"{key}\":{at}}}\n", phase.name().word())
}

/// The line of `row` in a samples file, with `key` in the place of its own.
fn written(row: &Row, key: u64) -> String {
    let op = match row.op() {
        Op::Get => "get",
        Op::Fill => "fill",
    };
    let outcome = match row.outcome() {
        Outcome::Hit => "hit",
        Outcome::Miss => "miss",
        Outcome::Acked => "acked",
        Outcome::Refused => "refused",
        Outcome::Error => "error",
        Outcome::Mismatched => "mismatched",
    };
    let (intended, start, end) = (row.intended_us(), row.start_us(), row.end_us());
    let bytes = row.bytes();
    format!("[{intended},{start},{end},\"{op}\",{key},{bytes},\"{outcome}\"]\n")
}

/// The phase whose rows give the measure `name` of a samples file its line, and `None` for a name
/// that is none of [`MEASURES`].
fn phase_of(name: &str) -> Option<PhaseName> {
    match name {
        "fill-throughput" => Some(PhaseName::Load),
        "hit-latency-p50" | "hit-latency-p90" | "hit-latency-p99" => Some(PhaseName::Steady),
        "hit-latency-large-p99" | "fill-latency-p99" => Some(PhaseName::Steady),
        "hit-throughput" => Some(PhaseName::Saturation),
        "first-recovered-hit" | "origin-load" => Some(PhaseName::Restart),
        "refill-time" => Some(PhaseName::Refill),
        _ => None,
    }
}

/// The `MEASURE` lines of `verdict` whose measures the phases of `roles` give, each as the judge
/// renders it: a file of `roles` holds no row of another phase, so a line of another phase's
/// measure would state a phase that the run did not make.
fn printed(verdict: &Verdict, roles: Roles) -> String {
    let text = verdict.text();
    let named = |line: &Line| phase_of(line.name()).is_some_and(|phase| roles.holds(phase));
    let lines = verdict.lines().iter().zip(text.lines());
    let kept = lines.filter(|(line, _)| named(line));
    kept.map(|(_, text)| format!("{text}\n")).collect()
}

/// The notes of `verdict` that open with a phase of `roles` or with a measure that such a phase
/// gives.
fn noted(verdict: &Verdict, roles: Roles) -> impl Iterator<Item = &String> {
    let of_phase = move |note: &str| {
        let named = |phase: &PhaseName| {
            roles.holds(*phase) && note.starts_with(&format!("phase {}:", phase.word()))
        };
        PHASES.iter().any(named)
    };
    let of_measure = move |note: &str| {
        let named = |name: &&str| {
            let held = phase_of(name).is_some_and(|phase| roles.holds(phase));
            held && note.starts_with(&format!("{name}:"))
        };
        MEASURES.iter().any(named)
    };
    let notes = verdict.notes().iter();
    notes.filter(move |note| of_phase(note) || of_measure(note))
}

#[derive(Debug, PartialEq, Eq)]
struct Asked {
    workload: PathBuf,
    samples: PathBuf,
    roles: Roles,
}

fn arguments(args: &[OsString]) -> Result<Asked, String> {
    let names = ["--workload", "--samples", "--roles", "--shift"];
    let [workload, samples, roles, shift] = input::flags(args, names)?;
    let required = |value: Option<&OsString>, flag: &str| {
        let path = value.map(PathBuf::from);
        path.ok_or(format!("{flag} is missing"))
    };
    Ok(Asked {
        workload: required(workload, "--workload")?,
        samples: required(samples, "--samples")?,
        roles: roled(roles, shift)?,
    })
}

/// `roled` reads the values of `--roles` and `--shift`. `Err` names a flag that is missing, a
/// value of `--roles` other than `load`, `steady` or `load,steady`, a value of `--shift` that is
/// no whole number in digits alone, and a shift above 0 with no role `steady`, whose misses alone
/// it moves.
fn roled(roles: Option<&OsString>, shift: Option<&OsString>) -> Result<Roles, String> {
    let roles = roles.ok_or("--roles is missing")?;
    let shift = shift.ok_or("--shift is missing")?;
    let (load, steady) = match roles.to_str() {
        Some("load") => (true, false),
        Some("steady") => (false, true),
        Some("load,steady") => (true, true),
        _ => {
            return Err(format!(
                "--roles takes load, steady or load,steady, and reads {roles:?}"
            ));
        }
    };
    let digits = |text: &&str| {
        let plain = *text == "0" || !text.starts_with('0');
        !text.is_empty() && plain && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    let read = shift.to_str().filter(digits);
    let Some(shift) = read.and_then(|text| text.parse::<u64>().ok()) else {
        return Err(format!(
            "--shift takes a whole number up to 18446744073709551615 in digits alone, and reads {shift:?}"
        ));
    };
    if shift > 0 && !steady {
        return Err("--shift above 0 stands beside the role steady alone".to_owned());
    }
    Ok(Roles {
        load,
        steady,
        shift,
    })
}

fn judged(asked: &Asked) -> Result<Verdict, String> {
    let at = |path: &Path, reason: String| format!("{path:?}: {reason}");
    let read = |path: &Path, limit| input::file(path, limit).map_err(|reason| at(path, reason));
    let bytes = read(&asked.workload, FILE_MAX_BYTES)?;
    let workload = Workload::read(&bytes);
    let workload = workload.map_err(|refusal| at(&asked.workload, refusal.to_string()))?;
    let bytes = read(&asked.samples, SAMPLES_MAX_BYTES)?;
    let named = |reason: String| at(&asked.samples, reason);
    let samples = Samples::read(&bytes).map_err(|refusal| named(refusal.to_string()))?;
    drop(bytes);
    let verdict = judge::judge(&workload, &samples);
    let verdict = verdict.map_err(|refusal| named(refusal.to_string()))?;
    held(&workload, &samples, asked.roles).map_err(|departed| named(departed.to_string()))?;
    Ok(verdict)
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let asked = match input::admit(os, arch, args, arguments) {
        Ok(asked) => asked,
        Err(_) if input::helps(os, arch, args) => {
            return match writeln!(io::stdout(), "{USAGE}") {
                Ok(()) => 0,
                Err(error) => {
                    let _ = writeln!(err, "{NAME}: the usage text is not written whole: {error}");
                    3
                }
            };
        }
        Err(reason) => {
            let _ = write!(err, "{}", input::fault(NAME, USAGE, args, &reason));
            return 2;
        }
    };
    let verdict = match judged(&asked) {
        Ok(verdict) => verdict,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            return 1;
        }
    };
    for note in noted(&verdict, asked.roles) {
        let _ = writeln!(err, "{NAME}: {note}");
    }
    let text = printed(&verdict, asked.roles);
    let out = io::stdout().as_fd().try_clone_to_owned();
    match out.and_then(|out| File::from(out).write_all(text.as_bytes())) {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(err, "{NAME}: the lines are not written whole: {error}");
            3
        }
    }
}

#[cfg(test)]
mod tests;
