//! [`Schedule::of`] builds the tape of a workload and seed again with `measure::tape::write` and keeps what a raw
//! samples file is held to: the open section's rows for the steady span, and the classes of the load and the
//! saturation sections in the tape's order, with the workload's digest, the seed the tape is built from and the
//! SHA-256 of the tape's text, which a raw samples file names as the tape its case read.
//!
//! A part of a raw samples file holds at most `bounds::COUNT_MAX` rows, and its open part holds
//! `requests_per_second * steady_s` rows: [`open_rows`] refuses a workload above that count, and
//! [`Schedule::of`] refuses it before it builds the tape. The same count bounds each section of the tape the
//! tool builds: its open section holds `requests_per_second * max(steady_s, restart_span_s)` rows and each of
//! its two other sections a row for each object of the population, and a workload that gives a section more
//! rows is refused by the same two, ahead of the tape.
//!
//! A schedule holds 16 bytes for each open row of the steady span, and a byte for each object of the population
//! in each of the two other sections. While it is built, the tape's text is held whole, since the digest is
//! taken of all of it. A row of the load section takes at most 28 bytes of that text, one of the open section
//! 34 and one of the saturation section 27, where a section holds at most `bounds::COUNT_MAX` rows: a key
//! below twice that count has eight digits, an offset below 86,400 seconds eleven and a class two. So the
//! text of the rows is under 3 GB, 33,554,432 times 89 bytes, in a buffer that grows by doubling. The
//! text is read a line at a time and dropped as the schedule is returned.

use std::fmt;
use std::io::Write;

use crate::measure::bounds::COUNT_MAX;
use crate::measure::sha256;
use crate::measure::tape::{self, TapeError};
use crate::measure::workload::Workload;

/// One row of the open section: its offset from the part's begin, whether its key stands above the population
/// (a write on the volume, a fill on the wire) and its class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub offset_us: u64,
    pub above: bool,
    pub class: u8,
}

/// The rows a raw samples file follows, with the digest of their workload, the seed of their tape and the
/// SHA-256 of the tape's text. `open` holds the open section's first `rate * steady_s` rows. `load` holds the
/// class of each object of the population, and `saturation` the classes of as many rows, each of a key drawn
/// from the population, so neither is empty. [`Schedule::of`] alone builds one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    workload_sha256: String,
    seed: u64,
    tape_sha256: String,
    open: Vec<Entry>,
    load: Vec<u8>,
    saturation: Vec<u8>,
}

/// Why no schedule is built.
#[derive(Debug)]
pub enum Unbuilt {
    /// The workload's open part holds this many rows, more than the `bounds::COUNT_MAX` of a part.
    Rows(u64),
    /// The open section of the workload's tape holds this many rows, `requests_per_second` times the longer of
    /// `steady_s` and `restart_span_s`, more than the `bounds::COUNT_MAX` the tool builds a section of.
    Open(u128),
    /// The workload's population holds this many objects, and the tape's load and saturation sections a row
    /// for each, more than the `bounds::COUNT_MAX` the tool builds a section of.
    Population(u64),
    Composition,
    /// The tape is not printed. [`Schedule::of`] reports [`TapeError::Seed`] itself, ahead of the tape, for a
    /// seed that is none of the workload's; any other value is what `measure::tape::write` returned.
    Tape(TapeError),
}

impl std::error::Error for Unbuilt {}

impl fmt::Display for Unbuilt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unbuilt::Rows(rows) => write!(
                f,
                "the open part holds {rows} rows, requests_per_second times steady_s, and a part of a raw \
                 samples file holds at most {COUNT_MAX}"
            ),
            Unbuilt::Open(rows) => write!(
                f,
                "the tape's open section holds {rows} rows, requests_per_second times the longer of steady_s \
                 and restart_span_s, and the tool builds a tape of at most {COUNT_MAX} rows a section"
            ),
            Unbuilt::Population(rows) => write!(
                f,
                "the tape's load and saturation sections hold {rows} rows each, population_objects, and the \
                 tool builds a tape of at most {COUNT_MAX} rows a section"
            ),
            Unbuilt::Composition => write!(
                f,
                "the workload holds a composition, and the tool builds the tape of a workload with none"
            ),
            Unbuilt::Tape(TapeError::Seed) => write!(f, "the seed is none of the workload's seeds"),
            Unbuilt::Tape(TapeError::Write(error)) => write!(f, "the tape is not written: {error}"),
        }
    }
}

