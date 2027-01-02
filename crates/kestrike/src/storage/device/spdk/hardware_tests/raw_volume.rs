//! The raw volume case of a device kind's ceiling run: reads and writes of the workload's objects on the bound
//! volume, each command submitted to the SPDK driver and each completion picked from it by the case itself.
//!
//! [`the_raw_volume_is_timed`] runs on the owner host, as root and alone in its process, as the volume cases of the
//! parent module do. Beside `KESTRIKE_MAPPINGS` it reads four environment values: `KESTRIKE_RAW_PLAN`, the file
//! `measure-raw-pair plan` printed for the workload; `KESTRIKE_RAW_TAPE`, the tape of the workload and the run's
//! seed; `KESTRIKE_RAW_COMMIT`, the 40 lowercase hexadecimal digits of the commit the executable was built from;
//! and `KESTRIKE_RAW_SAMPLES`, an absolute path that holds no entry, where the raw samples file stands once the
//! case passed. The case creates the file under a second name, that path with the suffix [`PENDING`], which
//! holds no entry either, and gives it the path as its last act, behind every check of its verdict: by a hard
//! link, which replaces no entry, the second name's removal and a sync of the directory. So the file appears at
//! `KESTRIKE_RAW_SAMPLES` only behind a verdict that passed, and a run that failed ahead of that act leaves its
//! file, whole or in part, under the second name, or none. The case's exit status is still the verdict: the
//! removal and the sync follow the link, so a case that fails or is stopped while it settles the name can
//! leave the file at the path. `measure-raw-pair lines` is given the file of a case that exited 0, and no
//! other.
//! The file's directory and every directory above it, on the path as given and on its canonical form, is owned by
//! root or the running user and writable by neither its group nor others, as [`private_state_dir`] checks it, so a
//! private directory below a shared one, a sticky `/tmp` among them, is refused. A link on the way is taken where
//! root or the running user owns it, and every entry its target leads through is held to the same rule. The path
//! ends in the file's name: one that goes on behind it, by a separator or a `.`, is refused, and so is one whose
//! file name ends in the second name's suffix. The prefill overwrites the first `volume_gib` GiB of the volume,
//! so the volume is one the cell may wipe.
//!
//! A run may set two further values, each to `1` and to nothing else: `KESTRIKE_RAW_HELD_READ`, by which it keeps
//! one read in flight through the open part, as HELD states it, and `KESTRIKE_RAW_READS_ONLY`, by which it writes
//! nothing, as READS-ONLY states it. A run that sets neither is the default run, which the other rules describe.
//!
//! The rules the case keeps:
//!
//! - RAW-NO-CACHE: the SPDK driver is the one layer between the case and the device. The case attaches it as the
//!   driver-level cases of the parent module do, submits each command and picks each completion.
//! - LENGTH: an object's range is its body and metadata bytes rounded up to the device's logical block, as the
//!   driver reports it. A range no longer than the driver's largest transfer is one command. A longer one is split
//!   at that transfer, its commands are submitted together, and its row ends at the last completion.
//! - OFFSET: a read of key `k` starts at `4096 * (splitmix(k) % starts)`, where `starts` counts the 4,096-byte
//!   starts of the span that leave the object inside it, so every read lies in the prefilled span. A write starts at
//!   the next free 4,096-byte start, counted from the span's start, and at the span's start again once it would
//!   pass the span's end.
//! - EXTENT: the prefill writes every byte of the plan's span, the first `volume_gib` GiB of the volume, and the
//!   measuring volume holds blocks above the span that a run must not write. So a plan whose span is above 95 GiB
//!   is refused, and so is a span that reaches the volume's last whole block: a span ends one logical block below
//!   the capacity the device layer validates, or lower. Both refusals stand where the span is fixed, ahead of the
//!   prefill and of the samples header. The rig holds each range to the span once more where it submits it,
//!   ahead of the range's first command, and ends the case on a range that ends behind the span. A write
//!   command is held to the span again where it takes its queue entry, and the held read of HELD is the one
//!   range that starts at the span's end.
//! - SPAN: a row's `start_us` is the clock read at the submit of its first command, and its `end_us` the clock read
//!   behind the pick that returned its last completion. A row the queue cannot take whole waits and keeps its
//!   intended send. The buffers are reserved and touched before a part starts, and a part runs inside that memory
//!   and the rows' storage. A part ends the case when a minute passes with a command outstanding and no
//!   completion, and when a row ends more than 2^32 - 1 microseconds behind its start, the longest span its
//!   stamp holds, at the pick that returned its last completion. The run holds each clock read to the read
//!   before it: a read that stands below it, which a clock that only rises does not give, counts as that
//!   earlier read, so no span, no part's time and no minute is counted from a later read to an earlier one.
//!   From the read that fell on the run submits nothing: a part starts no further row, whatever is left of
//!   its time or of its rows, the prefill starts no further queue, no page is asked and a wait for a page
//!   ends. The reads then stand still for as long as the clock reads below its old mark, so no minute
//!   passes by them: the part picks what it issued by no clock and counts its patience in picks, 1,024 in a
//!   row that return no completion with a command outstanding, from none again at each pick that returns
//!   one, the case parked a millisecond behind each pick that returns none but the one that ends the count.
//!   At that count it ends the case as it does at the minute: by an unwind that the caller answers with the
//!   process's abort, ahead of any new use of a buffer that an outstanding command still holds. A part of
//!   whose clock no read fell counts no pick and parks behind none. The run ends with the name of the part
//!   the read stood in or ahead of, behind the step the read stood in, with no row's command and no held
//!   read outstanding and none of the part's rows written. It names the fall ahead of what that step itself
//!   ended with: a step that met a read that fell may have ended early, and its last read can fall behind
//!   all of its work, as a rate part's end read can. The fall is told ahead of the step's result either
//!   way, so the prefill's refusal of a failed write, a reading's of a lost device and a part's of a
//!   refused command each give way to the fall where one stands beside it.
//! - ROWS: a part holds at most 2^25 rows, the count the tool's reader takes of one part. The rows' storage is one
//!   allocation of 16 bytes a row, at most 512 MiB, reserved and touched before the attach: room for the open
//!   section's rows inside `steady_s`, for 300,000 rows a second of `saturation_s` up to the 2^25, and for one
//!   queue of prefill commands. A tape whose open section holds more than 2^25 rows inside `steady_s` is refused
//!   before the attach, and a rate part that fills the storage ends the case with no line of the part written.
//!   Above a `saturation_s` of 111 seconds the 2^25 rows, and not the 300,000 rows a second, bound the rate a
//!   part can hold: 2^25 rows divided by the part's `saturation_s`.
//! - FLUSH: the driver's commands are read, write and reservation. A plan whose `raw_flush` is true asks for a
//!   flush behind each write, so the case refuses it, and the case runs only on a volume whose Identify data
//!   admits durable completions: whole, of the attached volume, and reporting the volatile write cache absent.
//! - HELD: where `KESTRIKE_RAW_HELD_READ` is `1`, one read of one logical block of the device, as the driver
//!   reports it, is in flight through the open part: the block at the span's end, the first above the stream's
//!   span, which the shape leaves below the device's capacity. The read is submitted ahead of the part's begin
//!   and again on the turn whose pick returned its completion, in the part's own loop, and its last completion
//!   is picked behind the part's end. It takes one entry of the queue and opens no row: its completions are
//!   counted apart from the stream's rows, on a line of their own behind the open part. A plan whose longest
//!   object takes every command of the granted queue is refused with the plans the driver cannot run, ahead of
//!   the samples file's creation, since that object would find no room beside the read. The minute of SPAN
//!   runs for the read by its own completions and for a row's command by the rows' completions, so a read that
//!   completes turn after turn does not cover a row's command that does not. No rate part holds the read. The
//!   case holds the block the driver reports; how the volume serves that read is not the case's to state.
//!   "In flight" is the host's custody from the submit, as a row's `start_us` is: the driver's queue pair
//!   submits delayed, so the device takes a held read at the part's next pick, with that turn's rows. In an
//!   open part with no row the first pick stands behind the part's end, so the held read can reach the device
//!   behind the part's close, and the count of such a part says nothing of the device.
//! - READS-ONLY: where `KESTRIKE_RAW_READS_ONLY` is `1`, the run writes nothing. It makes no prefill, runs of
//!   the open section the rows of a key of the population alone, its reads, each at its tape row's offset, and
//!   runs neither write part. Its reads lie in the plan's span as an earlier run left it: a default run of the
//!   case on this volume, by a plan of this `volume_gib` or of a greater, prefilled every byte of the span. The
//!   case reads the span as it stands and cannot tell a span that no run filled.
//! - PAGE: the case takes a reading of the device's statistics page twice for each part, ahead of the part's
//!   begin and behind its last completion, through the driver's sequenced reading of that page. Each reading
//!   is one request of the case, until a reading does not return or comes out of sequence, and none behind
//!   that, as stated below. Behind its request the case makes one service call of the driver after another,
//!   with the clock read behind each, until the driver has published the reading or the bound has passed:
//!   one call at the least and no fixed count, as many as the driver takes to poll its own list read, to
//!   submit the page command and to find it answered. No page is asked
//!   with a command outstanding, a row's or the held read, and nothing is asked or looked at inside a part: the
//!   page command is submitted, polled and answered between the parts, so the prefill stands outside every pair
//!   of readings and no row's span holds a page command. The driver's own read of the Changed Namespace List,
//!   which it submits behind each page command that ended, stands outstanding across the part that follows
//!   and is polled at the next service call the case makes, the first of a reading it asks or a look's: the
//!   case makes no service call inside a part,
//!   so nothing is submitted to the admin queue and nothing is polled there. A pair's two readings stand
//!   around the part with its
//!   drain, from ahead of its begin to behind the last completion it picked, and name no narrower span. A
//!   reading that fails is written with its reason and ends nothing, but for one that finds the driver's
//!   device lost: the run ends at that reading, between two parts, ahead of the next part's first submit. A
//!   reading that does not return inside
//!   [`PAGE_BOUND_US`], or that the driver publishes under another number than the next, ends nothing either:
//!   the case asks no further page of the attachment, writes each later
//!   reading as one it did not ask, and looks once at each later part's open, by one service call of the driver
//!   ahead of the part's begin, whether the unanswered command has ended, by its late return or by the driver's
//!   abandoning it. The look reads the driver's receipt of the request the case made for that reading, which
//!   the driver ends where it publishes the outcome of the request's page command, the refusal of that
//!   command's submit or the loss of its device for the request. The number of a reading orders the driver's
//!   publications and names no request, so the look reads none. A part that began while the page command
//!   stood unanswered may hold that one command beside its rows, which no row shows.
//! - GONE: a data command that the driver refuses for a lost device ends the run with that refusal where no
//!   other data command is outstanding, as a reading that finds the device lost does: the driver queued nothing
//!   for the refused command, its queue entry goes back to the free ones, and with every entry free no
//!   command's memory is the device's to reach. The refusal says "no data command": the page command of a
//!   reading that did not return or came out of sequence may still be outstanding then, and it holds no
//!   queue entry and no buffer of the arena. So a device lost between two parts, behind a boundary that
//!   makes no call of the driver, ends the run at the next part's first submit and reaches the stop and the
//!   teardown. The rig judges this by its queue entries and not by its count of rows: a split row is counted
//!   only behind its submits, and the held read is marked as outstanding only behind its accepted submit. A
//!   refusal for a lost device with a command outstanding, and every refusal of another reason, ends the
//!   case in a panic as before, under the caller's abort. The case asks the driver nothing for this: no
//!   page, no poll and no read of its state enters a part.
//! - INPUTS: the case reads each launcher's file whole, inside a bound it holds the file's length to ahead of
//!   the read: a file that reports more bytes than its bound is refused with none of its bytes held. Both
//!   bounds are working values. A plan's file holds [`PLAN_BYTES`] at the most. A tape's file holds at the
//!   most what [`tape_bytes`] states from the plan's `population_objects`, the one bound both raw cases hold
//!   that file to, which the raw wire case's file declares, so the plan is read and judged
//!   ahead of the tape's load: the header's line, the three sections' opening lines, a row of the load and
//!   of the saturation section for each object of the population, and 2^25 rows of the open section, since
//!   the plan holds neither the rate nor the open section's count, each line at the widest form the cases'
//!   readers take of it, a row's for a class of a plan: the readers read a row's class as a number of the
//!   host's width, so a row of a class no plan names can be wider. The bound is one on the file's bytes and
//!   holds them whatever its rows are. The read of a file inside its bound stays whole, a stated limit: the
//!   text of a tape and the rows read from it stand in memory together until the tape is read.
//!
//! The samples file opens with one header line, which repeats the tape header's kind, seed and workload digest,
//! names the commit under `built_from` and states under `facts` the device's block, the longest command, the
//! commands of the longest object, `plan_sha256`, the SHA-256 of the plan file's bytes as the case read them, so
//! a reader that prints the plan of the workload again can tell whether the case ran by it, and as its last
//! member `tape_sha256`, the SHA-256 of the tape file's bytes as the case read them, whole, ahead of the cut at
//! `steady_s`. A key sets the device offset of its read and no row of the samples file carries the key, so the
//! plan's digest binds the span and the sizes, and the tape's binds the keys: a reader that builds the tape of the
//! workload and the header's seed again can tell whether the case read those keys. Between the commands of the
//! longest object and the two patch sets, the `facts` of a run that holds a read state `held_read_offset_bytes`,
//! the byte of the device the held block starts at, and the `facts` of a run that writes nothing state
//! `reads_only` as `true`, in that order. The default run's `facts` hold neither member. Ahead of
//! `plan_sha256` the `facts` of every run state two patch sets of the native install, each a constant of the
//! binding crate's library that this executable was built with, read from no file at the run:
//! `install_patches`, the digest on the `Patches` line of the build record of the install the executable
//! linked, or `null` where that install gave none, and `commit_patches`, the digest of the patch set in the
//! commit the executable was built from. The tool `measure-raw-pair` refuses a file that lacks either member,
//! states `null` for the first or states two digests that differ: it prints no line of record from a writer
//! that linked an install of another patch set than its commit's. The parts `open`,
//! `read-1`, `read`, `write-1` and `write` follow, each
//! opened by `{"part":NAME,"depth":D,"begin_us":N}` and closed by `{"part":NAME,"end_us":N}` around its rows
//! `[intended_us,start_us,end_us,op,class,outcome]`. `open` holds the tape's open section for `steady_s` in the
//! tape's order, a key of the population as a read and a key above it as a write. A rate part holds its depth in
//! flight for `saturation_s`, reads over the saturation section's keys and writes over the load section's, and
//! holds its rows in the order they started, each intended at its start. It starts an object only on a turn
//! whose first clock read stands below `saturation_s` from its begin, a row's `start_us` being a later read of
//! that turn, and its `end_us` is read behind the end of the last object in flight, so the depth holds over the
//! first `saturation_s` of the part alone. A run that holds a read writes one line behind the open part's closing
//! line and its close reading, `{"held_read":{"ok":N,"error":N}}`: the held reads that completed with success
//! and those that completed
//! with another status. A run that writes nothing writes the parts `open`, `read-1` and `read` alone, and its
//! `open` holds the open section's reads. PAGE: the lines of a part's open reading stand ahead of its opening
//! line and those of its close reading behind its closing line, outside the part's own lines. A reading that
//! returned a page is three lines:
//! `{"page":AT,"asked_us":N,"returned_us":N,"sequence":N,"read":{"ops":N,"bytes":N,"time_us":N},"write":{"ops":N,"bytes":N,"time_us":N},"exceeded":{"volume_iops_us":N,"volume_throughput_us":N,"instance_iops_us":N,"instance_throughput_us":N}}`,
//! with `open` or `close` for `AT`, the clock at the request and behind the service call that returned the
//! reading, and the driver's sequence number of the reading, and behind it
//! `{"page_read_latency":[[LOWER_US,UPPER_US,COUNT],...]}` and `{"page_write_latency":[...]}`, the bins of the
//! page's two histograms in the page's order. The page's queue length is written nowhere. A page of 64 bins of
//! the longest figures gives no line above 4,096 bytes, the longest line the tool's reader takes. The lines
//! of a reading, the three of a page and the one of a state, and the sentences of a reading that did not
//! return and of one out of sequence are written by the functions of the driver's module `page_reading`,
//! which states the bound as well: a lab build's page ask, which answers a measuring program through the
//! word `page`, writes its answers by those functions, so the case and that ask write one form. A reading
//! that gave no page is the one line `{"page":AT,"state":STATE,"failed":REASON}`: its state, one word of a
//! closed set, and its reason in words. The states are `unanswered`, a reading that did not return inside
//! [`PAGE_BOUND_US`]; `out-of-sequence`, one the driver published under another number than the next;
//! `unasked`, each reading behind either of those two; `lost`, a reading the driver answered with the loss
//! of its device; and `failed`, every other failure, behind which the run goes on. The tool's reader tells
//! the states by that member and by no word of the reason. The run ends at a reading that finds the device
//! lost, with neither reading of that part written, so a file the case completed holds no `lost`. Behind a
//! reading that did not return or came out of sequence, one line stands ahead of each later part's open
//! reading,
//! `{"page_look":{"at_us":N,"command":WORD}}`: the clock behind the look, and `ended` or `not ended`. The
//! header and each part's lines are handed to the file and synced to
//! its device before the next part begins, so no part is timed while the samples file's own bytes are written
//! back.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::super::connect;
use super::super::page_reading::{BOUND_US, out_of_sequence, paged, pageless, unanswered, unread};
use super::cell::state::{installed, replaced, unlinked_by_way};
use super::{AbortOnUnwind, CONFIG, PATIENCE, TestPlatform, bound, start_with};
use crate::bind::private_state_dir;
use crate::native::ArenaRegistration;
use crate::net::host_pair_tests::tape_bytes;
use crate::storage::seeded::SplitMix64;
use crate::storage::{
    AttachFacts, Buffer, BufferArena, BufferConfig, Classification, CommandToken, Completion,
    CompletionSink, DeviceGeometry, DeviceRange, Disk, EngineBudget, HugepageSize, Native,
    NodeMask, PoolKind, PoolSpec, RefusalReason, SpdkConfig, SpdkDisk, StatisticsHandle,
    StatisticsReceipt, SubmitRefusal, completion_is_durable,
};

