//! [`read`] reads a measuring driver's samples file, form 2, and refuses the whole file at the
//! first fault it detects. A fault in a line is reported with that line's number, and a file
//! that ends ahead of its closing line without one. A row that ends past its phase's
//! `end_us` is detected at the phase's closing line and reported at the row's line. In a file
//! whose phase lines state counters, a phase's count of the poll's turns is held behind the
//! file's last line, once every line stands in its form, and a fault of it is reported at the
//! phase line that holds it.
//!
//! Line 1 is `{"form":2,"kind":K,"seed":S,"workload_sha256":H,"run":RUN,"members":{NAME:NUMBER,
//! ...},"zero_unix_us":Z,"patches":P,"caller":C,"debug_assertions":B}`. The file holds
//! stamps of three clocks. Each stamp of a phase line and of a row is on the driver's sample
//! clock. The two stamps of a page line are written as the driver's client gave them, as
//! stamps of the clock of the owner that read the page: nothing in the file shows that they
//! are, and this reader takes any stamps there. `zero_unix_us` is Unix time. The sample
//! clock reads
//! 0 as the driver starts, and `zero_unix_us` is the client's wall clock read in the call
//! directly behind the reading that is that clock's 0, in microseconds since the Unix epoch:
//! the client's wall clock at its sample clock's zero, to within the gap between the two
//! readings. It places an event that is stamped on the client's wall clock among the requests.
//! It bounds no other host's clock: a reader that places another host's event bounds that
//! host's offset from the client's clock, and its drift, apart. No
//! figure reads it, and the reader holds it to a whole number alone. `RUN` is the name of the run,
//! a text, which no figure reads either: the record of `--record` names it and the members as
//! the header states them. `debug_assertions` is
//! `true` where the crate that compiles the driver was built with debug assertions on and
//! `false` where it was not, as the caller of the driver stated it. A header that holds no such
//! member is refused with the member's name: a file that does not state its driver's build
//! gives no line. From a file whose member is `true` the command prints no line, as `rows`
//! states. `caller`, a text, states how the driver takes the client's decisions: a driver
//! writes `polling`, for a loop of calls of the client's poll that neither sleeps nor waits
//! blocked between two calls, whichever thread advances the client's runtime. It is the one
//! member a header may leave out. The
//! reader holds it to a text and decides nothing on it: the record of `--record` states the
//! caller's form as the header states it, and nothing of it where the header holds no such
//! member, so a header's silence states no `polling`.
//!
//! `patches` states the patch set of the program that ran the driver, as that program's caller
//! of the driver stated it: `null` where the program linked no native install, and otherwise
//! `{"client":{"install":D,"commit":D},"owner":O}`, where `D` is 64 lowercase hexadecimal digits,
//! an `install` is `null` where the install gave no digest, and `O` is the owner's pair in the
//! client's form or `null` where the run's order stated none. A header that holds no such
//! member is refused with the member's name, and so is one in which a pair holds `null` for
//! the install's digest, one in which a pair's two digests differ and one whose owner's pair
//! differs from the client's, each with the digests it states: the lines of such a file would
//! stand on a build that its header does not vouch for. A file whose `patches` is `null` gives
//! each of its lines the mark `no_install`, and one whose owner's pair is `null` the mark
//! `owner_unstated`, as [`Driven::mark`] holds it. A header whose `members` name one of the
//! command's marks is refused, so a line holds a member of a mark's name only as its mark.
//!
//! The phases `load`, `steady` and `saturation` follow in that order, each opened by
//! `{"phase":NAME,"begin_us":N,"counters":C,"handle_counters":H,"poll_turns":T}` and closed by
//! the same line with `end_us` in the place of `begin_us`, with
//! rows `[intended_us,start_us,end_us,op,key,bytes,outcome,compared,attempted_us,owner,order,
//! in_flight,engine_us]` between the two. `C` is what the client counted of its port at that
//! bound, read outside the phase's span: an array of six members, the port's five allowance
//! counts, of inbound bandwidth, outbound bandwidth, packets a second, tracked connections and
//! link-local traffic, and then the receiving port's count of missed frames, each a whole
//! number or `null` where the client gave none. `H` is the client's own counters at that
//! bound, an object of whole numbers under the names the client gives them; a counter the
//! client does not have is absent, and the reader takes every name but the one of the count
//! of turns. `T` is that count, the first of the three readings below, which a file offered
//! for a candidate states on both lines of each of the three phases.
//! Behind `C` and `H` a phase line
//! may state three readings of the thread that turns the client's poll, each a whole number
//! read at the line's bound: `T`, the cumulative count of the thread's turns;
//! `poll_cpu_us`, its cumulative CPU time in microseconds; and, on a closing line alone,
//! `poll_longest_us`, its longest turn of the phase in microseconds. A line that has no such
//! reading states no such member, and a header whose `members` name one of the three is
//! refused, since each belongs to a phase's bound. The reader keeps the three for the record.
//! THE COUNT STANDS BESIDE THE TWO MAPS AND INSIDE NEITHER: a phase line whose `H` names the
//! member of the count is refused at that line, whether the line states a count beside the
//! maps or not, and so is a line of the read-back, which is of the same members. A
//! file whose phase lines state counters is one offered for a candidate, and the kind's rule
//! refuses a candidate's file that lacks
//! the count at either bound of a phase or whose count falls: the reader refuses the file at
//! the first line, in the file's order, that is the opening or the closing line of `load`, of
//! `steady` or of `saturation` and states no count, or is a closing line whose count stands
//! under its opening line's. Equal counts are taken, 0 is a count, and no order is held
//! between two phases. The counts are held once every line stands in its form, so a fault of
//! a line's form is named ahead of a fault of a count. THE THREAD'S TWO TIMES ARE STATED
//! WHOLE OR NOT AT ALL: in a file of which any phase line states `poll_cpu_us` or
//! `poll_longest_us`, each opening and each closing line of `load`, `steady` and `saturation`
//! states `poll_cpu_us` and each of their closing lines `poll_longest_us`, but for a phase
//! whose two lines state equal counts of turns: no turn was counted in it, so its closing
//! line states no longest turn, and one stated there is refused. A closing line's
//! `poll_cpu_us` stands at or above its opening line's, in a phase and in the read-back's pair
//! alike. A file that stands in its form is held to this
//! behind its last line and behind its counts, and is refused at the first phase line, in the
//! file's order, that
//! breaks it: the form's own refusals come first and keep their order, and a fault of a count
//! is named ahead of a fault of a time. A
//! file that states neither of the two on any line reads with both unknown.
//! Between the closing line
//! of `steady` and the opening line of `saturation` stand an opening and a closing line of the
//! word `read_back`, of the same members but that neither needs a count of turns, with no row
//! between them: the two lines bound the
//! read-back's checks and open no phase. The reader holds their stamps to the file's order,
//! the opening one at or behind the end of `steady`, the closing one at or behind the opening
//! one and the begin of `saturation` at or behind the closing one, requires no reading of the
//! polling thread of them, and keeps nothing of them:
//! it requires no count of the poll's turns of them and holds a count there to no order.
//!
//! In a file that states counters one group of page lines may stand directly ahead of the
//! opening line of `saturation`, behind the read-back's pair, and one directly behind its
//! closing line: a reading of the volume's statistics page that the driver's client gave at
//! that bound of the span, in the raw volume case's forms. A group is the three lines of a
//! reading that returned a page, `{"page":AT,"asked_us":N,"returned_us":N,"sequence":N,
//! "read":{...},"write":{...},"exceeded":{...}}`, `{"page_read_latency":[...]}` and
//! `{"page_write_latency":[...]}`, or the one line `{"page":AT,"state":WORD,"failed":REASON}`
//! of a reading that gave none, with `open` or `close` for `AT` and `unanswered`,
//! `out-of-sequence`, `unasked`, `lost` or `failed` for `WORD`. The raw pair's reader of those
//! lines reads them here as well, so a line's members stand in that form's order. A group is
//! held to its form alone: either word at either place, any sequence number and any stamps
//! are taken, and the record states what the two groups give the span. A second group at a
//! place, a group at another place or in a file of the earlier form, and a line of another
//! word, state or order are refused as every line outside the form is. A page's first line
//! with no line of its bins behind it is refused at the line that stands there, with the
//! words of `raw::bins`, and a file that ends inside a group as `the file holds no closing
//! line`, with no line number. No `MEASURE` line reads a group, and none of the command's
//! notes on its lines does: the record's `volume_page` alone states the two groups, with a
//! note of its own.
//!
//! A driver's file of the earlier form states no counters: each phase line is
//! `{"phase":NAME,"begin_us":N}` or `{"phase":NAME,"end_us":N}`, and no line of `read_back`
//! stands in it. The first phase line of a file, the opening line of `load`, decides which of
//! the two forms the file is, and every later phase line is held to that form whole: a file
//! that states counters on some of its phase lines alone, one of the earlier form that holds a
//! line of `read_back` and one that states counters and holds no such pair are each refused at
//! the first line outside its form. A file of the earlier form reads as that form: its phases
//! carry no counters, so the record's `counters` is `null` and the rise of every counter is
//! unknown. Its phase lines state no count of the poll's turns and none is asked of them: the
//! file stands for no candidate.
//!
//! The last line is `{"closed":{"hits":H,"compared_bytes":B,"fills":F,"read_back":R}}`.
//! Each line holds one JSON value and ends in a line feed, and an object's members stand in any
//! order, each once, but for a page line, whose members stand in the raw volume case's order.
//! The value starts at the line's first byte and ends directly ahead of the
//! line feed: white space between its tokens is taken, and white space around it is refused.
//! A line that holds an object, line 1 and each opening and closing line of a phase among
//! them, holds at most [`HEADER_MAX_BYTES`] bytes ahead of its line feed, since it holds the
//! names a client gives, and a row at most [`LINE_MAX_BYTES`]; a longer line is refused before
//! it is parsed.
//!
//! Held here: every stamp and count is a whole number; a GET ends as `hit`, `miss`, `refused` or
//! `error` and a fill as `acked`, `refused` or `error`; `intended_us <= attempted_us <= start_us
//! <= end_us` in every row, with `attempted_us` equal to `start_us` in `load` and `saturation`; a
//! row of `load` or of `saturation`, the two closed loops, is intended at its start, since a
//! closed loop sends a request as a slot frees and holds no schedule of its own: a row of
//! either whose `intended_us` is earlier than its `start_us` is refused by its line with the
//! phase's name, and the steady phase, an open loop, is held to no such rule; a
//! row is intended at or behind its phase's `begin_us` and ends at or ahead of its `end_us`, and
//! a phase begins at or behind the end of the one before it and ends at or behind its own begin;
//! `load` holds fills alone and `saturation` GETs alone, since a driver answers no saturation
//! miss with a fill; `compared` is a whole number in a hit and `null` in every other row; `owner`
//! is `null` or a whole number; `order` is a whole number and `in_flight` one of 1 or more, the
//! row's own request among those it counts; `engine_us` is `null` or a whole number. `order` is
//! the count of the run's calls that the client admitted ahead of the row's, and `in_flight`
//! the count of requests the client held admitted directly behind the row's admission;
//! `schedule` holds both to the file's stamps. `engine_us` is the instant of the engine's
//! admission on the sample clock as the client reported it. The reader takes it in its form
//! and keeps it for nothing: no line, no record and no refusal of a stamp reads it.
//!
//! A driver that stopped at a failed comparison writes `{"failed":{"phase":P,"key":K,"why":W,
//! "offset":N}}` as its last line, in the closing line's place: behind the opening line and the
//! rows of the phase it stopped in, or behind the opening line of `read_back`, and ahead of
//! that section's closing line. [`read`] refuses such a file at
//! that line and names the line's four members.
//!
//! Six members of a row and of a file's last line stand in the form that no `MEASURE` line
//! reads: `attempted_us`, `owner`, `order`,
//! `in_flight`, `engine_us` and the `failed` line. No `MEASURE` line reads a phase line's
//! members either: the record reads `counters` and the three readings of the polling thread,
//! the note beside a latency line reads the `fetch.get_retries` of `handle_counters`, the
//! reader holds the count of turns to the rule on a phase's two counts, and
//! nothing reads the two lines
//! of `read_back`. The record of `--record` reads three of the six,
//! `attempted_us` through its `lag_us`, `owner` through its `owners` and the steady rows'
//! `in_flight` through its steady count in flight; `schedule` holds `order` and `in_flight` to
//! the stamps; nothing reads `engine_us`; and the
//! form carries `attempted_us`, `owner` and the `failed` line for the campaign's hardware run of
//! an owner's loss under a client's
//! load. `attempted_us` is the sample clock when the driver first tried to start the request,
//! ahead of any wait for a slot; for a steady fill it is the first try of the fill behind its
//! miss, and in `load` and `saturation` it equals `start_us`. `owner` is the index of the owner
//! endpoint that answered, and `null` where none did. In the `failed` line `P` is `load`,
//! `steady`, `saturation` or `read_back`, `W` is `differs`, `miss`, `refused` or `error`, and `N`
//! is the first offset at which the returned metadata and body differ from the key's content, a
//! missing or a surplus byte counting as a difference, and `null` where no bytes came back.
//! [`read`] holds `attempted_us` to its place among the stamps, `owner` to `null` or a whole
//! number, and the `failed` line to those words of `P` and `W` with a whole number or `null` as
//! `N`; it holds no `N` to its cause.