/// The rows of the open part of `workload`: `requests_per_second * steady_s`, which the workload reader's
/// bounds keep inside `u64`. The workload is one whose tape the tool builds: no section of that tape holds more
/// rows than a part of a raw samples file.
///
/// # Errors
///
/// [`Unbuilt::Rows`] where a part of a raw samples file holds fewer rows than the open part's;
/// [`Unbuilt::Open`] where the tape's open section, which runs for the longer of `steady_s` and
/// `restart_span_s`, holds more rows than a part; and [`Unbuilt::Population`] where the population holds more
/// objects than a part holds rows. They are judged in that order.
pub fn open_rows(workload: &Workload) -> Result<u64, Unbuilt> {
    open_rows_within(workload, COUNT_MAX)
}

/// [`open_rows`] with `cap` as the most rows a part and a section of the tape hold.
fn open_rows_within(workload: &Workload, cap: u64) -> Result<u64, Unbuilt> {
    if workload.composition().is_some() {
        return Err(Unbuilt::Composition);
    }
    let rate = workload.requests_per_second();
    let rows = rate * workload.steady_s();
    if rows > cap {
        return Err(Unbuilt::Rows(rows));
    }
    let span_s = workload.steady_s().max(workload.restart_span_s());
    let open = u128::from(rate) * u128::from(span_s);
    if open > u128::from(cap) {
        return Err(Unbuilt::Open(open));
    }
    let population = workload.population_objects();
    match population <= cap {
        true => Ok(rows),
        false => Err(Unbuilt::Population(population)),
    }
}

/// A section of a tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Load,
    Open,
    Saturation,
}

/// One row of a tape: its offset, which a row of the open section alone holds, its key and its class.
#[derive(Debug, PartialEq, Eq)]
struct Row {
    offset_us: Option<u64>,
    key: u64,
    class: u8,
}

/// What a line of a tape behind its header is: the opening of a section, or a row.
#[derive(Debug, PartialEq, Eq)]
enum Line {
    Opens(Section),
    Row(Row),
}

