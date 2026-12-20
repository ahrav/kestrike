//! [`Opened::open`] reads a raw samples file's header and [`Opened::read`] its parts, and each refuses the
//! file at the first line that differs from the workload, from the tape of its seed or from the file's form.
//!
//! Line 1 is `{"raw":WHICH,"kind":K,"seed":S,"workload_sha256":H,"built_from":C,"facts":{...}}`. Five parts follow
//! in the order of [`Which::parts`], or the first three of them in the one file the arms below name, each opened
//! by `{"part":NAME,"depth":D,"begin_us":N}` and closed by
//! `{"part":NAME,"end_us":N}` around its rows `[intended_us,start_us,end_us,op,class,outcome]`. Every line holds
//! at most [`LINE_MAX_BYTES`] bytes ahead of its line feed, and a part at most `bounds::COUNT_MAX` rows. A rate
//! part holds fewer rows than [`storage`] gives for its raw case: a raw case ends a rate part that filled the
//! storage of its rows with no line of the part
//! written. A line is one JSON value with no white space around it, and an object's members stand in the order
//! above, as the raw cases write them. A rate part of the wire's file holds one member more behind the stamp of
//! each of its two lines, `"counters":{"client":C,"owner":C}`: the allowance counters of both hosts' dataplane
//! ports as the raw wire case read them ahead of the part's begin and behind its end, each port's
//! [`COUNTERS`] counts as an array in the order of [`COUNTER_NAMES`], or `null` where the port's read gave
//! none or the responder's answer did not arrive. The reader refuses a wire's rate part whose line lacks the
//! member, and takes the member on no other line.
//!
//! What an accepted file holds:
//!
//! - The header names the workload's kind and digest, one of its seeds and a commit of 40 lowercase hexadecimal
//!   digits, and its `facts` follow the ceiling run's derivation: the volume's block is a power of two from 512
//!   to 4,096 bytes, its largest transfer a multiple of 4,096 bytes up to 256 KiB, and its `large_commands` the
//!   commands of the longest object at that block and transfer; the wire's `data_datagrams` are each class's
//!   `ceil((body + metadata) / 8192)`. No volume's file is one of a workload whose `raw_flush` is true or whose
//!   span is above [`SPAN_GIB_MAX`] GiB: the raw volume case refuses either plan. The `facts` end with
//!   `"plan_sha256"` and `"tape_sha256"`, each 64 lowercase
//!   hexadecimal digits: a raw case writes there the SHA-256 of the bytes of the plan file it ran by and of the
//!   tape file it read. The reader holds the first to the SHA-256 of the plan `plan::text` prints for the
//!   workload, so a file that was run by another plan is refused, and [`Opened::read`] holds the second to the
//!   SHA-256 of the tape its schedule was built from, so a file that was run by a tape of other keys is refused:
//!   on the volume a key sets the device offset of its read, and no row carries the key. No file is one of a
//!   workload with an object longer than its raw case takes: more than
//!   [`STRIPE_DATAGRAMS`] DATA datagrams on the wire, or more than [`COMMANDS_MAX`] commands at the volume's
//!   stated block and transfer. No volume's file is one of a workload whose `concurrency` objects of the
//!   longest class take, at that block and transfer, more commands than [`queue`] of that `concurrency`: the
//!   raw volume case asks its driver for that queue, the driver grants it or a shorter one, and the case refuses
//!   a plan whose objects in flight take more commands than the granted queue holds. That the span fits the
//!   device and that the granted queue holds the objects stays the case's rule: the header names neither the
//!   device's bytes nor the queue that the driver granted.
//! - A volume's header states its run's arm between `large_commands` and the two digests, as the raw volume
//!   case writes it, and a header that states neither member is the default run's. `"held_read_offset_bytes"`
//!   is the byte at the end of the workload's span: the run held one read of one block there in flight
//!   through its open part. Its file holds one line behind the open part's closing line,
//!   `{"held_read":{"ok":N,"error":N}}`, the held reads by outcome, one or more: they are counted apart from
//!   the rows and are held to no row's rule, and the open part's rows are held to the whole queue, of which
//!   the held read took one entry: that the longest object left the read an entry stays the case's rule.
//!   `"reads_only":true`, behind the held read's member where both
//!   stand, is a run that wrote nothing: its file holds the parts `open`, `read-1` and `read` alone, and its
//!   `open` holds the open section's rows of a key of the population, the reads, each with its tape row's
//!   offset and class. The reader holds a file to the arm its header states and to no other: a line of a held
//!   read's counts, a missing write part or an open part of the reads alone is refused under a header that
//!   does not state it.
//! - `open` has depth 0 and holds the open section's first `rate * steady_s` rows: row `i` is intended at the
//!   part's begin plus the tape's offset and carries the tape row's class, with the operation its tape key
//!   gives it: a read or a hit for a key of the population, a write or a fill for a key above it. On the wire at
//!   most [`SLOTS`] of its rows are in flight at a row's start, the exchanges a pinger holds at once. On the
//!   volume a row takes the commands of its class at the stated block and transfer, each row in flight at its
//!   start holds a command or more, and the two together are at most [`queue`] of the workload's
//!   `concurrency`: the raw volume case starts a row only where the queue it asks for has a free entry for
//!   each of the row's commands.
//! - The rate parts have the depths 1 and `concurrency`, run for `saturation_s` or longer, and hold their one
//!   operation over the classes of their tape section in order, from its first row again behind its last; each
//!   row is intended at its start, and at most the part's depth of rows are in flight at a row's start, a row
//!   from its start up to its end. At most the part's depth of rows end at or behind `saturation_s` from the
//!   part's begin, and no row starts behind the earliest of those ends: a raw case starts a row only on a turn
//!   that begins inside that span and reads such an end only behind the part's last start. A volume's rate part
//!   whose last row starts at or behind that span's end holds exactly its depth of rows that end there: the raw
//!   volume case's turn that starts a row leaves the depth in flight ahead of its one pick of completions, as
//!   [`Drain`] states it. Apart from that the reader holds the depth from above alone: that a part kept its
//!   depth of rows in flight over `saturation_s` is its raw case's rule.
//! - Parts follow each other in time, the rows of a part stand in the order they started, and each row satisfies
//!   `begin_us <= intended_us <= start_us <= end_us <= part.end_us`.
//! - A row ends at most [`SPAN_MAX_US`] behind its start, the longest row a raw case's stamp holds. A row of the
//!   wire is `ok` where it ends less than [`LOST_US`] behind its start and `lost` where it ends that long or
//!   longer behind it, the wire case's rule of a lost exchange.
//!
//! A row's latency runs from its intended send to its end, so it holds the wait ahead of a late start. A part
//! keeps the longest such wait of its rows, a row's start less its intended send, which the record states for an
//! open part. An accepted file keeps 24 bytes a row: 768 MiB for a part of `bounds::COUNT_MAX` rows.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt;
use std::io::{BufRead, Read};

use super::plan;
use super::schedule::Schedule;
use crate::measure::bounds::COUNT_MAX;
use crate::measure::reader::{self, Value};
use crate::measure::sha256;
use crate::measure::workload::Workload;

pub const LINE_MAX_BYTES: usize = 4096;

