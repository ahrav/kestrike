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
//! [`COUNTERS`] counts as an array in the order of [`COUNTER_NAMES`], or `null`. The client's member is
//! `null` where its port's read gave none. The owner's member on an opening line is `null` where the
//! responder answered that its read gave none: an opening ask with no answer within the pinger's wait of a
//! second ends the run ahead of the part, so no line of the part stands. The owner's member on a closing
//! line is `null` where the read gave none or no answer of the responder was taken within that wait. The
//! reader refuses a wire's rate part whose line lacks the member, and takes the member on no other line.
//!
//! What an accepted file holds:
//!
//! - The header names the workload's kind and digest, one of its seeds and a commit of 40 lowercase hexadecimal
//!   digits, and its `facts` follow the ceiling run's derivation: the volume's block is a power of two from 512
//!   to 4,096 bytes, its largest transfer a multiple of 4,096 bytes up to 256 KiB, and its `large_commands` the
//!   commands of the longest object at that block and transfer; the wire's `data_datagrams` are each class's
//!   `ceil((body + metadata) / 8192)`. No volume's file is one of a workload whose `raw_flush` is true or whose
//!   span is above [`SPAN_GIB_MAX`] GiB: the raw volume case refuses either plan. Ahead of their last two
//!   members the `facts` state two patch sets of the native install, which a raw case takes from the constants
//!   of the binding crate's library: `"install_patches"`, the digest on the `Patches` line of the build record
//!   of the install the case's executable linked, or `null` where that install gave none, and
//!   `"commit_patches"`, the digest of the patch set in the commit the executable was built from, each 64
//!   lowercase hexadecimal digits. The reader refuses a file whose two digests differ and one that states
//!   `null` for the install's: its writer linked an install of another patch set than its commit's, or one
//!   whose patch set no build record states, and no line of record is printed from it. The refusal names both
//!   members as the file states them, and so does the refusal of a header that lacks one of them, which holds
//!   other facts. The command holds the two files of a pair to one patch set, as it holds them to one commit.
//!   The `facts` end with `"plan_sha256"` and `"tape_sha256"`, each 64 lowercase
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
//! - A volume's header states its run's arm between `large_commands` and the two patch sets, as the raw volume
//!   case writes it, and a header that states neither member is the default run's. `"held_read_offset_bytes"`
//!   is the byte at the end of the workload's span: the run held one read of one block there in flight
//!   through its open part. Its file holds one line behind the open part's closing line, and behind that
//!   part's close reading of the statistics page where the file holds page lines,
//!   `{"held_read":{"ok":N,"error":N}}`, the held reads by outcome, one or more: they are counted apart from
//!   the rows and are held to no row's rule, and the open part's rows are held to the whole queue, of which
//!   the held read took one entry: that the longest object left the read an entry stays the case's rule.
//!   `"reads_only":true`, behind the held read's member where both
//!   stand, is a run that wrote nothing: its file holds the parts `open`, `read-1` and `read` alone, and its
//!   `open` holds the open section's rows of a key of the population, the reads, each with its tape row's
//!   offset and class. The reader holds a file to the arm its header states and to no other: a line of a held
//!   read's counts, a missing write part or an open part of the reads alone is refused under a header that
//!   does not state it.
//! - A volume's file holds the raw volume case's two readings of the volume's statistics page at every part,
//!   or a page line at none, as a file written ahead of those readings does; a file with a page line at some
//!   parts alone is refused. The reader tells a page line and a look by the name of the line's first member
//!   and not by its opening bytes, so white space inside a line changes nothing. The lines of a part's open
//!   reading stand ahead of its opening line and those of
//!   its close reading behind its closing line. A reading that returned a page is three lines:
//!   `{"page":AT,"asked_us":N,"returned_us":N,"sequence":N,"read":{"ops":N,"bytes":N,"time_us":N},"write":{"ops":N,"bytes":N,"time_us":N},"exceeded":{"volume_iops_us":N,"volume_throughput_us":N,"instance_iops_us":N,"instance_throughput_us":N}}`
//!   with `open` or `close` for `AT`, then `{"page_read_latency":[[LOWER_US,UPPER_US,COUNT],...]}` and
//!   `{"page_write_latency":[...]}`, each of [`PAGE_BINS`] bins at the most, so a line of bins of the longest
//!   figures stands inside [`LINE_MAX_BYTES`]. A reading that gave no page is the one line
//!   `{"page":AT,"state":STATE,"failed":REASON}`: its state, one word of `unanswered`, `out-of-sequence`,
//!   `unasked`, `lost` and `failed`, and its reason in words. Behind a reading that did not return or came
//!   out of sequence, the case
//!   asks no page and looks
//!   ahead of each later part whether the unanswered command has ended: one line
//!   `{"page_look":{"at_us":N,"command":WORD}}`, with `ended` or `not ended`, ahead of the part's open
//!   reading. The reader holds these lines to their form and their stamps to the case's order, by which a
//!   reading that returned a page stands outside every part's span and returned less than
//!   [`PAGE_BOUND_US`] behind its request. Each stamp is held against the one before it as its line is
//!   read, so a stamp out of its order is refused at the line that holds it, also where the file ends
//!   inside its reading. The reader holds the case's latch as well, by the
//!   `state` of each failed line and by no word of its reason, and refuses an order of lines the case cannot
//!   write: behind a reading that is `unanswered` or `out-of-sequence`, a reading that returned a page or
//!   holds another state than `unasked`, and an open reading with no look ahead of it; a reading that is
//!   `unasked`, and a look, with neither of those two before it; a look that reads `not ended` behind one
//!   that read `ended`; a reading that is `unanswered` whose next stamp, its part's begin or the next part's
//!   look, stands less than [`PAGE_BOUND_US`] behind the stamp ahead of the reading, since the case writes
//!   that state only that long behind the reading's request; a close reading that is `unanswered` behind a
//!   part's end that stands less than that bound below the last microsecond a stamp holds, at the file's
//!   last part as well, behind which no stamp follows; and a reading that is `lost`. The case ends its
//!   run at a reading that finds the
//!   device lost and writes neither reading and no line of that part, so no file it completed holds that
//!   state: a file that does is refused at the reading and is not read on as behind another failure, whether
//!   a part's lines stand behind the reading or it is the file's last line. A file whose failed lines hold no
//!   `state`, `{"page":AT,"failed":REASON}`, is one the case wrote ahead of that member. The reader takes it
//!   for its rows and holds its page lines to their form and their stamps to that order. No line of such a
//!   file names the reading that set the latch, so the reader holds its looks to what needs no failure's
//!   text: the case looks only once the latch is set, so a look behind a close reading that returned a page
//!   is refused, and from the file's first look on each later part holds its look, no look reads
//!   `not ended` behind one that read `ended`, and no reading returns a page. The reader reads no
//!   reading and no look from such a file: each reading of it is stated as [`STATELESS`], and
//!   [`Raw::stateless`] names the file. Of its open part's open reading, the run's first page request, it
//!   keeps one fact, in [`Raw::open_unread`]: whether that reading is a failed line. That form is the first
//!   unit's, and a file of it whose every reading returned a page holds no line that shows it. A call that
//!   names the volume's file as that form says so through [`Opened::named_first_unit`]: the reader then
//!   refuses a failed line with a `state` and a file that holds no page line, and states each reading of a
//!   file with no failed line as [`NAMED`], with no look. [`Raw::first_unit`] says that a file is of that
//!   form, by its own failed lines or by the call. A file that holds
//!   failed lines of both forms is refused, and a line
//!   out of form refuses a file of either. The reader compares two readings in one member alone, the
//!   sequence number: the driver numbers each reading it publishes upward, a failed one among them, so a
//!   returned page whose number does not rise above that of the returned page before it in the file by
//!   more than the count of the failed lines between the two is refused. A failed line holds no number of
//!   its own, and the file's first returned page, which has none before it, is held to no count. A pair's
//!   counters and bins are stated as the case
//!   read them. A wire's file holds no page line.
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
//!   [`Drain`] states it. A volume's rate part that holds a row holds its depth of rows or more, and none of
//!   them ends ahead of the start of the depth-th: the case's first turn of a part starts the depth's rows
//!   ahead of its first pick of completions, as [`Batch`] states it, and a row that ends in the microsecond
//!   of that start is read. Apart from those two rules the reader holds the depth from above alone: that a
//!   part kept its depth of rows in flight over its first `saturation_s` stays its raw case's rule. The
//!   volume's case holds the depth throughout. On the
//!   wire the depth is a target and an upper bound that the pinger refills toward: a send that the transport
//!   refuses leaves that turn below it, for either operation, and a part of hits starts toward the depth
//!   again on the first
//!   turn on which no receipt waits.
//! - Parts follow each other in time, the rows of a part stand in the order they started, and each row satisfies
//!   `begin_us <= intended_us <= start_us <= end_us <= part.end_us`.
//! - A row ends at most [`SPAN_MAX_US`] behind its start, the longest row a raw case's stamp holds. A row of the
//!   wire is `ok` where it ends less than [`LOST_US`] behind its start and `lost` where it ends that long or
//!   longer behind it, the wire case's rule of a lost exchange.
//!
//! A row's latency runs from its intended send to its end, so it holds the wait ahead of a late start. A part
//! keeps the longest such wait of its rows, a row's start less its intended send, which the record states for an
//! open part. An accepted file keeps 24 bytes a row, its start among them as the microseconds of its span: 768
//! MiB for a part of `bounds::COUNT_MAX` rows.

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