/// Reads `text`, one line of a tape behind its header, where `within` is the section the lines before it
/// opened. The line opens a section, `{"section":NAME,"rows":N}` with `,"rate":R` behind the rows in `open`,
/// or is a row of `within` in the tape's form: `[null,"fill",key,class,1]` in `load`,
/// `[offset,"get",key,class,1]` in `open` and `[null,"get",key,class,1]` in `saturation`. Each number stands in
/// digits alone, with no zero ahead of another digit.
///
/// # Errors
///
/// What the line holds where it has another form: a section of another name, or opened with other members than
/// its rows and the open section's rate; a row ahead of the first section; a line that is no array; fewer or
/// more members than five; an offset, a key or a class that is no number where a tape holds one; an offset in
/// another section than `open`; another operation than the section's; a class above `u8::MAX`; and another
/// last member than 1.
fn line(text: &str, within: Option<Section>) -> Result<Line, String> {
    let number = |text: &str, what: &str| {
        let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        let whole = digits && (text == "0" || !text.starts_with('0'));
        let read = whole.then(|| text.parse::<u64>().ok()).flatten();
        read.ok_or_else(|| format!("holds {what} that is no number"))
    };
    if let Some(rest) = text.strip_prefix("{\"section\":\"") {
        let (name, counts) = rest.split_once('"').unwrap_or((rest, ""));
        let section = match name {
            "load" => Section::Load,
            "open" => Section::Open,
            "saturation" => Section::Saturation,
            _ => {
                let named = "opens a section of another name than load, open and saturation";
                return Err(named.to_owned());
            }
        };
        let counts = counts
            .strip_prefix(",\"rows\":")
            .and_then(|rest| rest.strip_suffix('}'));
        let (rows, rate) = match (section, counts) {
            (Section::Open, Some(counts)) => counts.split_once(",\"rate\":").unzip(),
            (_, counts) => (counts, None),
        };
        let rated = rate.is_some() == (section == Section::Open);
        let mut counts = rows.into_iter().chain(rate);
        let counted = rows.is_some() && counts.all(|count| number(count, "a count").is_ok());
        return match rated && counted {
            true => Ok(Line::Opens(section)),
            false => Err(
                "opens a section with other members than its rows and the open section's rate"
                    .to_owned(),
            ),
        };
    }
    let section = within.ok_or("stands ahead of the tape's first section")?;
    let inner = text
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'));
    let mut fields = inner.ok_or("is no row of a tape")?.split(',');
    let mut field = || fields.next().ok_or("holds fewer members than a row's five");
    let (offset, op, key, class, last) = (field()?, field()?, field()?, field()?, field()?);
    if fields.next().is_some() {
        return Err("holds more members than a row's five".to_owned());
    }
    let (offset_us, operation) = match section {
        Section::Open => (Some(number(offset, "an offset")?), "\"get\""),
        Section::Load if offset == "null" => (None, "\"fill\""),
        Section::Saturation if offset == "null" => (None, "\"get\""),
        _ => return Err("holds an offset outside the open section".to_owned()),
    };
    if op != operation {
        return Err(format!(
            "holds another operation than its section's {operation}"
        ));
    }
    let (key, class) = (number(key, "a key")?, number(class, "a class")?);
    let class =
        u8::try_from(class).map_err(|_| format!("holds the class {class}, above {}", u8::MAX))?;
    if last != "1" {
        return Err("holds another last member than 1".to_owned());
    }
    Ok(Line::Row(Row {
        offset_us,
        key,
        class,
    }))
}

impl Schedule {
    /// Builds the schedule from the tape `measure::tape::write` prints. The tape's text is held whole for its
    /// digest and read a line at a time.
    ///
    /// # Errors
    ///
    /// [`Unbuilt::Tape`] with [`TapeError::Seed`] where `seed` is none of the workload's seeds, whatever the
    /// workload's count of rows, and what [`open_rows`] refuses: a workload whose open part holds more rows
    /// than a part may, or whose tape holds more rows in a section. All stand ahead of the tape: no line of it
    /// is printed.
    ///
    /// # Panics
    ///
    /// If the tape `measure::tape::write` printed holds, behind its header, a line of another form than a
    /// tape's: a section of another name or of other members, a row that is no array of five members, a member
    /// that is no number where a tape holds one, or a class above `u8::MAX`. A workload holds 64 classes at
    /// most, so `write` prints the classes 0 to 63. Also if the tape gives the schedule another count of rows
    /// than the workload names: `requests_per_second * steady_s` open rows, and a row for each object of the
    /// population in each of the two other sections.
    pub fn of(workload: &Workload, seed: u64) -> Result<Schedule, Unbuilt> {
        Self::built(workload, seed, COUNT_MAX, |mut out| {
            tape::write(workload, seed, &mut out)
        })
    }