/// The longest payload of a DATA datagram, in bytes.
pub const DATA_BYTES: u64 = 8192;
/// The unit a command of the volume starts at, in bytes.
const UNIT_BYTES: u64 = 4096;
/// The driver's largest command, in bytes.
const COMMAND_MAX_BYTES: u64 = 256 << 10;
/// The most DATA datagrams an object of the wire takes: one stripe of the transport, the raw wire case's
/// `STRIPE`. The case refuses a plan with a longer object.
pub const STRIPE_DATAGRAMS: u64 = 64;
/// The most exchanges a pinger holds in flight, in any part: the raw wire case's `SLOTS`, which is the bound of
/// its plan's `concurrency`. The case starts an exchange only on a free slot.
pub const SLOTS: u64 = 1024;
/// The most commands an object of the volume takes: the raw volume case counts a row's outstanding commands in
/// a `u8` and refuses a plan with an object of more.
pub const COMMANDS_MAX: u64 = 255;
/// The greatest span of the volume a workload names, in GiB: the raw volume case's `SPAN_GIB_MAX`. The case
/// refuses a plan of a greater span ahead of its prefill.
pub const SPAN_GIB_MAX: u64 = 95;
/// The fewest commands the raw volume case asks its driver to hold: the case's `QUEUE`.
pub const QUEUE: u64 = 64;
/// The commands the raw volume case asks its driver to hold for each object of the workload's `concurrency`:
/// the case's `QUEUE_PER_OBJECT`.
pub const QUEUE_PER_OBJECT: u64 = 4;
// An object of an accepted file has the length a raw case holds. The volume's, rounded, is at most
// `COMMANDS_MAX` commands of `COMMAND_MAX_BYTES`: it fits the case's `u32` and the span of one GiB, the least a
// workload names. The wire's is at most `STRIPE_DATAGRAMS` payloads and fits the case's `u32`. A workload's
// object holds a byte or more, so neither is empty.
const _: () = assert!(COMMANDS_MAX * COMMAND_MAX_BYTES <= u32::MAX as u64);
const _: () = assert!(COMMANDS_MAX * COMMAND_MAX_BYTES <= 1 << 30);
const _: () = assert!(STRIPE_DATAGRAMS * DATA_BYTES <= u32::MAX as u64);
/// How long behind its send an exchange of the wire that is not complete is a row `lost`, in microseconds: the
/// raw wire case's `LOST_US`.
pub const LOST_US: u64 = 1_000_000;
/// The longest a row lasts from its start, in microseconds: what the `u32` of a raw case's stamp holds. No raw
/// case writes a longer row.
pub const SPAN_MAX_US: u64 = u32::MAX as u64;

/// The commands the raw volume case asks its driver to hold for a workload of `concurrency`, the case's `queue`:
/// [`QUEUE_PER_OBJECT`] for each object in flight, and [`QUEUE`] at least. The driver grants that queue or a
/// shorter one, so no run of the case holds more commands, or more rows of a command or more each, in flight.
pub fn queue(concurrency: u64) -> u64 {
    concurrency.saturating_mul(QUEUE_PER_OBJECT).max(QUEUE)
}

/// The rows a raw case reserves for each second of a rate part: the cases' `ROWS_PER_SECOND`.
pub const ROWS_PER_SECOND: u64 = 300_000;

/// The rows the storage of the raw case of `which` holds for one part, the case's `part_rows`: the rows of
/// `saturation_s` at [`ROWS_PER_SECOND`], `COUNT_MAX` at the most, or the `open` rows of the open part where
/// those are more, or, on the volume, the commands of [`queue`] of `concurrency` where those are more. A case
/// ends a rate part that filled this storage with no line of the part written, so a rate part of a file holds
/// fewer rows.
pub fn storage(which: Which, saturation_s: u64, open: u64, concurrency: u64) -> u64 {
    let rate = saturation_s.saturating_mul(ROWS_PER_SECOND).min(COUNT_MAX);
    match which {
        Which::Volume => rate.max(open).max(queue(concurrency)),
        Which::Wire => rate.max(open),
    }
}

/// Which half of the ceiling run a file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Volume,
    Wire,
}

impl Which {
    pub fn word(self) -> &'static str {
        match self {
            Which::Volume => "volume",
            Which::Wire => "wire",
        }
    }

    /// The parts in the file's order: the open part, then the rate parts of the read or the hit at depth 1 and
    /// at the concurrency, then those of the write or the fill. Every rate part runs over keys of the
    /// population.
    pub fn parts(self) -> [&'static str; 5] {
        match self {
            Which::Volume => ["open", "read-1", "read", "write-1", "write"],
            Which::Wire => ["open", "hit-1", "hit", "fill-1", "fill"],
        }
    }

    /// The read or the hit, and the write or the fill. In the open part a key of the population takes the first
    /// and a key at or above the population's count the second; a rate part holds one of the two over keys of
    /// the population.
    pub fn ops(self) -> [&'static str; 2] {
        match self {
            Which::Volume => ["read", "write"],
            Which::Wire => ["hit", "fill"],
        }
    }

    /// The outcome of a row that counts for no measure.
    pub fn failed(self) -> &'static str {
        match self {
            Which::Volume => "error",
            Which::Wire => "lost",
        }
    }
}

/// A refused file: the line and what it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub line: usize,
    pub reason: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.reason)
    }
}

impl std::error::Error for Refused {}

/// One row: its end, its latency from its intended send, its class, its operation and whether its outcome is
/// `ok`. `above` names the operation: `false` for a read or a hit, `true` for a write or a fill. In the open
/// part that is the side of the row's tape key against the population; a rate part holds one operation, over
/// keys of the population.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    end_us: u64,
    latency_us: u64,
    class: u8,
    above: bool,
    ok: bool,
}

impl Sample {
    pub fn end_us(&self) -> u64 {
        self.end_us
    }

    /// `end_us - intended_us`.
    pub fn latency_us(&self) -> u64 {
        self.latency_us
    }

    pub fn class(&self) -> u8 {
        self.class
    }

    pub fn above(&self) -> bool {
        self.above
    }

    pub fn ok(&self) -> bool {
        self.ok
    }
}

/// The allowance counters a port's read gives, and their names in the port's order: the counts of packets
/// the host's network allowances queued or dropped, inbound and outbound bandwidth first. A raw wire case
/// writes a port's counts in this order.
pub const COUNTERS: usize = 5;
pub const COUNTER_NAMES: [&str; COUNTERS] = [
    "bw_in_allowance_exceeded",
    "bw_out_allowance_exceeded",
    "pps_allowance_exceeded",
    "conntrack_allowance_exceeded",
    "linklocal_allowance_exceeded",
];

/// One port's allowance counters at one bound of a wire's rate part, in the order of [`COUNTER_NAMES`], or
/// `None` where the file holds `null` for the port: its read gave none, or it is the responder's and its
/// answer did not arrive.
pub type Counts = Option<[u64; COUNTERS]>;

/// Both ports' allowance counters at one bound of a wire's rate part: the pinger's own port's, on the client
/// host, and the responder's, on the owner host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub client: Counts,
    pub owner: Counts,
}