/// One row: its end, its latency from its intended send, its span from its start, its class, its operation
/// and whether its outcome is
/// `ok`. `above` names the operation: `false` for a read or a hit, `true` for a write or a fill. In the open
/// part that is the side of the row's tape key against the population; a rate part holds one operation, over
/// keys of the population.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    end_us: u64,
    latency_us: u64,
    span_us: u32,
    class: u8,
    above: bool,
    ok: bool,
}

// The figure the module's text and the tool's usage state for the memory of an accepted file's rows.
const _: () = assert!(size_of::<Sample>() == 24);

impl Sample {
    pub fn end_us(&self) -> u64 {
        self.end_us
    }

    /// `end_us - intended_us`.
    pub fn latency_us(&self) -> u64 {
        self.latency_us
    }

    /// `end_us - start_us`, at most [`SPAN_MAX_US`].
    pub fn span_us(&self) -> u64 {
        u64::from(self.span_us)
    }

    /// The row's start: its end less its span.
    pub fn start_us(&self) -> u64 {
        self.end_us - u64::from(self.span_us)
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

/// The allowance counters a port's read gives: the counts of packets the host's network allowances queued
/// or dropped.
pub const COUNTERS: usize = 5;
/// The counters' names in the port's order, inbound and outbound bandwidth first. A raw wire case writes a
/// port's counts in this order.
pub const COUNTER_NAMES: [&str; COUNTERS] = [
    "bw_in_allowance_exceeded",
    "bw_out_allowance_exceeded",
    "pps_allowance_exceeded",
    "conntrack_allowance_exceeded",
    "linklocal_allowance_exceeded",
];

/// One port's allowance counters at one bound of a wire's rate part, in the order of [`COUNTER_NAMES`], or
/// `None` where the file holds `null` for the port: its read gave none, or it is the responder's on a
/// part's closing line and no answer of the responder was taken within the pinger's wait of a second.
pub type Counts = Option<[u64; COUNTERS]>;

/// Both ports' allowance counters at one bound of a wire's rate part: the pinger's own port's, on the client
/// host, and the responder's, on the owner host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub client: Counts,
    pub owner: Counts,
}

/// One part of an accepted file: its name, its depth, its span, its rows in the file's order, the longest
/// wait of a row for its start, for a rate part of the wire's file the snapshots of both ports' allowance
/// counters ahead of its begin and behind its end, and for a part of a volume's file that holds them the
/// readings of the statistics page around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    name: &'static str,
    depth: u64,
    begin_us: u64,
    end_us: u64,
    samples: Vec<Sample>,
    lag_us: u64,
    counters: Option<[Snapshot; 2]>,
    pages: Option<Pages>,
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

    /// The readings of the volume's statistics page around the part, and `None` for a part of the wire and
    /// for a part of a volume's file that holds no page line.
    pub fn pages(&self) -> Option<&Pages> {
        self.pages.as_ref()
    }
}

/// The held read of a volume's run that held one: the held reads that completed with success and those that
/// completed with another status, as the line behind the file's open part counts them, apart from the rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldRead {
    pub ok: u64,
    pub failed: u64,
}

/// The most bins a histogram of the volume's statistics page holds.
pub const PAGE_BINS: usize = 64;
/// The bound of a reading of the volume's statistics page, in microseconds: the raw volume case's
/// `PAGE_BOUND_US`. The case writes a reading that the driver has not published at a read of its clock below
/// this bound behind the request as one that did not return, so a page returned less than it behind.
pub const PAGE_BOUND_US: u64 = 1_000_000;

/// One reading of the volume's statistics page that returned a page, as its three lines state it: the case's
/// clock at the request and at the return, the driver's sequence number of the reading, the operations, bytes
/// and microseconds of the reads and of the writes, the four times an allowance was exceeded in the lines'
/// order, and each histogram's bins as lower bound, upper bound and count. The stamps count microseconds on the
/// raw volume case's clock, as a row's do. Nothing here is a difference of two readings, and a return's stamp
/// is no age of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Counters {
    pub asked_us: u64,
    pub returned_us: u64,
    pub sequence: u64,
    pub read: [u64; 3],
    pub write: [u64; 3],
    pub exceeded: [u64; 4],
    pub read_latency: Vec<[u64; 3]>,
    pub write_latency: Vec<[u64; 3]>,
}

/// One reading of the volume's statistics page: the page's counters, or the reason in words of a reading that
/// gave none, as the raw volume case writes it for one that failed, did not return or was not asked. In a
/// file of the first unit's form, one of which [`Raw::first_unit`] is true, each reading holds the reader's
/// own reason, [`STATELESS`] or [`NAMED`], in the place of what the file states: such a reading says
/// nothing of whether the case's reading returned a page.
pub type Page = Result<Counters, String>;