/// The unit every command starts at, in bytes.
const UNIT: u64 = 4096;
/// The greatest span a plan states, in GiB. The prefill writes every byte of the span, and the measuring volume
/// holds blocks above the span that a run must not write.
const SPAN_GIB_MAX: u64 = 95;
/// The length of each arena buffer, the driver's largest command.
const BUFFER: u32 = 256 << 10;
/// The fewest commands the case asks the driver to hold, so the prefill, which writes a queue of longest commands
/// at a time, keeps 64 in flight where the plan's concurrency asks for fewer. The driver may grant fewer than the
/// case asks, and [`Shape::of`] judges the plan by the queue it granted.
const QUEUE: u32 = 64;
/// The commands the case asks the driver to hold for each object of the plan's concurrency: room for an object
/// split in four, which takes the io2-served workload's longest object, 241,059 bytes with its metadata, at any transfer
/// from 61,440 bytes up. An object of more commands runs where the granted queue holds them, and [`Shape::of`]
/// refuses it where the queue does not.
const QUEUE_PER_OBJECT: u32 = 4;
/// The rows a rate part reserves for each second it runs, above the 256,000 operations a second an io2 volume is
/// provisioned to at most.
const ROWS_PER_SECOND: u64 = 300_000;
/// The most rows a part holds: the count of rows the tool's reader takes of one part.
const PART_ROWS_MAX: usize = 1 << 25;
/// The greatest `concurrency` a plan states, the workload form's.
const CONCURRENCY_MAX: u64 = 1024;
/// The most seconds a plan states as its `steady_s` or its `saturation_s`, the workload form's longest duration.
const DURATION_MAX_S: u64 = 86_400;
/// The classes a plan names at most.
const CLASSES: usize = 255;
/// How long a part waits for a completion while a command is outstanding.
const PATIENCE_US: u64 = 60_000_000;
/// SPAN: the picks in a row that return no completion, with a command outstanding, at which a part ends the
/// case once a clock read fell: the patience such a part can no longer count on its clock. A working value:
/// it bounds the part against a command that does not complete, and is no measured figure of a device.
const DRAIN_TURNS: u32 = 1024;
/// SPAN: how long the rig parks behind each such pick but the one that ends the count. A pick that returns
/// nothing returns at once, so the count alone states no time: with the park, [`DRAIN_TURNS`] picks last a
/// second at the least, by the system's timer and by no read of the case's clock.
const DRAIN_PAUSE: Duration = Duration::from_millis(1);
/// SPAN: what the case says of a clock read that fell, ahead of where it stood.
const FELL: &str = "a clock read stood below the read before it";
/// PAGE: how long the case waits for a reading of the statistics page, from its request, before it writes the
/// reading as one that did not return. The bound is judged at the clock's read behind each service call of
/// the driver and does not cut a call short. It stands far below the driver's own threshold for a slow admin
/// command.
const PAGE_BOUND_US: u64 = 1_000_000;
/// PAGE: the case's bound is the bound the lines of a reading are written under, which the sentence of a
/// reading that did not return states.
const _: () = assert!(PAGE_BOUND_US == BOUND_US);
/// PAGE: the reason of a reading the case did not ask.
const UNASKED: &str =
    "no page is asked behind a reading that did not return or came out of sequence";
/// The refusal of a tape with a section that holds no row where a rate part draws its keys from it, or with a
/// row of a class the plan lacks.
const UNCLASSED: &str = "the tape holds an empty section or a row of no class of the plan";
/// What the samples file's second name adds to its final name. The file stands under the second name while the
/// case runs, and takes the final name once the case passed.
const PENDING: &str = ".pending";
/// INPUTS: the most bytes a plan's file holds, a working value above the longest text a plan's form writes,
/// fewer than 11,000 bytes for eight lines of which two hold 255 numbers of 20 digits.
const PLAN_BYTES: u64 = 16 << 10;
/// The names of the plan's lines, in the plan's order.
const PLAN: [&str; 8] = [
    "object_bytes",
    "metadata_bytes",
    "population_objects",
    "volume_gib",
    "concurrency",
    "steady_s",
    "saturation_s",
    "raw_flush",
];

/// The figures `measure-raw-pair plan` prints for a workload: one line for each name of [`PLAN`], the name and its
/// values separated by single spaces. The `concurrency` is 1 to [`CONCURRENCY_MAX`], and `steady_s` and
/// `saturation_s` are 1 to [`DURATION_MAX_S`] each, the workload form's ranges, so a span in microseconds and the
/// commands the case asks the driver for stay far inside their integers.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    object_bytes: Vec<u64>,
    metadata_bytes: Vec<u64>,
    population_objects: u64,
    volume_gib: u64,
    concurrency: u64,
    steady_s: u64,
    saturation_s: u64,
    raw_flush: bool,
    /// The SHA-256 of the text the plan was read from, in 64 lowercase hexadecimal digits.
    sha256: String,
}

impl Plan {
    /// Reads a plan only where writing its figures again, as `measure-raw-pair plan` writes them, gives the text's
    /// bytes: each line ended by one line feed, each number without a sign or a leading zero.
    ///
    /// # Errors
    ///
    /// The first line that carries another name than its place's or a value of another form, a plan of another
    /// count of lines, a plan whose sizes name no class, more than 255 classes or another count of metadata
    /// sizes, a concurrency outside 1 to [`CONCURRENCY_MAX`], a `steady_s` or a `saturation_s` outside 1 to
    /// [`DURATION_MAX_S`], and a text of other bytes than the plan's lines written again, as one with a carriage
    /// return, without its last line feed or with a number written `+2` or `02`. The reader takes of a text one
    /// line more than a plan's lines and of a line one value more than a plan's classes, so a text of more lines
    /// or values is refused with none of the further ones read or kept.
    fn read(text: &str) -> Result<Self, String> {
        let lines: Vec<&str> = text.lines().take(PLAN.len() + 1).collect();
        let value = |at: usize| {
            let line = lines.get(at).copied().unwrap_or("");
            let rest = line
                .strip_prefix(PLAN[at])
                .and_then(|rest| rest.strip_prefix(' '));
            rest.ok_or_else(|| {
                format!(
                    "line {} of the plan is not {} and its values",
                    at + 1,
                    PLAN[at]
                )
            })
        };
        let numbers = |at: usize| {
            let values = value(at)?.split(' ').take(CLASSES + 1);
            let parsed: Result<Vec<u64>, _> = values.map(str::parse).collect();
            parsed.map_err(|_| format!("the plan's {} holds a value that is no number", PLAN[at]))
        };
        let number = |at: usize| match numbers(at)?[..] {
            [value] => Ok(value),
            _ => Err(format!("the plan's {} is not one number", PLAN[at])),
        };
        let plan = Self {
            object_bytes: numbers(0)?,
            metadata_bytes: numbers(1)?,
            population_objects: number(2)?,
            volume_gib: number(3)?,
            concurrency: number(4)?,
            steady_s: number(5)?,
            saturation_s: number(6)?,
            raw_flush: match value(7)? {
                "true" => true,
                "false" => false,
                _ => return Err("the plan's raw_flush is neither true nor false".to_owned()),
            },
            sha256: sha256(text),
        };
        let classes = plan.object_bytes.len();
        if lines.len() != PLAN.len()
            || !(1..=CLASSES).contains(&classes)
            || plan.metadata_bytes.len() != classes
        {
            return Err("the plan's lines or classes are outside its form".to_owned());
        }
        if !(1..=CONCURRENCY_MAX).contains(&plan.concurrency) {
            return Err(format!(
                "the plan's concurrency is outside 1 to {CONCURRENCY_MAX}"
            ));
        }
        for (name, seconds) in [
            ("steady_s", plan.steady_s),
            ("saturation_s", plan.saturation_s),
        ] {
            if !(1..=DURATION_MAX_S).contains(&seconds) {
                return Err(format!(
                    "the plan's {name} is outside 1 to {DURATION_MAX_S}"
                ));
            }
        }
        let spaced = |values: &[u64]| {
            let written: Vec<String> = values.iter().map(u64::to_string).collect();
            written.join(" ")
        };
        let figures = [
            spaced(&plan.object_bytes),
            spaced(&plan.metadata_bytes),
            plan.population_objects.to_string(),
            plan.volume_gib.to_string(),
            plan.concurrency.to_string(),
            plan.steady_s.to_string(),
            plan.saturation_s.to_string(),
            plan.raw_flush.to_string(),
        ];
        let lines = PLAN.iter().zip(&figures);
        let written: String = lines
            .map(|(name, figure)| format!("{name} {figure}\n"))
            .collect();
        // The header's digest is of these bytes, and the tool's reader holds it to the plan it prints.
        if written != text {
            return Err(
                "the plan's bytes are not the lines measure-raw-pair plan writes for its figures"
                    .to_owned(),
            );
        }
        Ok(plan)
    }
}

/// What a run does beside the default run, which sets neither member.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Arm {
    /// HELD: one read of one logical block is in flight through the open part.
    held_read: bool,
    /// READS-ONLY: the run writes nothing.
    reads_only: bool,
}

impl Arm {
    /// Reads the arm from the two values a run may set, `KESTRIKE_RAW_HELD_READ` and `KESTRIKE_RAW_READS_ONLY`,
    /// each as `value` gives it for its name, as [`std::env::var_os`] does: a value that is not set leaves its
    /// member off, and `1` sets it.
    ///
    /// # Errors
    ///
    /// The first of the two values that is set to anything but `1`, by its name. No other spelling sets or
    /// clears a member, so a run takes no arm its caller did not name.
    fn read(value: impl Fn(&str) -> Option<OsString>) -> Result<Self, String> {
        let set = |name: &str| match value(name) {
            None => Ok(false),
            Some(value) if value == "1" => Ok(true),
            Some(_) => Err(format!("{name} is set to another value than 1")),
        };
        Ok(Self {
            held_read: set("KESTRIKE_RAW_HELD_READ")?,
            reads_only: set("KESTRIKE_RAW_READS_ONLY")?,
        })
    }

    /// HELD: whether a run of the arm finds room for every row beside the held read, in a queue of `entries`
    /// commands. The read holds one entry through the open part, and a row starts only where the queue has a
    /// free entry for each of its commands, so an object of the shape's most commands needs one entry more
    /// than its own.
    ///
    /// # Errors
    ///
    /// In an arm that holds a read, a longest object that takes every command of the queue: beside the read
    /// it would never start, and the open part would not end.
    fn fits(self, shape: &Shape, entries: u32) -> Result<(), String> {
        let commands = shape.large_commands;
        if self.held_read && commands >= entries {
            return Err(format!(
                "the driver holds {entries} commands, and the longest object's {commands} leave none for the held read"
            ));
        }
        Ok(())
    }

    /// The members the arm adds to the samples header's `facts`, each led by a comma: `held_read_offset_bytes`,
    /// the byte of the device the held block starts at, which is the end of a span of `span` bytes, and
    /// `reads_only`. The default run adds no byte.
    fn facts(self, span: u64) -> String {
        let mut facts = String::new();
        if self.held_read {
            facts.push_str(&format!(",\"held_read_offset_bytes\":{span}"));
        }
        if self.reads_only {
            facts.push_str(",\"reads_only\":true");
        }
        facts
    }
}