/// One part of an accepted file: its name, its depth, its span, its rows in the file's order, the longest
/// wait of a row for its start and, for a rate part of the wire's file, the snapshots of both ports'
/// allowance counters ahead of its begin and behind its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    name: &'static str,
    depth: u64,
    begin_us: u64,
    end_us: u64,
    samples: Vec<Sample>,
    lag_us: u64,
    counters: Option<[Snapshot; 2]>,
}

impl Part {
    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn depth(&self) -> u64 {
        self.depth
    }

    pub fn begin_us(&self) -> u64 {
        self.begin_us
    }

    pub fn end_us(&self) -> u64 {
        self.end_us
    }

    pub fn samples(&self) -> &[Sample] {
        &self.samples
    }

    /// The largest start of a row behind its intended send, `start_us - intended_us`, over the part's rows of
    /// either outcome, and 0 where the part holds no row. A rate part's rows are intended at their starts, so
    /// there it is 0.
    pub fn start_lag_us(&self) -> u64 {
        self.lag_us
    }

    /// The snapshots of both ports' allowance counters ahead of the part's begin and behind its end, which a
    /// rate part of the wire's file holds and no other part.
    pub fn counters(&self) -> Option<&[Snapshot; 2]> {
        self.counters.as_ref()
    }
}

/// The held read of a volume's run that held one: the held reads that completed with success and those that
/// completed with another status, as the line behind the file's open part counts them, apart from the rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldRead {
    pub ok: u64,
    pub failed: u64,
}

/// An accepted file: its header as written and its parts in the file's order, the order of [`Which::parts`]:
/// the five of them, or the first three in a volume's file of a run that wrote nothing, with the counts of
/// the held read where the volume's run held one. [`Opened::read`] alone builds one, so each part is the one
/// its place names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raw {
    which: Which,
    header: String,
    parts: Vec<Part>,
    held_read: Option<HeldRead>,
}

impl Raw {
    pub fn which(&self) -> Which {
        self.which
    }

    /// The header line as the file holds it.
    pub fn header(&self) -> &str {
        &self.header
    }

    /// The parts in the file's order.
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The part that follows the tape's open section.
    pub fn open(&self) -> &Part {
        &self.parts[0]
    }

    /// The rate part at depth `concurrency` of one operation: of the write or the fill where `above` is set, of
    /// the read or the hit where it is not. Both run over keys of the population. `None` for the write of a
    /// file that [`reads_only`](Self::reads_only), which holds no write part.
    pub fn rate_part(&self, above: bool) -> Option<&Part> {
        self.parts.get(if above { 4 } else { 2 })
    }

    /// Whether the file is a volume's of a run that wrote nothing: it holds the open part and the two read
    /// parts alone.
    pub fn reads_only(&self) -> bool {
        self.parts.len() == 3
    }

    /// The counts of the held read, where the file is a volume's of a run that held one.
    pub fn held_read(&self) -> Option<HeldRead> {
        self.held_read
    }
}

/// The span in which a rate part starts its rows, in microseconds: the workload's `saturation_s`.
pub fn saturation_us(workload: &Workload) -> u64 {
    workload.saturation_s() * 1_000_000
}

/// The file's lines, each read into one buffer and refused above [`LINE_MAX_BYTES`] before it is parsed.
struct Lines<R> {
    source: R,
    at: usize,
    line: Vec<u8>,
}

impl<R: BufRead> Lines<R> {
    fn refused(&self, reason: impl Into<String>) -> Refused {
        Refused {
            line: self.at,
            reason: reason.into(),
        }
    }

    /// Reads the next line into `line`, without its line feed, and returns whether the file held one.
    fn advance(&mut self) -> Result<bool, Refused> {
        self.line.clear();
        let mut bounded = Read::take(&mut self.source, LINE_MAX_BYTES as u64 + 1);
        let read = bounded.read_until(b'\n', &mut self.line);
        self.at += 1;
        match read {
            Err(error) => return Err(self.refused(format!("is not read: {error}"))),
            Ok(0) => return Ok(false),
            Ok(_) => {}
        }
        if self.line.pop() != Some(b'\n') {
            let reason = match self.line.len() < LINE_MAX_BYTES {
                true => "ends with no line feed".to_owned(),
                false => format!("holds more than {LINE_MAX_BYTES} bytes"),
            };
            return Err(self.refused(reason));
        }
        match self.line.trim_ascii() == self.line {
            true => Ok(true),
            false => Err(self.refused("holds white space around its value")),
        }
    }

    /// The next line as one JSON value, or `None` at the file's end. The value is read from the line's bytes,
    /// so a line that is no UTF-8 is no JSON value.
    fn value(&mut self) -> Result<Option<Value>, Refused> {
        if !self.advance()? {
            return Ok(None);
        }
        let parsed = reader::parse(&self.line);
        let parsed = parsed.map_err(|fault| self.refused(format!("is no JSON value: {fault}")));
        parsed.map(Some)
    }
}

/// The members of `value` in the order of `keys`, where `value` is an object of exactly those members in that
/// order.
fn members<'v, const N: usize>(value: &'v Value, keys: [&str; N]) -> Option<[&'v Value; N]> {
    let Value::Object(held) = value else {
        return None;
    };
    listed(held, keys)
}

/// The members `held` in the order of `keys`, where they are exactly those members in that order.
fn listed<'v, const N: usize>(
    held: &'v [(String, Value)],
    keys: [&str; N],
) -> Option<[&'v Value; N]> {
    let held: &[(String, Value); N] = held.try_into().ok()?;
    let named = held.iter().zip(keys).all(|((name, _), key)| name == key);
    named.then(|| held.each_ref().map(|(_, value)| value))
}

/// The snapshot a `counters` member holds: an object of `client` and `owner`, each `null` or an array of
/// [`COUNTERS`] counts.
fn snapshot(value: &Value) -> Option<Snapshot> {
    let port = |value: &Value| match value {
        Value::Null => Some(None),
        Value::Array(counts) => {
            let counts: Option<Vec<u64>> = counts.iter().map(integer).collect();
            Some(Some(counts?.try_into().ok()?))
        }
        _ => None,
    };
    let [client, owner] = members(value, ["client", "owner"])?;
    Some(Snapshot {
        client: port(client)?,
        owner: port(owner)?,
    })
}

/// What one of a part's two lines gives: its stamp, the part's begin or its end, and, for a rate part of the
/// wire's file, the snapshot the line holds.
type Bound = (u64, Option<Snapshot>);

/// A part's line as [`bounded`] reads it: its members under the keys asked, and the snapshot of a counted
/// part's line.
type Lined<'v, const N: usize> = ([&'v Value; N], Option<Snapshot>);

/// A part's opening or closing line `value` as its members under `keys`, and, for a `counted` part, a rate
/// part of the wire's file, the snapshot that its last member `counters` holds behind them. `Ok(None)` for a
/// line of another form, which is no such line of the part.
///
/// # Errors
///
/// For a counted part, a line of `keys` alone and a line whose `counters` is no snapshot.
fn bounded<'v, const N: usize>(
    value: &'v Value,
    keys: [&str; N],
    counted: bool,
) -> Result<Option<Lined<'v, N>>, &'static str> {
    let Value::Object(held) = value else {
        return Ok(None);
    };
    let stamps = listed(held, keys);
    if !counted {
        return Ok(stamps.map(|stamps| (stamps, None)));
    }
    if stamps.is_some() {
        return Err(
            "holds no counters of the two ports, which each line of a rate part of the wire holds",
        );
    }
    let Some(((name, counters), ahead)) = held.split_last() else {
        return Ok(None);
    };
    let Some(stamps) = listed(ahead, keys).filter(|_| name == "counters") else {
        return Ok(None);
    };
    match snapshot(counters) {
        Some(snapshot) => Ok(Some((stamps, Some(snapshot)))),
        None => Err("holds counters that are not each port's five counts or null"),
    }
}