use super::run::{
    Form, Group, MARKS, NO_INSTALL, OWNER_UNSTATED, Phase, Polled, Request, Run, Snapshot, Stage,
};
use crate::measure::reader::{self, Value};
use crate::measure::samples::{LINE_MAX_BYTES, Outcome};
use crate::measure::sha256;
use crate::tools::measure_drive::NAMED_LINE_MAX_BYTES;
use crate::tools::measure_raw_pair::raw::{self, Counters, Reading};

pub(super) const FORM: u64 = 2;

/// The header's member that states the driver's build.
const BUILD: &str = "debug_assertions";

/// The header's member that states the patch set of the program that ran the driver.
const PATCHES: &str = "patches";

/// The header's member that states how the driver takes the client's decisions, the one member
/// a header may leave out.
const CALLER: &str = "caller";

/// The word of the read-back's two lines.
const READ_BACK: &str = "read_back";

/// The member of a phase line that states the cumulative count of turns of the thread that
/// turns the client's poll, read at the line's bound.
const POLL_TURNS: &str = "poll_turns";

/// The member of a phase line that states the cumulative CPU time, in microseconds, of the
/// thread that turns the client's poll, read from that thread's clock at the line's bound.
const POLL_CPU_US: &str = "poll_cpu_us";

/// The member of a phase's closing line that states the longest turn, in microseconds, of the
/// thread that turns the client's poll among its turns counted between the phase's bounds.
const POLL_LONGEST_US: &str = "poll_longest_us";