    /// [`of`](Self::of) with `cap` as the most rows a part and a section of the tape hold and `print` as the
    /// tape's writer. The seed and the counts of rows are held ahead of `print`, which is not called for a seed
    /// or a workload that is refused.
    ///
    /// # Panics
    ///
    /// As [`of`](Self::of): if the tape `print` wrote holds a line of another form than a tape's, or gives the
    /// schedule another count of rows than the workload names. The tape writer prints the workload's counts, so
    /// no schedule is returned whose open part or whose cycle of a rate part lacks a row.
    fn built(
        workload: &Workload,
        seed: u64,
        cap: u64,
        print: impl FnOnce(&mut dyn Write) -> Result<(), TapeError>,
    ) -> Result<Schedule, Unbuilt> {
        if !workload.seeds().contains(&seed) {
            return Err(Unbuilt::Tape(TapeError::Seed));
        }
        let rows = open_rows_within(workload, cap)?;
        let schedule = Self::printed(workload, seed, print)?;
        if let Err(fault) = schedule.counted(rows, workload.population_objects()) {
            panic!("the tape {fault}");
        }
        Ok(schedule)
    }

    /// Holds the schedule to the counts its workload names: `rows` open rows, and `population` rows in each of
    /// the two other sections, which a raw samples file's rate parts follow in a cycle.
    ///
    /// # Errors
    ///
    /// The first section of another count, with both counts.
    fn counted(&self, rows: u64, population: u64) -> Result<(), String> {
        let sections = [
            ("open", self.open.len(), rows),
            ("load", self.load.len(), population),
            ("saturation", self.saturation.len(), population),
        ];
        for (section, held, named) in sections {
            if held as u64 != named {
                return Err(format!(
                    "gives the schedule {held} rows of its {section} section, and the workload names {named}"
                ));
            }
        }
        Ok(())
    }

    /// Builds the schedule of `workload` and `seed` from the tape `print` writes: its digest is taken of the
    /// whole text, and its lines are read one at a time. The tape's
    /// first line is its header, which names what `workload` and `seed` name, and is not read. The schedule's
    /// rows take their room once, by the counts the workload names.
    ///
    /// # Errors
    ///
    /// What `print` returns.
    ///
    /// # Panics
    ///
    /// If a line behind the header has another form than a tape's, with what [`line`] says of it.
    fn printed(
        workload: &Workload,
        seed: u64,
        print: impl FnOnce(&mut dyn Write) -> Result<(), TapeError>,
    ) -> Result<Schedule, Unbuilt> {
        let mut bytes = Vec::new();
        print(&mut bytes).map_err(Unbuilt::Tape)?;
        let steady_us = workload.steady_s() * 1_000_000;
        let population = workload.population_objects();
        let room = |rows: u64| usize::try_from(rows).unwrap_or(0);
        let steady = room(workload.requests_per_second() * workload.steady_s());
        let mut schedule = Schedule {
            workload_sha256: workload.sha256().to_owned(),
            seed,
            tape_sha256: sha256::hex(&bytes),
            open: Vec::with_capacity(steady),
            load: Vec::with_capacity(room(population)),
            saturation: Vec::with_capacity(room(population)),
        };
        let mut within = None;
        let tape = std::str::from_utf8(&bytes).expect("a tape is UTF-8");
        for text in tape.lines().skip(1) {
            match line(text, within) {
                Ok(Line::Opens(section)) => within = Some(section),
                Ok(Line::Row(row)) => match (within, row.offset_us) {
                    (Some(Section::Load), _) => schedule.load.push(row.class),
                    (Some(Section::Saturation), _) => schedule.saturation.push(row.class),
                    (_, Some(offset_us)) if offset_us < steady_us => schedule.open.push(Entry {
                        offset_us,
                        above: row.key >= population,
                        class: row.class,
                    }),
                    _ => {}
                },
                Err(fault) => panic!("a line of the tape {fault}: {text}"),
            }
        }
        Ok(schedule)
    }

    pub fn workload_sha256(&self) -> &str {
        &self.workload_sha256
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The SHA-256 of the tape's text, as 64 lowercase hexadecimal digits.
    pub fn tape_sha256(&self) -> &str {
        &self.tape_sha256
    }

    pub fn open(&self) -> &[Entry] {
        &self.open
    }

    pub fn load(&self) -> &[u8] {
        &self.load
    }

    pub fn saturation(&self) -> &[u8] {
        &self.saturation
    }
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