fn integer(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(number) => Some(*number),
        _ => None,
    }
}

fn word(value: &Value) -> Option<&str> {
    match value {
        Value::Text(text) => Some(text),
        _ => None,
    }
}

/// Each class's object bytes, body and metadata, or `None` where a class's sum passes `u64`.
fn totals(workload: &Workload) -> Option<Vec<u64>> {
    let sizes = workload
        .object_bytes()
        .iter()
        .zip(workload.metadata_bytes());
    sizes
        .map(|(body, metadata)| body.checked_add(*metadata))
        .collect()
}

/// What a volume's header states of its run beside the default run, whose header states neither: the raw
/// volume case's two arms. A wire's header states neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Arm {
    /// The run held one read of one block in flight through its open part, at the end of the workload's span.
    held_read: bool,
    /// The run wrote nothing: its open part holds the open section's reads alone, and the file no write part.
    reads_only: bool,
}

/// Checks a header's `facts` against the ceiling run's derivation for `workload`, and the digest of the plan the
/// case ran by against the plan the tool prints for `workload`. Returns their last member, the digest of the
/// tape the case read, each class's commands at the volume's stated block and transfer, which is empty
/// for the wire, and the arm the facts of a volume state.
fn facts(
    which: Which,
    facts: &Value,
    workload: &Workload,
) -> Result<(String, Vec<u64>, Arm), String> {
    let unrounded = "belongs to a workload with an object too long to round";
    let totals = totals(workload).ok_or(unrounded)?;
    let (planned, taped, commands, arm) = match which {
        Which::Volume => {
            if workload.raw_flush() {
                let flushed = "belongs to a workload that asks for a flush, which the raw volume case refuses";
                return Err(flushed.to_owned());
            }
            let span = workload.volume_gib();
            if span > SPAN_GIB_MAX {
                return Err(format!(
                    "belongs to a workload with a span of {span} GiB, more than the {SPAN_GIB_MAX} GiB the raw volume case prefills"
                ));
            }
            let other = "holds other facts than the volume's three, those of its arm and the digests of its plan and its tape";
            // The members in the case's order: the three of every run, the held read's byte and `reads_only`
            // where the run's arm states them, and the two digests.
            let Value::Object(stated) = facts else {
                return Err(other.to_owned());
            };
            let mut stated = stated.iter().peekable();
            let mut member = |key: &str| {
                let named = stated.next_if(|(name, _)| name == key);
                named.map(|(_, value)| value)
            };
            let three = ["sector_bytes", "transfer_bytes", "large_commands"].map(&mut member);
            let armed = (member("held_read_offset_bytes"), member("reads_only"));
            let digests = (member("plan_sha256"), member("tape_sha256"));
            let (Some(planned), Some(taped), None) = (digests.0, digests.1, stated.next()) else {
                return Err(other.to_owned());
            };
            let [Some(sector), Some(transfer), Some(commands)] =
                three.map(|member| member.and_then(integer))
            else {
                return Err(other.to_owned());
            };
            if !sector.is_power_of_two() || !(512..=UNIT_BYTES).contains(&sector) {
                return Err(format!("states a block of {sector} bytes"));
            }
            let whole = transfer.is_multiple_of(UNIT_BYTES);
            if !whole || !(UNIT_BYTES..=COMMAND_MAX_BYTES).contains(&transfer) {
                return Err(format!("states a largest transfer of {transfer} bytes"));
            }
            // Each class's commands: its object rounded up to the block and cut at the transfer. The longest
            // class takes the most.
            let cut =
                |total: &u64| Some(total.checked_next_multiple_of(sector)?.div_ceil(transfer));
            let cuts: Option<Vec<u64>> = totals.iter().map(cut).collect();
            let cuts = cuts.ok_or(unrounded)?;
            let derived = cuts.iter().copied().max().unwrap_or(0);
            if derived > COMMANDS_MAX {
                return Err(format!(
                    "gives the longest object {derived} commands, more than the {COMMANDS_MAX} a row of the raw volume case counts"
                ));
            }
            // The objects in flight at the depth `concurrency`, each of the longest class, against the queue
            // the case asks for. The count is 255 at the most here.
            let (objects, held) = (workload.concurrency(), queue(workload.concurrency()));
            let needed = objects.saturating_mul(derived);
            if needed > held {
                return Err(format!(
                    "gives {objects} objects of the longest class {needed} commands, more than the {held} the raw volume case asks its driver to hold"
                ));
            }
            if commands != derived {
                return Err(format!(
                    "states {commands} commands for the longest object, and the derivation gives {derived}"
                ));
            }
            // The held read's block starts at the end of the span, as the case states it: `span` GiB, 95 at
            // the most here.
            let end = span << 30;
            let held_read = match armed.0.map(integer) {
                None => false,
                Some(Some(stated)) if stated == end => true,
                Some(Some(stated)) => {
                    return Err(format!(
                        "states a held read at byte {stated}, and the raw volume case holds the block at the end of the span, byte {end}"
                    ));
                }
                Some(None) => return Err(other.to_owned()),
            };
            let reads_only = match armed.1 {
                None => false,
                Some(Value::Bool(true)) => true,
                Some(_) => {
                    let unset = "states reads_only as another value than true, which the raw volume case states of a run that wrote nothing and of no other";
                    return Err(unset.to_owned());
                }
            };
            let arm = Arm {
                held_read,
                reads_only,
            };
            (planned, taped, cuts, arm)
        }
        Which::Wire => {
            let other = "holds other facts than the wire's datagram counts and the digests of its plan and its tape";
            let keys = ["data_datagrams", "plan_sha256", "tape_sha256"];
            let [counts, planned, taped] = members(facts, keys).ok_or(other)?;
            let stated = match counts {
                Value::Array(counts) => counts.iter().map(integer).collect(),
                _ => None,
            };
            let stated: Vec<u64> = stated.ok_or(other)?;
            let derived: Vec<u64> = totals
                .iter()
                .map(|total| total.div_ceil(DATA_BYTES))
                .collect();
            let longest = derived.iter().copied().max().unwrap_or(0);
            if longest > STRIPE_DATAGRAMS {
                return Err(format!(
                    "belongs to a workload with an object of {longest} DATA datagrams, more than the {STRIPE_DATAGRAMS} of a stripe of the raw wire case"
                ));
            }
            if stated != derived {
                return Err(format!(
                    "states the DATA datagrams {stated:?}, and the derivation gives {derived:?}"
                ));
            }
            (planned, taped, Vec::new(), Arm::default())
        }
    };
    let printed = sha256::hex(plan::text(workload).as_bytes());
    match word(planned) {
        Some(stated) if stated == printed => {}
        Some(stated) if sha256::is_hex(stated) => {
            return Err("was run by another plan than the workload's".to_owned());
        }
        _ => return Err("names no plan digest of 64 lowercase hexadecimal digits".to_owned()),
    }
    let taped = word(taped).filter(|stated| sha256::is_hex(stated));
    let taped = taped.ok_or("names no tape digest of 64 lowercase hexadecimal digits")?;
    Ok((taped.to_owned(), commands, arm))
}