/// The states of a reading that gave no page, the closed set of the raw volume case's `state`.
pub const STATES: [&str; 5] = ["unanswered", "out-of-sequence", "unasked", "lost", "failed"];

/// The first line of one reading of the volume's statistics page, as [`reading`] takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// A reading that returned a page: its stamps, its sequence number and its counts. The page's two
    /// lists of bins stand on the two lines behind this one, as [`bins`] takes them, and are empty here.
    Returned(Counters),
    /// A reading that gave no page: its `state`, where the line holds that member, and its reason, a text
    /// of one character or more.
    Failed {
        state: Option<String>,
        reason: String,
    },
}

/// The word of `page` and the reading that `value` states, where `value` is the first line of a reading in
/// one of the forms the module's text gives, its members in the form's order: the line of a returned page's
/// stamps and counts, or the line of a reading that gave none, with its `state` or without. `None` for
/// every other value. The word, the state and the stamps are held to nothing here: each reader holds them to
/// its own file's rules.
pub fn reading(value: &Value) -> Option<(&str, Reading)> {
    let three = |value: &Value| {
        let [ops, bytes, time] = members(value, ["ops", "bytes", "time_us"])?;
        Some([integer(ops)?, integer(bytes)?, integer(time)?])
    };
    let four = |value: &Value| {
        let keys = [
            "volume_iops_us",
            "volume_throughput_us",
            "instance_iops_us",
            "instance_throughput_us",
        ];
        let [first, second, third, fourth] = members(value, keys)?;
        Some([
            integer(first)?,
            integer(second)?,
            integer(third)?,
            integer(fourth)?,
        ])
    };
    let failed = |state: Option<&Value>, reason: &Value| {
        let state = match state {
            Some(state) => Some(word(state)?.to_owned()),
            None => None,
        };
        let reason = word(reason).filter(|reason| !reason.is_empty())?;
        let reason = reason.to_owned();
        Some(Reading::Failed { state, reason })
    };
    if let Some([page, state, reason]) = members(value, ["page", "state", "failed"]) {
        return Some((word(page)?, failed(Some(state), reason)?));
    }
    if let Some([page, reason]) = members(value, ["page", "failed"]) {
        return Some((word(page)?, failed(None, reason)?));
    }
    let keys = [
        "page",
        "asked_us",
        "returned_us",
        "sequence",
        "read",
        "write",
        "exceeded",
    ];
    let [page, asked, returned, sequence, read, write, exceeded] = members(value, keys)?;
    let counters = Counters {
        asked_us: integer(asked)?,
        returned_us: integer(returned)?,
        sequence: integer(sequence)?,
        read: three(read)?,
        write: three(write)?,
        exceeded: four(exceeded)?,
        read_latency: Vec::new(),
        write_latency: Vec::new(),
    };
    Some((word(page)?, Reading::Returned(counters)))
}

/// The bins of `value`, one line of a histogram's bins behind a reading's counters,
/// `{NAME:[[LOWER_US,UPPER_US,COUNT],...]}`: [`PAGE_BINS`] bins at the most, each two bounds and a count that
/// fits the page's four bytes.
///
/// # Errors
///
/// The words of the refusal, for no value, where the file ended there, and for a line of another form.
pub fn bins(value: Option<&Value>, name: &str) -> Result<Vec<[u64; 3]>, String> {
    let bin = |bin: &Value| match bin {
        Value::Array(bin) => match bin.as_slice() {
            [lower, upper, count] => {
                let count = integer(count).filter(|count| *count <= u64::from(u32::MAX))?;
                Some([integer(lower)?, integer(upper)?, count])
            }
            _ => None,
        },
        _ => None,
    };
    let bins: Option<Vec<[u64; 3]>> = match value.and_then(|value| members(value, [name])) {
        Some([Value::Array(bins)]) if bins.len() <= PAGE_BINS => bins.iter().map(bin).collect(),
        _ => None,
    };
    bins.ok_or_else(|| {
        format!("is no line {name} of at most {PAGE_BINS} bins behind a reading's counters")
    })
}

/// The reason the reader states for each reading of a volume's file whose failed page lines hold no `state`:
/// the file's own reasons and page values are not read.
pub const STATELESS: &str = "the file's failed page lines hold no state, the form the raw volume case wrote ahead of that member, and no reading is read from it";

/// The reason the reader states for each reading of a volume's file that the call names as the first unit's
/// form and that holds no failed page line: every reading of it returned a page, and none is read.
pub const NAMED: &str = "the call names the file as the first unit's form, the form the raw volume case wrote ahead of the member state, and no reading is read from it";

/// The look of the raw volume case, ahead of a part's open reading, at whether the page command that a
/// reading left unanswered has ended, behind a reading that did not return or one that came out of sequence:
/// the case's clock behind the look and what it found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub at_us: u64,
    pub ended: bool,
}

/// The readings of the volume's statistics page around one part: the one ahead of its begin, the one behind
/// its last completion and, behind a reading that did not return or came out of sequence, the look ahead of
/// the first. `unanswered` says that the part began while a page command of the case could still be
/// outstanding: behind a reading that did not return or came out of sequence, the part's own open reading
/// among them, with no look since that read `ended`. Such a part may hold that one command beside its rows,
/// which no row shows. In a file of the first unit's form the reader puts its own reason in both readings,
/// as [`Page`] states, with no look and `unanswered` unset: the three then state nothing of the run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pages {
    pub open: Page,
    pub close: Page,
    pub look: Option<Look>,
    pub unanswered: bool,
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
    stateless: bool,
    first_unit: bool,
    open_unread: bool,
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

    /// Whether the file is a volume's whose failed page lines hold no `state`, the form the raw volume case
    /// wrote ahead of that member. Each reading of such a file is stated as [`STATELESS`] and no part of it
    /// holds a look: the file is taken for its rows. A file of that form whose every reading returned a page
    /// holds no such line and is not stateless: [`first_unit`](Self::first_unit) names it where the call does.
    pub fn stateless(&self) -> bool {
        self.stateless
    }

    /// Whether the file is a volume's of the first unit's form: one that is [`stateless`](Self::stateless),
    /// or one that the call named as that form through [`Opened::named_first_unit`]. No reading and no look
    /// of such a file is read: each reading is stated as failed, by [`STATELESS`] or, where the file holds no
    /// failed line, by [`NAMED`].
    pub fn first_unit(&self) -> bool {
        self.first_unit
    }

    /// Whether the file is [`stateless`](Self::stateless) and the open reading of its open part is a failed
    /// line. That reading is the run's first page request, and the case asks a page between two parts
    /// alone. A failed line with no `state` does not say whether its page command ended, so that command
    /// may have stood unanswered beside the open part's rows. Where that reading returned a page, no page
    /// command was outstanding while the open part ran.
    pub fn open_unread(&self) -> bool {
        self.open_unread
    }
}