/// One row of the tape: its offset in the open section, zero in the others, its key and its class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Request {
    offset_us: u64,
    key: u64,
    class: usize,
}

/// The rows of a tape the case runs. `members` is the header's text between `"form":1,` and its closing brace: the
/// kind, the seed and the workload's digest, which the samples header repeats byte for byte.
#[derive(Debug, PartialEq, Eq)]
struct Tape {
    members: String,
    load: Vec<Request>,
    open: Vec<Request>,
    saturation: Vec<Request>,
    /// The SHA-256 of the whole text the tape was read from, in 64 lowercase hexadecimal digits.
    sha256: String,
}

impl Tape {
    /// Reads the tape a plan runs: of its open section, the rows inside the plan's `steady_s`, at most
    /// [`PART_ROWS_MAX`] of them.
    ///
    /// # Errors
    ///
    /// As for [`read`](Self::read).
    fn of(text: &str, plan: &Plan) -> Result<Self, String> {
        let steady_us = plan.steady_s.saturating_mul(1_000_000);
        Self::read(text, steady_us, PART_ROWS_MAX)
    }

    /// Reads a tape of form 1 and keeps, of its open section, the rows whose offset lies below `steady_us`. A line
    /// is read only where writing its values again, as the tape's writer writes them, gives the line's bytes, and
    /// each line ends with one line feed.
    ///
    /// # Errors
    ///
    /// A text that does not end with a line feed; a first line that is no header of form 1; a section that does
    /// not open in the tape's order with its count of rows and, for `open`, its positive rate; a saturation
    /// section of another count of rows than the load section's; an open section whose opening puts more than
    /// `rows_max` rows below `steady_us`, refused at that line, ahead of the section's rows; a section whose kept
    /// rows have no memory; a row that is missing or is not the row of its place, as [`request`] reads it; and a
    /// line behind the last section's rows.
    fn read(text: &str, steady_us: u64, rows_max: usize) -> Result<Self, String> {
        let ended = text.strip_suffix('\n');
        let ended = ended.ok_or("the tape does not end with a line feed")?;
        let mut lines = ended.split('\n');
        let members = lines.next().and_then(identity);
        let members = members.ok_or("line 1 of the tape is no header of form 1")?;
        let mut sections = [Vec::new(), Vec::new(), Vec::new()];
        let (mut population, mut written) = (0, String::new());
        for (name, rows) in ["load", "open", "saturation"]
            .into_iter()
            .zip(&mut sections)
        {
            let opening = lines.next().and_then(|line| opened(line, name));
            let (count, rate) =
                opening.ok_or_else(|| format!("the tape's section {name} does not open"))?;
            if name == "load" {
                population = count;
            } else if name == "saturation" && count != population {
                return Err(format!(
                    "the tape's section saturation holds {count} rows, and its load section {population}"
                ));
            }
            // The rows the section keeps: all of them outside `open`, and of `open` the rows whose offset,
            // `floor(index * 1,000,000 / rate)`, lies below `steady_us`: its first
            // `ceil(steady_us * rate / 1,000,000)` rows. The opening line fixes the count, so a section of more
            // rows than a part holds is refused here, with none of its rows read or stored.
            let inside = (u128::from(steady_us) * u128::from(rate)).div_ceil(1_000_000);
            let kept = match name {
                "open" => u128::from(count).min(inside),
                _ => u128::from(count),
            };
            if name == "open" && kept > rows_max as u128 {
                return Err(format!(
                    "the tape's open section holds more than {rows_max} rows inside steady_s"
                ));
            }
            let room = usize::try_from(kept).ok();
            let room = room.and_then(|kept| rows.try_reserve_exact(kept).ok());
            room.ok_or_else(|| {
                format!("no memory for the {kept} rows of the tape's section {name}")
            })?;
            for index in 0..count {
                let place = (name, index, rate, population);
                let row = lines
                    .next()
                    .and_then(|line| request(line, place, &mut written));
                let row = row.ok_or_else(|| {
                    format!("row {index} of the tape's section {name} does not read")
                })?;
                if u128::from(index) < kept {
                    rows.push(row);
                }
            }
        }
        if lines.next().is_some() {
            return Err("a line stands behind the tape's last section".to_owned());
        }
        let [load, open, saturation] = sections;
        Ok(Self {
            members: members.to_owned(),
            load,
            open,
            saturation,
            sha256: sha256(text),
        })
    }

    /// READS-ONLY: the tape with the open section's reads alone. A row of a key at or above `population`,
    /// which the open part runs as a write, is dropped, and the rows of a key below it keep their order and
    /// their offsets. The rows stay in the memory the tape was read into.
    fn without_writes(mut self, population: u64) -> Self {
        self.open.retain(|row| row.key < population);
        self
    }
}

/// The SHA-256 of `text`'s bytes, in 64 lowercase hexadecimal digits.
fn sha256(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether `text` is `digits` lowercase hexadecimal digits.
fn hexadecimal(text: &str, digits: usize) -> bool {
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    text.len() == digits && text.bytes().all(digit)
}

/// Reads a tape's header of form 1, `{"form":1,"kind":K,"seed":S,"workload_sha256":H}`, and returns its text
/// between `"form":1,` and the closing brace: a kind of 1 to 32 lowercase letters, digits and hyphens, a seed and
/// a digest of 64 lowercase hexadecimal digits, each written as the tape's writer writes it and nothing beside
/// them. A kind or a digest out of that form is refused where it is read, so the members are written again, for
/// the comparison with the header's bytes, only from fields of the form's lengths.
fn identity(header: &str) -> Option<&str> {
    let members = header.strip_prefix("{\"form\":1,")?.strip_suffix('}')?;
    let rest = members.strip_prefix("\"kind\":\"")?;
    let (kind, rest) = rest.split_once("\",\"seed\":")?;
    let (seed, rest) = rest.split_once(",\"workload_sha256\":\"")?;
    let digest = rest.strip_suffix('"')?;
    let seed: u64 = seed.parse().ok()?;
    let named = |byte: u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-');
    let formed = (1..=32).contains(&kind.len()) && kind.bytes().all(named);
    if !formed || !hexadecimal(digest, 64) {
        return None;
    }
    let written = format!("\"kind\":\"{kind}\",\"seed\":{seed},\"workload_sha256\":\"{digest}\"");
    (written == members).then_some(members)
}

/// Reads the opening line of the tape's section `name`: its count of rows and its rate, which is zero outside
/// `open`. The line is `{"section":NAME,"rows":N}`, and `{"section":"open","rows":N,"rate":R}` with a positive
/// rate for `open`.
fn opened(line: &str, name: &str) -> Option<(u64, u64)> {
    let rest = line.strip_prefix("{\"section\":\"")?.strip_prefix(name)?;
    let rest = rest.strip_prefix("\",\"rows\":")?.strip_suffix('}')?;
    let (rows, rate) = match name {
        "open" => rest.split_once(",\"rate\":")?,
        _ => (rest, "0"),
    };
    let (rows, rate): (u64, u64) = (rows.parse().ok()?, rate.parse().ok()?);
    let written = match name {
        "open" => format!("{{\"section\":\"open\",\"rows\":{rows},\"rate\":{rate}}}"),
        _ => format!("{{\"section\":\"{name}\",\"rows\":{rows}}}"),
    };
    ((name == "open") == (rate > 0) && written == line).then_some((rows, rate))
}

/// Reads the tape row at `index` of the section `name`, whose open section states `rate` and whose load section
/// holds `population` rows: `[null,"fill",KEY,CLASS,1]` with the key `index` in `load`,
/// `[OFFSET,"get",KEY,CLASS,1]` with the offset `floor(index * 1,000,000 / rate)` in `open`, and
/// `[null,"get",KEY,CLASS,1]` with a key below `population` in `saturation`. `written` is the buffer the row is
/// written into again; a line of other bytes than that writing is no row.
fn request(
    line: &str,
    (name, index, rate, population): (&str, u64, u64, u64),
    written: &mut String,
) -> Option<Request> {
    let mut fields = line.strip_prefix('[')?.strip_suffix(']')?.split(',');
    let (_offset, _op, key, class) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    let (key, class): (u64, usize) = (key.parse().ok()?, class.parse().ok()?);
    let offset_us = match name {
        "open" => {
            let due = (u128::from(index) * 1_000_000).checked_div(u128::from(rate))?;
            u64::try_from(due).ok()?
        }
        _ => 0,
    };
    written.clear();
    let (keyed, rewritten) = match name {
        "load" => (
            key == index,
            write!(written, "[null,\"fill\",{key},{class},1]"),
        ),
        "open" => (
            true,
            write!(written, "[{offset_us},\"get\",{key},{class},1]"),
        ),
        _ => (
            key < population,
            write!(written, "[null,\"get\",{key},{class},1]"),
        ),
    };
    (keyed && rewritten.is_ok() && written == line).then_some(Request {
        offset_us,
        key,
        class,
    })
}

/// An object's range length: its body and metadata bytes rounded up to the device's logical block. `None` for an
/// empty object and for a length above `u32`.
fn length(body: u64, metadata: u64, sector: u32) -> Option<u32> {
    let bytes = body.checked_add(metadata)?;
    let rounded = bytes.checked_next_multiple_of(u64::from(sector))?;
    u32::try_from(rounded).ok().filter(|len| *len > 0)
}

/// The start of the read of `key`: uniform over the [`UNIT`] starts that leave `len` bytes inside `span`.
fn read_start(key: u64, len: u32, span: u64) -> u64 {
    let starts = (span - u64::from(len).next_multiple_of(UNIT)) / UNIT + 1;
    UNIT * SplitMix64::new(key).below(starts)
}

/// The next free start for a write of `len` bytes, and the span's start again once the write would pass the span's
/// end. `free` then stands at the [`UNIT`] start behind the write.
fn write_start(free: &mut u64, len: u32, span: u64) -> u64 {
    let taken = u64::from(len).next_multiple_of(UNIT);
    if *free + taken > span {
        *free = 0;
    }
    let start = *free;
    *free += taken;
    start
}

/// What the plan and the attached device fix for every part.
#[derive(Debug, PartialEq, Eq)]
struct Shape {
    /// The device's logical block, which every range length is a multiple of.
    sector: u32,
    /// The longest command, a [`UNIT`] multiple of at most [`BUFFER`] bytes.
    transfer: u32,
    /// The prefilled bytes from the device's start, which every row's range lies in. The held read's block
    /// starts at their end.
    span: u64,
    /// Each class's range length.
    lengths: Vec<u32>,
    /// The most commands an object of any class takes.
    large_commands: u32,
}

impl Shape {
    /// Reads the block, the longest transfer, the capacity and the queue from the geometry as the device layer's
    /// own [`DeviceGeometry::validate`] passes it, the check of the attach path, so the shape admits no device
    /// that check refuses. That check stands first, ahead of every refusal of the shape's own.
    ///
    /// # Errors
    ///
    /// In this order: a geometry the device layer refuses (a block that is no power of two from 512 to 4,096
    /// bytes, a capacity or a largest transfer below one [`UNIT`], a queue of no command), a plan that sets
    /// `raw_flush`, a plan whose span is above [`SPAN_GIB_MAX`] GiB, a device that holds fewer bytes than the
    /// plan's span, a span that covers the device's last whole block, a class whose object is empty or does
    /// not fit the span, a tape whose load or saturation section holds no row, which a rate part draws its keys
    /// from, a tape row of no class, an object of more commands than a row counts, and a queue that holds fewer
    /// commands than `concurrency` objects of the longest class take.
    fn of(plan: &Plan, tape: &Tape, geometry: DeviceGeometry) -> Result<Self, String> {
        let valid = geometry.validate().map_err(|refusal| {
            format!("the device layer refuses the volume's geometry: {refusal:?}")
        })?;
        if plan.raw_flush {
            return Err(
                "the plan sets raw_flush, and the driver holds no flush command".to_owned(),
            );
        }
        // The prefill writes every byte of the span, so the span is held here, ahead of the prefill and of the
        // samples header, below the blocks a run must not write.
        if plan.volume_gib > SPAN_GIB_MAX {
            return Err(format!(
                "the plan's span of {} GiB is above the {SPAN_GIB_MAX} GiB a run may prefill",
                plan.volume_gib
            ));
        }
        let (span, capacity) = (plan.volume_gib << 30, valid.capacity());
        if span > capacity {
            return Err(format!(
                "the device holds {capacity} bytes, fewer than the plan's {} GiB",
                plan.volume_gib
            ));
        }
        // The validated transfer is a positive multiple of the unit, as the buffer is, and the validated block is
        // one unit at most, of a capacity of one unit at least.
        let (sector, transfer) = (valid.block_size(), valid.max_transfer().min(BUFFER));
        if span > capacity - u64::from(sector) {
            return Err(format!(
                "the plan's span of {} GiB covers the last {sector}-byte block of the device's {capacity} bytes",
                plan.volume_gib
            ));
        }
        let sizes = plan.object_bytes.iter().zip(&plan.metadata_bytes);
        let lengths = sizes
            .map(|(body, metadata)| {
                let fits = |len: &u32| u64::from(*len).next_multiple_of(UNIT) <= span;
                length(*body, *metadata, sector).filter(fits)
            })
            .collect::<Option<Vec<u32>>>()
            .ok_or("a class's object is empty or does not fit the span")?;
        let rows = tape.load.iter().chain(&tape.open).chain(&tape.saturation);
        if tape.load.is_empty()
            || tape.saturation.is_empty()
            || rows.clone().any(|row| row.class >= lengths.len())
        {
            return Err(UNCLASSED.to_owned());
        }
        let large_commands = lengths
            .iter()
            .map(|len| len.div_ceil(transfer))
            .max()
            .unwrap_or(1);
        // A row counts its outstanding commands in the `u8` of `Stamp::left`.
        if large_commands > u32::from(u8::MAX) {
            return Err(format!(
                "an object takes {large_commands} commands, more than the 255 a row counts"
            ));
        }
        let held = u64::from(valid.queue_depth());
        let needed = plan.concurrency.saturating_mul(u64::from(large_commands));
        if needed > held {
            return Err(format!(
                "the driver holds {held} commands, fewer than {} objects of {large_commands} commands take",
                plan.concurrency
            ));
        }
        Ok(Self {
            sector,
            transfer,
            span,
            lengths,
            large_commands,
        })
    }
}

/// One row's stamps, while its commands are outstanding and once they ended. A stamp is 16 bytes, the figure the
/// module text's memory budget of a part's rows rests on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Stamp {
    start_us: u64,
    /// The microseconds from `start_us` to the row's end, set at its last completion.
    span_us: u32,
    /// The row's commands that are still outstanding.
    left: u8,
    class: u8,
    write: bool,
    failed: bool,
}