/// The members of a phase line that state a reading of the thread that turns the client's
/// poll.
const POLLED: [&str; 3] = [POLL_TURNS, POLL_CPU_US, POLL_LONGEST_US];

/// The most bytes of a line that holds an object, ahead of its line feed: line 1, which holds
/// the run's members, and a phase's opening and closing line, which hold the client's counters.
/// It is the driver's writer's bound of those lines, so the reader refuses no such line that
/// the writer writes for its length.
pub(super) const HEADER_MAX_BYTES: usize = NAMED_LINE_MAX_BYTES;

/// One row of a phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) intended_us: u64,
    pub(super) start_us: u64,
    pub(super) end_us: u64,
    pub(super) fill: bool,
    pub(super) key: u64,
    pub(super) bytes: u64,
    pub(super) outcome: Outcome,
    pub(super) compared: Option<u64>,
    pub(super) attempted_us: u64,
    pub(super) owner: Option<u64>,
    /// The count of the run's calls that the client admitted ahead of the row's.
    pub(super) order: u64,
    /// The count of requests the client held admitted directly behind the row's admission.
    pub(super) in_flight: u64,
}

/// One closed phase. Its row `i` stands on line `line + 1 + i` of the file.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) line: usize,
    pub(super) begin_us: u64,
    pub(super) end_us: u64,
    pub(super) entries: Vec<Entry>,
    /// What the phase's opening and its closing line state of the client's counters, in that
    /// order, and `None` in a file of the earlier form, whose phase lines state none.
    pub(super) counters: Option<[Snapshot; 2]>,
    /// What the phase's two lines state of the thread that turns the client's poll.
    pub(super) poll: Polled,
}

impl Span {
    /// The greatest `in_flight` among the phase's rows, the driver's own count of the requests
    /// its client held admitted at one instant, and 0 for a phase of no row.
    pub(super) fn in_flight(&self) -> u64 {
        let stated = self.entries.iter().map(|row| row.in_flight);
        stated.max().unwrap_or(0)
    }
}

/// The counts of the closing line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Closing {
    pub(super) hits: u64,
    pub(super) compared_bytes: u64,
    pub(super) fills: u64,
    pub(super) read_back: u64,
}

/// A file [`read`] took: `spans` holds the three phases in the order of [`Stage::ALL`].
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Driven {
    pub(super) kind: String,
    pub(super) seed: u64,
    pub(super) workload_sha256: String,
    /// The header's `run`, the name of the run.
    pub(super) name: String,
    pub(super) members: Vec<(String, u64)>,
    pub(super) zero_unix_us: u64,
    /// How the driver takes the client's decisions, as the header's `caller` states it, and
    /// `None` for a header that holds no such member.
    pub(super) caller: Option<String>,
    /// Whether the driver ran with debug assertions on, as the header states.
    pub(super) debug_assertions: bool,
    /// The mark each line of the file carries: [`NO_INSTALL`] where the header's `patches` is
    /// `null`, [`OWNER_UNSTATED`] where its owner's pair is, and none where it states both pairs.
    pub(super) mark: Option<&'static str>,
    pub(super) spans: Vec<Span>,
    /// The group of page lines directly ahead of the saturation's opening line and the one
    /// directly behind its closing line, each `None` where the file holds none there.
    pub(super) pages: [Option<Group>; 2],
    pub(super) closing: Closing,
}