/// The span in which the turns begin that start a rate part's rows, in microseconds: the workload's
/// `saturation_s`. A row's start is a later reading of the clock than its turn's first and can stand at or
/// behind the span, as `Drain` takes it.
pub fn saturation_us(workload: &Workload) -> u64 {
    workload.saturation_s() * 1_000_000
}

/// The file's lines, each read into one buffer and refused above [`LINE_MAX_BYTES`] before it is parsed.
struct Lines<R> {
    source: R,
    at: usize,
    line: Vec<u8>,
    /// Set while `line` holds a line that [`leads`](Self::leads) read ahead, or the file's end
    /// found there: whether it was a line. The next [`advance`](Self::advance) takes it.
    ahead: Option<bool>,
}

impl<R: BufRead> Lines<R> {
    fn refused(&self, reason: impl Into<String>) -> Refused {
        Refused {
            line: self.at,
            reason: reason.into(),
        }
    }

    /// Whether the file holds a next line that is a JSON object whose first member `named` takes by its name.
    /// The line is told by that member and not by its bytes, so white space inside it changes nothing. A
    /// line that is no JSON value leads with no member, and is refused where it is read. The line is read
    /// ahead, held to the bound and the form of every line, and stays the next line
    /// [`advance`](Self::advance) gives.
    fn leads(&mut self, named: impl Fn(&str) -> bool) -> Result<bool, Refused> {
        let found = self.advance()?;
        self.ahead = Some(found);
        Ok(found
            && match reader::parse(&self.line) {
                Ok(Value::Object(members)) => members.first().is_some_and(|(name, _)| named(name)),
                _ => false,
            })
    }

