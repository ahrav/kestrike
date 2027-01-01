//! The writer of the driver's samples file, form 2: the header, the three phases `load`, `steady`
//! and `saturation`, each an opening line, its rows and a closing line, with the read-back's two
//! lines between `steady` and `saturation`, and one last line, the
//! counts of a run that closed or the failure of a run that stopped.
//!
//! The file holds stamps of three clocks. Each stamp of a phase line and of a row is on the
//! sample clock, which reads 0 as the driver starts. The header's `zero_unix_us` is Unix
//! time, which the driver reads from the client's wall clock. The stamps of a page line are
//! written as the client gave them, as stamps of the clock of the owner that read the page,
//! and neither the driver nor this writer checks that they are.
//!
//! An opening and a closing line state what the client counted at that bound of the phase, read
//! outside the phase's span: `counters`, the six counts of its port in the order of
//! [`Port`]'s fields, each a number or `null` where the client gave none, and
//! `handle_counters`, the client's own counters by the names the client gives them. Behind
//! those two a line states `poll_turns`, the cumulative count of turns of the thread that turns
//! the client's poll, where the driver has one for that bound, and no such member where it has
//! none. Behind that a line states `poll_cpu_us`, the cumulative CPU time of that thread in
//! microseconds as its own clock read at that bound, and a closing line `poll_longest_us`, the
//! longest turn of that thread, in microseconds, among its turns counted between the two
//! bounds, each where the client's runtime gave the reading and no such member where it gave
//! none: a missing reading is never written as 0. The writer writes what the client gave, and
//! the file's reader, `measure-pair`, holds the two times whole, as [`Readings`] states. The
//! read-back opens no phase of rows: its
//! opening and its closing line stand next to each other and hold the same members, the
//! closing line's longest turn apart.
//!
//! Around the saturation's two lines a file may hold two readings of the volume's statistics
//! page, each as the lines the driver's client gave for it: the open's directly ahead of the
//! phase's opening line and the close's directly behind its closing line, so no such line
//! stands between a phase's opening line and its rows. A reading is the three lines of a page
//! or the one line of a reading that gave none, in the forms the raw volume case writes. The
//! writer writes each line as given and holds it to no form and no bound. The driver holds an
//! answer to one, two or three lines with no line feed inside one and reads none of them, so
//! the form of the lines is the client's to keep: a client that answers gives lines that the
//! reader of a driver's file takes, a whole group in the raw volume case's forms with each
//! line, ahead of its line feed, inside that reader's bound of 65,536 bytes, and for an answer
//! it cannot give in that form the one line of a reading that gave none. A file whose group
//! that reader refuses gives no line and no record for any phase. A client that has no
//! volume gives no reading, and its file holds no such line; the form's number is the same
//! with those lines and without.
//!
//! The header and a phase's opening and closing line hold the client's names, the members of
//! the one and the counters of the other. The writer holds each of them, the whole line ahead
//! of its line feed, to [`NAMED_LINE_MAX_BYTES`], the most the reader of a driver's file takes
//! of such a line, and writes no byte of a longer one: it hands the lines ahead of it to the
//! file and refuses the line. It forms such a line piece by piece into a [`Line`], which
//! counts every byte and keeps none past the bound, so the refusal of a line of any length
//! states the line's whole length and the writer holds no more of that line than the bound.
//!
//! The header's last member, `debug_assertions`, states the driver's build: `true` where the
//! crate that compiles the driver was built with debug assertions on. The command that starts
//! the driver, a file of the same crate, reads that of the crate's build and hands it over as a
//! value, since no file of the driver names a build configuration; a reader of the file tells
//! a rehearsal from a run of the kind by it.
//!
//! The member ahead of it, `caller`, states how the driver takes the client's decisions: the
//! word `polling`, since the driver takes them in a loop of calls of the client's poll that
//! neither sleeps nor waits blocked between two calls. The word says nothing of which thread
//! advances a client's runtime. It is [`CALLER`], one constant that no option and no caller
//! sets.
//!
//! The member ahead of `caller`, `patches`, reaches the header as `debug_assertions` does, a
//! value of the caller's: `null` where the caller states that its program linked no native
//! install, and otherwise the [`Patches`] the caller states.
//!
//! A row holds thirteen members: `[intended_us,start_us,end_us,op,key,bytes,outcome,compared,
//! attempted_us,owner,order,in_flight,engine_us]`. `order` is the count of calls of the run that
//! the client admitted ahead of the row's, the read-backs among them, which write no row.
//! `in_flight` is the count of requests the client held admitted directly behind the row's
//! admission, the row's own among them. `engine_us` is the instant of the engine's admission on
//! the sample clock, as the client reported it, and `null` where it reported none.
//!
//! The closing line's counts are the rows' own: `hits` counts the rows whose outcome is `hit`,
//! `compared_bytes` sums their `compared`, and `fills` counts the `fill` rows whose outcome is
//! `acked`. `read_back` is the count of acknowledged steady fills, each read back once; the bytes a
//! read-back compares are no part of `compared_bytes`.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};

