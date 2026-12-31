//! What a samples file of either form gives the figures and the record: one [`Request`] a row,
//! in the file's order, with the phases the file opens, each with what its two lines state of
//! the client's counters, and the mark its lines carry; and eight
//! helpers, the least and the
//! most count of requests in flight that a file's stamps leave open, the rise of a count
//! between a phase's two bounds, the text of a quotient in
//! thousandths rounded down, which a phase's mean count in flight is written as, and rounded
//! up, which the share of a phase's slot time is written as, the ends of two turns
//! ahead of a GET's first attempt, the text of a JSON object and that of a run's members.

use std::collections::BTreeSet;
use std::ops::Range;

use crate::measure::samples::Outcome;
use crate::measure::tape::quoted;
use crate::tools::measure_raw_pair::raw::Counters;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Load,
    Steady,
    Saturation,
}

impl Stage {
    /// The phases in the order a driver's file holds them.
    pub(super) const ALL: [Stage; 3] = [Stage::Load, Stage::Steady, Stage::Saturation];

    pub(super) fn word(self) -> &'static str {
        match self {
            Stage::Load => "load",
            Stage::Steady => "steady",
            Stage::Saturation => "saturation",
        }
    }
}

/// One request as the figures and the record read it. `start_us <= end_us`, both on the file's
/// sample clock.
#[derive(Clone, Copy, Debug)]
pub(super) struct Request {
    pub(super) stage: Stage,
    pub(super) fill: bool,
    /// Whether the request's key lies outside the workload file's population, so the tape
    /// plans its GET as a miss with its fill. No request of the hit gate's form is: each of its
    /// GETs is of a record the cell holds.
    pub(super) absent: bool,
    pub(super) outcome: Outcome,
    /// The index of the owner endpoint that answered, where one did. A row of the hit gate's
    /// form holds the label of the run's one routed owner, answered or not.
    pub(super) owner: Option<u64>,
    /// The body size of the object's class.
    pub(super) bytes: u64,
    /// The end less the intended send.
    pub(super) latency_us: u64,
    /// The first attempt less the intended send.
    pub(super) lag_us: u64,
    /// Where the request starts to count as in flight: a driver's row's `start_us`, and a hit
    /// gate's line's `admitted_us`.
    pub(super) start_us: u64,
    pub(super) end_us: u64,
}

impl Request {
    /// Whether the request ended as a hit or as an acknowledged fill. A latency line stands on
    /// those among them that its row expects by the tape's role.
    pub(super) fn counts(&self) -> bool {
        matches!(self.outcome, Outcome::Hit | Outcome::Acked)
    }
}

/// Which form of a samples file a run was read from, with what only that form states.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Form {
    /// A measuring driver's file, form 2, with three things its header states and the groups
    /// of page lines around its saturation.
    Driven {
        /// The name of the run that its header states as `run`. The record names it, and no
        /// figure reads it.
        name: String,
        /// Its header's word on the driver's build: whether the driver ran with debug
        /// assertions on. A run whose word is `true` is a rehearsal: the driver compares each
        /// hit's bytes as it drives and generates the content it compares with, a development
        /// build slows that work, and no figure of such a run is a figure of the kind.
        debug_assertions: bool,
        /// How the driver takes the client's decisions, as its header's `caller` states it,
        /// and `None` where the header holds no such member. The record states it as the
        /// header does, and no figure and no note reads it.
        caller: Option<String>,
        /// The group of page lines directly ahead of the saturation's opening line and the
        /// one directly behind its closing line, each `None` where the file holds none there.
        pages: Box<[Option<Group>; 2]>,
    },
    /// The file of the open-loop hit gate's client cell, with the request slots its header
    /// states. Such a run opens no phase, and each of its requests is a steady GET.
    Gate { slots: u64 },
}

/// One reading of the volume's statistics page, as a group of page lines of a driver's file
/// states it: whether the word of its `page` is `close` and not `open`, and the page's
/// counters, or the state and the reason of a reading that gave none. The stamps of a page
/// stand on the clock of the owner that read it, and `returned_us` is the time of the
/// reading's return: no time at which the device refreshed its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Group {
    pub(super) close: bool,
    pub(super) page: Result<Counters, (String, String)>,
}

/// The mark of a line from a driver's file whose writer linked no native install: its header's
/// `patches` is `null`.
pub(super) const NO_INSTALL: &str = "no_install";

/// The mark of a line from a file whose form states no digests of a patch set: the hit gate's.
pub(super) const NO_DIGESTS: &str = "no_digests";