const _: () = assert!(size_of::<Stamp>() == 16);

/// The commands the case asks the driver to hold for a plan of `concurrency`: [`QUEUE_PER_OBJECT`] for each
/// object in flight, and [`QUEUE`] at least.
fn queue(concurrency: u64) -> u32 {
    let asked = concurrency.saturating_mul(u64::from(QUEUE_PER_OBJECT));
    u32::try_from(asked).unwrap_or(u32::MAX).max(QUEUE)
}

/// The rows the case reserves for every part: room for the `open` rows of the tape's open section, for a rate
/// part's [`ROWS_PER_SECOND`] rows a second of `saturation_s`, [`PART_ROWS_MAX`] at most, and for a row of each
/// command of a queue of `queue` commands, which the prefill opens together.
fn part_rows(open: usize, saturation_s: u64, queue: u32) -> usize {
    let rate = saturation_s
        .saturating_mul(ROWS_PER_SECOND)
        .min(PART_ROWS_MAX as u64);
    (rate as usize).max(open).max(queue as usize)
}

/// Reserves and touches the storage of `rows` rows, which every part's rows stand in.
///
/// # Errors
///
/// No memory for the rows.
fn reserved(rows: usize) -> Result<Vec<Stamp>, String> {
    let mut stamps = Vec::new();
    let taken = stamps.try_reserve_exact(rows);
    taken.map_err(|_| format!("no memory for the {rows} rows of a part"))?;
    // The whole capacity is written, so a part's pushes touch no page for the first time.
    stamps.resize(stamps.capacity(), Stamp::default());
    stamps.clear();
    Ok(stamps)
}

/// HELD: the held read of a run that holds one, with its completions counted apart from the rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Held {
    /// Whether the read is outstanding.
    flying: bool,
    /// The clock at the read's last completion, or at its first submit.
    heard_us: u64,
    /// The held reads that completed with success.
    ok: u64,
    /// The held reads that completed with another status.
    failed: u64,
}

/// PAGE: the handle the case asks the driver's readings of the statistics page through, and what a reading
/// that did not return or came out of sequence leaves behind.
struct Pages {
    handle: StatisticsHandle,
    /// Set by the reading that did not return inside [`PAGE_BOUND_US`] and by a reading out of sequence, to
    /// the receipt of that reading's request, the last the case makes. While this is set the case asks no
    /// page, and the look reads the receipt: the request has ended once the driver published the outcome of
    /// its page command, the refusal of that command's submit or the loss of its device for it. The number
    /// of the driver's latest reading orders the publications and names no request. A reading the case did
    /// not ask can stand under any number, ahead of the case's own or behind it, so the look reads no
    /// number.
    silent: Option<StatisticsReceipt>,
}

/// The driver, one buffer for each command its queue holds, and the storage of one part's rows.
struct Rig<'d, 'a, D: Disk> {
    disk: &'d mut D,
    shape: Shape,
    /// Entry `slot` is the memory of the one outstanding command that holds `slot`.
    buffers: Vec<Buffer<'a>>,
    /// The slots no outstanding command holds.
    free: Vec<u32>,
    /// Each held slot's command length, which its completion's status is judged by.
    lens: Vec<u32>,
    done: Vec<Completion>,
    rows: Vec<Stamp>,
    /// The most rows a part holds: the capacity of `rows`, and [`PART_ROWS_MAX`] at most.
    limit: usize,
    /// The rows with a command outstanding.
    live: usize,
    /// The next free start of a write, which every part's writes move on from.
    write_at: u64,
    /// The clock at the last completion of a row's command, or at the submit that ended a queue with no row's
    /// command outstanding.
    heard_us: u64,
    /// HELD: the held read and its counts, and `None` in a run that holds no read.
    held: Option<Held>,
    /// SPAN: the parks of [`DRAIN_PAUSE`] the rig made, each behind a pick of a [`drain`](Self::drain)
    /// that returned no completion.
    parks: u64,
}

impl<'d, 'a, D: Disk> Rig<'d, 'a, D> {
    /// Takes one buffer of `arena` for each command the driver's queue holds and fills each with a pattern. The
    /// parts' rows stand in `rows`, the storage [`reserved`] made.
    ///
    /// # Errors
    ///
    /// An arena with fewer free buffers than the queue holds commands, and a storage of no row.
    ///
    /// # Safety
    ///
    /// `shape` is the value [`Shape::of`] gives for the geometry of `disk`, whole: its block, its transfer, its
    /// lengths and its span, or a span of fewer whole [`UNIT`]s that still takes every class. So each range the
    /// rig cuts, a class's and a chunk of the prefill's span, is a multiple of the device's block inside the
    /// device, and so is the held read's block at the span's end, which the shape leaves below the device's
    /// capacity. No command is outstanding on `disk` at the call, and no other code submits through `disk` until
    /// every command of the rig ended, by a picked completion or a proven stop: the rig's tokens would repeat
    /// another's. When `disk` may read or write a command's memory behind the submit call, as a controller's DMA
    /// does and as a simulated device does that runs a command at a later step, the caller keeps that memory
    /// the command's until its completion is picked or a stop is proven. It drops the rig only once a method
    /// returned with no command outstanding, as [`prefill`](Self::prefill), [`open`](Self::open) and
    /// [`closed`](Self::closed) return and [`start`](Self::start) and [`hold`](Self::hold) do not, and it aborts
    /// the process on an unwind out of any method of the rig, before any buffer of `arena` is acquired and before
    /// the arena is released. A dropped rig hands its buffers back to the arena, and an unwind drops the rig
    /// with its commands outstanding, in the frame that holds it and ahead of the caller's abort: until that
    /// abort no code may acquire a buffer, since a command still outstanding would read or write memory the
    /// buffer's next taker holds.
    unsafe fn new(
        disk: &'d mut D,
        arena: &'a BufferArena<TestPlatform>,
        shape: Shape,
        rows: Vec<Stamp>,
    ) -> Result<Self, String> {
        let limit = rows.capacity().min(PART_ROWS_MAX);
        if limit == 0 {
            return Err("the rows' storage holds no row".to_owned());
        }
        let slots = disk.geometry().queue_depth;
        let mut pattern = SplitMix64::new(u64::from(shape.sector));
        let mut buffers = Vec::with_capacity(slots as usize);
        for _ in 0..slots {
            let taken = arena.acquire(PoolKind::ReadResponse);
            let mut buffer = taken.map_err(|_| "the arena holds fewer buffers than the queue")?;
            for word in buffer.bytes_mut().as_chunks_mut::<8>().0 {
                *word = pattern.next_u64().to_le_bytes();
            }
            buffers.push(buffer);
        }
        Ok(Self {
            disk,
            shape,
            buffers,
            free: (0..slots).rev().collect(),
            lens: vec![0; slots as usize],
            done: Vec::with_capacity(slots as usize),
            rows,
            limit,
            live: 0,
            write_at: 0,
            heard_us: 0,
            held: None,
            parks: 0,
        })
    }

    /// Whether the queue has a free entry for each command of a range of `len` bytes. A queue without them has
    /// them again once completions are picked.
    fn room(&self, len: u32) -> bool {
        self.free.len() >= len.div_ceil(self.shape.transfer) as usize
    }

    /// Whether the rows' storage holds every row it has room for. No pick makes room in it: the storage empties
    /// where the next part or the prefill's next queue begins.
    fn full(&self) -> bool {
        self.rows.len() >= self.limit
    }

    /// Empties the rows' storage for a part's rows or for the prefill's next queue.
    ///
    /// # Panics
    ///
    /// When a command is outstanding: a row's, whose completion names a row of the storage, or the held read,
    /// which counts for no row and holds a queue entry.
    fn renew(&mut self) {
        assert!(
            self.live == 0,
            "a part begins while a command of an earlier row is outstanding"
        );
        let idle = self.free.len() == self.buffers.len();
        assert!(idle, "a part begins while the held read is outstanding");
        self.rows.clear();
    }

    /// Submits the commands of the range of `len` bytes at `start` together and opens its row. The clock is read
    /// at the first submit. SPAN: where that read or a read before it fell, the call returns `false` with no
    /// command submitted and no row opened, so the rig submits nothing from the read that fell on. The caller
    /// found the rows' storage not [`full`](Self::full).
    ///
    /// # Errors
    ///
    /// GONE: the driver's refusal of the range's first command for a lost device with no command outstanding,
    /// as [`command`](Self::command) returns it. No row is opened.
    ///
    /// # Panics
    ///
    /// Ahead of the clock's read and of the first command: when `len` is no positive multiple of the device's
    /// block, when the range takes more commands than the 255 a row counts, when `class` is above the 255 a row
    /// names, when the range ends behind the shape's span, which the prefill wrote and above which the volume
    /// holds blocks a run must not write, and when the queue has no [`room`](Self::room) for the range. Behind
    /// them: when a command is outside the driver's form or the driver refuses a command it has a free entry
    /// for, but for the refusal this method returns.
    fn submit(
        &mut self,
        write: bool,
        class: usize,
        start: u64,
        len: u32,
        clock: &impl Clock,
    ) -> Result<bool, SubmitRefusal> {
        let (transfer, sector) = (self.shape.transfer, self.shape.sector);
        assert!(
            len > 0 && len.is_multiple_of(sector),
            "a range of {len} bytes is no positive multiple of the device's {sector}-byte block"
        );
        let Ok(left) = u8::try_from(len.div_ceil(transfer)) else {
            panic!("a range of {len} bytes takes more commands than the 255 a row counts")
        };
        let Ok(class) = u8::try_from(class) else {
            panic!("the class {class} is above the 255 a row names")
        };
        // EXTENT: the whole range lies in the span, whatever the caller derived its start from.
        let span = self.shape.span;
        let ended = start.checked_add(u64::from(len));
        assert!(
            ended.is_some_and(|end| end <= span),
            "a range of {len} bytes at {start} ends behind the span of {span} bytes"
        );
        assert!(
            self.room(len),
            "the queue has no free entry for each command of a range of {len} bytes"
        );
        let row = self.rows.len() as u64;
        let start_us = clock.read();
        if clock.fell() {
            return Ok(false);
        }
        for at in (0..len).step_by(transfer as usize) {
            // SAFETY: a chunk is cut at the transfer, a multiple of the unit the block divides, from a length the
            // check at this method's top found a positive multiple of the block. `row` is the row this call
            // opens below, whose `left` counts each chunk, and the range lies in the span by the check above.
            unsafe { self.command(row, write, start + u64::from(at), (len - at).min(transfer)) }?;
        }
        if self.live == 0 {
            self.heard_us = start_us;
        }
        self.live += 1;
        self.rows.push(Stamp {
            start_us,
            span_us: 0,
            left,
            class,
            write,
            failed: false,
        });
        Ok(true)
    }

    /// Submits one command, a read or a write of `bytes` bytes at the device's byte `at`, in a free entry of the
    /// queue and under a token of `row` and of that entry, which holds the command's length until its completion
    /// is picked. The caller found a free entry for the command.
    ///
    /// # Errors
    ///
    /// GONE: the driver's refusal of the command for a lost device, where no other command is outstanding.
    /// The entry is free again, and with it every entry of the queue.
    ///
    /// # Panics
    ///
    /// Ahead of the entry's take: when `row` lies above the storage's bound, and when a write ends behind the
    /// shape's span, EXTENT's rule, whatever the caller checked. Behind it: when the command is outside the
    /// driver's form, when the driver refuses a command it has a free entry for with another reason than a
    /// lost device, and when it refuses one for a lost device with another command outstanding.
    ///
    /// # Safety
    ///
    /// `bytes` is a positive multiple of the device's block. `row` is the row of the storage that counts the
    /// command among its outstanding ones, or the storage's bound for the held read of a run that holds one, so
    /// the token's product stays inside a `u64`, no other outstanding command holds the token, and the completion
    /// ends the command its row counted. A write ends at or below the shape's span. The method asserts the row's
    /// bound and the write's end; that the row counts the command is the caller's alone to hold.
    unsafe fn command(
        &mut self,
        row: u64,
        write: bool,
        at: u64,
        bytes: u32,
    ) -> Result<(), SubmitRefusal> {
        let (limit, span) = (self.limit as u64, self.shape.span);
        assert!(
            row <= limit,
            "a command's row {row} lies above the storage's {limit}"
        );
        let ended = at.checked_add(u64::from(bytes));
        assert!(
            !write || ended.is_some_and(|end| end <= span),
            "a write at {at} ends behind the span of {span} bytes"
        );
        let slots = self.buffers.len() as u64;
        let Some(slot) = self.free.pop() else {
            unreachable!("the caller found a free entry for the command")
        };
        let range = DeviceRange::new(at, bytes);
        let memory = self.buffers[slot as usize].range(bytes);
        let (Ok(range), Ok(memory)) = (range, memory) else {
            panic!("a command of {bytes} bytes at {at} is outside the driver's form")
        };
        let token = CommandToken::from_raw(row * slots + u64::from(slot));
        // SAFETY: `slot` left the free list above and returns to it only once this command's completion is
        // picked, or below where the driver refused the command and queued nothing, so its buffer is this
        // command's alone until then and no reference to the buffer's bytes lives.
        // The range and the memory hold `bytes` bytes, a multiple of the device's block by this method's
        // contract. The token names `row` and the slot, which no other outstanding command of the rig holds,
        // and by `Rig::new`'s contract the driver holds no command of other code. The buffer stays mapped and
        // unread until the completion is picked: the rig holds it, and where the driver may reach the memory
        // behind this call, `Rig::new`'s caller drops the rig only with no command outstanding and aborts the
        // process on an unwind out of this method, before any buffer of the arena is acquired again.
        let taken = unsafe {
            match write {
                true => self.disk.submit_write(token, range, memory),
                false => self.disk.submit_read(token, range, memory),
            }
        };
        if let Err(refusal) = taken {
            // GONE: the driver queued nothing for a command it refused, so the entry and its buffer are the
            // rig's again. With every entry free no command is outstanding, a row's, an earlier chunk of this
            // row or the held read, and the refusal goes up to end the run. With one outstanding the device
            // may still reach that command's memory, and the case ends here, under the caller's abort.
            if refusal.reason == RefusalReason::DeviceGone {
                self.free.push(slot);
                if self.free.len() == self.buffers.len() {
                    return Err(refusal);
                }
            }
            panic!("the driver refused a command it had a free entry for: {refusal:?}");
        }
        self.lens[slot as usize] = bytes;
        Ok(())
    }