use super::client::{Counters, POLL_CPU_US, POLL_LONGEST_US, POLL_TURNS, Poll, Port, Readings};
use super::plan::{DIGEST_DIGITS, digest_formed};

pub const FORM: u64 = 2;

/// The most bytes, ahead of its line feed, of a line that holds a client's names: the header,
/// with the run's members, and a phase's opening and closing line, with the client's counters.
/// The writer writes no longer line of them, and the reader of a driver's file holds each
/// line that holds an object to this bound.
pub const NAMED_LINE_MAX_BYTES: usize = 1 << 16;

/// The header's `caller`, how the driver takes the client's decisions: in a loop of calls of
/// the client's poll, in the closed loops and in the steady loop alike, that neither sleeps
/// nor waits blocked between two calls. The word says nothing of which thread advances a
/// client's runtime.
const CALLER: &str = "polling";

/// The two digests of the patch set that one program states: `install`, the one its native
/// install gave, `None` where the install gave none, and `commit`, the one of the commit the
/// program was built from. Each is [`DIGEST_DIGITS`] lowercase hexadecimal digits. The fields
/// are private, so a `Pair` comes from [`Pair::new`] alone and the header holds no other text
/// in a digest's place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pair {
    install: Option<String>,
    commit: String,
}

impl Pair {
    /// # Errors
    ///
    /// A sentence that names the first digest outside its form, the install's ahead of the
    /// commit's.
    pub fn new(install: Option<&str>, commit: &str) -> Result<Pair, String> {
        let formed = |name: &str, digest: &str| match digest_formed(digest) {
            true => Ok(digest.to_owned()),
            false => Err(format!(
                "{name} is not {DIGEST_DIGITS} lowercase hexadecimal digits"
            )),
        };
        Ok(Pair {
            install: install
                .map(|digest| formed("install", digest))
                .transpose()?,
            commit: formed("commit", commit)?,
        })
    }

    fn text(&self) -> String {
        let install = self.install.as_ref();
        let install = install.map_or("null".to_owned(), |digest| format!("\"{digest}\""));
        format!("{{\"install\":{install},\"commit\":\"{}\"}}", self.commit)
    }
}

/// The header's `patches` of a program that linked a native install: the client's pair, the
/// program's own, and the owner's pair as the run's order states it, `None` where the order
/// states none. The driver writes both as its caller states them and compares neither.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patches {
    pub client: Pair,
    pub owner: Option<Pair>,
}

/// `ReadBack` names the GETs behind the steady phase: it writes an opening and a closing line
/// and no row between them, and a failed line names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Load,
    Steady,
    ReadBack,
    Saturation,
}

impl Phase {
    pub fn word(self) -> &'static str {
        match self {
            Phase::Load => "load",
            Phase::Steady => "steady",
            Phase::ReadBack => "read_back",
            Phase::Saturation => "saturation",
        }
    }
}

/// Why a run stopped at a GET or at a fill of the load. `Differs` holds the first offset at which
/// the returned metadata and body differ from the key's content; the other causes returned no
/// byte, and a fill stops a run as `Refused` or `Error` alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Differs(u64),
    Miss,
    Refused,
    Error,
}