/// What an accepted header gives its parts: its seed, its commit, the digest of the tape its case read, each
/// class's commands on the volume and the arm of the volume's run, as [`facts`] returns them.
struct Head {
    seed: u64,
    commit: String,
    tape_sha256: String,
    commands: Vec<u64>,
    arm: Arm,
}

/// Checks a header line against `workload` and returns what it gives the parts.
fn head(which: Which, header: &Value, workload: &Workload) -> Result<Head, String> {
    let keys = [
        "raw",
        "kind",
        "seed",
        "workload_sha256",
        "built_from",
        "facts",
    ];
    let Some([raw, kind, seed, digest, built, stated]) = members(header, keys) else {
        return Err("is no header of a raw samples file".to_owned());
    };
    if word(raw) != Some(which.word()) {
        return Err(format!("is no header of the {}'s samples", which.word()));
    }
    if word(kind) != Some(workload.kind()) {
        return Err("names another kind than the workload's".to_owned());
    }
    if word(digest) != Some(workload.sha256()) {
        return Err("names another workload file's digest".to_owned());
    }
    let seed = integer(seed).filter(|seed| workload.seeds().contains(seed));
    let seed = seed.ok_or("names a seed that is none of the workload's seeds")?;
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let commit = word(built).filter(|text| text.len() == 40 && text.bytes().all(digit));
    let commit = commit.ok_or("names no commit of 40 lowercase hexadecimal digits")?;
    let (tape_sha256, commands, arm) = facts(which, stated, workload)?;
    Ok(Head {
        seed,
        commit: commit.to_owned(),
        tape_sha256,
        commands,
        arm,
    })
}

/// A file whose header is read and accepted, with what the header and its workload hold the parts to: the
/// workload's digest and the header's seed, which name the tape, the digest of the tape the case read, each
/// class's commands on the volume at the header's block and transfer, which is empty for the wire, the arm
/// of a volume's run, and the workload's `concurrency` and `saturation_s`.
pub struct Opened<R> {
    which: Which,
    lines: Lines<R>,
    header: String,
    workload_sha256: String,
    seed: u64,
    commit: String,
    tape_sha256: String,
    commands: Vec<u64>,
    arm: Arm,
    concurrency: u64,
    saturation_us: u64,
}