impl Driven {
    /// What the figures and the record read of the file, whose run name and members move into
    /// the run.
    pub(super) fn run(self, population: u64) -> Run {
        let staged = || Stage::ALL.into_iter().zip(&self.spans);
        let rows = self.spans.iter().map(|span| span.entries.len()).sum();
        let mut requests = Vec::with_capacity(rows);
        requests.extend(staged().flat_map(|(stage, span)| {
            span.entries.iter().map(move |entry| Request {
                stage,
                fill: entry.fill,
                absent: entry.key >= population,
                outcome: entry.outcome,
                owner: entry.owner,
                bytes: entry.bytes,
                latency_us: entry.end_us - entry.intended_us,
                lag_us: entry.attempted_us - entry.intended_us,
                start_us: entry.start_us,
                end_us: entry.end_us,
            })
        }));
        let phases = Stage::ALL.into_iter().zip(self.spans);
        let phases = phases.map(|(stage, span)| Phase {
            stage,
            begin_us: span.begin_us,
            end_us: span.end_us,
            in_flight: span.in_flight(),
            counters: span.counters,
            poll: span.poll,
        });
        let phases = phases.collect();
        Run {
            form: Form::Driven {
                name: self.name,
                debug_assertions: self.debug_assertions,
                caller: self.caller,
                pages: Box::new(self.pages),
            },
            seed: self.seed,
            zero_unix_us: u128::from(self.zero_unix_us),
            members: self.members,
            mark: self.mark,
            phases,
            requests,
        }
    }
}

/// # Errors
///
/// The first fault detected, as `line N: <what>`: each line's own form as the line is read, and a
/// row's end against its phase's `end_us` at the phase's closing line. A row of `load` or of
/// `saturation` whose intended send is earlier than its start is named as that, with its
/// phase. A phase line whose `handle_counters` name the count of the poll's turns is named
/// as that, a line of the read-back among them. A header that holds no
/// member `debug_assertions` or no member `patches` is named as that, and one whose `patches`
/// state no build that vouches for its lines with the digests they state. `the file holds no
/// closing
/// line` for a file that ends ahead of it. Behind those, for a file whose every line stands in
/// the form and whose phase lines state counters, what [`turned`] refuses: a phase's opening
/// or closing line that states no count of
/// the poll's turns and a closing line whose count stands under its opening line's, each with
/// its line and its phase. Behind those, for a file that stands in its form,
/// the refusal of [`timed`].
pub(super) fn read(bytes: &[u8]) -> Result<Driven, String> {
    let mut lines = bytes.split_inclusive(|&byte| byte == b'\n').enumerate();
    let header = lines.next().map(|(_, line)| value(line, 1)).transpose()?;
    let header = header.as_ref().map_or(Err(NO_HEADER.to_owned()), headed);
    let mut driven = header.map_err(|what| format!("line 1: {what}"))?;
    let mut open: Option<Span> = None;
    let mut closing = None;
    // Whether the load's opening line states the client's counters, which every phase line of
    // the file then does; whether the read-back's pair has closed; and the end of the last
    // section that closed.
    let (mut counted, mut read_back, mut closed_us) = (None::<bool>, false, 0);
    // What each of the three phases' two lines state of the poll's turns, in the file's order,
    // and the line and the count of the opening line read last.
    let (mut turns, mut opening) = (Vec::with_capacity(Stage::ALL.len()), (0, None));
    // The phase lines that state counters, in the file's order, for [`timed`].
    let mut edges: Vec<Edge> = Vec::new();
    while let Some((at, line)) = lines.next() {
        let number = at + 1;
        let refuse = |what: &str| format!("line {number}: {what}");
        if closing.is_some() {
            return Err(refuse("stands behind the closing line"));
        }
        // The section that stands open or is due next: the read-back's pair behind the steady
        // phase of a file that states counters, and otherwise the next of the three phases.
        let phases = driven.spans.len();
        let section = match counted == Some(true) && phases == 2 && !read_back {
            true => Some((READ_BACK, None)),
            false => Stage::ALL
                .get(phases)
                .map(|stage| (stage.word(), Some(*stage))),
        };
        let value = value(line, number)?;
        // Where a group of page lines may stand at this line, in a file that states counters:
        // behind the read-back's pair, ahead of the saturation's opening line, and behind the
        // saturation's closing line, once at each.
        let place = match (counted, &open, phases) {
            (Some(true), None, 2) if read_back => Some(0),
            (Some(true), None, 3) => Some(1),
            _ => None,
        };
        if let Some(place) = place.filter(|place| driven.pages[*place].is_none())
            && let Some(group) = grouped(&value, &mut lines)?
        {
            driven.pages[place] = Some(group);
            continue;
        }
        match value {
            Value::Array(items) => {
                let (Some(span), Some((word, stage))) = (open.as_mut(), section) else {
                    return Err(refuse("holds a row outside a phase"));
                };
                let Some(stage) = stage else {
                    return Err(refuse("is a row between the read-back's two lines"));
                };
                let row = entry(&items, stage).filter(|row| row.intended_us >= span.begin_us);
                let row =
                    row.ok_or_else(|| refuse(&format!("is no row of the phase {word} in form 2")))?;
                if stage != Stage::Steady && row.intended_us < row.start_us {
                    return Err(refuse(&format!(
                        "is a row of the closed phase {word} whose intended send is earlier \
                         than its start"
                    )));
                }
                span.entries.push(row);
            }
            Value::Object(members) => match &members[..] {
                [(name, Value::Object(counts))] if name == "closed" => {
                    if open.is_some() || section.is_some() {
                        return Err(refuse("closes a file ahead of its third phase's end"));
                    }
                    let counts = closed(counts);
                    closing = Some(counts.ok_or_else(|| refuse("is no closing line of form 2"))?);
                }
                [(name, Value::Object(stop))] if name == "failed" => {
                    let stopped = failed(stop);
                    return Err(refuse(
                        stopped.as_deref().unwrap_or("is no failed line of form 2"),
                    ));
                }
                _ => {
                    let edge =
                        |key| section.and_then(|(word, _)| edge(&members, word, key, counted));
                    let (begins, ends) = (edge("begin_us"), edge("end_us"));
                    // The count of the poll's turns stands beside the two maps of a phase line
                    // and inside neither, whether the line states it beside them or not.
                    let bounds = begins.iter().chain(&ends);
                    let mut names = bounds
                        .filter_map(|(_, held)| held.as_ref())
                        .flat_map(|(counters, _)| &counters.handle);
                    if names.any(|(name, _)| name == POLL_TURNS) {
                        return Err(refuse(INSIDE));
                    }
                    // Whether the line bounds a phase of rows, whose lines alone have to state
                    // the thread's two times.
                    let rows = matches!(section, Some((_, Some(_))));
                    match (begins, ends, open.take()) {
                        (Some((begin_us, ahead)), None, None) => {
                            if begin_us < closed_us {
                                return Err(refuse("begins before the end of the phase before it"));
                            }
                            counted = Some(ahead.is_some());
                            let (ahead, polled) = ahead.unzip();
                            let Thread {
                                turns: stated,
                                cpu_us,
                                ..
                            } = polled.unwrap_or_default();
                            opening = (number, stated);
                            edges.extend(polled.map(|polled| Edge {
                                line: number,
                                rows,
                                closes: false,
                                polled,
                            }));
                            open = Some(Span {
                                line: number,
                                begin_us,
                                end_us: begin_us,
                                entries: Vec::new(),
                                counters: ahead.map(|ahead| [ahead, Snapshot::default()]),
                                poll: Polled {
                                    turns: [stated, None],
                                    cpu_us: [cpu_us, None],
                                    longest_us: None,
                                },
                            });
                        }
                        (None, Some((end_us, behind)), Some(mut span)) => {
                            let late = |row: &Entry| row.end_us > end_us;
                            if let Some(at) = span.entries.iter().position(late) {
                                let line = span.line + 1 + at;
                                return Err(format!("line {line}: ends after its phase's end_us"));
                            }
                            if end_us < span.begin_us {
                                return Err(refuse("closes its phase before its begin_us"));
                            }
                            (span.end_us, closed_us) = (end_us, end_us);
                            // The count of the poll's turns that the line states.
                            let stated = behind.as_ref().and_then(|(_, polled)| polled.turns);
                            if let (Some(counters), Some((behind, polled))) =
                                (&mut span.counters, behind)
                            {
                                counters[1] = behind;
                                span.poll.turns[1] = stated;
                                span.poll.cpu_us[1] = polled.cpu_us;
                                span.poll.longest_us = polled.longest_us;
                                edges.push(Edge {
                                    line: number,
                                    rows,
                                    closes: true,
                                    polled,
                                });
                            }
                            // The count of the poll's turns is held for the three phases of a
                            // file whose phase lines state counters: the earlier form states
                            // none and stands for no candidate.
                            if counted == Some(true)
                                && let Some((word, Some(_))) = section
                            {
                                turns.push(Turns {
                                    word,
                                    opens: opening,
                                    closes: (number, stated),
                                });
                            }
                            // The read-back's pair bounds no phase of rows and is kept for
                            // nothing behind its form and its stamps.
                            match section {
                                Some((_, None)) => read_back = true,
                                _ => driven.spans.push(span),
                            }
                        }
                        _ => return Err(refuse("is no phase line the file's order admits")),
                    }
                }
            },
            _ => return Err(refuse("is no row and no line of form 2")),
        }
    }
    driven.closing = closing.ok_or("the file holds no closing line")?;
    turned(&turns)?;
    timed(&edges)?;
    Ok(driven)
}