impl Cause {
    /// The failed line's `why` of the cause, with its `offset` where bytes came back.
    pub(super) fn words(self) -> (&'static str, Option<u64>) {
        match self {
            Cause::Differs(offset) => ("differs", Some(offset)),
            Cause::Miss => ("miss", None),
            Cause::Refused => ("refused", None),
            Cause::Error => ("error", None),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Op {
    Get,
    Fill,
}

/// A `get` ends as `Hit`, `Miss`, `Refused` or `Error`, and a `fill` as `Acked`, `Refused` or
/// `Error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Hit,
    Miss,
    Acked,
    Refused,
    Error,
}

/// One request or one fill: `intended_us <= attempted_us <= start_us <= end_us`. `bytes` is the
/// body size of the key's class, and `compared` the count of returned bytes compared with the
/// key's content for a hit and `None` for every other outcome. `order`, `in_flight` and
/// `engine_us` are as the module states them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) intended_us: u64,
    pub(super) start_us: u64,
    pub(super) end_us: u64,
    pub(super) op: Op,
    pub(super) key: u64,
    pub(super) bytes: u64,
    pub(super) outcome: Outcome,
    pub(super) compared: Option<u64>,
    pub(super) attempted_us: u64,
    pub(super) owner: Option<u64>,
    pub(super) order: u64,
    pub(super) in_flight: u64,
    pub(super) engine_us: Option<u64>,
}

/// A text as a line states it, JSON text between two quotes: a quote and a backslash each
/// behind a backslash, a character below U+0020 as `\u` and its four hexadecimal digits, and
/// every other character as it is.
struct Quoted<'a>(&'a str);

impl fmt::Display for Quoted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        for c in self.0.chars() {
            match c {
                '"' => f.write_str("\\\"")?,
                '\\' => f.write_str("\\\\")?,
                c if u32::from(c) < 0x20 => write!(f, "\\u{:04x}", u32::from(c))?,
                c => f.write_str(c.encode_utf8(&mut [0; 4]))?,
            }
        }
        f.write_str("\"")
    }
}

/// A count as a line states it: its digits, or `null` where there is none.
struct OrNull(Option<u64>);

impl fmt::Display for OrNull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(count) => write!(f, "{count}"),
            None => f.write_str("null"),
        }
    }
}

/// The names of a client's map as a line states them, each with its number and a comma
/// between two: the header's members and a phase line's counters of the client's own.
struct Named<'a>(&'a BTreeMap<String, u64>);

impl fmt::Display for Named<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, (name, number)) in self.0.iter().enumerate() {
            let comma = if at == 0 { "" } else { "," };
            write!(f, "{comma}{}:{number}", Quoted(name))?;
        }
        Ok(())
    }
}

/// The members a phase line holds behind its stamp, of a client's counters at that bound and
/// of the thread that turns its poll: `counters`, `handle_counters` and, each where there is
/// such a reading, [`POLL_TURNS`], the driver's count for that bound, [`POLL_CPU_US`], which
/// a runtime's thread alone has, and on a line that `closes` a phase [`POLL_LONGEST_US`]. An
/// opening line states no longest turn, whatever the client's answer holds. The six counts of
/// the port stand in the order of [`Port`]'s fields, and this is the one statement of that
/// order.
struct Counted<'a> {
    counters: &'a Counters,
    poll_turns: Option<u64>,
    closes: bool,
}

impl fmt::Display for Counted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Counted {
            counters,
            poll_turns,
            closes,
        } = *self;
        let Port {
            bw_in_allowance_exceeded,
            bw_out_allowance_exceeded,
            pps_allowance_exceeded,
            conntrack_allowance_exceeded,
            linklocal_allowance_exceeded,
            rx_missed_frames,
        } = counters.port;
        write!(
            f,
            "\"counters\":[{},{},{},{},{},{}],\"handle_counters\":{{{}}}",
            OrNull(bw_in_allowance_exceeded),
            OrNull(bw_out_allowance_exceeded),
            OrNull(pps_allowance_exceeded),
            OrNull(conntrack_allowance_exceeded),
            OrNull(linklocal_allowance_exceeded),
            OrNull(rx_missed_frames),
            Named(&counters.handle)
        )?;
        let (cpu_us, longest_us) = match counters.poll {
            Poll::Runtime(Readings {
                cpu_us, longest_us, ..
            }) => (cpu_us, longest_us.filter(|_| closes)),
            Poll::Unstated | Poll::Driver => (None, None),
        };
        let stated = [
            (POLL_TURNS, poll_turns),
            (POLL_CPU_US, cpu_us),
            (POLL_LONGEST_US, longest_us),
        ];
        for (name, reading) in stated {
            if let Some(reading) = reading {
                write!(f, ",\"{name}\":{reading}")?;
            }
        }
        Ok(())
    }
}