/// The mark of a line from a driver's file whose header states no pair for the owner.
pub(super) const OWNER_UNSTATED: &str = "owner_unstated";

/// The marks. A line carries a mark as a member of its `members`, under the mark's name at the
/// whole number 1, and a line that carries no mark holds no member of a mark's name: a driver's
/// header and a `--member` word that name one are refused.
pub(super) const MARKS: [&str; 3] = [NO_INSTALL, NO_DIGESTS, OWNER_UNSTATED];

/// One phase that a driver's file opens, with its `begin_us` and `end_us`, which stands at or
/// behind the begin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Phase {
    pub(super) stage: Stage,
    pub(super) begin_us: u64,
    pub(super) end_us: u64,
    /// The greatest `in_flight` among the phase's rows, the driver's own count of the requests
    /// its client held admitted at one instant, and 0 for a phase of no row.
    pub(super) in_flight: u64,
    /// What the phase's opening and its closing line state of the client's counters, in that
    /// order: the reading ahead of the phase's begin and the one behind its end. `None` for a
    /// file of the earlier form, whose phase lines state no counters.
    pub(super) counters: Option<[Snapshot; 2]>,
    /// What the phase's two lines state of the thread that turns the client's poll.
    pub(super) poll: Polled,
}

/// What a phase's opening and its closing line state of the thread that turns the client's
/// poll. Each reading is `None` where its line states none: a reading that is missing is
/// unknown and never 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Polled {
    /// The cumulative count of the thread's turns at the opening and at the closing line.
    pub(super) turns: [Option<u64>; 2],
    /// The thread's cumulative CPU time, in microseconds, at the opening and at the closing
    /// line.
    pub(super) cpu_us: [Option<u64>; 2],
    /// The thread's longest turn of the phase, in microseconds, which a closing line alone
    /// states.
    pub(super) longest_us: Option<u64>,
}

/// The client's counter of GET retries among the counters a phase line names: the count of
/// GET retries that fell due and were queued to be sent again.
pub(super) const GET_RETRIES: &str = "fetch.get_retries";

/// What one phase line of a driver's file states of the client's counters at that bound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Snapshot {
    /// The six counts of the client's port in the line's order, the port's five allowance
    /// counts and then the receiving port's count of missed frames, each `None` where the line
    /// states `null`.
    pub(super) port: [Option<u64>; 6],
    /// The client's own counters, each under the name the line gives it, in the line's order.
    pub(super) handle: Vec<(String, u64)>,
}

impl Snapshot {
    /// The client's own counter `name`, where the line states it.
    fn named(&self, name: &str) -> Option<u64> {
        let held = self.handle.iter().find(|(held, _)| held == name);
        held.map(|(_, count)| *count)
    }
}

/// How far a count rose between a phase's two bounds: the reading behind the phase less the
/// reading ahead of it, and `None` where either reading is missing or the later one is the
/// lower, so a count that was not read is unknown and never 0. Two readings show no more: a
/// count that was reset and then passed its earlier reading ahead of the later one gives a
/// difference under its true rise.
pub(super) fn risen(ahead: Option<u64>, behind: Option<u64>) -> Option<u64> {
    behind?.checked_sub(ahead?)
}

impl Phase {
    /// How far the client's counter [`GET_RETRIES`] rose over the phase, as [`risen`] reads its
    /// two lines, and `None` for a phase whose lines state no counters or not that one.
    pub(super) fn get_retries(&self) -> Option<u64> {
        let [ahead, behind] = self.counters.as_ref()?;
        risen(ahead.named(GET_RETRIES), behind.named(GET_RETRIES))
    }
}

/// One samples file that passed its form's checks. In
/// a driver's run each request stands in a stage whose phase the file opens and ends between
/// that phase's begin and its end; the hit gate's run opens no phase and holds each request as
/// a steady GET.
#[derive(Debug)]
pub(super) struct Run {
    pub(super) form: Form,
    pub(super) seed: u64,
    /// The client's wall clock, in microseconds since the Unix epoch, where the sample clock
    /// starts: a driver's `zero_unix_us`, read in the call directly behind the reading that is
    /// that clock's 0, and for the hit gate's
    /// form its header's `started_unix_ms` times 1,000, a reading of whole milliseconds that
    /// the cell takes just behind the start of its sample clock. The product of any header's
    /// number fits the type.
    pub(super) zero_unix_us: u128,
    /// The members each line carries, in the order the run names them. A driver's file states
    /// them in its header, and its record names them as well; the hit gate's run takes them
    /// from the `--member` words, which its record leaves out.
    pub(super) members: Vec<(String, u64)>,
    /// The mark each line carries behind those members, where the file gives one: one of
    /// [`MARKS`].
    pub(super) mark: Option<&'static str>,
    /// Each phase the file opens: the three of a driver's file, none of the hit gate's.
    pub(super) phases: Vec<Phase>,
    pub(super) requests: Vec<Request>,
}