/// What the two lines of one phase state of the poll's turns: the phase's word, and for its
/// opening and for its closing line the line's number and its count, `None` where the line
/// states none.
struct Turns {
    word: &'static str,
    opens: (usize, Option<u64>),
    closes: (usize, Option<u64>),
}

/// Holds the phases of a file that stands in its form and states counters to the kind's rule
/// on a candidate's
/// count of the poll's turns: each opening and each closing line states the count, and the
/// count does not fall from a phase's opening line to its closing line. Equal counts are
/// taken, and no order is held between two phases.
///
/// # Errors
///
/// The first fault in the file's order, as `line N: <what>` with the phase's name: an opening
/// line that states no count, a closing line that states none, and a closing line whose count
/// stands under its opening line's, with both counts.
fn turned(phases: &[Turns]) -> Result<(), String> {
    for phase in phases {
        let (word, (opening, ahead), (closing, behind)) = (phase.word, phase.opens, phase.closes);
        let Some(ahead) = ahead else {
            return Err(format!(
                "line {opening}: is the opening line of the phase {word} and states no {POLL_TURNS}"
            ));
        };
        let Some(behind) = behind else {
            return Err(format!(
                "line {closing}: is the closing line of the phase {word} and states no {POLL_TURNS}"
            ));
        };
        if behind < ahead {
            return Err(format!(
                "line {closing}: is the closing line of the phase {word} whose {POLL_TURNS}, \
                 {behind}, stands under the {ahead} of its opening line"
            ));
        }
    }
    Ok(())
}

/// What one phase line states of the thread that turns the client's poll, each reading
/// `None` where the line states none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Thread {
    /// The cumulative count of the thread's turns, the line's [`POLL_TURNS`].
    turns: Option<u64>,
    /// The thread's cumulative CPU time in microseconds, the line's [`POLL_CPU_US`].
    cpu_us: Option<u64>,
    /// The thread's longest turn of the phase in microseconds, the line's
    /// [`POLL_LONGEST_US`], which a closing line alone states.
    longest_us: Option<u64>,
}

/// One phase line that states counters: its number in the file, whether it bounds a phase of
/// rows, as the read-back's two lines do not, whether it closes its section, and the readings
/// of the polling thread that it states.
struct Edge {
    line: usize,
    rows: bool,
    closes: bool,
    polled: Thread,
}