impl<R: BufRead> Opened<R> {
    /// # Errors
    ///
    /// A first line that is absent, above the line limit or no header of `which` for `workload`.
    pub fn open(which: Which, source: R, workload: &Workload) -> Result<Self, Refused> {
        let mut lines = Lines {
            source,
            at: 0,
            line: Vec::new(),
        };
        let Some(value) = lines.value()? else {
            return Err(lines.refused("the file is empty"));
        };
        let head = head(which, &value, workload).map_err(|reason| lines.refused(reason))?;
        // The value was read from the line's bytes as UTF-8, so the text is the line as the file holds it.
        let header = String::from_utf8_lossy(&lines.line).into_owned();
        Ok(Self {
            which,
            lines,
            header,
            workload_sha256: workload.sha256().to_owned(),
            seed: head.seed,
            commit: head.commit,
            tape_sha256: head.tape_sha256,
            commands: head.commands,
            arm: head.arm,
            concurrency: workload.concurrency(),
            saturation_us: saturation_us(workload),
        })
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The commit the header names under `built_from`.
    pub fn commit(&self) -> &str {
        &self.commit
    }

    /// Reads the file's parts against `schedule`, which is [`Schedule::of`] the workload the file was opened for
    /// and the header's seed: the five parts, or the open part and the two read parts of a volume's file whose
    /// header states a run that wrote nothing, with the line of a held read's counts behind the open part where
    /// the header states one. Two files of one workload and seed share one schedule.
    ///
    /// # Errors
    ///
    /// A schedule of another workload or seed than the header names, and a header whose `tape_sha256` is not the
    /// digest of the schedule's tape, each at line 1 and ahead of every part; and the first line that breaks the
    /// file's form or differs from the schedule, as the module's text states.
    pub fn read(self, schedule: &Schedule) -> Result<Raw, Refused> {
        self.read_within(schedule, COUNT_MAX)
    }

    /// [`read`](Self::read) with `cap` as the most rows a part holds.
    fn read_within(mut self, schedule: &Schedule, cap: u64) -> Result<Raw, Refused> {
        if schedule.workload_sha256() != self.workload_sha256 || schedule.seed() != self.seed {
            let fault =
                "is read against the tape of another workload or seed than its header names";
            return Err(self.lines.refused(fault));
        }
        if schedule.tape_sha256() != self.tape_sha256 {
            let fault = "was run by another tape than the one of its workload and seed";
            return Err(self.lines.refused(fault));
        }
        let [open, single_below, below, single_above, above] = self.which.parts();
        let depth = self.concurrency;
        let rates = [
            (single_below, Follows::Saturation, 1),
            (below, Follows::Saturation, depth),
            (single_above, Follows::Load, 1),
            (above, Follows::Load, depth),
        ];
        // A file of a run that wrote nothing holds neither write part.
        let rates = &rates[..if self.arm.reads_only { 2 } else { 4 }];
        let first = self.part(open, (Follows::Open, 0), 0, (schedule, cap))?;
        let held_read = match self.arm.held_read {
            true => Some(self.held_line()?),
            false => None,
        };
        let mut parts = Vec::with_capacity(1 + rates.len());
        parts.push(first);
        for &(name, follows, depth) in rates {
            let after_us = parts.last().map_or(0, |part| part.end_us);
            parts.push(self.part(name, (follows, depth), after_us, (schedule, cap))?);
        }
        match self.lines.advance()? {
            true => Err(self.lines.refused("stands behind the last part")),
            false => Ok(Raw {
                which: self.which,
                header: self.header,
                parts,
                held_read,
            }),
        }
    }

    /// Reads the line of a held read's counts, `{"held_read":{"ok":N,"error":N}}`, which the raw volume case
    /// writes behind the open part's closing line in a run that held a read. The case submits the read ahead of
    /// the part's begin and picks its last completion behind the part's end, so the line counts one held read
    /// or more.
    ///
    /// # Errors
    ///
    /// A file that ends there, a line of another form and a line that counts no held read.
    fn held_line(&mut self) -> Result<HeldRead, Refused> {
        let value = self.lines.value()?;
        let counts = value
            .as_ref()
            .and_then(|value| members(value, ["held_read"]));
        let counts = counts.and_then(|[counts]| members(counts, ["ok", "error"]));
        match counts.map(|counts| counts.map(integer)) {
            Some([Some(0), Some(0)]) => Err(self.lines.refused(
                "counts no held read, and the raw volume case counts one or more in a run that held a read",
            )),
            Some([Some(ok), Some(failed)]) => Ok(HeldRead { ok, failed }),
            _ => Err(self.lines.refused(
                "is no line of a held read's counts, which stands behind the open part of a run that held a read",
            )),
        }
    }

    /// The rows the file's open part holds: those of the open section's steady span, and of them the reads
    /// alone, the rows of a key of the population, in a file of a run that wrote nothing.
    fn open_rows(&self, schedule: &Schedule) -> usize {
        let open = schedule.open();
        match self.arm.reads_only {
            true => open.iter().filter(|entry| !entry.above).count(),
            false => open.len(),
        }
    }

    /// Reads the part `name`, which follows `follows` at the depth `depth` and begins at or behind `after_us`:
    /// its opening line, its rows and its closing line. The open part holds the schedule's count of rows, and
    /// a rate part spans the workload's `saturation_s` or longer.
    fn part(
        &mut self,
        name: &'static str,
        (follows, depth): (Follows, u64),
        after_us: u64,
        (schedule, cap): (&Schedule, u64),
    ) -> Result<Part, Refused> {
        let (begin_us, ahead) = self.opening(name, depth, after_us)?;
        let held = (follows, schedule);
        let (samples, (end_us, behind), lag_us) = self.rows(name, (begin_us, depth), held, cap)?;
        let fault = match follows {
            Follows::Open if samples.len() != self.open_rows(schedule) => {
                Some(match self.arm.reads_only {
                    true => {
                        "holds another count of rows than the reads of the open section's steady span"
                    }
                    false => "holds another count of rows than the open section's steady span",
                })
            }
            Follows::Open => None,
            _ if end_us - begin_us < self.saturation_us => Some("spans less than saturation_s"),
            _ => None,
        };
        match fault {
            Some(fault) => Err(self.lines.refused(format!("the part {name} {fault}"))),
            None => Ok(Part {
                name,
                depth,
                begin_us,
                end_us,
                samples,
                lag_us,
                counters: ahead.zip(behind).map(<[Snapshot; 2]>::from),
            }),
        }
    }

    /// Reads the rows of the part `name`, which begins at `begin_us` and has the depth `depth`, up to its
    /// closing line, and returns them with the part's end, the snapshot its closing line holds where the part
    /// is a rate part of the wire's, and the largest start of a row behind its intended
    /// send. Each row is held to what `schedule` gives it and starts at or behind the row before it. A rate part
    /// holds at most `depth` rows in flight and at most `depth` rows that end at or behind its span, none of
    /// them ahead of a later row's start, as [`Drain`] holds them, and a volume's rate part whose last row
    /// starts at or behind its span exactly `depth` of them, which the part's closing line is held to; the
    /// wire's open part holds at most [`SLOTS`]
    /// rows in flight, and a part holds at most `cap` rows, a rate part fewer than `cap` and fewer than
    /// [`storage`] gives for the file's case, workload and tape. A row of the volume's
    /// open part starts only where the commands of its class, at the header's
    /// block and transfer, and one command for each row in flight are no more than [`queue`] of the workload's
    /// `concurrency`. The room of the open part's rows, the schedule's count, is reserved once, behind the
    /// part's first row. A rate part's rows take their room as they are read, by the doubling a `Vec` grows by,
    /// behind the bound on the part's rows, and the rows in flight theirs as [`Flight::takes`] reserves it.
    /// Each is a reservation that can fail.
    ///
    /// # Errors
    ///
    /// The first line that is no row of the part as these rules hold it and no closing line of the part, the
    /// closing line of a volume's rate part that [`Drain::closes`] refuses, a file that ends ahead of the
    /// closing line, an open part whose rows find no memory, at its first row, a rate part whose rows find none,
    /// at the row that asks for it, and a part whose rows in flight find none, at its first row.
    fn rows(
        &mut self,
        name: &str,
        (begin_us, depth): (u64, u64),
        (follows, schedule): (Follows, &Schedule),
        cap: u64,
    ) -> Result<(Vec<Sample>, Bound, u64), Refused> {
        let (mut samples, mut last_us, mut started_us) = (Vec::new(), begin_us, begin_us);
        let mut lag_us = 0;
        let queued = depth == 0 && self.which == Which::Volume;
        // The rows in flight at the most: a rate part's depth. The open part has the depth 0: on the wire its
        // rows take the pinger's slots, and on the volume a command or more each of the queue the raw volume
        // case asks for.
        let ceiling = match (depth, self.which) {
            (0, Which::Wire) => SLOTS,
            (0, Which::Volume) => queue(self.concurrency),
            _ => depth,
        };
        let mut flight = Flight {
            ceiling,
            ends: BinaryHeap::new(),
        };
        // A rate part has its depth and its span, and the open part neither.
        let span_end_us = (depth > 0).then(|| begin_us.saturating_add(self.saturation_us));
        let mut drain = Drain {
            span_end_us,
            depth,
            late: 0,
            earliest_us: u64::MAX,
            filled: self.which == Which::Volume,
            started_late: false,
        };
        // The rows the file's raw case stored of one part, for this workload and tape, and `cap` at the most.
        let (saturation_s, open) = (self.saturation_us / 1_000_000, self.open_rows(schedule));
        let most = storage(self.which, saturation_s, open as u64, self.concurrency).min(cap);
        // The open part of a run that wrote nothing holds the open section's reads alone: `at` is the place
        // of the next row in the schedule, which passes each row of a key above the population there. In
        // every other part it is the count of the rows read.
        let reads_alone = self.arm.reads_only && follows == Follows::Open;
        let mut at = 0;
        loop {
            let value = self.lines.value()?;
            let value = value
                .ok_or_else(|| self.lines.refused(format!("the part {name} is not closed")))?;
            let Value::Array(row) = &value else {
                let closed = closing(&value, name, (begin_us, last_us), self.counted(depth));
                let closed = closed.map_err(|reason| self.lines.refused(reason))?;
                let drained = drain.closes(name);
                drained.map_err(|reason| self.lines.refused(reason))?;
                return Ok((samples, closed, lag_us));
            };
            while reads_alone && schedule.open().get(at).is_some_and(|entry| entry.above) {
                at += 1;
            }
            let expected = expected(schedule, follows, at);
            at += 1;
            let read = sample(self.which, row, begin_us, expected);
            let (sample, start_us) = read.map_err(|reason| self.lines.refused(reason))?;
            // The open part holds the cap's rows at the most. A rate part holds fewer rows than the storage a
            // raw case reserves for a part: the case ends a rate part that filled it, with no line of the part
            // written.
            let held = samples.len() as u64;
            let fault = match follows {
                Follows::Open if held == cap => {
                    Some(format!("the part {name} holds more than {cap} rows"))
                }
                Follows::Open => None,
                _ if held.saturating_add(1) >= most => Some(format!(
                    "the part {name} holds the {most} rows of a part's storage, and a raw case writes no rate part that filled them"
                )),
                _ => None,
            };
            if let Some(fault) = fault {
                return Err(self.lines.refused(fault));
            }
            if start_us < started_us {
                return Err(self.lines.refused("starts ahead of the row before it"));
            }
            // What the row takes of the ceiling at its start: on the volume's open part the commands of its
            // class, since the case starts a row only where the queue has a free entry for each of them, and
            // one entry elsewhere.
            let class = usize::from(sample.class);
            let cost = match self.commands.get(class) {
                Some(commands) if queued => (*commands).max(1),
                _ => 1,
            };
            if let Err(grounded) = flight.takes(start_us, sample.end_us, cost) {
                let fault = match (grounded, cost) {
                    (Grounded::Unheld, _) => format!(
                        "the part {name} finds no memory for its rows in flight, {ceiling} at the most"
                    ),
                    (Grounded::Full(_), 1) => {
                        format!("starts with the {ceiling} rows of the part {name} in flight")
                    }
                    (Grounded::Full(flying), _) => format!(
                        "takes {cost} commands and starts with {flying} rows of the part {name} in flight, a command or more each, in a queue of {ceiling} commands"
                    ),
                };
                return Err(self.lines.refused(fault));
            }
            let drained = drain.takes(name, start_us, sample.end_us);
            drained.map_err(|reason| self.lines.refused(reason))?;
            started_us = start_us;
            last_us = last_us.max(sample.end_us);
            // A row's intended send is its end less its latency, at or ahead of its start.
            lag_us = lag_us.max(start_us - (sample.end_us - sample.latency_us));
            // The row's room, by a reservation that can fail, so that rows that find no memory refuse the file
            // at the row. The open part holds the schedule's count of rows, and their room is taken once, behind
            // the part's first row: a file whose open part holds no row reserves nothing. A rate part's room
            // grows with its rows, each of them below the bound above.
            let rows = open;
            let room = match follows {
                Follows::Open if samples.is_empty() => samples.try_reserve_exact(rows),
                _ => samples.try_reserve(1),
            };
            if room.is_err() {
                let fault = match follows {
                    Follows::Open => format!("the part {name} finds no memory for its {rows} rows"),
                    _ => format!("the part {name} finds no memory for more rows than its {held}"),
                };
                return Err(self.lines.refused(fault));
            }
            samples.push(sample);
        }
    }

    /// Whether the part of `depth` holds both ports' counters on its two lines: a rate part of the wire's file.
    fn counted(&self, depth: u64) -> bool {
        self.which == Which::Wire && depth > 0
    }

    /// Reads the opening line of the part `name`, which has the depth `depth` and begins at or behind
    /// `after_us`, and returns its begin and, for a rate part of the wire's, the snapshot the line holds.
    fn opening(&mut self, name: &str, depth: u64, after_us: u64) -> Result<Bound, Refused> {
        let value = self.lines.value()?;
        let value = value.ok_or_else(|| {
            self.lines
                .refused(format!("the file lacks the part {name}"))
        })?;
        let opened = bounded(&value, ["part", "depth", "begin_us"], self.counted(depth));
        let opened = opened.map_err(|reason| {
            self.lines
                .refused(format!("{reason}: the opening line of the part {name}"))
        })?;
        let ahead = opened.and_then(|(_, ahead)| ahead);
        let opened =
            opened.map(|([part, depth, begin], _)| (word(part), integer(depth), integer(begin)));
        let begun = match opened {
            Some((Some(part), Some(found), Some(_))) if part == name && found != depth => Err(
                format!("gives the part {name} the depth {found}, and the workload gives {depth}"),
            ),
            Some((Some(part), Some(_), Some(begin_us))) if part == name && begin_us < after_us => {
                Err(format!(
                    "begins the part {name} ahead of the end of the part before it"
                ))
            }
            Some((Some(part), Some(_), Some(begin_us))) if part == name => Ok((begin_us, ahead)),
            _ => Err(format!("does not open the part {name}")),
        };
        begun.map_err(|reason| self.lines.refused(reason))
    }
}

/// Reads `value` as the closing line of the part `name`, which began at `begin_us` and whose rows' latest end is
/// `last_us`, or `begin_us` where it holds no row, and returns the part's end and, for a `counted` part, a
/// rate part of the wire's, the snapshot the line holds.
fn closing(
    value: &Value,
    name: &str,
    (begin_us, last_us): (u64, u64),
    counted: bool,
) -> Result<Bound, String> {
    let closed = bounded(value, ["part", "end_us"], counted);
    let closed =
        closed.map_err(|reason| format!("{reason}: the closing line of the part {name}"))?;
    let behind = closed.and_then(|(_, behind)| behind);
    match closed.map(|([part, end], _)| (word(part), integer(end))) {
        Some((Some(part), Some(end_us))) if part == name && end_us < begin_us => {
            Err(format!("the part {name} closes ahead of its begin"))
        }
        Some((Some(part), Some(end_us))) if part == name && end_us < last_us => {
            Err(format!("the part {name} closes ahead of a row's end"))
        }
        Some((Some(part), Some(end_us))) if part == name => Ok((end_us, behind)),
        _ => Err(format!("is no row and no closing line of the part {name}")),
    }
}

/// The rows of a part that are in flight, by their ends: a row is in flight from its start up to its end.
/// `ceiling` is the most a row and the rows in flight at its start take together: a count of rows, or on the
/// volume's open part a count of the queue's commands, of which a row in flight holds one or more. So the
/// ceiling is also the most ends the heap holds.
struct Flight {
    ceiling: u64,
    ends: BinaryHeap<Reverse<u64>>,
}

/// Why a [`Flight`] takes no row.
#[derive(Debug, PartialEq, Eq)]
enum Grounded {
    /// The count of the rows in flight at the row's start, where they, at one each, and the row's cost are
    /// more than the ceiling.
    Full(u64),
    /// The ends of the ceiling's rows find no memory.
    Unheld,
}

impl Flight {
    /// Takes a row that starts at `start_us`, at or behind the start of each row taken before it, ends at
    /// `end_us` and takes `cost` of the ceiling at its start. A row that ended at or ahead of `start_us` is in
    /// flight no longer: a case reads the clock for an end ahead of the clock for the start that takes its
    /// place. The row is held to the ceiling ahead of the heap's room. That room, the ends of the ceiling's
    /// rows, is reserved once, at the first row the flight takes, by a reservation that can fail, and the
    /// heap asks the allocator for nothing behind it: a flight that takes no row reserves nothing.
    ///
    /// # Errors
    ///
    /// [`Grounded::Full`] for a row that passes the ceiling, and [`Grounded::Unheld`] for a first row whose
    /// flight finds no memory. The flight holds the rows in flight at `start_us` and not the refused row.
    fn takes(&mut self, start_us: u64, end_us: u64, cost: u64) -> Result<(), Grounded> {
        while self
            .ends
            .peek()
            .is_some_and(|Reverse(ended_us)| *ended_us <= start_us)
        {
            self.ends.pop();
        }
        let flying = self.ends.len() as u64;
        if flying.saturating_add(cost) > self.ceiling {
            return Err(Grounded::Full(flying));
        }
        if self.ends.capacity() == 0 {
            let most = usize::try_from(self.ceiling).ok();
            let room = most.and_then(|most| self.ends.try_reserve_exact(most).ok());
            room.ok_or(Grounded::Unheld)?;
        }
        self.ends.push(Reverse(end_us));
        Ok(())
    }
}

/// The rows of a rate part that end at or behind its span, the part's begin plus the workload's `saturation_s`.
/// A raw case starts a row of a rate part only on a turn whose first clock read stands inside the span, holds
/// at most the part's depth of rows in flight, and reads an end at or behind the span only behind every start
/// of the part: behind the starts of its last starting turn, or on a later turn. So the rows that end there
/// were in flight together behind the part's last start: they are at most the depth, and no row starts behind
/// the earliest of their ends.
///
/// The raw volume case holds their count from below as well, in one case. Its turn that starts a row starts
/// rows until the depth is in flight, ahead of the turn's one pick of completions: the queue it runs by has a
/// free entry for each command of `concurrency` objects, and it writes no part that filled the storage of its
/// rows. Where a part's last row starts at or behind the span, the turn that started it began inside the
/// span, behind every end read before it, and reads the end of each row of the depth it left in flight behind
/// that start: exactly the depth of rows end at or behind the span. A part whose last row starts inside the
/// span holds any count of them up to the depth, since the pick of its last starting turn may read an end
/// inside the span. The wire's pinger starts no row on a turn whose transport takes no request, so its turn
/// may leave fewer than the depth in flight, and a wire's part is held from above alone.
struct Drain {
    /// The end of the span, and `None` for the open part, which has no span.
    span_end_us: Option<u64>,
    depth: u64,
    /// The rows taken that end at or behind the span.
    late: u64,
    /// The earliest end of those rows, and the last microsecond a stamp holds while there is none.
    earliest_us: u64,
    /// Whether the file is the volume's, whose case leaves the depth in flight on a turn that starts a row.
    filled: bool,
    /// Whether a row taken starts at or behind the span. The part's last row then does: the rows stand in the
    /// order they started.
    started_late: bool,
}

impl Drain {
    /// Takes a row of the rate part `name` that starts at `start_us`, at or behind the start of each row taken
    /// before it, and ends at `end_us`. A row of the open part is taken as it is.
    ///
    /// # Errors
    ///
    /// The sentence for a row that starts behind the earliest end at or behind the span, and for the row that
    /// ends at or behind the span with the depth's count of rows that end there.
    fn takes(&mut self, name: &str, start_us: u64, end_us: u64) -> Result<(), String> {
        let Some(span_end_us) = self.span_end_us else {
            return Ok(());
        };
        if start_us > self.earliest_us {
            return Err(format!(
                "starts behind the end of a row of the part {name} that ended at or behind saturation_s"
            ));
        }
        if end_us >= span_end_us {
            if self.late == self.depth {
                let depth = self.depth;
                return Err(format!(
                    "ends at or behind saturation_s with the {depth} rows of the part {name} that end there"
                ));
            }
            self.late += 1;
            self.earliest_us = self.earliest_us.min(end_us);
        }
        self.started_late |= start_us >= span_end_us;
        Ok(())
    }