impl Run {
    /// The microseconds the requests of `stage` were in flight: each row's end less its start,
    /// summed over every row of the phase, whatever its outcome, the rows of the phase's drain
    /// among them. Over the phase's span it is the phase's mean count of requests in flight.
    /// The sum is taken in 128 bits: a file holds fewer than 2^33 rows, each of a span under
    /// 2^64 microseconds, so a thousand times the sum stands in the type as well.
    pub(super) fn flown_us(&self, stage: Stage) -> u128 {
        let rows = self.requests.iter().filter(|row| row.stage == stage);
        rows.map(|row| u128::from(row.end_us - row.start_us)).sum()
    }

    /// The microseconds the requests of `stage` that ended otherwise than as `outcome` were
    /// in flight, each row's end less its start: the part of [`Run::flown_us`] that the rows
    /// of another outcome hold, and the slot time of the phase that they held.
    pub(super) fn held_us(&self, stage: Stage, outcome: Outcome) -> u128 {
        let rows = self.requests.iter();
        let rows = rows.filter(|row| row.stage == stage && row.outcome != outcome);
        rows.map(|row| u128::from(row.end_us - row.start_us)).sum()
    }
}

/// `dividend` divided by `divisor`, rounded down to a thousandth, as a JSON number of at most
/// three decimals, and `None` where `divisor` is 0. A phase's mean count of requests in flight
/// is its microseconds in flight over its span, and the least mean a throughput line asks is
/// 19 times the concurrency over 20, a whole count of twentieths. A whole count of twentieths
/// is a whole count of thousandths, so a mean reads under that bound exactly where it stands
/// under it.
///
/// `dividend` times 1,000 stands in 128 bits: each caller gives the microseconds in flight of
/// one phase, as [`Run::flown_us`] bounds them, or 19 times a concurrency.
pub(super) fn thousandths(dividend: u128, divisor: u128) -> Option<String> {
    (dividend * 1_000).checked_div(divisor).map(decimal)
}

/// [`thousandths`] rounded up to a thousandth: the share of a phase's slot time that its
/// requests of another outcome held, their microseconds in flight over that slot time. The
/// most share a throughput line allows is a whole count of thousandths, so a share reads
/// above that bound exactly where it stands above it. `dividend` times 1,000 stands in 128
/// bits: its caller gives a part of one phase's microseconds in flight.
pub(super) fn thousandths_up(dividend: u128, divisor: u128) -> Option<String> {
    (divisor != 0).then(|| decimal((dividend * 1_000).div_ceil(divisor)))
}

/// A whole count of thousandths as a JSON number of at most three decimals.
fn decimal(thousandths: u128) -> String {
    let text = format!("{}.{:03}", thousandths / 1_000, thousandths % 1_000);
    let text = text.trim_end_matches('0');
    // One decimal stays behind the point, so a whole number reads as `1.0`.
    format!("{text}{}", if text.ends_with('.') { "0" } else { "" })
}

/// An edge of a request in the sweep of the count in flight. At one stamp the ends are applied
/// first, then the starts in the order of their admission, which is the variants' order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Edge {
    /// A request that spans time ends.
    End,
    /// The request at the place `row` of the order of admission starts; where `instant` holds
    /// it ends at the same stamp.
    Start { row: usize, instant: bool },
}