/// THE THREAD'S TWO TIMES ARE STATED WHOLE OR NOT AT ALL: holds `edges`, the phase lines of a
/// file that stands in its form, in the file's order, to the two times of the polling thread.
/// Where any of them states [`POLL_CPU_US`] or [`POLL_LONGEST_US`], each line of a phase of
/// rows states the first and each closing line of one the second, but for a phase whose two
/// lines state equal counts of turns, which counted no turn and states no longest turn. Where
/// a section's two lines both state [`POLL_CPU_US`], the closing line's stands at or above the
/// opening line's.
///
/// # Errors
///
/// The first line, in the file's order, that lacks a reading it has to state, which the
/// refusal names; that states a longest turn of a phase in which no turn was counted; or
/// that states a CPU time under its opening line's.
fn timed(edges: &[Edge]) -> Result<(), String> {
    let times = |edge: &Edge| edge.polled.cpu_us.is_some() || edge.polled.longest_us.is_some();
    if !edges.iter().any(times) {
        return Ok(());
    }
    let (mut opened_turns, mut opened_us) = (None, None);
    for edge in edges {
        let Thread {
            turns,
            cpu_us,
            longest_us,
        } = edge.polled;
        // A phase whose two lines state equal counts counted no turn. A count that is missing
        // or that fell proves no such phase.
        let empty = edge.closes && turns.is_some() && turns == opened_turns;
        let lacks = match (cpu_us, longest_us) {
            (None, _) => Some(POLL_CPU_US),
            (Some(_), None) if edge.closes && !empty => Some(POLL_LONGEST_US),
            _ => None,
        };
        if edge.rows
            && let Some(name) = lacks
        {
            return Err(format!(
                "line {}: states no {name} in a file whose phase lines state the polling \
                 thread's times",
                edge.line
            ));
        }
        if empty && longest_us.is_some() {
            return Err(format!(
                "line {}: states a {POLL_LONGEST_US} of a phase in which its lines count no turn",
                edge.line
            ));
        }
        if let (true, Some(opened_us), Some(cpu_us)) = (edge.closes, opened_us, cpu_us)
            && cpu_us < opened_us
        {
            return Err(format!(
                "line {}: states a {POLL_CPU_US} under its opening line's",
                edge.line
            ));
        }
        opened_us = cpu_us.filter(|_| !edge.closes);
        opened_turns = turns.filter(|_| !edge.closes);
    }
    Ok(())
}

/// The group of page lines that `first` opens, with its two lines of bins taken from `lines`
/// where it states a page, or `None` where `first` is no first line of a group: a line of
/// another form than a reading's first line, as [`raw::reading`] takes one, a word of `page`
/// other than `open` and `close`, and a reading that gave no page with no `state` or with one
/// outside [`raw::STATES`].
///
/// # Errors
///
/// A page's first line with no line of its bins behind it is refused at the line that stands
/// there: `line N:` with the words of [`raw::bins`], or with that line's own fault where
/// [`value`] refuses it. A file that ends inside a group, behind a page's first line or
/// behind its first line of bins, is refused as `the file holds no closing line`, with no
/// line number.
fn grouped<'b>(
    first: &Value,
    lines: &mut impl Iterator<Item = (usize, &'b [u8])>,
) -> Result<Option<Group>, String> {
    let Some((word, reading)) = raw::reading(first) else {
        return Ok(None);
    };
    let close = match word {
        "open" => false,
        "close" => true,
        _ => return Ok(None),
    };
    let page = match reading {
        Reading::Failed {
            state: Some(state),
            reason,
        } if raw::STATES.contains(&state.as_str()) => Err((state, reason)),
        Reading::Failed { .. } => return Ok(None),
        Reading::Returned(page) => {
            let mut bins = |name: &str| {
                let (at, line) = lines.next().ok_or("the file holds no closing line")?;
                let value = value(line, at + 1)?;
                raw::bins(Some(&value), name).map_err(|what| format!("line {}: {what}", at + 1))
            };
            let read_latency = bins("page_read_latency")?;
            let write_latency = bins("page_write_latency")?;
            Ok(Counters {
                read_latency,
                write_latency,
                ..page
            })
        }
    };
    Ok(Some(Group { close, page }))
}

fn value(line: &[u8], number: usize) -> Result<Value, String> {
    let refuse = |what: String| format!("line {number}: {what}");
    let body = line.strip_suffix(b"\n");
    let body = body.ok_or_else(|| refuse("ends with no line feed".to_owned()))?;
    // A line that opens an object holds a client's names and is few in a file; a row is one of
    // many and holds numbers alone.
    let limit = match body.first() {
        Some(b'{') => HEADER_MAX_BYTES,
        _ if number == 1 => HEADER_MAX_BYTES,
        _ => LINE_MAX_BYTES,
    };
    if body.len() > limit {
        return Err(refuse(format!("is longer than {limit} bytes")));
    }
    if body.trim_ascii() != body {
        return Err(refuse("holds white space around its value".to_owned()));
    }
    reader::parse(body).map_err(|fault| refuse(fault.to_string()))
}

/// The values of `keys` where `members` holds exactly those keys.
fn fields<'v, const N: usize>(
    members: &'v [(String, Value)],
    keys: [&str; N],
) -> Option<[&'v Value; N]> {
    found(members, keys).filter(|_| members.len() == N)
}

/// The values of `keys` where `members` holds each of them, beside whatever else it holds.
fn found<'v, const N: usize>(
    members: &'v [(String, Value)],
    keys: [&str; N],
) -> Option<[&'v Value; N]> {
    let mut found: [&'v Value; N] = [&Value::Null; N];
    for (slot, key) in found.iter_mut().zip(keys) {
        *slot = &members.iter().find(|(name, _)| name == key)?.1;
    }
    Some(found)
}

fn integer(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(value) => Some(*value),
        _ => None,
    }
}

fn text(value: &Value) -> Option<&str> {
    match value {
        Value::Text(text) => Some(text),
        _ => None,
    }
}

/// The refusal of a first line that is no header of the form.
const NO_HEADER: &str = "is no header of form 2";

/// The refusal of a header that holds no member [`BUILD`], whatever else it holds. The member
/// tells a rehearsal on a development build from a run of the kind, so a file without it
/// gives no line, and the refusal names the member.
const NO_BUILD: &str = "is a header that holds no member debug_assertions";

/// The refusal of a header that holds the member [`BUILD`] and no member [`PATCHES`]. The
/// member tells which build of the client and of the owner the file's lines stand on, so a
/// file without it gives no line, and the refusal names the member.
const NO_PATCHES: &str = "is a header that holds no member patches";

