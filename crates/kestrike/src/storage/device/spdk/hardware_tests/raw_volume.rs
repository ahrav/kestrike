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
//!   ahead of the range's first command, and ends the case on a range that ends behind the span.
//! - SPAN: a row's `start_us` is the clock read at the submit of its first command, and its `end_us` the clock read
//!   behind the pick that returned its last completion. A row the queue cannot take whole waits and keeps its
//!   intended send. The buffers are reserved and touched before a part starts, and a part runs inside that memory
//!   and the rows' storage. A part ends the case when a minute passes with a command outstanding and no
//!   completion, and when a row ends more than 2^32 - 1 microseconds behind its start, the longest span its
//!   stamp holds, at the pick that returned its last completion.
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
//!
//! The samples file opens with one header line, which repeats the tape header's kind, seed and workload digest,
//! names the commit under `built_from` and states under `facts` the device's block, the longest command, the
//! commands of the longest object, `plan_sha256`, the SHA-256 of the plan file's bytes as the case read them, so
//! a reader that prints the plan of the workload again can tell whether the case ran by it, and as its last
//! member `tape_sha256`, the SHA-256 of the tape file's bytes as the case read them, whole, ahead of the cut at
//! `steady_s`. A key sets the device offset of its read and no row of the samples file carries the key, so the
//! plan's digest binds the span and the sizes, and the tape's binds the keys: a reader that builds the tape of the
//! workload and the header's seed again can tell whether the case read those keys. The parts `open`, `read-1`,
//! `read`, `write-1` and `write` follow, each
//! opened by `{"part":NAME,"depth":D,"begin_us":N}` and closed by `{"part":NAME,"end_us":N}` around its rows
//! `[intended_us,start_us,end_us,op,class,outcome]`. `open` holds the tape's open section for `steady_s` in the
//! tape's order, a key of the population as a read and a key above it as a write. A rate part holds its depth in
//! flight for `saturation_s`, reads over the saturation section's keys and writes over the load section's, and
//! holds its rows in the order they started, each intended at its start. It starts an object only on a turn
//! whose first clock read stands below `saturation_s` from its begin, a row's `start_us` being a later read of
//! that turn, and its `end_us` is read behind the end of the last object in flight, so the depth holds over the
//! first `saturation_s` of the part alone. The header and each part's lines are handed to the file and synced to
//! its device before the next part begins, so no part is timed while the samples file's own bytes are written
//! back.

use std::fmt::Write as _;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use sha2::{Digest, Sha256};