    /// HELD: submits the held read, one read of the device's block at the span's end, the first block above
    /// the stream's span. It takes a free entry of the queue, which the caller found: every entry is free where
    /// a part begins, and the entry of the read's last completion is free on the turn that picked it. Its token
    /// names the row behind the storage's last, which no row of a part is, so its completion ends no row and is
    /// counted apart. The block's bytes land in the buffer of the entry the read takes, as a row's read does.
    /// The read is marked as outstanding behind its accepted submit.
    ///
    /// # Errors
    ///
    /// GONE: as [`command`](Self::command), with no held read outstanding.
    ///
    /// # Panics
    ///
    /// When the run holds no read, when a held read is outstanding, and as [`command`](Self::command).
    fn hold(&mut self) -> Result<(), SubmitRefusal> {
        let Some(held) = &self.held else {
            unreachable!("a run that holds no read submits none")
        };
        assert!(!held.flying, "a held read is submitted beside another");
        let (row, at, block) = (self.limit as u64, self.shape.span, self.shape.sector);
        // SAFETY: the read is one block of the device, by the shape `Rig::new`'s caller vouched for. Its row is
        // the storage's bound, which `poll` reads back as the held read's, and it writes nothing.
        unsafe { self.command(row, false, at, block) }?;
        if let Some(held) = &mut self.held {
            held.flying = true;
        }
        Ok(())
    }

    /// Submits one object, a read at its key's start or a write at the next free start, or returns `false` with
    /// nothing submitted and the next free start unmoved while the queue has no [`room`](Self::room) for it, and
    /// `false` with nothing submitted where [`submit`](Self::submit) found that a clock read fell. The
    /// caller found the rows' storage not [`full`](Self::full).
    ///
    /// # Errors
    ///
    /// GONE: as [`submit`](Self::submit).
    fn start(
        &mut self,
        request: Request,
        write: bool,
        clock: &impl Clock,
    ) -> Result<bool, SubmitRefusal> {
        let len = self.shape.lengths[request.class];
        if !self.room(len) {
            return Ok(false);
        }
        let start = match write {
            true => write_start(&mut self.write_at, len, self.shape.span),
            false => read_start(request.key, len, self.shape.span),
        };
        self.submit(write, request.class, start, len, clock)
    }

    /// Picks completions once. The clock is read behind a pick that returned a completion, and that reading ends
    /// each row whose last command the pick returned. HELD: a completion of the held read ends no row and is
    /// counted as the read's, by its status. SPAN: where the reading behind the pick fell, what the pick
    /// returned ends untimed, as in a [`drain`](Self::drain), and no patience is judged at that reading.
    ///
    /// # Panics
    ///
    /// As [`patient`](Self::patient) states, judged at `now_us` behind a pick that returned nothing and at the
    /// pick's own reading, where it did not fall, behind one that returned a completion; and when a row ends
    /// at such a reading more microseconds behind
    /// its start than its stamp's `u32` holds, so no row is written with an earlier end than the clock read
    /// behind its last completion.
    fn poll(&mut self, now_us: u64, clock: &impl Clock) {
        if !self.pick() {
            self.patient(now_us);
            return;
        }
        let end_us = clock.read();
        if clock.fell() {
            self.ended(None);
            return;
        }
        if self.ended(Some(end_us)) {
            self.heard_us = end_us;
        }
        self.patient(end_us);
    }

    /// Picks completions once into `self.done` and returns whether the pick returned one.
    fn pick(&mut self) -> bool {
        self.done.clear();
        let room = self.done.capacity();
        self.disk
            .pick_completions(&mut CompletionSink::new(&mut self.done, room));
        !self.done.is_empty()
    }

    /// Ends each command whose completion the last pick returned: its queue entry is free again, a row counts
    /// the command as ended and is marked where the command failed, and the held read is no longer
    /// outstanding and counts the completion by its status. `end_us` is the clock read behind the pick, which
    /// ends each row whose last command the pick returned and is the held read's last word, or `None` in a
    /// drain, which reads no clock, and behind a pick whose own read fell: a row that ends there is complete
    /// with no span, and is written nowhere.
    /// Returns whether the pick returned the completion of a row's command.
    ///
    /// # Panics
    ///
    /// When a row ends at `end_us` more microseconds behind its start than its stamp's `u32` holds.
    fn ended(&mut self, end_us: Option<u64>) -> bool {
        let slots = self.buffers.len() as u64;
        let mut heard = false;
        for completion in &self.done {
            let token = completion.token.raw();
            let (row, slot) = ((token / slots) as usize, (token % slots) as usize);
            self.free.push(slot as u32);
            let failed = completion.status.classify(self.lens[slot]) != Classification::Success;
            // HELD: the held read's token names the row behind the storage's last.
            if row == self.limit
                && let Some(held) = &mut self.held
            {
                held.flying = false;
                held.heard_us = end_us.unwrap_or(held.heard_us);
                match failed {
                    true => held.failed += 1,
                    false => held.ok += 1,
                }
                continue;
            }
            heard = true;
            let stamp = &mut self.rows[row];
            stamp.failed |= failed;
            stamp.left -= 1;
            if stamp.left == 0 {
                if let Some(end_us) = end_us {
                    let Ok(span_us) = u32::try_from(end_us - stamp.start_us) else {
                        panic!("a row lasted longer than the microseconds its stamp holds")
                    };
                    stamp.span_us = span_us;
                }
                self.live -= 1;
            }
        }
        heard
    }

    /// SPAN: picks what the rig issued until no command is outstanding, behind a clock read that fell. The
    /// minute of [`patient`](Self::patient) is judged at the clock's read, which stands still for as long as
    /// the clock reads below its old mark, so the drain reads no clock and counts its patience in picks: the
    /// picks in a row that return no completion, from none again at each pick that returns one. A pick that
    /// returns nothing returns at once, so the rig parks [`DRAIN_PAUSE`] behind each such pick but the one
    /// that ends the count, and the count states a time by the system's timer. Each outstanding command
    /// keeps its queue entry and its buffer until a pick returns its completion.
    ///
    /// # Panics
    ///
    /// When [`DRAIN_TURNS`] picks in a row returned no completion with a command outstanding, a row's or the
    /// held read: the case ends as it does behind the minute, by an unwind that the caller answers with the
    /// process's abort. The drain cannot return a refusal for a command that does not complete: behind an
    /// ordinary return with that command outstanding the caller could drop the rig and go on, and a dropped
    /// rig hands the command's buffer back to the arena while the device may still read or write it. The
    /// unwind drops the rig as well, with the command outstanding and in the frame that holds it, which
    /// hands that buffer back to the arena: by [`Rig::new`]'s contract the caller aborts the process on the
    /// unwind, before any buffer of the arena is acquired and before the arena is released.
    fn drain(&mut self) {
        let mut quiet = 0;
        while self.free.len() < self.buffers.len() {
            if self.pick() {
                self.ended(None);
                quiet = 0;
                continue;
            }
            quiet += 1;
            assert!(
                quiet < DRAIN_TURNS,
                "{FELL}, and {DRAIN_TURNS} picks in a row returned no completion with a command outstanding"
            );
            std::thread::sleep(DRAIN_PAUSE);
            self.parks += 1;
        }
    }

    /// Picks until no command is outstanding: by the minute of [`patient`](Self::patient) while no clock
    /// read fell, and from a read that fell on by the [`drain`](Self::drain), which reads no clock. Each
    /// turn's read is judged ahead of its pick: a turn whose own read fell makes no pick by the clock, and a
    /// pick whose own read fell ends what it returned untimed, as [`poll`](Self::poll) states, so what
    /// completes from a read that fell on ends untimed and under no timed patience.
    ///
    /// # Panics
    ///
    /// As [`poll`](Self::poll) and as [`drain`](Self::drain).
    fn settle(&mut self, clock: &impl Clock) {
        while self.free.len() < self.buffers.len() && !clock.fell() {
            let now_us = clock.read();
            if !clock.fell() {
                self.poll(now_us, clock);
            }
        }
        if clock.fell() {
            self.drain();
        }
    }

    /// SPAN: the minute of patience, judged at `now_us`. A row's command waits for a completion of a row's
    /// command, and the held read for its own: a held read that completes turn after turn is no word from a
    /// row's command that does not, nor a row's completion one from the held read.
    ///
    /// # Panics
    ///
    /// When `now_us` stands [`PATIENCE_US`] behind the last completion of a row's command with one outstanding,
    /// or behind the held read's last completion with that read outstanding.
    fn patient(&self, now_us: u64) {
        let late = |heard_us: u64| now_us.saturating_sub(heard_us) >= PATIENCE_US;
        let held = self
            .held
            .is_some_and(|held| held.flying && late(held.heard_us));
        assert!(
            !(self.live > 0 && late(self.heard_us)) && !held,
            "a minute passed with a command outstanding and no completion"
        );
    }
}

impl<D: Disk> Rig<'_, '_, D> {
    /// Writes the span once, untimed: a queue of longest commands at a time, each queue picked whole. SPAN: a
    /// prefill in which a clock read fell submits nothing from that read on and picks what it issued, as the
    /// [`drain`](Self::drain) does; the run ends at that fall. How much of the span then stands written is
    /// not stated: behind a read that fell while the last queue was picked, the span stands whole where
    /// every write succeeded, and a write of that queue can have failed.
    ///
    /// # Errors
    ///
    /// A write that completes with another status than success, and GONE: the first write of a queue that
    /// the driver refuses for a lost device.
    fn prefill(&mut self, clock: &impl Clock) -> Result<(), String> {
        let (span, transfer) = (self.shape.span, u64::from(self.shape.transfer));
        let mut at = 0;
        while at < span && !clock.fell() {
            self.renew();
            while at < span && !self.full() && self.room((span - at).min(transfer) as u32) {
                let len = (span - at).min(transfer) as u32;
                let submitted = self.submit(true, 0, at, len, clock);
                if !submitted.map_err(|refusal| gone("the prefill", refusal))? {
                    break;
                }
                at += u64::from(len);
            }
            self.settle(clock);
            if self.rows.iter().any(|row| row.failed) {
                return Err(format!("a write of the prefill failed below byte {at}"));
            }
        }
        Ok(())
    }

    /// Runs the open part: row `i` of `rows` is submitted at the first turn at or behind its intended send, the
    /// part's begin plus its offset, on which the queue has room for it, a key below `population` as a read and
    /// any other as a write. Returns the part's begin and end, with the rows in `self.rows` in the tape's order.
    /// HELD: a run that holds a read submits it ahead of the clock's read for the part's begin and again on
    /// each turn whose pick returned its completion, reads the part's end with the read outstanding and picks
    /// the read's last completion behind that, so the call returns with no command outstanding. SPAN: from a
    /// clock read that fell on, the part starts no row and submits the held read no more; it picks what it
    /// issued, as the [`drain`](Self::drain) does, and returns with the rows still to come
    /// unstarted, and the run ends at that fall.
    ///
    /// # Errors
    ///
    /// GONE: the driver's refusal of a row's command or of the held read for a lost device with no command
    /// outstanding, as [`start`](Self::start) and [`hold`](Self::hold) return it. The call then returns with
    /// none outstanding as well.
    ///
    /// # Panics
    ///
    /// When the rows' storage holds fewer rows than `rows`, before the part's begin: a row without room in the
    /// storage would never start. And as [`renew`](Self::renew).
    fn open(
        &mut self,
        population: u64,
        rows: &[Request],
        clock: &impl Clock,
    ) -> Result<(u64, u64), SubmitRefusal> {
        assert!(
            rows.len() <= self.limit,
            "the rows' storage holds fewer rows than the open section"
        );
        self.renew();
        if let Some(held) = &mut self.held {
            // The minute of the read's patience runs from its first submit.
            held.heard_us = clock.read();
            if !clock.fell() {
                self.hold()?;
            }
        }
        let begin_us = clock.read();
        let mut next = 0;
        while (next < rows.len() && !clock.fell()) || self.live > 0 {
            let now_us = clock.read();
            while next < rows.len() && !clock.fell() && begin_us + rows[next].offset_us <= now_us {
                if !self.start(rows[next], rows[next].key >= population, clock)? {
                    break;
                }
                next += 1;
            }
            if clock.fell() {
                break;
            }
            self.poll(now_us, clock);
            if !clock.fell() && self.held.is_some_and(|held| !held.flying) {
                self.hold()?;
            }
        }
        let end_us = clock.read();
        // Behind the part's end the one command a part can leave outstanding is the held read, and behind a
        // clock read that fell each command the part issued.
        self.settle(clock);
        Ok((begin_us, end_us))
    }

    /// Runs a rate part: `depth` objects stay in flight for `duration_us`, each started as one before it ends,
    /// over the keys of `section`, which holds a row, in order and from its first key again behind its last.
    /// Returns the part's begin and end, with the rows in `self.rows` in the order they started. A part that
    /// fills the rows' storage starts no further object and returns once its last object ended, with the storage
    /// [`full`](Self::full). SPAN: a part in which a clock read fell starts no further object either, from
    /// that read on and whatever is left of its time or of its storage: it picks what it issued, as the
    /// [`drain`](Self::drain) does, and the run ends at that fall.
    ///
    /// # Errors
    ///
    /// GONE: the driver's refusal of a row's command for a lost device with no command outstanding, as
    /// [`start`](Self::start) returns it.
    ///
    /// # Panics
    ///
    /// As [`renew`](Self::renew).
    fn closed(
        &mut self,
        section: &[Request],
        write: bool,
        depth: usize,
        duration_us: u64,
        clock: &impl Clock,
    ) -> Result<(u64, u64), SubmitRefusal> {
        self.renew();
        let begin_us = clock.read();
        loop {
            let now_us = clock.read();
            let running = !clock.fell() && now_us - begin_us < duration_us && !self.full();
            if !running && self.live == 0 {
                break;
            }
            while running && self.live < depth && !self.full() {
                let request = section[self.rows.len() % section.len()];
                if !self.start(request, write, clock)? {
                    break;
                }
            }
            if clock.fell() {
                self.drain();
                break;
            }
            self.poll(now_us, clock);
        }
        Ok((begin_us, clock.read()))
    }