    /// Judges the rate part `name` at its closing line, behind its last row. The open part and a wire's part
    /// close as they are.
    ///
    /// # Errors
    ///
    /// The sentence for a volume's part whose last row starts at or behind the span and that holds another
    /// count of rows that end there than its depth.
    fn closes(&self, name: &str) -> Result<(), String> {
        if self.filled && self.started_late && self.late != self.depth {
            let (late, depth) = (self.late, self.depth);
            return Err(format!(
                "closes the part {name} with {late} rows that end at or behind saturation_s, and behind a row that starts there the raw volume case holds the part's depth of {depth} in flight"
            ));
        }
        Ok(())
    }
}

/// Which rows of the tape a part follows: the open section's steady span row for row, or the classes of the
/// saturation or of the load section in a cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Follows {
    Open,
    Saturation,
    Load,
}

/// What the schedule gives one row: its offset from the part's begin in the open part and `None` in a rate part,
/// whose rows are intended at their start; its operation, a write or a fill where `above` is set and a read or
/// a hit where it is not; and its class.
struct Expected {
    offset_us: Option<u64>,
    above: bool,
    class: u8,
}

/// What the schedule gives row `at` of a part, or `None` behind the open section's steady span.
fn expected(schedule: &Schedule, follows: Follows, at: usize) -> Option<Expected> {
    let cycled = |section: &[u8], above: bool| Expected {
        offset_us: None,
        above,
        class: section[at % section.len()],
    };
    match follows {
        Follows::Open => schedule.open().get(at).map(|entry| Expected {
            offset_us: Some(entry.offset_us),
            above: entry.above,
            class: entry.class,
        }),
        Follows::Saturation => Some(cycled(schedule.saturation(), false)),
        Follows::Load => Some(cycled(schedule.load(), true)),
    }
}