use super::{AbortOnUnwind, CONFIG, TestPlatform, bound, start_with, stop, teardown};
use crate::bind::private_state_dir;
use crate::storage::seeded::SplitMix64;
use crate::storage::{
    Buffer, BufferArena, BufferConfig, Classification, CommandToken, Completion, CompletionSink,
    DeviceGeometry, DeviceRange, Disk, EngineBudget, HugepageSize, NodeMask, PoolKind, PoolSpec,
    SpdkConfig, completion_is_durable,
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
/// split in four, which takes the io2 workload's longest object, 241,059 bytes with its metadata, at any transfer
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
/// What the samples file's second name adds to its final name. The file stands under the second name while the
/// case runs, and takes the final name once the case passed.
const PENDING: &str = ".pending";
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
    /// The prefilled bytes from the device's start, which every range lies in.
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
            return Err(
                "the tape holds an empty section or a row of no class of the plan".to_owned(),
            );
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
    /// The clock at the last completion, or at the submit that ended an idle queue.
    heard_us: u64,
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
    /// device. No command is outstanding on `disk` at the call, and no other code submits through `disk` until
    /// every command of the rig ended, by a picked completion or a proven stop: the rig's tokens would repeat
    /// another's. When `disk` may read or write a command's memory behind the submit call, as a controller's DMA
    /// does and as a simulated device does that runs a command at a later step, the caller keeps that memory
    /// the command's until its completion is picked or a stop is proven. It drops the rig only once a method
    /// returned with no command outstanding, as [`prefill`](Self::prefill), [`open`](Self::open) and
    /// [`closed`](Self::closed) return and [`start`](Self::start) does not, and it aborts the process on an
    /// unwind out of any method of the rig, before any buffer of `arena` is acquired and before the arena is
    /// released. A dropped rig hands its buffers back to the arena, and an unwind drops the rig with its
    /// commands outstanding, in the frame that holds it and ahead of the caller's abort: until that abort no
    /// code may acquire a buffer, since a command still outstanding would read or write memory the buffer's next
    /// taker holds.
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
    /// When a command is outstanding: its completion names a row of the storage.
    fn renew(&mut self) {
        assert!(
            self.live == 0,
            "a part begins while a command of an earlier row is outstanding"
        );
        self.rows.clear();
    }

    /// Submits the commands of the range of `len` bytes at `start` together and opens its row. The clock is read
    /// at the first submit. The caller found the rows' storage not [`full`](Self::full).
    ///
    /// # Panics
    ///
    /// Ahead of the clock's read and of the first command: when `len` is no positive multiple of the device's
    /// block, when the range takes more commands than the 255 a row counts, when `class` is above the 255 a row
    /// names, when the range ends behind the shape's span, which the prefill wrote and above which the volume
    /// holds blocks a run must not write, and when the queue has no [`room`](Self::room) for the range. Behind
    /// them: when a command is outside the driver's form or the driver refuses a command it has a free entry for.
    fn submit(
        &mut self,
        write: bool,
        class: usize,
        start: u64,
        len: u32,
        clock: &impl Fn() -> u64,
    ) {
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
        let (row, slots) = (self.rows.len() as u64, self.buffers.len() as u64);
        let start_us = clock();
        for at in (0..len).step_by(transfer as usize) {
            let bytes = (len - at).min(transfer);
            let Some(slot) = self.free.pop() else {
                unreachable!("the queue had room for each command of the range")
            };
            let range = DeviceRange::new(start + u64::from(at), bytes);
            let memory = self.buffers[slot as usize].range(bytes);
            let (Ok(range), Ok(memory)) = (range, memory) else {
                panic!("a command of {bytes} bytes at {start} is outside the driver's form")
            };
            let token = CommandToken::from_raw(row * slots + u64::from(slot));
            // SAFETY: `slot` left the free list above and returns to it only once this command's completion is
            // picked, so its buffer is this command's alone until then and no reference to the buffer's bytes
            // lives. The range and the memory hold `bytes` bytes, a multiple of the device's block: `len` is one
            // by the check at this method's top, and every chunk is cut at the transfer, a multiple of the unit
            // the block divides, by the shape `Rig::new`'s caller vouched for. The token names the row and the
            // slot, which no other outstanding command of the rig holds, and by `Rig::new`'s contract the driver
            // holds no command of other code. The buffer stays mapped and unread until the completion is picked:
            // the rig holds it, and where the driver may reach the memory behind this call, `Rig::new`'s caller
            // drops the rig only with no command outstanding and aborts the process on an unwind out of this
            // method, before any buffer of the arena is acquired again.
            let taken = unsafe {
                match write {
                    true => self.disk.submit_write(token, range, memory),
                    false => self.disk.submit_read(token, range, memory),
                }
            };
            if let Err(refusal) = taken {
                panic!("the driver refused a command it had a free entry for: {refusal:?}");
            }
            self.lens[slot as usize] = bytes;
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
    }

    /// Submits one object, a read at its key's start or a write at the next free start, or returns `false` with
    /// nothing submitted and the next free start unmoved while the queue has no [`room`](Self::room) for it. The
    /// caller found the rows' storage not [`full`](Self::full).
    fn start(&mut self, request: Request, write: bool, clock: &impl Fn() -> u64) -> bool {
        let len = self.shape.lengths[request.class];
        if !self.room(len) {
            return false;
        }
        let start = match write {
            true => write_start(&mut self.write_at, len, self.shape.span),
            false => read_start(request.key, len, self.shape.span),
        };
        self.submit(write, request.class, start, len, clock);
        true
    }

    /// Picks completions once. The clock is read behind a pick that returned a completion, and that reading ends
    /// each row whose last command the pick returned.
    ///
    /// # Panics
    ///
    /// When `now_us` stands [`PATIENCE_US`] behind the last completion with a command outstanding, and when a
    /// row ends more microseconds behind its start than its stamp's `u32` holds, so no row is written with an
    /// earlier end than the clock read behind its last completion.
    fn poll(&mut self, now_us: u64, clock: &impl Fn() -> u64) {
        self.done.clear();
        let room = self.done.capacity();
        self.disk
            .pick_completions(&mut CompletionSink::new(&mut self.done, room));
        if self.done.is_empty() {
            let waited_us = now_us.saturating_sub(self.heard_us);
            assert!(
                self.live == 0 || waited_us < PATIENCE_US,
                "a minute passed with a command outstanding and no completion"
            );
            return;
        }
        let end_us = clock();
        let slots = self.buffers.len() as u64;
        for completion in &self.done {
            let token = completion.token.raw();
            let (row, slot) = ((token / slots) as usize, (token % slots) as usize);
            self.free.push(slot as u32);
            let stamp = &mut self.rows[row];
            stamp.failed |= completion.status.classify(self.lens[slot]) != Classification::Success;
            stamp.left -= 1;
            if stamp.left == 0 {
                let Ok(span_us) = u32::try_from(end_us - stamp.start_us) else {
                    panic!("a row lasted longer than the microseconds its stamp holds")
                };
                stamp.span_us = span_us;
                self.live -= 1;
            }
        }
        self.heard_us = end_us;
    }
}

impl<D: Disk> Rig<'_, '_, D> {
    /// Writes the span once, untimed: a queue of longest commands at a time, each queue picked whole.
    ///
    /// # Errors
    ///
    /// A write that completes with another status than success.
    fn prefill(&mut self, clock: &impl Fn() -> u64) -> Result<(), String> {
        let (span, transfer) = (self.shape.span, u64::from(self.shape.transfer));
        let mut at = 0;
        while at < span {
            self.renew();
            while at < span && !self.full() && self.room((span - at).min(transfer) as u32) {
                let len = (span - at).min(transfer) as u32;
                self.submit(true, 0, at, len, clock);
                at += u64::from(len);
            }
            while self.live > 0 {
                self.poll(clock(), clock);
            }
            if self.rows.iter().any(|row| row.failed) {
                return Err(format!("a write of the prefill failed below byte {at}"));
            }
        }
        Ok(())
    }

    /// Runs the open part: row `i` of `rows` is submitted at the first turn at or behind its intended send, the
    /// part's begin plus its offset, on which the queue has room for it, a key below `population` as a read and
    /// any other as a write. Returns the part's begin and end, with the rows in `self.rows` in the tape's order.
    ///
    /// # Panics
    ///
    /// When the rows' storage holds fewer rows than `rows`, before the part's begin: a row without room in the
    /// storage would never start. And as [`renew`](Self::renew).
    fn open(&mut self, population: u64, rows: &[Request], clock: &impl Fn() -> u64) -> (u64, u64) {
        assert!(
            rows.len() <= self.limit,
            "the rows' storage holds fewer rows than the open section"
        );
        self.renew();
        let begin_us = clock();
        let mut next = 0;
        while next < rows.len() || self.live > 0 {
            let now_us = clock();
            while next < rows.len() && begin_us + rows[next].offset_us <= now_us {
                if !self.start(rows[next], rows[next].key >= population, clock) {
                    break;
                }
                next += 1;
            }
            self.poll(now_us, clock);
        }
        (begin_us, clock())
    }

    /// Runs a rate part: `depth` objects stay in flight for `duration_us`, each started as one before it ends,
    /// over the keys of `section`, which holds a row, in order and from its first key again behind its last.
    /// Returns the part's begin and end, with the rows in `self.rows` in the order they started. A part that
    /// fills the rows' storage starts no further object and returns once its last object ended, with the storage
    /// [`full`](Self::full).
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
        clock: &impl Fn() -> u64,
    ) -> (u64, u64) {
        self.renew();
        let begin_us = clock();
        loop {
            let now_us = clock();
            let running = now_us - begin_us < duration_us && !self.full();
            if !running && self.live == 0 {
                break;
            }
            while running && self.live < depth && !self.full() {
                let request = section[self.rows.len() % section.len()];
                if !self.start(request, write, clock) {
                    break;
                }
            }
            self.poll(now_us, clock);
        }
        (begin_us, clock())
    }
}