/// The largest count of requests in flight at one instant among `spans`, each a request's
/// `start_us` and `end_us` with the start at or ahead of the end, in the order in which their
/// loop admitted them, as far as the stamps and that order force it: no run that wrote
/// these rows held fewer requests at once, so the count is never above the run's own. The
/// cell admits its GETs in request order and a driver's closed loop its rows in the tape's
/// order, so the rows of either stand in the order of admission; a driver's steady loop keeps
/// a call that the client answers `busy` waiting while it admits the calls behind it, so its
/// rows stand in no such order and no reader gives them to this count: `schedule` holds each
/// of them to its own start.
/// A request that spans time is in flight from its start to the instant before its end, so a
/// request that starts where another ends takes that one's place. A request that starts and
/// ends at one stamp holds one slot at that stamp beside the requests that span it, and beside
/// each request that starts at that stamp and was admitted ahead of it: the loop admitted that
/// request first, so it was in flight as the later one started. It holds no slot beside a
/// request that starts at its stamp and was admitted behind it: the stamps leave open that it
/// ended ahead of that start. Several requests of no length at
/// one stamp may have run one behind another, so together they count as one.
pub(super) fn in_flight(spans: impl Iterator<Item = (u64, u64)>) -> u64 {
    let mut edges: Vec<(u64, Edge)> = Vec::with_capacity(spans.size_hint().0.saturating_mul(2));
    for (row, (start, end)) in spans.enumerate() {
        let instant = start == end;
        edges.push((start, Edge::Start { row, instant }));
        if !instant {
            edges.push((end, Edge::End));
        }
    }
    edges.sort_unstable();
    let (mut now, mut most) = (0i64, 0i64);
    for (_, edge) in edges {
        match edge {
            Edge::End => now -= 1,
            Edge::Start { instant: true, .. } => most = most.max(now + 1),
            Edge::Start { .. } => {
                now += 1;
                most = most.max(now);
            }
        }
    }
    most.unsigned_abs()
}

/// The most requests of `spans`, each a request's `start_us` and `end_us` with the start at or
/// ahead of the end, that the stamps
/// admit in flight at one instant, whatever the order of the rows. A request counts from its
/// start through its end, and at one stamp the starts are applied ahead of the ends, so two
/// requests that start at one stamp, a request that starts at another's end and a request of
/// no length at another's start all count as held together. A request is in flight between
/// the two readings its stamps are, so two requests whose stamps do not meet were never in
/// flight together: no run that wrote these rows held more requests at once, and where this
/// count is [`in_flight`]'s the run's own count is that one.
pub(super) fn in_flight_most(spans: impl Iterator<Item = (u64, u64)>) -> u64 {
    let mut edges: Vec<(u64, bool)> = Vec::with_capacity(spans.size_hint().0.saturating_mul(2));
    for (start, end) in spans {
        edges.extend([(start, false), (end, true)]);
    }
    edges.sort_unstable();
    let (mut now, mut most) = (0u64, 0u64);
    for (_, ends) in edges {
        if ends {
            now -= 1;
        } else {
            now += 1;
            most = most.max(now);
        }
    }
    most
}

/// Whether two of `ends` that differ stand in `due`, the instants from a GET's intended send
/// to the instant before its first attempt. `ends` holds the `end_us` of rows that stand
/// ahead of that GET in its file, each decided by a turn of a loop that runs one turn a pass.
///
/// Such a loop first tries, in each pass, every GET whose intended send has come, then runs
/// its turn and stamps every request the turn decides with one reading of its clock, taken
/// behind the turn. So two ends that differ are the ends of two turns, and the pass ahead of
/// the later turn stands at or behind the earlier end and at or ahead of the later one: it
/// first tries each GET that was due at the earlier end. A GET first tried behind both ends
/// was due at a pass that did not try it, and no run of the loop holds it.
///
/// The ends below `due.start` are dropped first, so `ends` holds no end that stands ahead of
/// the intended send of the GET asked last. A reader asks GET by GET in the file's order. In
/// a file its form takes, the intended sends do not fall in that order, so a dropped end
/// stands in no later GET's `due`; a file whose intended sends fall is refused by its
/// schedule, whatever this function answers for it.
pub(super) fn turned(ends: &mut BTreeSet<u64>, due: &Range<u64>) -> bool {
    while ends.first().is_some_and(|end| *end < due.start) {
        ends.pop_first();
    }
    ends.range(..due.end).nth(1).is_some()
}

/// The JSON object of `members`, each a name and its value's JSON text, in the order given.
pub(crate) fn object(members: impl IntoIterator<Item = (String, String)>) -> String {
    let members: Vec<String> = members
        .into_iter()
        .map(|(name, value)| format!("{}: {value}", quoted(&name)))
        .collect();
    format!("{{{}}}", members.join(", "))
}

/// The JSON object of `members`, each a name and its whole number, in the order given, as a
/// line and a driver's record carry them.
pub(super) fn numbered(members: &[(String, u64)]) -> String {
    let members = members.iter();
    object(members.map(|(name, number)| (name.clone(), number.to_string())))
}