/// Reads one row of a part that begins at `begin_us`, holds it to what the schedule expects of it and returns it
/// with its start.
fn sample(
    which: Which,
    row: &[Value],
    begin_us: u64,
    expected: Option<Expected>,
) -> Result<(Sample, u64), String> {
    let [intended, start, end, op, class, outcome] = row else {
        return Err("is no row of six members".to_owned());
    };
    let stamps = (integer(intended), integer(start), integer(end));
    let words = (word(op), integer(class), word(outcome));
    let ((Some(intended), Some(start), Some(end)), (Some(op), Some(class), Some(outcome))) =
        (stamps, words)
    else {
        return Err("is no row of three stamps, an operation, a class and an outcome".to_owned());
    };
    let Some(expected) = expected else {
        return Err("stands behind the last row of the open section's steady span".to_owned());
    };
    if !(begin_us <= intended && intended <= start && start <= end) {
        return Err("holds stamps out of their order".to_owned());
    }
    let (due, source) = match expected.offset_us {
        Some(offset) => {
            let due = begin_us.checked_add(offset);
            let due =
                due.ok_or("is intended by the tape behind the last microsecond a stamp holds")?;
            (due, "the tape")
        }
        None => (start, "its start"),
    };
    if intended != due {
        return Err(format!(
            "is intended at {intended}, and {source} gives {due}"
        ));
    }
    let operation = which.ops()[usize::from(expected.above)];
    if op != operation {
        let held = match expected.offset_us {
            Some(_) => "its tape row's key gives",
            None => "its part holds",
        };
        return Err(format!(
            "holds the operation {op:?}, and {held} {operation:?}"
        ));
    }
    if class != u64::from(expected.class) {
        let taped = expected.class;
        return Err(format!(
            "holds the class {class}, and the tape gives {taped}"
        ));
    }
    let ok = match outcome {
        "ok" => true,
        failed if failed == which.failed() => false,
        _ => return Err(format!("holds the outcome {outcome:?}")),
    };
    let span_us = end - start;
    if span_us > SPAN_MAX_US {
        let half = which.word();
        return Err(format!(
            "ends {span_us} microseconds behind its start, and the {half}'s row lasts {SPAN_MAX_US} at most"
        ));
    }
    if which == Which::Wire && ok != (span_us < LOST_US) {
        let ruled = if ok { which.failed() } else { "ok" };
        return Err(format!(
            "holds the outcome {outcome:?} {span_us} microseconds behind its start, where the wire's row is {ruled:?}"
        ));
    }
    let sample = Sample {
        end_us: end,
        latency_us: end - intended,
        class: expected.class,
        above: expected.above,
        ok,
    };
    Ok((sample, start))
}

#[cfg(test)]
#[path = "raw_tests.rs"]
pub(crate) mod tests;