/// Writes one part: its opening line, one row for each stamp and its closing line, and flushes `out` behind them. A
/// row of the open part is intended at the part's begin plus its tape row's offset, a row of a rate part at its
/// start.
fn part(
    out: &mut impl Write,
    (name, depth): (&str, u64),
    (begin_us, end_us): (u64, u64),
    rows: &[Stamp],
    open: Option<&[Request]>,
) -> std::io::Result<()> {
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
    out.flush()
}

/// Prefills the span, runs the five parts in the file's order and writes the samples file to `out`, each part's
/// rows behind the part. `out` is flushed behind the header and behind each part, ahead of the next part's begin.
/// The parts' rows stand in `rows`, the storage [`reserved`] made. The call returns, `Ok` or `Err`, with no
/// command outstanding: the prefill and each part end with their last completion picked, and every refusal
/// stands between them.
///
/// # Errors
///
/// What [`Rig::new`] refuses, a rows' storage that holds fewer rows than the tape's open section, ahead of the
/// prefill's first write, what the prefill refuses, a rate part that filled the storage of its rows, and a failed
/// write to `out`.
///
/// # Safety
///
/// As for [`Rig::new`], whose rig lives inside this call: `shape` is [`Shape::of`] the plan, the tape and the
/// geometry of `disk`, no command is outstanding on `disk`, and when `disk` may read or write a command's memory
/// behind the submit call, as a controller's DMA does, the caller aborts the process on an unwind out of this
/// call, before any buffer of `arena` is acquired and before the arena is released. The unwind drops the rig on
/// its way, which hands the buffers of the commands outstanding back to the arena ahead of that abort.
unsafe fn run<D: Disk>(
    disk: &mut D,
    arena: &BufferArena<TestPlatform>,
    shape: Shape,
    (plan, tape, commit): (&Plan, &Tape, &str),
    rows: Vec<Stamp>,
    clock: &impl Fn() -> u64,
    out: &mut impl Write,
) -> Result<(), String> {
    let header = format!(
        "{{\"raw\":\"volume\",{},\"built_from\":\"{commit}\",\"facts\":{{\"sector_bytes\":{},\"transfer_bytes\":{},\"large_commands\":{},\"plan_sha256\":\"{}\",\"tape_sha256\":\"{}\"}}}}",
        tape.members, shape.sector, shape.transfer, shape.large_commands, plan.sha256, tape.sha256
    );
    // SAFETY: the caller's promise for this call is the rig's. The rig is dropped where the call returns, behind
    // the prefill's or a part's last completion, and on an unwind, ahead of the abort the caller promised.
    let mut rig = unsafe { Rig::new(disk, arena, shape, rows) }?;
    if tape.open.len() > rig.limit {
        return Err(format!(
            "the rows' storage holds {} rows, fewer than the tape's open section",
            rig.limit
        ));
    }
    rig.prefill(clock)?;
    let unwritten = |error: std::io::Error| format!("the samples file is not written: {error}");
    let headed = writeln!(out, "{header}").and_then(|()| out.flush());
    headed.map_err(unwritten)?;
    let steady = rig.open(plan.population_objects, &tape.open, clock);
    part(out, ("open", 0), steady, &rig.rows, Some(&tape.open)).map_err(unwritten)?;
    let duration_us = plan.saturation_s.saturating_mul(1_000_000);
    for (name, section, write, depth) in [
        ("read-1", &tape.saturation, false, 1),
        ("read", &tape.saturation, false, plan.concurrency),
        ("write-1", &tape.load, true, 1),
        ("write", &tape.load, true, plan.concurrency),
    ] {
        let span = rig.closed(section, write, depth as usize, duration_us, clock);
        if rig.full() {
            return Err(format!(
                "the part {name} filled the storage of its {} rows",
                rig.limit
            ));
        }
        part(out, (name, depth), span, &rig.rows, None).map_err(unwritten)?;
    }
    Ok(())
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
/// [`std::fs::remove_file`] does. The final name stands from the link on, while those two steps can still
/// fail: where one does, the final name is removed again and the directory synced once more, and the refusal
/// says whether both were done. A case that is stopped behind the link leaves the file at `samples`.
///
/// # Errors
///
/// A directory that is not opened and a link that is not made, each with no entry made at `samples`. A
/// removal or a sync that fails behind the link, with what became of the final name: removed again with the
/// directory synced, or possibly still there, with the error of the step that did not take it back.
fn named(
    second: &Path,
    samples: &Path,
    removed: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let unnamed =
        |error: std::io::Error| format!("the samples file does not take its final name: {error}");
    let directory = std::fs::File::open(samples.parent().unwrap_or(samples)).map_err(unnamed)?;
    std::fs::hard_link(second, samples).map_err(unnamed)?;
    let settled = removed(second).and_then(|()| directory.sync_all());
    let Err(error) = settled else {
        return Ok(());
    };
    // The link stands and a step behind it failed: the name is taken back, and the refusal says whether it was.
    let undone = removed(samples).and_then(|()| directory.sync_all());
    Err(match undone {
        Ok(()) => format!(
            "the samples file's final name is not settled: {error}; the name is removed again and its \
             directory synced"
        ),
        Err(kept) => format!(
            "the samples file's final name is not settled: {error}; the name may still stand, since its \
             removal is not settled either: {kept}"
        ),
    })
}

/// The case's last act. Where `passed`, the case's verdict behind every check of it, is `Ok`, the samples
/// file at `second` takes its final name `samples`, as [`named`] gives it. Where the verdict is a refusal,
/// nothing is touched: the file keeps its second name and no entry is made at `samples`.
///
/// # Errors
///
/// The verdict's refusal, and what [`named`] refuses.
fn concluded(passed: Result<(), String>, second: &Path, samples: &Path) -> Result<(), String> {
    passed?;
    named(second, samples, |entry| std::fs::remove_file(entry))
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
/// of that data.
///
/// # Errors
///
/// A driver that captured no facts of the volume, and the first condition of that check the facts fail.
fn durable(disk: &impl Disk) -> Result<(), String> {
    let facts = disk.attach_facts();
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
/// behind the last of these refusals, and prefills the span, runs the five parts and writes the file. A refusal
/// ahead of the creation leaves no entry at `second`, and a later one leaves the file there with the bytes
/// written before it. No return gives the file its final name, which is [`concluded`]'s to give behind the
/// case's verdict. The call returns, `Ok` or `Err`, with no command outstanding.
///
/// # Errors
///
/// What [`durable`] and [`Shape::of`] refuse, a samples file that is not created, what [`run`] refuses, and a
/// samples file that is not synced.
///
/// # Safety
///
/// No command is outstanding on `disk`, and when `disk` may read or write a command's memory behind the submit
/// call, as a controller's DMA does, the caller aborts the process on an unwind out of this call, before any
/// buffer of `arena` is acquired and before the arena is released, as for [`run`].
unsafe fn timed<D: Disk>(
    disk: &mut D,
    arena: &BufferArena<TestPlatform>,
    (plan, tape, commit): (&Plan, &Tape, &str),
    rows: Vec<Stamp>,
    second: &Path,
    clock: &impl Fn() -> u64,
) -> Result<(), String> {
    durable(disk)?;
    let shape = Shape::of(plan, tape, disk.geometry())?;
    let file = created(second);
    let file = file.map_err(|error| format!("the samples file is not created: {error}"))?;
    let mut out = Settled(std::io::BufWriter::new(file));
    let inputs = (plan, tape, commit);
    // SAFETY: `shape` is of this disk's geometry, and the rest is the caller's promise for this call.
    unsafe { run(disk, arena, shape, inputs, rows, clock, &mut out) }?;
    // The run's last flush settled every byte and the file's length; this sync also settles the metadata a sync
    // of the data may leave, once, behind the last timed part.
    let synced = out.0.get_ref().sync_all();
    synced.map_err(|error| format!("the samples file is not synced: {error}"))
}

/// What the case reads, checks and reserves ahead of the attach, apart from the samples path: the plan, the tape
/// the plan runs, the commands it asks the driver to hold, [`queue`] of the plan's concurrency, and the rows'
/// storage of [`part_rows`] for that tape, plan and queue. `plan` and `tape` load the two texts, as [`loaded`]
/// does. The plan's text is loaded, read and judged ahead of the tape's load, so a plan out of form is refused
/// whatever stands at the tape's path, and each text is dropped where its reading ends, the tape's ahead of the
/// reservation of the rows' storage.
///
/// # Errors
///
/// In this order: a plan's text that `plan` does not load and what [`Plan::read`] refuses of it, a tape's text
/// that `tape` does not load and what [`Tape::of`] refuses of it, a `commit` that is not 40 lowercase
/// hexadecimal digits, a plan that sets `raw_flush`, so a flushed plan attaches no volume, and no memory for
/// the rows.
fn admitted(
    plan: impl FnOnce() -> Result<String, String>,
    tape: impl FnOnce() -> Result<String, String>,
    commit: &str,
) -> Result<(Plan, Tape, u32, Vec<Stamp>), String> {
    // Each text lives to the end of its statement: the plan's is read and dropped ahead of the tape's load, and
    // the tape's ahead of the reservation below.
    let plan = Plan::read(&plan()?)?;
    let tape = Tape::of(&tape()?, &plan)?;
    if !hexadecimal(commit, 40) {
        return Err("KESTRIKE_RAW_COMMIT is not 40 lowercase hexadecimal digits".to_owned());
    }
    if plan.raw_flush {
        return Err("the plan sets raw_flush, and the driver holds no flush command".to_owned());
    }
    let depth = queue(plan.concurrency);
    let rows = reserved(part_rows(tape.open.len(), plan.saturation_s, depth))?;
    Ok((plan, tape, depth, rows))
}

/// Loads the text of the regular file at `path`, which the environment value `name` names: a tape's file whole
/// where `whole` is set, and else a plan's file of 16,384 bytes at the most, above the longest text a plan's
/// form writes, fewer than 11,000 bytes for eight lines of which two hold 255 numbers of 20 digits.
///
/// The open waits for no writer and takes no controlling terminal, and the opened file is judged ahead of any
/// read: a FIFO, a directory or a device at the path is refused by its type. Of a plan's file the loader reads
/// one byte more than the bound at the most, so a longer file, one that grows under the read among them, costs
/// that memory and no more, and none of its bytes reaches [`Plan::read`] or a digest. A tape's file has no bound
/// of its own: a tape is as long as the sections of its workload, and the case reads it whole and digests it
/// whole, so a tape that is refused costs the memory of its length.
///
/// # Errors
///
/// Each with `name`: the error of the open, of the opened file's metadata or of the read; an opened file that
/// is no regular file; a plan's file of more bytes than the bound, by the length it reports or by the bytes it
/// yields; a length whose bytes find no memory; and bytes that are no UTF-8 text.
fn loaded(name: &str, path: &Path, whole: bool) -> Result<String, String> {
    use std::io::Read as _;
    const PLAN_BYTES: u64 = 16 << 10;
    let limit = if whole { u64::MAX } else { PLAN_BYTES };
    let failed = |error: std::io::Error| format!("{name}: {error}");
    let longer =
        || format!("{name}: the file holds more than the {limit} bytes a plan's text is read to");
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

/// The volume's raw part of the ceiling run: after one prefill of the span, the tape's open section and the four
/// rate parts run against the driver alone, and the samples file holds a row for each object. The case checks the
/// samples path and the file's second name, paths with no entry below directories no other user owns or can
/// write, reads its inputs and reserves the rows' storage, as [`admitted`] does, before it attaches the volume. It
/// refuses a volume without durable completions and a plan the driver cannot run, and behind the last of these
/// refusals it creates the samples file under its second name, ahead of the prefill. The file takes its final
/// name as the case's last act, behind the stop, the teardown and the case's last line, as [`concluded`] gives
/// it: the file appears at the samples path only behind a verdict that passed, and a run that failed ahead of
/// that act leaves no entry there. The case's exit status is still the verdict: a case that fails or is stopped
/// while it settles the name can leave the file at the path. A panic while a command may be outstanding aborts
/// the process, so no code of the case hands a buffer to its next taker or releases the arena while the device
/// may still read or write it. The abort is no proof that the controller stopped: on a host that runs the driver
/// without an IOMMU the device may still write into memory the ended process gave back, and what follows an
/// abort there is the measuring cell's to order. A refusal behind the attach returns with no command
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
    let commit = var("KESTRIKE_RAW_COMMIT");
    let (plan, tape) = (var("KESTRIKE_RAW_PLAN"), var("KESTRIKE_RAW_TAPE"));
    // The tape's file is opened only behind a plan that reads, and each text is dropped inside the call, ahead
    // of the reservation of the rows' storage and of the attach.
    let inputs = admitted(
        || loaded("KESTRIKE_RAW_PLAN", Path::new(&plan), false),
        || loaded("KESTRIKE_RAW_TAPE", Path::new(&tape), true),
        &commit,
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
    let inputs = (&plan, &tape, commit.as_str());
    // SAFETY: the attach's own commands ended before it returned, and nothing else submits through `disk`.
    // `guard` aborts the process on an unwind out of the call, before any code of the case acquires a buffer of
    // the arena again or releases the arena.
    let ended = unsafe { timed(&mut disk, &arena, inputs, rows, &second, &clock) };
    drop(guard);
    // The call returned with no command outstanding, so a refusal reaches the stop and the teardown as a whole
    // run does. Its sentence is written first, since a stop that fails panics ahead of the report below, and
    // written without a panic of its own: a standard error that takes no write keeps neither the stop nor the
    // teardown from running.
    if let Err(reason) = &ended {
        let _ = writeln!(std::io::stderr(), "the raw volume case ends: {reason}");
    }
    stop(&mut disk);
    teardown(registration, disk);
    // The verdict: the run ended whole, the stop and the teardown passed, and the case's last line is written.
    // The file takes its final name behind all of them, and a refusal of that step fails the case as well.
    let passed = ended.map(|()| eprintln!("observe: raw-volume samples written"));
    concluded(passed, &second, samples).unwrap_or_else(|reason| panic!("{reason}"));
}

#[path = "raw_volume_tests.rs"]
mod tests;