    /// PAGE: takes one reading of the statistics page between two parts, `at` a part's `open` or its `close`,
    /// and returns the reading's lines for the samples file. Behind each page command that ended the driver
    /// submits a read of the Changed Namespace List by a request of its own, which stands outstanding from
    /// that reading's return to the case's next service call, the next reading's first or a look's. So the
    /// driver submits a reading's page command at the first service call behind the request where no list
    /// read stands outstanding at the request, as for the first reading and for a reading behind a page
    /// submit the driver refused, and otherwise at the call behind the one that found the list read
    /// answered, the second at the earliest, and publishes the reading at the service call that finds the
    /// page command answered: a reading takes as many calls as that, and no count of them is fixed;
    /// the clock is read ahead of the request and behind each service call, and the reading returned at the
    /// read behind the call that published it.
    ///
    /// The bound is judged at each of those reads, ahead of the reading: a reading that the driver has not
    /// published at a read below [`PAGE_BOUND_US`] behind its request is written as one that did not return,
    /// one that the call across the bound published among them, since a service call can last as long as the
    /// device takes. Where that call also latched the loss of the driver's device, the reason keeps the
    /// timeout and states behind it the failure the driver published for the request: the latest reading,
    /// where the request's receipt reads ended and that reading stands under the next number, the one
    /// publication behind the number read ahead of the request. With the receipt open, on a running driver
    /// or under a later number the reason is the timeout alone. A reading under the next number is the
    /// case's own where the receipt of its request reads ended; one that did not end the request answers
    /// another, and the wait goes on. A reading the driver
    /// publishes under another sequence number than the next shows a publication the case did not ask, and
    /// is written as out of sequence. The branch is a check on that number alone: it reads no page of the
    /// other publication and says nothing of who asked it, and the case's own command can then
    /// still be outstanding. From either reading on the case asks no page: each later reading is written as
    /// not asked, and ahead of each later `open` reading stands the line of one look, made by one service
    /// call, at whether the driver has ended the case's request, by the receipt that request holds. SPAN: a
    /// wait in which a clock read fell ends at that read, since the bound is not counted from a read that
    /// fell: the request stays the driver's as one behind the bound does, the case asks no further page, and
    /// the run ends at that fall with no line of the reading written.
    ///
    /// # Panics
    ///
    /// When a command is outstanding, a row's or the held read: a page is asked, and the unanswered command
    /// looked at, only between the parts.
    fn page(&mut self, pages: &mut Pages, at: &str, clock: &impl Clock) -> String {
        assert!(
            self.live == 0 && self.free.len() == self.buffers.len(),
            "a page is asked while a command is outstanding"
        );
        if let Some(own) = pages.silent {
            let mut lines = String::new();
            if at == "open" {
                self.disk.service();
                let at_us = clock.read();
                let command = match pages.handle.ended(own) {
                    true => "ended",
                    false => "not ended",
                };
                lines =
                    format!("{{\"page_look\":{{\"at_us\":{at_us},\"command\":\"{command}\"}}}}\n");
            }
            lines.push_str(&pageless(at, "unasked", UNASKED));
            return lines;
        }
        let before = pages.handle.latest().map_or(0, |reading| reading.sequence);
        let asked_us = clock.read();
        if clock.fell() {
            return pageless(at, "unasked", FELL);
        }
        let own = pages.handle.request();
        let (returned_us, reading) = loop {
            self.disk.service();
            let now_us = clock.read();
            if clock.fell() {
                pages.silent = Some(own);
                return pageless(at, "unanswered", FELL);
            }
            // The receipt is read ahead of the latest reading: a publication between the two reads can only
            // make the number later, which the checks below take for a publication the case did not ask.
            let ended = pages.handle.ended(own);
            let latest = pages.handle.latest();
            if now_us.saturating_sub(asked_us) >= PAGE_BOUND_US {
                pages.silent = Some(own);
                // The call across the bound can be the one in which the driver latched the loss of its device
                // and published its failure for this request: the reason then holds that failure behind the
                // timeout, which the bound still judges first. The latest reading is the request's where the
                // receipt reads ended and the reading stands under the next number: a publication behind the
                // request ended it, and one publication alone stands behind the number read ahead of the
                // request. Under a later number the request's own reading is not told from one the case did
                // not ask, and with the receipt open the latest reading answers another request.
                let own_reading =
                    ended && latest.is_some_and(|reading| reading.sequence == before + 1);
                let failed = latest.filter(|_| own_reading && self.disk.lost());
                let failed = failed.and_then(|reading| reading.outcome.err());
                let failed = failed.map_or_else(String::new, |failure| {
                    format!(", and {}", unread(failure).1)
                });
                return pageless(
                    at,
                    "unanswered",
                    &format!("{}{failed}", unanswered(asked_us)),
                );
            }
            // A reading under another number than the next shows a publication the case did not ask and
            // ends the wait. Under the next number the reading is the case's own only where the receipt
            // reads ended: one that left the receipt open answers another request, and the wait goes on
            // until the case's request ends or the bound passes.
            let behind = latest.filter(|reading| reading.sequence > before);
            if let Some(reading) = behind.filter(|reading| ended || reading.sequence != before + 1)
            {
                break (now_us, reading);
            }
        };
        let sequence = reading.sequence;
        if sequence != before + 1 {
            // The number seen says that a publication the case did not ask came, and says nothing of the
            // case's own command: the look reads the receipt of the case's request.
            pages.silent = Some(own);
            return pageless(at, "out-of-sequence", &out_of_sequence(sequence, before));
        }
        match reading.outcome {
            Ok(page) => paged(at, (asked_us, returned_us, sequence), &page),
            Err(failure) => {
                let (state, reason) = unread(failure);
                pageless(at, state, &reason)
            }
        }
    }

    /// PAGE: [`page`](Self::page) for the part `name`, `at` its `open` or its `close`, held to a driver
    /// that still runs. A reading's page command or a look's poll can find the device lost; the run then
    /// ends here, between two parts and with no command of a row outstanding, ahead of the first submit
    /// of the part behind it.
    ///
    /// # Errors
    ///
    /// A driver that latched the loss of its device, by the reading it stands behind and that reading's
    /// last line, which holds the driver's reason where the reading was asked.
    fn reading(
        &mut self,
        pages: &mut Pages,
        (name, at): (&str, &str),
        clock: &impl Clock,
    ) -> Result<String, String> {
        let lines = self.page(pages, at, clock);
        match self.disk.lost() {
            true => Err(format!(
                "the driver's device is lost behind the {at} reading of the part {name}, which reads {}",
                lines.lines().last().unwrap_or_default()
            )),
            false => Ok(lines),
        }
    }
}

/// Writes one part: the lines of its open reading of the statistics page, its opening line, one row for each
/// stamp, its closing line and the lines of its close reading, and flushes `out` behind them. `pages` holds
/// the two readings' lines as [`Rig::page`] returned them. A
/// row of the open part is intended at the part's begin plus its tape row's offset, a row of a rate part at its
/// start.
fn part(
    out: &mut impl Write,
    (name, depth): (&str, u64),
    (begin_us, end_us): (u64, u64),
    rows: &[Stamp],
    open: Option<&[Request]>,
    pages: (&str, &str),
) -> std::io::Result<()> {
    out.write_all(pages.0.as_bytes())?;
    writeln!(
        out,
        "{{\"part\":\"{name}\",\"depth\":{depth},\"begin_us\":{begin_us}}}"
    )?;
    for (at, row) in rows.iter().enumerate() {
        let intended_us = open.map_or(row.start_us, |open| begin_us + open[at].offset_us);
        let (start_us, ended_us) = (row.start_us, row.start_us + u64::from(row.span_us));
        let op = if row.write { "write" } else { "read" };
        let outcome = if row.failed { "error" } else { "ok" };
        let class = row.class;
        writeln!(
            out,
            "[{intended_us},{start_us},{ended_us},\"{op}\",{class},\"{outcome}\"]"
        )?;
    }
    writeln!(out, "{{\"part\":\"{name}\",\"end_us\":{end_us}}}")?;
    out.write_all(pages.1.as_bytes())?;
    out.flush()
}

/// The two patch sets of the native install as the header's `facts` state them ahead of `plan_sha256`:
/// `install_patches`, the digest `installed` or `null` for an install that gave none, and `commit_patches`,
/// the digest `committed`.
fn patch_sets(installed: Option<&str>, committed: &str) -> String {
    let installed = installed.map_or_else(|| "null".to_owned(), |digest| format!("\"{digest}\""));
    format!("\"install_patches\":{installed},\"commit_patches\":\"{committed}\"")
}

/// GONE: the sentence of a run that ends in `place`, the prefill or a part, at a data command the driver
/// refused for a lost device with no data command outstanding, with the driver's code where it gave one. A
/// page command may still be outstanding where a reading did not return or came out of sequence, so the
/// sentence speaks of the data commands alone.
fn gone(place: &str, refusal: SubmitRefusal) -> String {
    let code = refusal
        .code
        .map_or_else(String::new, |code| format!(" with the code {code}"));
    format!(
        "the driver's device is lost in {place}: the driver refused a command as gone{code}, with no data command outstanding"
    )
}

/// Prefills the span, runs the five parts in the file's order and writes the samples file to `out`, each part's
/// rows behind the part. `out` is flushed behind the header and behind each part, ahead of the next part's begin.
/// The parts' rows stand in `rows`, the storage [`reserved`] made. The call returns, `Ok` or `Err`, with no
/// row's command and no held read outstanding: the prefill and each part end with their last completion
/// picked, and every refusal
/// stands between them or, GONE, at a command the driver refused with every queue entry free. HELD: a run
/// of an `arm` that holds a read keeps it in flight through the open part and
/// writes the line of its counts behind that part, flushed as a part is. READS-ONLY: a run of an `arm` that
/// writes nothing makes no prefill and runs the open part and the two read parts alone. PAGE: `pages` is the
/// handle of `disk`'s statistics page, which the caller takes from that driver; the run takes a reading ahead
/// of each part's begin and behind its last
/// completion, with no row's command and no held read outstanding, and writes both with the part's lines. A
/// page request can still stand with the driver at the return: the command of a reading that did not return
/// or came out of sequence, which can still be outstanding, and the command that was outstanding where a
/// reading or a look found the driver's device lost, which the driver then abandoned. Such a request holds
/// no buffer of the arena. The driver frees the request of a command whose answer a service call of the
/// running driver takes, and keeps every other until an accepted detach: no stop and no refused detach
/// frees it. The latch that stops the page requests is this run's, so the caller stops the controller ahead
/// of any other run on the attachment.
///
/// # Errors
///
/// What [`Rig::new`] refuses, a rows' storage that holds fewer rows than the tape's open section, what
/// [`Arm::fits`] refuses of the shape and the queue, and an open section with a row of a key at or above the
/// population, a write, in a run that writes nothing, each ahead of the first command; what the prefill
/// refuses, a rate part that filled the storage of its rows, a part in or ahead of which a clock read stood
/// below the read before it, as [`risen`] holds the reads, refused behind the step the read stood in, the
/// prefill, a reading or the part's own loop, ahead of what that step itself refused and with none of the
/// part's rows
/// written, a driver whose device a reading of the
/// statistics page or a look found lost, GONE: a data command that the driver refused for a lost device with
/// no command outstanding, by the prefill or the part it stood in, and a failed write to `out`.
///
/// # Safety
///
/// As for [`Rig::new`], whose rig lives inside this call: `shape` is [`Shape::of`] the plan, the tape and the
/// geometry of `disk`, no command is outstanding on `disk`, and when `disk` may read or write a command's memory
/// behind the submit call, as a controller's DMA does, the caller aborts the process on an unwind out of this
/// call, before any buffer of `arena` is acquired and before the arena is released. The unwind drops the rig on
/// its way, which hands the buffers of the commands outstanding back to the arena ahead of that abort.
unsafe fn run<D: Disk>(
    (disk, pages): (&mut D, &StatisticsHandle),
    arena: &BufferArena<TestPlatform>,
    shape: Shape,
    (plan, tape, commit, arm): (&Plan, &Tape, &str, Arm),
    rows: Vec<Stamp>,
    clock: &impl Fn() -> u64,
    out: &mut impl Write,
) -> Result<(), String> {
    let header = format!(
        "{{\"raw\":\"volume\",{},\"built_from\":\"{commit}\",\"facts\":{{\"sector_bytes\":{},\"transfer_bytes\":{},\"large_commands\":{}{},{},\"plan_sha256\":\"{}\",\"tape_sha256\":\"{}\"}}}}",
        tape.members,
        shape.sector,
        shape.transfer,
        shape.large_commands,
        arm.facts(shape.span),
        patch_sets(spdk_sys::INSTALL_PATCHES, spdk_sys::COMMIT_PATCHES),
        plan.sha256,
        tape.sha256
    );
    // SAFETY: the caller's promise for this call is the rig's. The rig is dropped where the call returns, behind
    // the prefill's or a part's last completion, and on an unwind, ahead of the abort the caller promised.
    let mut rig = unsafe { Rig::new(disk, arena, shape, rows) }?;
    // SPAN: every read of the run's clock, the rig's and the readings', is held to the read before it, and a
    // read that fell ends the run behind the step it stood in, ahead of the next: each step's result goes
    // through `judged`, which tells the fall ahead of what the step itself returned.
    let clock = &Rising {
        clock,
        last_us: std::cell::Cell::new(0),
        fell: std::cell::Cell::new(false),
    };
    if tape.open.len() > rig.limit {
        return Err(format!(
            "the rows' storage holds {} rows, fewer than the tape's open section",
            rig.limit
        ));
    }
    if arm.held_read {
        arm.fits(&rig.shape, rig.buffers.len() as u32)?;
        rig.held = Some(Held::default());
    }
    if arm.reads_only {
        // READS-ONLY: the run makes no prefill, and its open part holds no row it would write.
        let written = |row: &Request| row.key >= plan.population_objects;
        if tape.open.iter().any(written) {
            return Err(
                "the tape's open section holds a row of a key at or above the population, a write, and the run writes nothing"
                    .to_owned(),
            );
        }
    } else {
        clock.judged("open", rig.prefill(clock))?;
    }
    let unwritten = |error: std::io::Error| format!("the samples file is not written: {error}");
    let headed = writeln!(out, "{header}").and_then(|()| out.flush());
    headed.map_err(unwritten)?;
    let mut pages = Pages {
        handle: pages.clone(),
        silent: None,
    };
    let opened = rig.reading(&mut pages, ("open", "open"), clock);
    let opened = clock.judged("open", opened)?;
    let steady = rig.open(plan.population_objects, &tape.open, clock);
    let steady = steady.map_err(|refusal| gone("the part open", refusal));
    let steady = clock.judged("open", steady)?;
    let closed = rig.reading(&mut pages, ("open", "close"), clock);
    let closed = clock.judged("open", closed)?;
    let (rows, read) = (&rig.rows, (opened.as_str(), closed.as_str()));
    part(out, ("open", 0), steady, rows, Some(&tape.open), read).map_err(unwritten)?;
    if let Some(held) = rig.held.take() {
        let (ok, failed) = (held.ok, held.failed);
        let counted = writeln!(out, "{{\"held_read\":{{\"ok\":{ok},\"error\":{failed}}}}}");
        counted.and_then(|()| out.flush()).map_err(unwritten)?;
    }
    let duration_us = plan.saturation_s.saturating_mul(1_000_000);
    let rates = [
        ("read-1", &tape.saturation, false, 1),
        ("read", &tape.saturation, false, plan.concurrency),
        ("write-1", &tape.load, true, 1),
        ("write", &tape.load, true, plan.concurrency),
    ];
    // READS-ONLY: neither write part runs.
    let parts = rates.into_iter().filter(|rate| !(arm.reads_only && rate.2));
    for (name, section, write, depth) in parts {
        let opened = rig.reading(&mut pages, (name, "open"), clock);
        let opened = clock.judged(name, opened)?;
        let span = rig.closed(section, write, depth as usize, duration_us, clock);
        let span = span.map_err(|refusal| gone(&format!("the part {name}"), refusal));
        let span = clock.judged(name, span)?;
        if rig.full() {
            return Err(format!(
                "the part {name} filled the storage of its {} rows",
                rig.limit
            ));
        }
        let closed = rig.reading(&mut pages, (name, "close"), clock);
        let closed = clock.judged(name, closed)?;
        let read = (opened.as_str(), closed.as_str());
        part(out, (name, depth), span, &rig.rows, None, read).map_err(unwritten)?;
    }
    Ok(())
}