/// A line of the client's names as the writer forms it, ahead of its line feed. `bytes`
/// counts every byte of the line, and `kept` holds the line whole while `bytes` is at most
/// [`NAMED_LINE_MAX_BYTES`]: the piece that carries the count past the bound is counted and
/// not kept, and so is each piece behind it. `kept` takes its room once, of the bound's
/// size, so a line of any length asks the allocator for that room and for no more.
struct Line {
    kept: Vec<u8>,
    bytes: u64,
}

impl Line {
    /// The line that `form` states. Each piece of `form` reaches the line as the formatter
    /// hands it over, so no text of the whole line, of a name or of the names' list stands
    /// beside `kept`. A line takes every piece, so the write of a form into it does not fail.
    fn formed(form: fmt::Arguments<'_>) -> io::Result<Line> {
        let mut line = Line {
            kept: Vec::with_capacity(NAMED_LINE_MAX_BYTES),
            bytes: 0,
        };
        line.write_fmt(form)?;
        Ok(line)
    }

    /// Whether the line, as far as it is formed, holds at most [`NAMED_LINE_MAX_BYTES`]
    /// bytes.
    fn fits(&self) -> bool {
        self.bytes <= NAMED_LINE_MAX_BYTES as u64
    }
}

impl Write for Line {
    /// Counts `piece` whole, keeps it where the line still fits its bound, and fails for no
    /// piece.
    fn write(&mut self, piece: &[u8]) -> io::Result<usize> {
        self.bytes += piece.len() as u64;
        if self.fits() {
            self.kept.extend_from_slice(piece);
        }
        Ok(piece.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The writer counts the rows it writes, so the closing line holds the counts the rows give.
pub(super) struct Samples<W> {
    out: W,
    /// Whether the driver was built with debug assertions on, as its caller states it.
    debug_assertions: bool,
    /// The text of the header's `patches`, as the driver's caller states them.
    patches: String,
    hits: u64,
    compared_bytes: u64,
    fills: u64,
}

impl<W: Write> Samples<W> {
    pub(super) fn new(out: W, debug_assertions: bool, patches: Option<&Patches>) -> Self {
        let pair = |pair: &Option<Pair>| pair.as_ref().map_or("null".to_owned(), Pair::text);
        let patches = patches.map_or("null".to_owned(), |patches| {
            let (client, owner) = (patches.client.text(), pair(&patches.owner));
            format!("{{\"client\":{client},\"owner\":{owner}}}")
        });
        Samples {
            out,
            debug_assertions,
            patches,
            hits: 0,
            compared_bytes: 0,
            fills: 0,
        }
    }

    /// Writes `line`, the header or a phase's opening or closing line, and its line feed,
    /// where the line holds at most [`NAMED_LINE_MAX_BYTES`] bytes.
    ///
    /// # Errors
    ///
    /// A longer line, named as `what` with its length, of which no byte is written; the lines
    /// written ahead of it are flushed first, and where that flush fails its error stands in
    /// the refusal's place. A write that fails.
    fn named(&mut self, what: impl fmt::Display, line: &Line) -> io::Result<()> {
        if !line.fits() {
            // The output took every line ahead of this one and has not failed, so the run's
            // stop leaves them in it.
            self.out.flush()?;
            let long = format!(
                "{what} holds {} bytes, and a line that holds the client's names holds at \
                 most {NAMED_LINE_MAX_BYTES}",
                line.bytes
            );
            return Err(io::Error::new(io::ErrorKind::InvalidInput, long));
        }
        self.out.write_all(&line.kept)?;
        self.out.write_all(b"\n")
    }

    /// The header, with `members` as the client names them.
    ///
    /// # Errors
    ///
    /// Those of [`Samples::named`].
    pub(super) fn header(
        &mut self,
        kind: &str,
        seed: u64,
        workload_sha256: &str,
        run: &str,
        members: &BTreeMap<String, u64>,
        zero_unix_us: u64,
    ) -> io::Result<()> {
        let line = Line::formed(format_args!(
            "{{\"form\":{FORM},\"kind\":{},\"seed\":{seed},\"workload_sha256\":{},\"run\":{},\"members\":{{{}}},\"zero_unix_us\":{zero_unix_us},\"patches\":{},\"caller\":\"{CALLER}\",\"debug_assertions\":{}}}",
            Quoted(kind),
            Quoted(workload_sha256),
            Quoted(run),
            Named(members),
            self.patches,
            self.debug_assertions
        ))?;
        self.named("the header", &line)
    }

    /// The opening line of `phase`, with what the client counted ahead of the phase's begin,
    /// the count of the poll's turns there, where the driver has one, and the CPU time of the
    /// polling thread there, where the client's answer holds one.
    ///
    /// # Errors
    ///
    /// Those of [`Samples::named`].
    pub(super) fn begin(
        &mut self,
        phase: Phase,
        begin_us: u64,
        ahead: &Counters,
        poll_turns: Option<u64>,
    ) -> io::Result<()> {
        let counted = Counted {
            counters: ahead,
            poll_turns,
            closes: false,
        };
        let phase = phase.word();
        let line = Line::formed(format_args!(
            "{{\"phase\":\"{phase}\",\"begin_us\":{begin_us},{counted}}}"
        ))?;
        self.named(format_args!("the opening line of {phase}"), &line)
    }

    pub(super) fn row(&mut self, row: &Row) -> io::Result<()> {
        let op = match row.op {
            Op::Get => "get",
            Op::Fill => "fill",
        };
        let outcome = match row.outcome {
            Outcome::Hit => "hit",
            Outcome::Miss => "miss",
            Outcome::Acked => "acked",
            Outcome::Refused => "refused",
            Outcome::Error => "error",
        };
        self.hits += u64::from(row.outcome == Outcome::Hit);
        self.compared_bytes += row.compared.unwrap_or(0);
        self.fills += u64::from(row.outcome == Outcome::Acked);
        writeln!(
            self.out,
            "[{},{},{},\"{op}\",{},{},\"{outcome}\",{},{},{},{},{},{}]",
            row.intended_us,
            row.start_us,
            row.end_us,
            row.key,
            row.bytes,
            OrNull(row.compared),
            row.attempted_us,
            OrNull(row.owner),
            row.order,
            row.in_flight,
            OrNull(row.engine_us)
        )
    }

    /// The closing line of `phase`, with what the client counted behind the phase's end, the
    /// count of the poll's turns there, where the driver has one, and the CPU time of the
    /// polling thread there and its longest turn of the phase, each where the client's answer
    /// holds one.
    ///
    /// # Errors
    ///
    /// Those of [`Samples::named`].
    pub(super) fn end(
        &mut self,
        phase: Phase,
        end_us: u64,
        behind: &Counters,
        poll_turns: Option<u64>,
    ) -> io::Result<()> {
        let counted = Counted {
            counters: behind,
            poll_turns,
            closes: true,
        };
        let phase = phase.word();
        let line = Line::formed(format_args!(
            "{{\"phase\":\"{phase}\",\"end_us\":{end_us},{counted}}}"
        ))?;
        self.named(format_args!("the closing line of {phase}"), &line)
    }

    /// Writes the lines of one reading of the volume's statistics page as the client gave
    /// them, each with its line feed. The writer reads no line and holds none to a bound.
    pub(super) fn page(&mut self, lines: &[String]) -> io::Result<()> {
        lines
            .iter()
            .try_for_each(|line| writeln!(self.out, "{line}"))
    }

    /// Writes the last line of a run that closed and flushes the file.
    pub(super) fn closed(&mut self, read_back: u64) -> io::Result<()> {
        let (hits, compared, fills) = (self.hits, self.compared_bytes, self.fills);
        writeln!(
            self.out,
            "{{\"closed\":{{\"hits\":{hits},\"compared_bytes\":{compared},\"fills\":{fills},\"read_back\":{read_back}}}}}"
        )?;
        self.out.flush()
    }

    /// Hands the lines written so far to the file, for a run that ends with neither last line.
    pub(super) fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    /// Writes the last line of a run that stopped at a GET or at a fill of the load and flushes
    /// the file.
    pub(super) fn failed(&mut self, phase: Phase, key: u64, cause: Cause) -> io::Result<()> {
        let (why, offset) = cause.words();
        writeln!(
            self.out,
            "{{\"failed\":{{\"phase\":\"{}\",\"key\":{key},\"why\":\"{why}\",\"offset\":{}}}}}",
            phase.word(),
            OrNull(offset)
        )?;
        self.out.flush()
    }
}