    /// Reads the next line into `line`, without its line feed, and returns whether the file held one.
    fn advance(&mut self) -> Result<bool, Refused> {
        if let Some(found) = self.ahead.take() {
            return Ok(found);
        }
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
/// line of another form, which is no such line of the part, and for a line of a counted part whose first
/// member is not `part` with the part's `name`: a line that names another part is no line of this one,
/// whatever it holds behind the name, and the member's faults are for a line that names the part.
///
/// # Errors
///
/// For a counted part, a line of `keys` alone that names the part, and a line that names it and holds
/// exactly `keys` with `counters` behind them where `counters` is no snapshot. A line that names the part in
/// any other layout is `Ok(None)`, no line of the part, and takes the caller's words.
fn bounded<'v, const N: usize>(
    value: &'v Value,
    name: &str,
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
    let named = |(key, value): &(String, Value)| key == "part" && word(value) == Some(name);
    if !held.first().is_some_and(named) {
        return Ok(None);
    }
    if stamps.is_some() {
        return Err(
            "holds no counters of the two ports, which each line of a rate part of the wire holds",
        );
    }
    let Some(((member, counters), ahead)) = held.split_last() else {
        return Ok(None);
    };
    let Some(stamps) = listed(ahead, keys).filter(|_| member == "counters") else {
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

/// What the `facts` of a header state of the two patch sets, as a refusal names them: each member's text as
/// written, with a control byte escaped, `null`, a number by its digits, a boolean by its word, an array or
/// an object by its kind, or that the facts hold no such member.
fn patch_sets(facts: &Value) -> String {
    let shown = |key: &str| {
        let Value::Object(stated) = facts else {
            return "no member".to_owned();
        };
        match stated.iter().find(|(name, _)| name == key) {
            Some((_, Value::Text(text))) => format!("{text:?}"),
            Some((_, Value::Null)) => "null".to_owned(),
            Some((_, Value::Bool(stated))) => stated.to_string(),
            Some((_, Value::Integer(stated))) => stated.to_string(),
            Some((_, Value::Decimal(stated))) => stated.clone(),
            Some((_, Value::Array(_))) => "an array".to_owned(),
            Some((_, Value::Object(_))) => "an object".to_owned(),
            None => "no member".to_owned(),
        }
    };
    format!(
        "install_patches {} and commit_patches {}",
        shown("install_patches"),
        shown("commit_patches")
    )
}

/// Holds the two patch sets that `facts` state, `installed` and `committed`, to one digest, and returns it:
/// the file's writer linked an install of the patch set of the commit it was built from.
///
/// # Errors
///
/// Two digests that differ, `null` for the install's, and a member of another form, each with both members
/// as the file states them.
fn patched<'v>(
    facts: &Value,
    installed: &'v Value,
    committed: &'v Value,
) -> Result<&'v str, String> {
    fn digest(value: &Value) -> Option<&str> {
        word(value).filter(|text| sha256::is_hex(text))
    }
    let cause = match (installed, digest(installed), digest(committed)) {
        (_, Some(linked), Some(built)) if linked == built => return Ok(built),
        (_, Some(_), Some(_)) => {
            "its writer linked an install of another patch set than its commit's"
        }
        (Value::Null, _, Some(_)) => "the install its writer linked gave no patch set",
        _ => {
            "a patch set is 64 lowercase hexadecimal digits, and the install's is null where the install gave none"
        }
    };
    Err(format!("states {}: {cause}", patch_sets(facts)))
}

/// Checks a header's `facts` against the ceiling run's derivation for `workload`, the two patch sets they
/// state against each other, and the digest of the plan the
/// case ran by against the plan the tool prints for `workload`. Returns the one patch set the facts state,
/// their last member, the digest of the tape the case read, each class's commands at the volume's stated
/// block and transfer, which is empty for the wire, and the arm the facts of a volume state.
fn facts(
    which: Which,
    facts: &Value,
    workload: &Workload,
) -> Result<(String, String, Vec<u64>, Arm), String> {
    let unrounded = "belongs to a workload with an object too long to round";
    let totals = totals(workload).ok_or(unrounded)?;
    let (patches, planned, taped, commands, arm) = match which {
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
            let other = || {
                format!(
                    "holds other facts than the volume's three, those of its arm, install_patches, commit_patches and the digests of its plan and its tape; it states {}",
                    patch_sets(facts)
                )
            };
            // The members in the case's order: the three of every run, the held read's byte and `reads_only`
            // where the run's arm states them, the two patch sets and the two digests.
            let Value::Object(stated) = facts else {
                return Err(other());
            };
            let mut stated = stated.iter().peekable();
            let mut member = |key: &str| {
                let named = stated.next_if(|(name, _)| name == key);
                named.map(|(_, value)| value)
            };
            let three = ["sector_bytes", "transfer_bytes", "large_commands"].map(&mut member);
            let armed = (member("held_read_offset_bytes"), member("reads_only"));
            let last = [
                "install_patches",
                "commit_patches",
                "plan_sha256",
                "tape_sha256",
            ]
            .map(&mut member);
            let ([Some(installed), Some(committed), Some(planned), Some(taped)], None) =
                (last, stated.next())
            else {
                return Err(other());
            };
            let [Some(sector), Some(transfer), Some(commands)] =
                three.map(|member| member.and_then(integer))
            else {
                return Err(other());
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
                Some(None) => return Err(other()),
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
            ((installed, committed), planned, taped, cuts, arm)
        }
        Which::Wire => {
            let other = || {
                format!(
                    "holds other facts than the wire's datagram counts, install_patches, commit_patches and the digests of its plan and its tape; it states {}",
                    patch_sets(facts)
                )
            };
            let keys = [
                "data_datagrams",
                "install_patches",
                "commit_patches",
                "plan_sha256",
                "tape_sha256",
            ];
            let [counts, installed, committed, planned, taped] =
                members(facts, keys).ok_or_else(other)?;
            let stated = match counts {
                Value::Array(counts) => counts.iter().map(integer).collect(),
                _ => None,
            };
            let stated: Vec<u64> = stated.ok_or_else(other)?;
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
            (
                (installed, committed),
                planned,
                taped,
                Vec::new(),
                Arm::default(),
            )
        }
    };
    let patches = patched(facts, patches.0, patches.1)?;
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
    Ok((patches.to_owned(), taped.to_owned(), commands, arm))
}

/// What an accepted header gives its parts: its seed, its commit, the one patch set it states, the digest of
/// the tape its case read, each class's commands on the volume and the arm of the volume's run, as [`facts`]
/// returns them.
struct Head {
    seed: u64,
    commit: String,
    patches: String,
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
    let (patches, tape_sha256, commands, arm) = facts(which, stated, workload)?;
    Ok(Head {
        seed,
        commit: commit.to_owned(),
        patches,
        tape_sha256,
        commands,
        arm,
    })
}

/// What the page lines read so far leave of the raw volume case's latch. The reader holds it by the `state`
/// of each failed line and by no word of its reason, and in a file whose failed lines hold no `state` by
/// its looks alone.
#[derive(Clone, Copy, Debug, Default)]
struct Latch {
    /// Whether the file's failed page lines hold a `state`, from the first of them on: a file states it at
    /// each failed line or at none.
    stated: Option<bool>,
    /// A reading did not return or came out of sequence: from there on the case asks no page. A failed
    /// line's `state` says so, and in a file whose failed lines hold none the first look, which the case
    /// writes behind such a reading alone.
    silent: bool,
    /// A look behind that reading read `ended`.
    ended: bool,
    /// The reading read last did not return, and no stamp behind it is read yet: the case wrote it
    /// [`PAGE_BOUND_US`] or longer behind its request, so the next stamp stands that far behind the last.
    overdue: bool,
}

/// A file whose header is read and accepted, with what the header and its workload hold the parts to: the
/// workload's digest and the header's seed, which name the tape, the digest of the tape the case read, each
/// class's commands on the volume at the header's block and transfer, which is empty for the wire, the arm
/// of a volume's run, and the workload's `concurrency` and `saturation_s`. `latch` is what the page lines of
/// a volume's file leave of the case's latch as they are read, `sequence` the sequence number of the
/// returned page read last, 0 ahead of the first, and `failures` the count of the failed lines read behind
/// that page: the driver numbers its readings from 1 upward, a failed one among them. `named` says that the
/// call names the file as the first unit's form.
pub struct Opened<R> {
    which: Which,
    lines: Lines<R>,
    header: String,
    workload_sha256: String,
    seed: u64,
    commit: String,
    patches: String,
    tape_sha256: String,
    commands: Vec<u64>,
    arm: Arm,
    concurrency: u64,
    saturation_us: u64,
    latch: Latch,
    sequence: u64,
    failures: u64,
    named: bool,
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
            ahead: None,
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
            patches: head.patches,
            tape_sha256: head.tape_sha256,
            commands: head.commands,
            arm: head.arm,
            concurrency: workload.concurrency(),
            saturation_us: saturation_us(workload),
            latch: Latch::default(),
            sequence: 0,
            failures: 0,
            named: false,
        })
    }

    /// The file as one that the call names as the first unit's form, the form the raw volume case wrote
    /// ahead of the member `state` of a failed page line. The name is a volume's file's alone: the call's,
    /// resting on the build
    /// record of the case, since a file of that form whose every reading returned a page holds no line that
    /// shows it. [`read`](Self::read) holds a file so named to the form and reads no reading of it; a wire's
    /// file, which holds no page line, is refused under the name at its line 1.
    pub fn named_first_unit(mut self) -> Self {
        self.named = true;
        self
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The commit the header names under `built_from`.
    pub fn commit(&self) -> &str {
        &self.commit
    }

    /// The one patch set the header states as its install's and as its commit's.
    pub fn patches(&self) -> &str {
        &self.patches
    }

    /// Reads the file's parts against `schedule`, which is [`Schedule::of`] the workload the file was opened for
    /// and the header's seed: the five parts, or the open part and the two read parts of a volume's file whose
    /// header states a run that wrote nothing, with the line of a held read's counts behind the open part where
    /// the header states one. Two files of one workload and seed share one schedule.
    ///
    /// # Errors
    ///
    /// A schedule of another workload or seed than the header names, and a header whose `tape_sha256` is not the
    /// digest of the schedule's tape, each at line 1 and ahead of every part; a volume's file that the call
    /// names as the first unit's form and that holds no page line, at the line behind its header, where a
    /// line that is no JSON value keeps its own fault, and a wire's file so named at its line 1; and the
    /// first line
    /// that breaks the file's form or differs from the schedule, as the module's text states.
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
        // A volume's file holds both readings of the statistics page at every part, or a page line at none:
        // the line behind the header says which, by its first member.
        let paged = self.which == Which::Volume && self.lines.leads(|name| name == "page")?;
        // A file of the first unit's form holds both readings at every part. The line read ahead is read
        // as a value first, so a line that is no JSON value keeps its own fault.
        if self.named && !paged {
            if self.which == Which::Volume {
                self.lines.value()?;
            }
            return Err(self.lines.refused(
                "holds no page line, and the call names the file as the first unit's form, which holds both readings of the statistics page at every part",
            ));
        }
        let first = self.part(open, (Follows::Open, 0), (None, paged), (schedule, cap))?;
        let held_read = match self.arm.held_read {
            true => Some(self.held_line()?),
            false => None,
        };
        let mut parts = Vec::with_capacity(1 + rates.len());
        parts.push(first);
        for &(name, follows, depth) in rates {
            let before = (parts.last(), paged);
            parts.push(self.part(name, (follows, depth), before, (schedule, cap))?);
        }
        // No reading and no look is read from a file of the first unit's form: one whose failed page lines
        // hold no state, or one that the call names, which holds no failed line where every reading
        // returned a page.
        let stateless = self.latch.stated == Some(false);
        let first_unit = stateless || self.named;
        // The open part's open reading is the run's first page request: whether it is a failed line is
        // kept of such a file, ahead of the readings' replacement.
        let opened = parts[0].pages.as_ref();
        let open_unread = stateless && opened.is_some_and(|pages| pages.open.is_err());
        if first_unit {
            let reason = if stateless { STATELESS } else { NAMED };
            for part in &mut parts {
                let unread = || Err(reason.to_owned());
                part.pages = Some(Pages {
                    open: unread(),
                    close: unread(),
                    look: None,
                    unanswered: false,
                });
            }
        }
        match self.lines.advance()? {
            true => Err(self.lines.refused("stands behind the last part")),
            false => Ok(Raw {
                which: self.which,
                header: self.header,
                parts,
                held_read,
                stateless,
                first_unit,
                open_unread,
            }),
        }
    }

    /// Reads the line of a held read's counts, `{"held_read":{"ok":N,"error":N}}`, which the raw volume case
    /// writes behind the open part's closing line, and behind that part's close reading of the statistics
    /// page where the file holds page lines, in a run that held a read. The case submits the read ahead of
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

    /// Reads the part `name`, which follows `follows` at the depth `depth` and begins at or behind the end of
    /// `before`, the part ahead of it in the file:
    /// its opening line, its rows and its closing line. The open part holds the schedule's count of rows, and
    /// a rate part spans the workload's `saturation_s` or longer.
    ///
    /// In a file that is `paged` the part's two readings of the statistics page stand around those lines, as
    /// [`paged`](Self::paged) reads them, with a look ahead of the first where [`look`](Self::look) finds
    /// one, and their stamps and the case's latch are held as the module's text states them. In a volume's
    /// file that is not `paged` a page line ahead of the part or behind it is refused.
    fn part(
        &mut self,
        name: &'static str,
        (follows, depth): (Follows, u64),
        (before, paged): (Option<&Part>, bool),
        (schedule, cap): (&Schedule, u64),
    ) -> Result<Part, Refused> {
        let mix = "is a page line, and the file holds none at its first part: a volume's file holds both readings of the statistics page at every part or a page line at none";
        // A page line of any kind, a reading's, a look's or a line of bins, by its first member's name.
        let page_line = |name: &str| name.starts_with("page");
        let stray = !paged && self.which == Which::Volume;
        if stray && self.lines.leads(page_line)? {
            return Err(self.lines.refused(mix));
        }
        let after_us = before.map_or(0, |part| part.end_us);
        let behind = before.and_then(|part| part.pages.as_ref());
        let settled = before.map(|part| {
            let closed = behind.and_then(|pages| pages.close.as_ref().ok());
            closed.map_or(part.end_us, |page| page.returned_us)
        });
        // The stamp read last, with its name: each stamp of the part's page lines and of its two lines is
        // held to stand at or behind it as its own line is read, so a stamp out of its order is refused at
        // the line that holds it, whatever stands behind that line.
        let mut last =
            settled.map(|stamp_us| ("the part before it and its close reading", stamp_us));
        let look = match paged {
            true => self.look(name)?,
            false => None,
        };
        if paged {
            let returned = behind.is_some_and(|pages| pages.close.is_ok());
            self.looked(name, look, returned)?;
        }
        if let Some(look) = look {
            self.ordered(name, last, ("its look", look.at_us))?;
            self.waited(name, "its look", look.at_us - settled.unwrap_or(0))?;
            last = Some(("its look", look.at_us));
        }
        let opened = match paged {
            true => Some(self.paged(name, "open", last)?),
            false => None,
        };
        if let Some(Ok(page)) = &opened {
            last = Some(("its open reading's return", page.returned_us));
        }
        // The latch at the part's begin: set, and by no look read as ended.
        let unanswered = self.latch.silent && !self.latch.ended;
        let (begin_us, ahead) = self.opening(name, depth, after_us)?;
        self.ordered(name, last, ("its begin", begin_us))?;
        self.waited(name, "its begin", begin_us - settled.unwrap_or(0))?;
        let held = (follows, schedule);
        let (samples, (end_us, after), lag_us) = self.rows(name, (begin_us, depth), held, cap)?;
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
        if let Some(fault) = fault {
            return Err(self.lines.refused(format!("the part {name} {fault}")));
        }
        let closed = match paged {
            true => Some(self.paged(name, "close", Some(("its end", end_us)))?),
            false => None,
        };
        // A close reading that did not return was written the case's bound or longer behind its request,
        // which stands at or behind the part's end. The look of the next part holds that wait where one
        // follows. An end with no stamp that far behind it shows the fault at every part, the file's last
        // among them, behind which no stamp stands.
        if self.latch.overdue && end_us.checked_add(PAGE_BOUND_US).is_none() {
            return Err(self.lines.refused(format!(
                "the close reading of the part {name} is unanswered behind the part's end at {end_us}, and the raw volume case writes that state {PAGE_BOUND_US} or longer behind the reading's request, behind the last microsecond a stamp holds"
            )));
        }
        if stray && self.lines.leads(page_line)? {
            return Err(self.lines.refused(mix));
        }
        let pages = opened.zip(closed);
        let pages = pages.map(|(open, close)| Pages {
            open,
            close,
            look,
            unanswered,
        });
        Ok(Part {
            name,
            depth,
            begin_us,
            end_us,
            samples,
            lag_us,
            counters: ahead.zip(after).map(<[Snapshot; 2]>::from),
            pages,
        })
    }

    /// Holds a stamp of the part `name` to the case's order at the line that holds it, the line read last:
    /// the stamp `stamp_us`, which `what` names, stands at or behind `before`, the stamp read last ahead of
    /// it with its name, where one stands.
    ///
    /// # Errors
    ///
    /// A stamp that stands ahead of the one before it, with the names of the two.
    fn ordered(
        &self,
        name: &str,
        before: Option<(&str, u64)>,
        (what, stamp_us): (&str, u64),
    ) -> Result<(), Refused> {
        match before {
            Some((ahead, before_us)) if stamp_us < before_us => Err(self
                .lines
                .refused(format!("the part {name}: {what} stands ahead of {ahead}"))),
            _ => Ok(()),
        }
    }

    /// Holds the first stamp behind a reading that did not return to the case's bound, at the line that
    /// holds it, the line read last: the look of a part behind a close reading, and the begin of a part
    /// behind its own open reading, stands `waited_us` behind the stamp ahead of that reading, and the case
    /// asks a reading behind that stamp and waits out the bound. `what` names the stamp. The stamp is the
    /// first behind the reading, so the reader looks for no second.
    ///
    /// # Errors
    ///
    /// A wait below [`PAGE_BOUND_US`] behind a reading that did not return.
    fn waited(&mut self, name: &str, what: &str, waited_us: u64) -> Result<(), Refused> {
        if std::mem::take(&mut self.latch.overdue) && waited_us < PAGE_BOUND_US {
            return Err(self.lines.refused(format!(
                "the part {name}: {what} stands {waited_us} microseconds behind the stamp ahead of a reading that did not return, and the raw volume case writes that state {PAGE_BOUND_US} or longer behind the reading's request"
            )));
        }
        Ok(())
    }

    /// Reads the line of a look, `{"page_look":{"at_us":N,"command":WORD}}` with `ended` or `not ended` for
    /// `WORD`, where one stands ahead of the open reading of the part `name`: the raw volume case writes one
    /// ahead of each part's open reading behind a reading that did not return or came out of sequence. `None`
    /// where the next line is
    /// none.
    ///
    /// # Errors
    ///
    /// A line that leads with a look's member and is of another form.
    fn look(&mut self, name: &str) -> Result<Option<Look>, Refused> {
        if !self.lines.leads(|name| name == "page_look")? {
            return Ok(None);
        }
        let value = self.lines.value()?;
        let look = value
            .as_ref()
            .and_then(|value| members(value, ["page_look"]));
        let look = look.and_then(|[look]| members(look, ["at_us", "command"]));
        let ended = |command: &Value| match word(command) {
            Some("ended") => Some(true),
            Some("not ended") => Some(false),
            _ => None,
        };
        match look.map(|[at, command]| (integer(at), ended(command))) {
            Some((Some(at_us), Some(ended))) => Ok(Some(Look { at_us, ended })),
            _ => Err(self.lines.refused(format!(
                "is no look at a page command ahead of the part {name}"
            ))),
        }
    }

    /// Holds the look of the part `name`, or the lack of one, to the case's latch and takes what the look
    /// read into it. `returned` says whether the reading behind the look, the close reading of the part
    /// before, returned a page. A file whose failed page lines hold no `state` names no reading that set
    /// the latch, and its looks are held to what needs no failure's text: the case looks only once the
    /// latch is set, so the close reading behind a look gave no page, and a look there sets the latch for
    /// the arms below and for each reading from its part on.
    ///
    /// # Errors
    ///
    /// A part with no look behind a reading that did not return or came out of sequence, a part with a look
    /// and no such reading before it, a look that reads `not ended` behind one that read `ended`, and, in a
    /// file whose failed page lines hold no `state`, a look behind a close reading that returned a page.
    fn looked(&mut self, name: &str, look: Option<Look>, returned: bool) -> Result<(), Refused> {
        if self.latch.stated == Some(false) && look.is_some() {
            if returned {
                return Err(self.lines.refused(format!(
                    "the part {name} holds a look behind a close reading that returned a page, and the raw volume case looks only behind a reading that did not return or came out of sequence, behind which it asks no page"
                )));
            }
            self.latch.silent = true;
        }
        let fault = match look {
            None if self.latch.silent => {
                "holds no look, and a reading before it did not return or came out of sequence"
            }
            Some(_) if !self.latch.silent => {
                "holds a look, and no reading before it did not return or came out of sequence"
            }
            Some(look) if self.latch.ended && !look.ended => {
                "holds a look that reads not ended, and a look before it read ended"
            }
            _ => {
                self.latch.ended |= look.is_some_and(|look| look.ended);
                return Ok(());
            }
        };
        Err(self.lines.refused(format!("the part {name} {fault}")))
    }

    /// Takes the `state` of the failed line of the reading `at` the `open` or the `close` of the part `name`
    /// into the case's latch: `unanswered` and `out-of-sequence` set it, and behind either each reading is
    /// `unasked`. The words of the line's reason are not read.
    ///
    /// # Errors
    ///
    /// A state in a file whose earlier failed lines hold none, a state in a file that the call names as the
    /// first unit's form, a state outside the closed set, the state
    /// `lost`, which no file the case completed holds, another state
    /// than `unasked` behind a reading that did not return or came out of sequence, and `unasked` with no such
    /// reading before it.
    fn failed(&mut self, name: &str, at: &str, state: &str) -> Result<(), Refused> {
        if self.latch.stated == Some(false) {
            return Err(self.lines.refused(
                "is a failed page line with a state, and the file holds one with none: a file states it at each failed line or at none",
            ));
        }
        if self.named {
            return Err(self.lines.refused(
                "is a failed page line with a state, and the call names the file as the first unit's form, whose failed page lines hold none",
            ));
        }
        self.latch.stated = Some(true);
        let silent = self.latch.silent;
        let fault = match state {
            "lost" => {
                "holds the state \"lost\", and the raw volume case ends its run at a reading that finds the device lost, with neither reading and no line of that part written"
                    .to_owned()
            }
            "unanswered" | "out-of-sequence" | "failed" if silent => format!(
                "holds the state {state:?} behind a reading that did not return or came out of sequence, where the raw volume case asks no page and writes each reading as unasked"
            ),
            "unasked" if !silent => {
                "holds the state \"unasked\", and no reading before it did not return or came out of sequence"
                    .to_owned()
            }
            "unanswered" | "out-of-sequence" => {
                self.latch.silent = true;
                self.latch.overdue = state == "unanswered";
                return Ok(());
            }
            "unasked" | "failed" => return Ok(()),
            _ => format!(
                "holds the state {state:?}, which is none of unanswered, out-of-sequence, unasked, lost and failed"
            ),
        };
        Err(self
            .lines
            .refused(format!("the {at} reading of the part {name} {fault}")))
    }

    /// Reads one reading of the volume's statistics page, `at` the `open` or the `close` of the part `name`,
    /// in either form the module's text gives: the three lines of a reading that returned a page, or the one
    /// line of a reading that gave none, whose reason holds a character or more, with its `state` or, in a
    /// file whose failed lines hold none, without. A failed line's state is taken into the case's latch, as
    /// [`failed`](Self::failed) holds it. `before` is the stamp read last ahead of the reading, with its
    /// name: a returned page's request is held to stand at or behind it at the reading's first line, the
    /// line that holds the page's stamps, ahead of its two lines of bins.
    ///
    /// # Errors
    ///
    /// A file that ends there, a first line that is no reading at `at`, in either form, a reading that
    /// returns ahead of its request or holds the sequence number 0, the first the driver gives being 1, a
    /// reading that returned a page [`PAGE_BOUND_US`] or longer behind its request, a
    /// reading that returned a page behind one that did not return or came out of sequence, a failed line
    /// with no `state` in a file whose earlier failed lines hold one, what [`failed`](Self::failed) refuses,
    /// a request that stands ahead of `before`, a sequence number that does not rise above that of the
    /// returned page before it in the file, or rises above it by no more than the count of the failed lines
    /// between the two, and a line of bins that is missing or of another form.
    fn paged(
        &mut self,
        name: &str,
        at: &str,
        before: Option<(&str, u64)>,
    ) -> Result<Page, Refused> {
        let formless = format!(
            "is no {at} reading of the statistics page of the part {name}, and the file holds both readings of every part"
        );
        let line = self.lines.value()?;
        let read = line.as_ref().and_then(reading);
        let Some((_, read)) = read.filter(|(stated, _)| *stated == at) else {
            return Err(self.lines.refused(formless));
        };
        let page = match read {
            Reading::Returned(page) => page,
            Reading::Failed { state, reason } => {
                match state {
                    Some(state) => self.failed(name, at, &state)?,
                    None if self.latch.stated == Some(true) => {
                        return Err(self.lines.refused(
                            "is a failed page line with no state, and the file holds one with a state: a file states it at each failed line or at none",
                        ));
                    }
                    None => self.latch.stated = Some(false),
                }
                self.failures += 1;
                return Ok(Err(reason));
            }
        };
        let (asked_us, returned_us, sequence) = (page.asked_us, page.returned_us, page.sequence);
        if returned_us < asked_us || sequence == 0 {
            let fault = format!(
                "the {at} reading of the part {name} returns ahead of its request or holds the sequence number 0"
            );
            return Err(self.lines.refused(fault));
        }
        let waited_us = returned_us - asked_us;
        if waited_us >= PAGE_BOUND_US {
            let fault = format!(
                "the {at} reading of the part {name} returned {waited_us} microseconds behind its request, and the raw volume case writes a reading that did not return inside {PAGE_BOUND_US} as one that gave no page"
            );
            return Err(self.lines.refused(fault));
        }
        if self.latch.silent {
            let fault = format!(
                "the {at} reading of the part {name} returned a page behind a reading that did not return or came out of sequence, where the raw volume case asks no page"
            );
            return Err(self.lines.refused(fault));
        }
        self.ordered(
            name,
            before,
            (&format!("its {at} reading's request"), asked_us),
        )?;
        // The driver numbers its readings upward, and a failed line holds no number of its own: the number
        // is held against that of the returned page read last.
        if sequence <= self.sequence {
            let fault = format!(
                "the {at} reading of the part {name} holds the sequence number {sequence}, which does not rise above the {} of the returned page before it: the driver numbers its readings upward",
                self.sequence
            );
            return Err(self.lines.refused(fault));
        }
        // A failed reading took a number of the driver's as well, so behind a returned page the next one
        // rises above it by more than the failed lines between the two. The file's first returned page has
        // none before it and is held to no count.
        if self.sequence != 0 && sequence - self.sequence <= self.failures {
            let fault = format!(
                "the {at} reading of the part {name} holds the sequence number {sequence}, which rises above the {} of the returned page before it by no more than the count of the failed lines between the two, {}: the driver numbers a failed reading as well",
                self.sequence, self.failures
            );
            return Err(self.lines.refused(fault));
        }
        (self.sequence, self.failures) = (sequence, 0);
        let read_latency = self.bins("page_read_latency")?;
        let write_latency = self.bins("page_write_latency")?;
        Ok(Ok(Counters {
            read_latency,
            write_latency,
            ..page
        }))
    }

    /// Reads one line of a histogram's bins behind a reading's counters, as [`bins`] takes it.
    ///
    /// # Errors
    ///
    /// A file that ends there and a line of another form.
    fn bins(&mut self, name: &str) -> Result<Vec<[u64; 3]>, Refused> {
        let value = self.lines.value()?;
        bins(value.as_ref(), name).map_err(|reason| self.lines.refused(reason))
    }

    /// Reads the rows of the part `name`, which begins at `begin_us` and has the depth `depth`, up to its
    /// closing line, and returns them with the part's end, the snapshot its closing line holds where the part
    /// is a rate part of the wire's, and the largest start of a row behind its intended
    /// send. Each row is held to what `schedule` gives it and starts at or behind the row before it. A rate part
    /// holds at most `depth` rows in flight and at most `depth` rows that end at or behind its span, none of
    /// them ahead of a later row's start, as [`Drain`] holds them, and a volume's rate part whose last row
    /// starts at or behind its span exactly `depth` of them, which the part's closing line is held to; a
    /// volume's rate part holds none of its first `depth` rows ended ahead of the start of the last of them,
    /// and `depth` rows or more where it holds a row, as [`Batch`] holds them; the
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
    /// closing line of a volume's rate part that [`Batch::closes`] or [`Drain::closes`] refuses, a file that
    /// ends ahead of the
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
        // A volume's rate part has a first batch of its depth, and no other part has one.
        let mut batch = Batch {
            depth: match self.which {
                Which::Volume => depth,
                Which::Wire => 0,
            },
            started: 0,
            earliest_us: u64::MAX,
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
                let batched = batch.closes(name);
                batched.map_err(|reason| self.lines.refused(reason))?;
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
            let batched = batch.takes(name, start_us, sample.end_us);
            batched.map_err(|reason| self.lines.refused(reason))?;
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
        let opened = bounded(
            &value,
            name,
            ["part", "depth", "begin_us"],
            self.counted(depth),
        );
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
    let closed = bounded(value, name, ["part", "end_us"], counted);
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

/// The first rows of a volume's rate part, up to its depth: the rows the raw volume case starts on the part's
/// first turn. That turn starts rows until the depth is in flight, ahead of its one pick of completions: the
/// queue the case runs by has a free entry for each command of `concurrency` objects, and it writes no part
/// that filled the storage of its rows. The case reads the clock for a row's end only behind a pick. So a part
/// that holds a row holds its depth of rows or more, and none of its rows ends ahead of the start of the
/// depth-th. A row may end in the microsecond of that start, since the clock counts microseconds. A part that
/// holds no row is one whose first turn began at or behind its span's end, and has no first batch. Neither
/// has a wire's part, whose pinger starts no row on a turn whose transport takes no request, nor the open
/// part, which has no depth.
struct Batch {
    /// The rows the part's first turn starts: the depth of a volume's rate part, and 0 for every other part.
    depth: u64,
    /// The rows taken, up to `depth`.
    started: u64,
    /// The earliest end of those rows, and the last microsecond a stamp holds while there is none.
    earliest_us: u64,
}

impl Batch {
    /// Takes a row of the part `name` that starts at `start_us`, at or behind the start of each row taken
    /// before it, and ends at `end_us`. A row behind the depth-th is taken as it is.
    ///
    /// # Errors
    ///
    /// The sentence for the depth-th row where it starts behind the end of a row before it.
    fn takes(&mut self, name: &str, start_us: u64, end_us: u64) -> Result<(), String> {
        if self.started == self.depth {
            return Ok(());
        }
        self.started += 1;
        if self.started == self.depth && start_us > self.earliest_us {
            let depth = self.depth;
            return Err(format!(
                "starts behind the end of a row of the part {name} as one of its first {depth} rows, which the raw volume case starts ahead of the part's first pick of completions"
            ));
        }
        self.earliest_us = self.earliest_us.min(end_us);
        Ok(())
    }

    /// Judges the part `name` at its closing line, behind its last row.
    ///
    /// # Errors
    ///
    /// The sentence for a part that holds a row and fewer rows than its depth.
    fn closes(&self, name: &str) -> Result<(), String> {
        if self.started != 0 && self.started < self.depth {
            let (started, depth) = (self.started, self.depth);
            return Err(format!(
                "closes the part {name} with {started} rows, and the raw volume case starts the part's depth of {depth} ahead of its first pick of completions"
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
    let Ok(span) = u32::try_from(span_us) else {
        let half = which.word();
        return Err(format!(
            "ends {span_us} microseconds behind its start, and the {half}'s row lasts {SPAN_MAX_US} at most"
        ));
    };
    if which == Which::Wire && ok != (span_us < LOST_US) {
        let ruled = if ok { which.failed() } else { "ok" };
        return Err(format!(
            "holds the outcome {outcome:?} {span_us} microseconds behind its start, where the wire's row is {ruled:?}"
        ));
    }
    let sample = Sample {
        end_us: end,
        latency_us: end - intended,
        span_us: span,
        class: expected.class,
        above: expected.above,
        ok,
    };
    Ok((sample, start))
}

#[cfg(test)]
#[path = "raw_tests.rs"]
pub(crate) mod tests;