/// The refusal of a phase line whose `handle_counters` name [`POLL_TURNS`]. The kind's rule
/// puts the count of the poll's turns beside the line's two maps and inside neither, so a
/// file with the name inside the client's own counters gives no line, whether the line
/// states a count beside the maps or not.
const INSIDE: &str = "is a phase line whose handle_counters name poll_turns, a count that stands beside \
                      counters and handle_counters and inside neither";

/// The file a header opens, with no phase read yet.
///
/// # Errors
///
/// [`NO_BUILD`] for an object that holds no member [`BUILD`], then [`NO_PATCHES`] for one that
/// holds no member [`PATCHES`]; [`NO_HEADER`] for every other value outside the form; the
/// refusal of [`patched`]; a sentence that names the first of the header's `members`
/// whose name is one of [`MARKS`]; and one that names the first of [`POLLED`] that the header's
/// `members` hold.
fn headed(value: &Value) -> Result<Driven, String> {
    let Value::Object(members) = value else {
        return Err(NO_HEADER.to_owned());
    };
    let held = |key: &str| members.iter().find(|(name, _)| name == key);
    if held(BUILD).is_none() {
        return Err(NO_BUILD.to_owned());
    }
    let (_, patches) = held(PATCHES).ok_or(NO_PATCHES)?;
    let mut driven = formed(members).ok_or(NO_HEADER)?;
    driven.mark = patched(patches)?;
    let marks = |(name, _): &&(String, u64)| MARKS.contains(&name.as_str());
    if let Some((name, _)) = driven.members.iter().find(marks) {
        return Err(format!(
            "is a header whose members name {name}, a mark of this command"
        ));
    }
    if let Some(name) = POLLED.into_iter().find(|polled| {
        let named = |(name, _): &(String, u64)| name == polled;
        driven.members.iter().any(named)
    }) {
        return Err(format!(
            "is a header whose members name {name}, a member of a phase line"
        ));
    }
    Ok(driven)
}

/// The install's digest of a pair of the header's `patches`, where the pair states one, and
/// its commit's digest; `None` for a value outside the pair's form.
fn pair(value: &Value) -> Option<(Option<&str>, &str)> {
    let Value::Object(members) = value else {
        return None;
    };
    let [install, commit] = fields(members, ["install", "commit"])?;
    let digest = |value| text(value).filter(|digest| sha256::is_hex(digest));
    let install = match install {
        Value::Null => None,
        install => Some(digest(install)?),
    };
    Some((install, digest(commit)?))
}

/// The mark that the header's `patches` give each line of the file: [`NO_INSTALL`] for `null`,
/// [`OWNER_UNSTATED`] for an owner's pair of `null`, and none where the client's and the
/// owner's pair each hold one digest twice and the two pairs are equal.
///
/// # Errors
///
/// [`NO_HEADER`] for a value that is neither `null` nor an object of `client` and `owner`.
/// Then the client's pair and, where the header states one, the owner's, each in turn:
/// [`NO_HEADER`] for a pair outside its form, then, with the digests the pair states, a pair
/// that holds `null` for the install's digest and a pair whose two digests differ. Last an
/// owner's pair that differs from the client's, with both digests.
fn patched(value: &Value) -> Result<Option<&'static str>, String> {
    let members = match value {
        Value::Null => return Ok(Some(NO_INSTALL)),
        Value::Object(members) => members,
        _ => return Err(NO_HEADER.to_owned()),
    };
    let [client, owner] = fields(members, ["client", "owner"]).ok_or(NO_HEADER)?;
    // The one digest of a pair that states it for the install and for the commit alike.
    let digest = |whose: &str, value: &Value| match pair(value).ok_or(NO_HEADER)? {
        (Some(install), commit) if install == commit => Ok(commit.to_owned()),
        (Some(install), commit) => Err(format!(
            "is a header whose patches state two digests that differ in the {whose}'s pair, \
             the install's {install} and the commit's {commit}"
        )),
        (None, commit) => Err(format!(
            "is a header whose patches state null for the install's digest in the {whose}'s \
             pair, beside the commit's {commit}"
        )),
    };
    let client = digest("client", client)?;
    if *owner == Value::Null {
        return Ok(Some(OWNER_UNSTATED));
    }
    let owner = digest("owner", owner)?;
    if owner != client {
        return Err(format!(
            "is a header whose patches state another pair for the owner than for the client, \
             {owner} and {client}"
        ));
    }
    Ok(None)
}

/// The file of a header's `members`, or `None` where they are not the form's: the nine members
/// every header holds, each in its form, and beside them [`CALLER`] alone, as a text. The file
/// holds no mark: [`patched`] reads the member [`PATCHES`], which is held here to its place alone.
fn formed(members: &[(String, Value)]) -> Option<Driven> {
    let keys = [
        "form",
        "kind",
        "seed",
        "workload_sha256",
        "run",
        "members",
        "zero_unix_us",
        PATCHES,
        BUILD,
    ];
    let [form, kind, seed, digest, run, named, zero, _, built] = found(members, keys)?;
    let caller = members.iter().find(|(name, _)| name == CALLER);
    let caller = match caller {
        Some((_, caller)) => Some(text(caller)?.to_owned()),
        None => None,
    };
    if members.len() != keys.len() + usize::from(caller.is_some()) {
        return None;
    }
    let Value::Object(named) = named else {
        return None;
    };
    let Value::Bool(debug_assertions) = built else {
        return None;
    };
    let named = named.iter();
    let named = named.map(|(name, number)| Some((name.clone(), integer(number)?)));
    let digest = text(digest).filter(|digest| sha256::is_hex(digest))?;
    (integer(form) == Some(FORM)).then_some(())?;
    Some(Driven {
        kind: text(kind)?.to_owned(),
        seed: integer(seed)?,
        workload_sha256: digest.to_owned(),
        name: text(run)?.to_owned(),
        members: named.collect::<Option<_>>()?,
        zero_unix_us: integer(zero)?,
        caller,
        debug_assertions: *debug_assertions,
        mark: None,
        spans: Vec::new(),
        pages: [None, None],
        closing: Closing::default(),
    })
}

/// What a phase line that states counters holds behind its stamp: the client's counters at
/// that bound, and the readings of the polling thread that the line states.
type Counted = (Snapshot, Thread);