/// SPAN: a clock as the rig reads it: its read, in microseconds, and whether a read of it fell. Behind a
/// read that fell the rig submits nothing and picks what it issued by no clock, as [`Rig::drain`] states,
/// since the reads then stand still.
trait Clock {
    /// The clock's read.
    fn read(&self) -> u64;
    /// Whether a read stood below the read before it.
    fn fell(&self) -> bool;
}

/// A clock that no run holds to its earlier reads, as a case hands one to the rig: it states no fall.
impl<C: Fn() -> u64> Clock for C {
    fn read(&self) -> u64 {
        self()
    }

    fn fell(&self) -> bool {
        false
    }
}

/// SPAN: the clock of a run, each read held to the read before it by [`risen`].
struct Rising<'c, C> {
    clock: &'c C,
    /// The greatest read so far.
    last_us: std::cell::Cell<u64>,
    fell: std::cell::Cell<bool>,
}

impl<C: Fn() -> u64> Clock for Rising<'_, C> {
    fn read(&self) -> u64 {
        risen((self.clock)(), &self.last_us, &self.fell)
    }

    fn fell(&self) -> bool {
        self.fell.get()
    }
}

impl<C> Rising<'_, C> {
    /// SPAN: what a step of the run ends with: the fall's sentence at the part `name` where a read of
    /// this clock fell in the step or ahead of it, whatever the step itself returned, and else the step's
    /// own result. A step that met a read that fell may have ended early, and an error of its own can
    /// come of that end; its last read can also fall behind all of its work, as a rate part's end read
    /// can. The fall is told ahead of the step's result either way.
    fn judged<T>(&self, name: &str, step: Result<T, String>) -> Result<T, String> {
        match self.fell.get() {
            true => Err(format!("{FELL}, at the part {name} or ahead of it")),
            false => step,
        }
    }
}

/// SPAN: holds a clock read to the read before it. Returns `read_us`, or the greatest read so far, `last_us`,
/// where `read_us` stands below it, which a clock that only rises does not give, and then sets `fell`. A
/// run that reads its clock through this function counts no span, no part's time and no minute from a
/// later read to an earlier one. Behind a read that fell the returned value stands at `last_us` for as long
/// as the clock reads below it, so nothing waits on that value to pass a later mark: the run judges `fell`
/// behind each read its waits go on by, submits nothing from the read that fell on, and ends at the part
/// that read stood in or ahead of.
fn risen(read_us: u64, last_us: &std::cell::Cell<u64>, fell: &std::cell::Cell<bool>) -> u64 {
    if read_us < last_us.get() {
        fell.set(true);
    }
    last_us.set(last_us.get().max(read_us));
    last_us.get()
}

/// An arena of `count` buffers of [`BUFFER`] bytes, each the memory of one command.
fn arena(platform: TestPlatform, count: u32) -> BufferArena<TestPlatform> {
    let pools = [PoolSpec {
        kind: PoolKind::ReadResponse,
        count,
        buffer_len: BUFFER,
    }];
    let config = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    };
    let validated = config.validate().unwrap();
    BufferArena::initialize(&validated, platform, &mut EngineBudget::new(usize::MAX)).unwrap()
}

/// Checks the samples path ahead of the attach: an absolute path with no entry, whose directory and every
/// directory above it root and the running user alone own and can write, as [`private_state_dir`] checks them, so
/// no other user can replace an entry on the path before the file's creation. That check takes a link on the way
/// where root or the running user owns it and holds every entry the link's target leads through to the same
/// rule. The path is itself no second name: one whose file name ends in [`PENDING`] is refused ahead of every
/// reading, since a passed run's file there would stand under the name of a run that failed or has not ended,
/// which `measure-raw-pair lines` refuses. The file's second name, [`pending`] of the path, lies in the same
/// directory and is held to the same reading: it holds no entry. The creation refuses an entry that stands at
/// the second name all the same, and the link that gives the file its final name one that stands there. Returns
/// the second name.
///
/// # Errors
///
/// The sentence of the first check the path fails: a relative path, a path whose file name ends in [`PENDING`],
/// a directory on the path that is unread or that another user owns or can write, what [`vacant`] refuses of
/// the path, and what it refuses of the second name, with that name.
fn placed(samples: &Path) -> Result<PathBuf, String> {
    // SAFETY: reads the effective user ID.
    let user = unsafe { libc::geteuid() };
    placed_below(samples, |parent| private_state_dir(parent, user))
}

/// [`placed`] by the check `private` makes of the path's directory, which names the first directory it refuses:
/// the path is absolute and its file name does not end in [`PENDING`], its directory passes `private`, and then
/// the readings of the path and of its second name, [`vacant`], decide.
///
/// # Errors
///
/// As for [`placed`], in that order.
fn placed_below(
    samples: &Path,
    private: impl FnOnce(&Path) -> Result<(), PathBuf>,
) -> Result<PathBuf, String> {
    if !samples.is_absolute() {
        return Err("KESTRIKE_RAW_SAMPLES is no absolute path".to_owned());
    }
    let name = samples.file_name();
    if name.is_some_and(|name| name.as_encoded_bytes().ends_with(PENDING.as_bytes())) {
        return Err(format!(
            "KESTRIKE_RAW_SAMPLES ends in {PENDING}, the suffix of the name the file holds until the case \
             passed"
        ));
    }
    let parent = samples.parent().unwrap_or(samples);
    if let Err(shared) = private(parent) {
        return Err(format!(
            "KESTRIKE_RAW_SAMPLES lies under {shared:?}, which is unread or another user can write"
        ));
    }
    vacant(samples)?;
    let second = pending(samples);
    match vacant(&second) {
        Ok(()) => Ok(second),
        Err(reason) => Err(format!(
            "{reason}: {second:?}, the name the file holds until the case passed"
        )),
    }
}

/// The samples file's second name: `samples` with the suffix [`PENDING`], an entry of the same directory.
fn pending(samples: &Path) -> PathBuf {
    let mut name = samples.as_os_str().to_owned();
    name.push(PENDING);
    PathBuf::from(name)
}

/// Whether no entry stands at `samples`, read without following a link there. A path that goes on behind its
/// file's name, by a separator or a `.`, is refused first: an lstat of such a path follows a link at the name.
///
/// # Errors
///
/// A path that does not end in the name of a file, an entry at the path, a link without a target among them, and
/// a path that is read as neither an entry nor the lack of one, as a path below a file is.
fn vacant(samples: &Path) -> Result<(), String> {
    let path = samples.as_os_str().as_encoded_bytes();
    let named = samples.file_name();
    if !named.is_some_and(|name| path.ends_with(name.as_encoded_bytes())) {
        return Err("KESTRIKE_RAW_SAMPLES does not end in the name of a file".to_owned());
    }
    match samples.symlink_metadata() {
        Ok(_) => Err("KESTRIKE_RAW_SAMPLES names a path that holds an entry".to_owned()),
        Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(unread) => Err(format!(
            "KESTRIKE_RAW_SAMPLES names a path that is not read: {unread}"
        )),
    }
}

/// Creates the samples file at `path`, its second name, for its owner alone. The open fails for an existing
/// entry, a link at the path included, so an earlier run's file keeps its bytes.
fn created(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// Gives the samples file at `second` its final name `samples`, an entry of the same directory, with no
/// replacement. The directory is opened first and its handle kept, so two steps that can fail follow the
/// link: the second name's removal and a sync of the directory, behind which the final name is kept. The link
/// is a hard link, which fails where an entry stands at `samples`. `removed` removes an entry, as
/// [`std::fs::remove_file`] does, and `synced` syncs the directory, as [`std::fs::File::sync_all`] does. The
/// final name stands from the link on, while those two steps can still fail. Where the second name's removal
/// fails and that name is seen to hold `file`, the run's samples file, the final name is taken back by
/// [`withdrawn`], and the refusal says what became of it. Another file that took the final name meanwhile stays
/// there. Where the second name is not seen to hold `file`, the final name can be its last one and is not withdrawn. Where the
/// second name is gone,
/// by the removal or because the removal finds no entry, as behind another process that removed it, the
/// final name can be the file's one name: it is not withdrawn, so a run that passed does not lose its samples, and where
/// the sync then fails the refusal says so. A case that is
/// stopped behind the link leaves the file at `samples`.
///
/// Limits: the link is made from the name `second`. A file that another process puts there ahead of the link takes the
/// final name in the run's place, and the step reports no failure. And the look at `second` is of its instant: a
/// process that takes that name between the look and the withdrawal can leave the file with no name.
///
/// # Errors
///
/// A directory that is not opened and a link that is not made, each with no entry made at `samples`. A
/// removal that fails behind the link, with what became of the final name. A sync
/// that fails behind the second name's removal, with the final name not withdrawn.
fn named(
    (second, file): (&Path, &std::fs::File),
    samples: &Path,
    removed: impl Fn(&Path) -> std::io::Result<()>,
    synced: impl Fn(&std::fs::File) -> std::io::Result<()>,
) -> Result<(), String> {
    let unnamed =
        |error: std::io::Error| format!("the samples file does not take its final name: {error}");
    let directory = std::fs::File::open(samples.parent().unwrap_or(samples)).map_err(unnamed)?;
    std::fs::hard_link(second, samples).map_err(unnamed)?;
    let removal = match removed(second) {
        // A second name that is no entry is gone as one this step removed.
        Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => Ok(()),
        removal => removal,
    };
    let Err(error) = removal else {
        // The final name can be the file's one name from here on, so a sync that fails does not withdraw it.
        return synced(&directory).map_err(|unsynced| {
            format!(
                "the samples file's final name is not settled: the second name is gone, the final name was \
                 not withdrawn, and the sync of the directory failed: {unsynced}"
            )
        });
    };
    let unsettled =
        |left: &str| format!("the samples file's final name is not settled: {error}; {left}");
    if installed(second, file).is_err() {
        let synced = match synced(&directory) {
            Ok(()) => "its directory is synced".to_owned(),
            Err(unsynced) => format!("its directory is not synced: {unsynced}"),
        };
        return Err(unsettled(&format!(
            "the final name was not withdrawn, since the second name was not seen to hold the file, and {synced}"
        )));
    }
    // The link stands beside the second name, which holds the file as well. A removal syncs the directory itself.
    Err(match withdrawn(samples, file) {
        Ok(true) => unsettled("the name is removed again and its directory synced"),
        Ok(false) => match synced(&directory) {
            Ok(()) => unsettled(
                "that name had gone already, its directory is synced, and the file keeps its second name",
            ),
            Err(unsynced) => unsettled(&format!(
                "that name had gone already, and the sync of the directory failed: {unsynced}"
            )),
        },
        Err(kept) if replaced(&kept) => unsettled(
            "another file stands at that name and stays, and the samples file keeps its second name",
        ),
        Err(kept) => unsettled(&format!(
            "the name may still stand, since its removal is not settled either: {kept}"
        )),
    })
}

/// Removes the entry at `samples` where it is `file`, by the cell's removal of a held file and under the limit
/// that its doc states, syncs the directory behind it and returns whether it removed one. Another file there stays,
/// with the error that [`replaced`] reads true for. The removal goes by a name of the file's inode and this
/// process, whose length does not grow with that of the final name. It ends in [`PENDING`] twice, which neither a
/// samples file's final name nor its second one can in a directory that takes note of case.
fn withdrawn(samples: &Path, file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let name = samples.file_name().and_then(std::ffi::OsStr::to_str);
    let name = name.ok_or(std::io::ErrorKind::InvalidInput)?;
    let way = format!(
        ".raw-samples.{}.{}{PENDING}{PENDING}",
        file.metadata()?.ino(),
        std::process::id()
    );
    unlinked_by_way(samples.parent().unwrap_or(samples), (name, way), file)
}

/// The case's last act. Where `passed`, the case's verdict behind every check of it, is `Ok`, it holds the samples
/// file, which stands at `second` and takes its final name `samples`, as [`named`] gives it. Where the verdict is
/// a refusal,
/// nothing is touched: the file keeps its second name and no entry is made at `samples`.
///
/// # Errors
///
/// The verdict's refusal, and what [`named`] refuses.
fn concluded(
    passed: Result<std::fs::File, String>,
    second: &Path,
    samples: &Path,
) -> Result<(), String> {
    let file = passed?;
    let removed = |entry: &Path| std::fs::remove_file(entry);
    let synced = std::fs::File::sync_all;
    named((second, &file), samples, removed, synced)
}

/// The samples file behind a buffer. A flush hands the buffered bytes to the file and returns once the file's
/// device holds them, so none of them is left to be written back while a later part is timed.
struct Settled(std::io::BufWriter<std::fs::File>);

impl Write for Settled {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()?;
        self.0.get_ref().sync_data()
    }
}

/// FLUSH: whether the attached volume's Identify data admits durable completions, by the storage layer's own check
/// of that data. `facts` are what the driver captured of the volume at its attach, and none where it captured
/// none.
///
/// # Errors
///
/// A driver that captured no facts of the volume, and the first condition of that check the facts fail.
fn durable(facts: Option<&AttachFacts>) -> Result<(), String> {
    let facts = facts.ok_or("the driver captured no facts of the volume")?;
    let admitted = completion_is_durable(facts.identify.raw().record(), &facts.identity);
    admitted.map_err(|refusal| {
        format!(
            "the volume's completions are not durable ({refusal:?}), and the driver holds no flush command"
        )
    })
}