/// The stamp of the phase line of the section `word` under `key` and, where the line states
/// counters, the client's counters at that bound with the readings of the polling thread
/// that the line states beside them. A line of the earlier form is
/// `{"phase":WORD,KEY:N}`, and a line that states counters holds the members `counters` and
/// `handle_counters` beside those two and, beside the four, each of [`POLLED`] or not, a
/// whole number, and no other member; an opening line states no [`POLL_LONGEST_US`]. A file
/// offered for a candidate states the count of the poll's turns on each opening and closing
/// line of a phase, which [`turned`] holds once every line stands in its form: a line
/// without the count is a phase line here.
/// `counted` is whether the file's phase lines state
/// counters, as its first one decided, and `None` for that first line, which either form
/// takes: every later line holds the same members as the first or is no phase line.
fn edge(
    members: &[(String, Value)],
    word: &str,
    key: &str,
    counted: Option<bool>,
) -> Option<(u64, Option<Counted>)> {
    let named =
        |phase: &Value, stamp: &Value| (text(phase) == Some(word)).then(|| integer(stamp))?;
    if counted != Some(true)
        && let Some([phase, stamp]) = fields(members, ["phase", key])
    {
        return Some((named(phase, stamp)?, None));
    }
    if counted == Some(false) {
        return None;
    }
    let keys = ["phase", key, "counters", "handle_counters"];
    let [phase, stamp, port, handle] = found(members, keys)?;
    // The reading that the line states under `name`, a whole number, and none where it holds
    // no such member.
    let reading = |name: &str| match members.iter().find(|(held, _)| held == name) {
        Some((_, value)) => integer(value).map(Some),
        None => Some(None),
    };
    let polled = Thread {
        turns: reading(POLL_TURNS)?,
        cpu_us: reading(POLL_CPU_US)?,
        longest_us: reading(POLL_LONGEST_US)?,
    };
    let stated = [polled.turns, polled.cpu_us, polled.longest_us];
    let stated = keys.len() + stated.iter().flatten().count();
    if members.len() != stated || (key == "begin_us" && polled.longest_us.is_some()) {
        return None;
    }
    Some((
        named(phase, stamp)?,
        Some((snapshot(port, handle)?, polled)),
    ))
}

/// A whole number, or `None` for `null`; `None` for every other value.
fn optional(value: &Value) -> Option<Option<u64>> {
    match value {
        Value::Null => Some(None),
        value => integer(value).map(Some),
    }
}

/// The client's counters that a phase line states: `counters`, six counts of its port, each a
/// whole number or `null`, and `handle_counters`, an object of names and whole numbers.
fn snapshot(port: &Value, handle: &Value) -> Option<Snapshot> {
    let (Value::Array(port), Value::Object(handle)) = (port, handle) else {
        return None;
    };
    let port: Option<Vec<Option<u64>>> = port.iter().map(optional).collect();
    let handle = handle.iter();
    let handle = handle.map(|(name, count)| Some((name.clone(), integer(count)?)));
    Some(Snapshot {
        port: port?.try_into().ok()?,
        handle: handle.collect::<Option<_>>()?,
    })
}

/// A row of `stage`, or `None` for items the module's rules of a row refuse.
fn entry(items: &[Value], stage: Stage) -> Option<Entry> {
    let [
        intended,
        start,
        end,
        op,
        key,
        bytes,
        outcome,
        compared,
        attempted,
        owner,
        order,
        in_flight,
        engine,
    ] = items
    else {
        return None;
    };
    let fill = match text(op)? {
        "get" => false,
        "fill" => true,
        _ => return None,
    };
    let outcome = match (fill, text(outcome)?) {
        (false, "hit") => Outcome::Hit,
        (false, "miss") => Outcome::Miss,
        (true, "acked") => Outcome::Acked,
        (_, "refused") => Outcome::Refused,
        (_, "error") => Outcome::Error,
        _ => return None,
    };
    let row = Entry {
        intended_us: integer(intended)?,
        start_us: integer(start)?,
        end_us: integer(end)?,
        fill,
        key: integer(key)?,
        bytes: integer(bytes)?,
        outcome,
        compared: optional(compared)?,
        attempted_us: integer(attempted)?,
        owner: optional(owner)?,
        order: integer(order)?,
        in_flight: integer(in_flight)?,
    };
    // The engine's admission is held to its form and kept for nothing.
    optional(engine)?;
    let ordered = row.intended_us <= row.attempted_us
        && row.attempted_us <= row.start_us
        && row.start_us <= row.end_us;
    let at_once = stage == Stage::Steady || row.attempted_us == row.start_us;
    let op_fits = match stage {
        Stage::Load => fill,
        Stage::Steady => true,
        Stage::Saturation => !fill,
    };
    let compared_fits = row.compared.is_some() == (outcome == Outcome::Hit);
    let counted = row.in_flight >= 1;
    (ordered && at_once && op_fits && compared_fits && counted).then_some(row)
}

fn closed(members: &[(String, Value)]) -> Option<Closing> {
    let keys = ["hits", "compared_bytes", "fills", "read_back"];
    let [hits, compared, fills, read_back] = fields(members, keys)?;
    Some(Closing {
        hits: integer(hits)?,
        compared_bytes: integer(compared)?,
        fills: integer(fills)?,
        read_back: integer(read_back)?,
    })
}

/// The refusal of a `failed` line: its phase, key, cause and offset.
fn failed(members: &[(String, Value)]) -> Option<String> {
    let [phase, key, why, offset] = fields(members, ["phase", "key", "why", "offset"])?;
    let phases = ["load", "steady", "saturation", "read_back"];
    let phase = text(phase).filter(|phase| phases.contains(phase))?;
    let causes = ["differs", "miss", "refused", "error"];
    let why = text(why).filter(|why| causes.contains(why))?;
    let offset = match offset {
        Value::Null => "null".to_owned(),
        offset => integer(offset)?.to_string(),
    };
    let key = integer(key)?;
    Some(format!(
        "the driver stopped in the phase {phase} at key {key}: {why}, offset {offset}"
    ))
}

#[cfg(test)]
#[path = "driven_tests.rs"]
mod tests;