/// What the case does on the attached volume, between its attach and its stop. It refuses a volume without
/// durable completions and a plan the driver cannot run, creates the samples file at `second`, its second name,
/// behind the last of these refusals, and prefills the span, runs the five parts and writes the file, or what
/// the run's arm makes of them, as [`run`] states it. A refusal ahead of the creation leaves no entry at
/// `second`, and a later one leaves the file there with the bytes written before it. No return gives the file
/// its final name, which is [`concluded`]'s to give behind the case's verdict. The call returns, `Ok` or `Err`,
/// with no row's command and no held read outstanding. PAGE: `pages` is the handle of `disk`'s statistics
/// page, and a page request can still stand with the driver at the return, left by a reading that did not
/// return, came out of sequence or found the device lost, and kept until an accepted detach, as for [`run`].
///
/// It returns the samples file, open, so the case's last act tells it from any other file.
///
/// # Errors
///
/// What [`durable`], [`Shape::of`] and [`Arm::fits`] refuse, each ahead of the file's creation, a samples file
/// that is not created, what [`run`] refuses, and a samples file that is not synced.
///
/// # Safety
///
/// No command is outstanding on `disk`, and when `disk` may read or write a command's memory behind the submit
/// call, as a controller's DMA does, the caller aborts the process on an unwind out of this call, before any
/// buffer of `arena` is acquired and before the arena is released, as for [`run`].
unsafe fn timed<D: Disk>(
    (disk, pages): (&mut D, &StatisticsHandle),
    arena: &BufferArena<TestPlatform>,
    (plan, tape, commit, arm): (&Plan, &Tape, &str, Arm),
    rows: Vec<Stamp>,
    second: &Path,
    clock: &impl Fn() -> u64,
) -> Result<std::fs::File, String> {
    durable(disk.attach_facts())?;
    let shape = Shape::of(plan, tape, disk.geometry())?;
    arm.fits(&shape, disk.geometry().queue_depth)?;
    let file = created(second);
    let file = file.map_err(|error| format!("the samples file is not created: {error}"))?;
    let mut out = Settled(std::io::BufWriter::new(file));
    let inputs = (plan, tape, commit, arm);
    // SAFETY: `shape` is of this disk's geometry, and the rest is the caller's promise for this call.
    unsafe { run((disk, pages), arena, shape, inputs, rows, clock, &mut out) }?;
    // The run's last flush settled every byte and the file's length; this sync also settles the metadata a sync
    // of the data may leave, once, behind the last timed part.
    let unsynced = |error: std::io::Error| format!("the samples file is not synced: {error}");
    let file = (out.0.into_inner()).map_err(|error| unsynced(error.into_error()))?;
    file.sync_all().map_err(unsynced)?;
    Ok(file)
}

/// What the case reads, checks and reserves ahead of the attach, apart from the samples path: the plan, the tape
/// the plan runs, the commands it asks the driver to hold, [`queue`] of the plan's concurrency, and the rows'
/// storage of [`part_rows`] for that tape, plan and queue. `plan` and `tape` load the two texts, as [`loaded`]
/// does, the tape's by the bound it is handed: [`tape_bytes`] of the plan's population. The plan's text is
/// loaded, read and judged ahead of the tape's load, so a plan out of form is refused
/// whatever stands at the tape's path, and each text is dropped where its reading ends, the tape's ahead of the
/// reservation of the rows' storage. READS-ONLY: for an `arm` that writes nothing the tape is the one
/// [`Tape::without_writes`] leaves, and the rows' storage is reserved for its open section. The cut drops rows
/// ahead of [`Shape::of`], which holds each row to the plan's classes, so the open section is held to them here,
/// whole and ahead of the cut.
///
/// # Errors
///
/// In this order: a plan's text that `plan` does not load and what [`Plan::read`] refuses of it, a population
/// that gives the tape's file no bound, a tape's text
/// that `tape` does not load and what [`Tape::of`] refuses of it, a `commit` that is not 40 lowercase
/// hexadecimal digits, a plan that sets `raw_flush`, so a flushed plan attaches no volume, in an arm that writes
/// nothing a tape whose open section holds a row of no class of the plan, and no memory for the rows.
fn admitted(
    plan: impl FnOnce() -> Result<String, String>,
    tape: impl FnOnce(u64) -> Result<String, String>,
    commit: &str,
    arm: Arm,
) -> Result<(Plan, Tape, u32, Vec<Stamp>), String> {
    // Each text lives to the end of its statement: the plan's is read and dropped ahead of the tape's load, and
    // the tape's ahead of the reservation below.
    let plan = Plan::read(&plan()?)?;
    let tape = Tape::of(&tape(tape_bytes(plan.population_objects)?)?, &plan)?;
    if !hexadecimal(commit, 40) {
        return Err("KESTRIKE_RAW_COMMIT is not 40 lowercase hexadecimal digits".to_owned());
    }
    if plan.raw_flush {
        return Err("the plan sets raw_flush, and the driver holds no flush command".to_owned());
    }
    let tape = match arm.reads_only {
        true if tape
            .open
            .iter()
            .any(|row| row.class >= plan.object_bytes.len()) =>
        {
            return Err(UNCLASSED.to_owned());
        }
        true => tape.without_writes(plan.population_objects),
        false => tape,
    };
    let depth = queue(plan.concurrency);
    let rows = reserved(part_rows(tape.open.len(), plan.saturation_s, depth))?;
    Ok((plan, tape, depth, rows))
}

/// Loads the text of the regular file at `path`, which the environment value `name` names and which holds
/// `limit` bytes at the most: [`PLAN_BYTES`] for a plan's file, and for a tape's file what [`tape_bytes`]
/// states from its plan.
///
/// The open waits for no writer and takes no controlling terminal, and the opened file is judged ahead of any
/// read: a FIFO, a directory or a device at the path is refused by its type, and a file that reports more
/// bytes than the bound by its length, with none of its bytes read or held. Of a file inside the bound the
/// loader reads one byte more than the bound at the most, so a file that yields more bytes than it reports,
/// one that grows under the read among them, costs that memory and no more, and none of its bytes reaches a
/// reader or a digest. A file inside its bound is read whole and digested whole, so a tape that is refused
/// behind its load costs the memory of its length.
///
/// # Errors
///
/// Each with `name`: the error of the open, of the opened file's metadata or of the read; an opened file that
/// is no regular file; a file of more bytes than the bound, by the length it reports or by the bytes it
/// yields; a length whose bytes find no memory; and bytes that are no UTF-8 text.
fn loaded(name: &str, path: &Path, limit: u64) -> Result<String, String> {
    use std::io::Read as _;
    let failed = |error: std::io::Error| format!("{name}: {error}");
    let longer =
        || format!("{name}: the file holds more than the {limit} bytes its text is read to");
    // `O_NONBLOCK` opens a FIFO with no writer at once, and `O_NOCTTY` keeps a terminal from becoming the
    // process's controlling one. A read of a regular file is the same under both.
    let mut options = std::fs::OpenOptions::new();
    let flags = libc::O_NONBLOCK | libc::O_NOCTTY;
    let file = options.read(true).custom_flags(flags).open(path);
    let file = file.map_err(failed)?;
    let opened = file.metadata().map_err(failed)?;
    if !opened.is_file() {
        return Err(format!("{name}: the opened file is no regular file"));
    }
    if opened.len() > limit {
        return Err(longer());
    }
    let mut bytes = Vec::new();
    let room = usize::try_from(opened.len()).ok();
    let room = room.and_then(|length| bytes.try_reserve_exact(length).ok());
    room.ok_or_else(|| format!("{name}: no memory for the file's bytes"))?;
    let read = file.take(limit.saturating_add(1)).read_to_end(&mut bytes);
    if read.map_err(failed)? as u64 > limit {
        return Err(longer());
    }
    String::from_utf8(bytes).map_err(|_| format!("{name}: the file's bytes are no UTF-8 text"))
}

/// The case's end behind its run: the controller's stop and the attach's teardown, through the driver's own
/// stop path within `patience`. That path starts the controller's disable and proves it from the
/// controller's registers before it records the stop in `registration`, unregisters the arena and detaches.
/// Where the disable stays unproven behind the patience, it parks the calling thread for good behind its
/// notice on standard error: the call neither returns nor unwinds, so no code behind it hands the arena back
/// or ends the process while the device may still hold a command, a page command that a reading left
/// unanswered among them.
///
/// Behind the proven disable the path runs its unregistration and its detach under a watchdog of its own, of
/// thirty seconds, and hands that watchdog back armed. The end takes the watchdog's final checkpoint behind
/// the detach and then drops it. A teardown that outlived that deadline, with its detach accepted or with a
/// step refused, therefore parks the calling thread as well: the checkpoint decides the expiry where the
/// watchdog's worker has not, the worker parks behind its own notice, `kestrike: the teardown
/// watchdog expired; custody stays held until the host is contained`, which it attempts again one minute
/// behind the return of each attempt, and
/// the drop waits on that worker for
/// good. The disable is proven at that park, and what the teardown undid ahead of it stays undone. The
/// deadline covers the work up to the detach and nothing behind it.
///
/// # Errors
///
/// The stop's record that the registration refused, the watchdog's start that the system refused, and,
/// inside the deadline, the unregistration or the detach that failed, each in that path's words and each
/// behind the proven disable. The controller then stays attached, disabled.
fn stopped<N: Native>(
    disk: SpdkDisk<'_, N>,
    registration: ArenaRegistration<'_>,
    patience: Duration,
) -> Result<(), String> {
    let watchdog = connect::stop(disk, registration, patience)?;
    let _ = watchdog.disarm();
    drop(watchdog);
    Ok(())
}

/// The volume's raw part of the ceiling run: after one prefill of the span, the tape's open section and the four
/// rate parts run against the driver alone, and the samples file holds a row for each object and, around each
/// part, the two readings of the statistics page that PAGE states. The case checks the
/// samples path and the file's second name, paths with no entry below directories no other user owns or can
/// write, reads the run's arm, as [`Arm::read`] does, and its inputs, and reserves the rows' storage, as
/// [`admitted`] does, before it attaches the volume. It
/// refuses a volume without durable completions and a plan the driver cannot run, and behind the last of these
/// refusals it creates the samples file under its second name, ahead of the prefill. The file takes its final
/// name as the case's last act, behind the stop, the teardown and the case's last line, as [`concluded`] gives
/// it: the file appears at the samples path only behind a verdict that passed, and a run that failed ahead of
/// that act leaves no entry there. The case's exit status is still the verdict: a case that fails or is stopped
/// while it settles the name can leave the file at the path. A panic while a command may be outstanding aborts
/// the process, so no code of the case hands a buffer to its next taker or releases the arena while the device
/// may still read or write it. The abort is no proof that the controller stopped: on a host that runs the driver
/// without an IOMMU the device may still write into memory the ended process gave back, and what follows an
/// abort there is the measuring cell's to order. The case ends through the driver's own stop path, as
/// [`stopped`] states it. A controller whose disable stays unproven inside the cases' patience parks the
/// case's thread there, behind the driver's notice on standard error, `kestrike: the controller's stop stayed
/// unproven; custody stays held until the host is contained`: the controller stays attached and the arena
/// registered, a page command that a reading left unanswered stays the driver's, and the case neither passes
/// nor fails while its process lives. The park is no proof that the controller stopped either: the process
/// keeps its memory only while it lives, and what follows a park, as what follows an abort, is the measuring
/// cell's to order. A teardown that outlives the stop path's own deadline parks the thread as well, behind
/// a proven disable, as [`stopped`] states it. A refusal behind the attach returns with no row's command
/// and no held read
/// outstanding, and the case stops the controller and tears the attach down before it fails with the refusal's
/// sentence.
#[test]
#[ignore = "needs a cell: root, the owner host's io2 volume, which the prefill overwrites, bound by kestrike-bind and named by KESTRIKE_MAPPINGS, and the KESTRIKE_RAW_* values of the module's text"]
fn the_raw_volume_is_timed() {
    let var = |name: &str| {
        std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the module's text"))
    };
    let samples = var("KESTRIKE_RAW_SAMPLES");
    let samples = Path::new(&samples);
    let second = placed(samples).unwrap_or_else(|reason| panic!("{reason}"));
    let arm = Arm::read(|name| std::env::var_os(name));
    let arm = arm.unwrap_or_else(|reason| panic!("{reason}"));
    let commit = var("KESTRIKE_RAW_COMMIT");
    let (plan, tape) = (var("KESTRIKE_RAW_PLAN"), var("KESTRIKE_RAW_TAPE"));
    // The tape's file is opened only behind a plan that reads, and each text is dropped inside the call, ahead
    // of the reservation of the rows' storage and of the attach.
    let inputs = admitted(
        || loaded("KESTRIKE_RAW_PLAN", Path::new(&plan), PLAN_BYTES),
        |bound| loaded("KESTRIKE_RAW_TAPE", Path::new(&tape), bound),
        &commit,
        arm,
    );
    let (plan, tape, depth, rows) = inputs.unwrap_or_else(|reason| panic!("{reason}"));
    let (lock, env) = bound();
    let arena = arena(TestPlatform::linux(), depth);
    let config = SpdkConfig {
        queue_depth: depth,
        ..CONFIG
    };
    let (registration, mut disk) = start_with(&lock, &env, &arena, config);
    let guard = AbortOnUnwind;
    let start = Instant::now();
    let clock = || start.elapsed().as_micros() as u64;
    let inputs = (&plan, &tape, commit.as_str(), arm);
    let pages = disk.statistics();
    // SAFETY: the attach's own commands ended before it returned, and nothing else submits through `disk`.
    // `guard` aborts the process on an unwind out of the call, before any code of the case acquires a buffer of
    // the arena again or releases the arena.
    let ended = unsafe { timed((&mut disk, &pages), &arena, inputs, rows, &second, &clock) };
    drop(guard);
    // The call returned with no row's command and no held read outstanding, so a refusal reaches the stop and
    // the teardown as a whole run does; a page request that a reading left with the driver, one that did not
    // return, came out of sequence or found the device lost, holds no buffer of the arena, and the driver
    // keeps it over the stop until the teardown's detach is accepted. The refusal's sentence is written
    // first, since a stop that stays unproven or a teardown that outlives its deadline parks the thread, and
    // a step that returns its failure panics, ahead of the report below, and
    // written without a panic of its own: a standard error that takes no write keeps neither the stop nor the
    // teardown from running.
    if let Err(reason) = &ended {
        let _ = writeln!(std::io::stderr(), "the raw volume case ends: {reason}");
    }
    stopped(disk, registration, PATIENCE).unwrap_or_else(|reason| panic!("{reason}"));
    // The verdict: the run ended whole, the stop and the teardown passed, and the case's last line is written.
    // The file takes its final name behind all of them, and a refusal of that step fails the case as well.
    let passed = ended.inspect(|_| eprintln!("observe: raw-volume samples written"));
    concluded(passed, &second, samples).unwrap_or_else(|reason| panic!("{reason}"));
}

#[path = "raw_volume_tests.rs"]
mod tests;
