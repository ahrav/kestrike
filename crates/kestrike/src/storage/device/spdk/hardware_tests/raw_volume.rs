//! The raw volume case of a device kind's ceiling run: reads and writes of the workload's objects on the bound
//! volume, each command submitted to the SPDK driver and each completion picked from it by the case itself.
//!
//! [`the_raw_volume_is_timed`] runs on the owner host, as root and alone in its process, as the volume cases of the
//! parent module do. Beside `KESTRIKE_MAPPINGS` it reads four environment values: `KESTRIKE_RAW_PLAN`, the file
//! `measure-raw-pair plan` printed for the workload; `KESTRIKE_RAW_TAPE`, the tape of the workload and the run's
//! seed; `KESTRIKE_RAW_COMMIT`, the 40 hexadecimal digits of the commit the executable was built from; and
//! `KESTRIKE_RAW_SAMPLES`, an absolute path that holds no entry, in a directory that root and the running user
//! alone can write, where the case creates the raw samples file. The prefill overwrites the first `volume_gib` GiB
//! of the volume, so the volume is one the cell may wipe.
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
//! - SPAN: a row's `start_us` is the clock read at the submit of its first command, and its `end_us` the clock read
//!   behind the pick that returned its last completion. A row the queue cannot take whole waits and keeps its
//!   intended send. The buffers and the rows' storage are reserved and touched before a part starts, and a part
//!   runs inside that memory. A part ends the case when a minute passes with a command outstanding and no
//!   completion.
//! - FLUSH: the driver's commands are read, write and reservation. A plan whose `raw_flush` is true asks for a
//!   flush behind each write, so the case refuses it, and the case runs only on a volume whose Identify data
//!   admits durable completions: whole, of the attached volume, and reporting the volatile write cache absent.
//!
//! The samples file opens with one header line, which repeats the tape header's kind, seed and workload digest,
//! names the commit under `built_from` and states under `facts` the device's block, the longest command and the
//! commands of the longest object. The parts `open`, `read-1`, `read`, `write-1` and `write` follow, each
//! opened by `{"part":NAME,"depth":D,"begin_us":N}` and closed by `{"part":NAME,"end_us":N}` around its rows
//! `[intended_us,start_us,end_us,op,class,outcome]`. `open` holds the tape's open section for `steady_s` in the
//! tape's order, a key of the population as a read and a key above it as a write. A rate part holds its depth in
//! flight for `saturation_s`, reads over the saturation section's keys and writes over the load section's, and
//! holds its rows in the order they started, each intended at its start. It starts an object only on a turn
//! whose first clock read stands below `saturation_s` from its begin, a row's `start_us` being a later read of
//! that turn, and its `end_us` is read behind the end of the last object in flight, so the depth holds over the
//! first `saturation_s` of the part alone.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Instant;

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
/// The length of each arena buffer, the driver's largest command.
const BUFFER: u32 = 256 << 10;
/// The fewest commands the case asks the driver to hold; it asks for four for each object of the plan's
/// concurrency where that is more.
const QUEUE: u32 = 64;
/// The rows a rate part reserves for each second it runs, above the 256,000 operations a second an io2 volume is
/// provisioned to at most.
const ROWS_PER_SECOND: u64 = 300_000;
/// How long a part waits for a completion while a command is outstanding.
const PATIENCE_US: u64 = 60_000_000;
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
/// values separated by single spaces.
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
}

impl Plan {
    /// # Errors
    ///
    /// The first line that carries another name than its place's or a value of another form, a plan of another
    /// count of lines, and a plan whose sizes name no class, more than 255 classes or another count of metadata
    /// sizes, or whose concurrency is zero.
    fn read(text: &str) -> Result<Self, String> {
        let lines: Vec<&str> = text.lines().collect();
        let value = |at: usize| {
            let line = lines.get(at).copied().unwrap_or("");
            let rest = line
                .strip_prefix(PLAN[at])
                .and_then(|rest| rest.strip_prefix(' '));
            rest.ok_or(format!(
                "line {} of the plan is not {} and its values",
                at + 1,
                PLAN[at]
            ))
        };
        let numbers = |at: usize| {
            let parsed: Result<Vec<u64>, _> = value(at)?.split(' ').map(str::parse).collect();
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
        };
        let classes = plan.object_bytes.len();
        let formed = lines.len() == PLAN.len()
            && (1..=255).contains(&classes)
            && plan.metadata_bytes.len() == classes
            && plan.concurrency > 0;
        match formed {
            true => Ok(plan),
            false => {
                Err("the plan's lines, classes or concurrency are outside its form".to_owned())
            }
        }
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
}

impl Tape {
    /// Reads a tape of form 1 and keeps, of its open section, the rows whose offset lies below `steady_us`.
    ///
    /// # Errors
    ///
    /// A first line that is no header of form 1, a section that does not open in the tape's order, a row of
    /// another form or count than its section states, and a line behind the last section's rows.
    fn read(text: &str, steady_us: u64) -> Result<Self, String> {
        let mut lines = text.lines();
        let header = lines.next().unwrap_or("");
        let members = header
            .strip_prefix("{\"form\":1,")
            .and_then(|rest| rest.strip_suffix('}'))
            .ok_or("line 1 of the tape is no header of form 1")?;
        let mut sections = [Vec::new(), Vec::new(), Vec::new()];
        for (name, rows) in ["load", "open", "saturation"]
            .into_iter()
            .zip(&mut sections)
        {
            let opening = format!("{{\"section\":\"{name}\",\"rows\":");
            let count = lines
                .next()
                .and_then(|line| line.strip_prefix(&opening))
                .and_then(|rest| rest.split([',', '}']).next())
                .and_then(|digits| digits.parse::<usize>().ok())
                .ok_or(format!("the tape's section {name} does not open"))?;
            for _ in 0..count {
                let row = lines.next().and_then(request);
                let row = row.ok_or(format!("a row of the tape's section {name} does not read"))?;
                if name != "open" || row.offset_us < steady_us {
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
        })
    }
}

/// Reads a tape row `[offset,op,key,class,1]`, whose offset is `null` outside the open section.
fn request(line: &str) -> Option<Request> {
    let mut fields = line.strip_prefix('[')?.strip_suffix(']')?.split(',');
    let (offset, _op, key, class) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    Some(Request {
        offset_us: match offset {
            "null" => 0,
            digits => digits.parse().ok()?,
        },
        key: key.parse().ok()?,
        class: class.parse().ok()?,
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
    /// that check refuses.
    ///
    /// # Errors
    ///
    /// A plan that sets `raw_flush`, a geometry the device layer refuses (a block that is no power of two from
    /// 512 to 4,096 bytes, a capacity or a largest transfer below one [`UNIT`], a queue of no command), a device
    /// that holds fewer bytes than the plan's span, a class whose object is empty or does not fit the span, a
    /// tape row of no class, an object of more commands than a row counts, and a queue that holds fewer commands
    /// than `concurrency` objects of the longest class take.
    fn of(plan: &Plan, tape: &Tape, geometry: DeviceGeometry) -> Result<Self, String> {
        if plan.raw_flush {
            return Err(
                "the plan sets raw_flush, and the driver holds no flush command".to_owned(),
            );
        }
        let valid = geometry.validate().map_err(|refusal| {
            format!("the device layer refuses the volume's geometry: {refusal:?}")
        })?;
        let span = plan.volume_gib.checked_mul(1 << 30);
        let span = span
            .filter(|span| *span <= valid.capacity())
            .ok_or(format!(
                "the device holds {} bytes, fewer than the plan's {} GiB",
                valid.capacity(),
                plan.volume_gib
            ))?;
        // The validated transfer is a positive multiple of the unit, as the buffer is.
        let (sector, transfer) = (valid.block_size(), valid.max_transfer().min(BUFFER));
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

/// One row's stamps, while its commands are outstanding and once they ended.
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
    /// The rows with a command outstanding.
    live: usize,
    /// The next free start of a write, which every part's writes move on from.
    write_at: u64,
    /// The clock at the last completion, or at the submit that ended an idle queue.
    heard_us: u64,
}

impl<'d, 'a, D: Disk> Rig<'d, 'a, D> {
    /// Takes one buffer of `arena` for each command the driver's queue holds, fills each with a pattern, and
    /// reserves and touches the storage of `rows` rows.
    ///
    /// # Errors
    ///
    /// An arena with fewer free buffers than the queue holds commands, and no memory for the rows.
    fn new(
        disk: &'d mut D,
        arena: &'a BufferArena<TestPlatform>,
        shape: Shape,
        rows: usize,
    ) -> Result<Self, String> {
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
        let mut stamps = Vec::new();
        let reserved = stamps.try_reserve_exact(rows);
        reserved.map_err(|_| format!("no memory for the {rows} rows of a part"))?;
        stamps.resize(rows, Stamp::default());
        stamps.clear();
        Ok(Self {
            disk,
            shape,
            buffers,
            free: (0..slots).rev().collect(),
            lens: vec![0; slots as usize],
            done: Vec::with_capacity(slots as usize),
            rows: stamps,
            live: 0,
            write_at: 0,
            heard_us: 0,
        })
    }

    /// Whether the queue has a free entry for each command of a range of `len` bytes and the rows' storage has
    /// room for its row.
    fn room(&self, len: u32) -> bool {
        let commands = len.div_ceil(self.shape.transfer) as usize;
        self.free.len() >= commands && self.rows.len() < self.rows.capacity()
    }

    /// Submits the commands of the range of `len` bytes at `start` together and opens its row. The clock is read
    /// at the first submit. The caller found [`room`](Self::room) for the range.
    ///
    /// # Panics
    ///
    /// When a command is outside the driver's form or the driver refuses a command it has a free entry for.
    fn submit(
        &mut self,
        write: bool,
        class: usize,
        start: u64,
        len: u32,
        clock: &impl Fn() -> u64,
    ) {
        let transfer = self.shape.transfer;
        let (row, slots) = (self.rows.len() as u64, self.buffers.len() as u64);
        let start_us = clock();
        for at in (0..len).step_by(transfer as usize) {
            let bytes = (len - at).min(transfer);
            let Some(slot) = self.free.pop() else {
                unreachable!("the caller counted a free entry for each command")
            };
            let range = DeviceRange::new(start + u64::from(at), bytes);
            let memory = self.buffers[slot as usize].range(bytes);
            let (Ok(range), Ok(memory)) = (range, memory) else {
                panic!("a command of {bytes} bytes at {start} is outside the driver's form")
            };
            let token = CommandToken::from_raw(row * slots + u64::from(slot));
            // SAFETY: `slot` left the free list above and returns to it only once this command's completion is
            // picked, so its buffer is this command's alone until then and no reference to the buffer's bytes
            // lives. The range and the memory hold `bytes` bytes, a multiple of the device's block, which
            // divides the unit every chunk is cut at. The token names the slot, which no other outstanding
            // command holds, and no other code submits through the driver while the case runs. Each part
            // returns with no command outstanding, and a panic ahead of that unwinds into the case's
            // `AbortOnUnwind`, which ends the process before a buffer is acquired again or the arena unmaps.
            // The companion cases hold no guard: their scripted driver reads and writes no buffer behind the
            // submit call.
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
            left: len.div_ceil(transfer) as u8,
            class: class as u8,
            write,
            failed: false,
        });
    }

    /// Submits one object, a read at its key's start or a write at the next free start, or returns `false` with
    /// nothing submitted and the next free start unmoved while the queue or the rows' storage has no room for it.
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
            self.rows.clear();
            while at < span && self.room((span - at).min(transfer) as u32) {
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
    fn open(&mut self, population: u64, rows: &[Request], clock: &impl Fn() -> u64) -> (u64, u64) {
        self.rows.clear();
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
    /// over the keys of `section` in order and from its first key again behind its last. Returns the part's
    /// begin and end, with the rows in `self.rows` in the order they started. A part that fills the rows' storage
    /// starts no further object.
    fn closed(
        &mut self,
        section: &[Request],
        write: bool,
        depth: usize,
        duration_us: u64,
        clock: &impl Fn() -> u64,
    ) -> (u64, u64) {
        self.rows.clear();
        let begin_us = clock();
        loop {
            let now_us = clock();
            let running = now_us - begin_us < duration_us;
            if !running && self.live == 0 {
                break;
            }
            while running && self.live < depth {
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

/// Writes one part: its opening line, one row for each stamp and its closing line. A row of the open part is
/// intended at the part's begin plus its tape row's offset, a row of a rate part at its start.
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
    writeln!(out, "{{\"part\":\"{name}\",\"end_us\":{end_us}}}")
}

/// Prefills the span, runs the five parts in the file's order and writes the samples file to `out`, each part's
/// rows behind the part. `shape` is [`Shape::of`] the plan, the tape and the driver's geometry. A panic in here
/// leaves commands outstanding, so a caller whose device writes a buffer behind the submit holds an
/// [`AbortOnUnwind`] across the call, as the case does.
///
/// # Errors
///
/// What [`Rig::new`] and the prefill refuse, a rate part that filled the storage of its rows, and a failed write
/// to `out`.
fn run<D: Disk>(
    disk: &mut D,
    arena: &BufferArena<TestPlatform>,
    shape: Shape,
    (plan, tape, commit): (&Plan, &Tape, &str),
    clock: &impl Fn() -> u64,
    out: &mut impl Write,
) -> Result<(), String> {
    let header = format!(
        "{{\"raw\":\"volume\",{},\"built_from\":\"{commit}\",\"facts\":{{\"sector_bytes\":{},\"transfer_bytes\":{},\"large_commands\":{}}}}}",
        tape.members, shape.sector, shape.transfer, shape.large_commands
    );
    let rate_rows = plan.saturation_s.saturating_mul(ROWS_PER_SECOND);
    let rows = usize::try_from(rate_rows).unwrap_or(usize::MAX);
    // The prefill opens a row for each command of a full queue.
    let rows = rows
        .max(tape.open.len())
        .max(disk.geometry().queue_depth as usize);
    let mut rig = Rig::new(disk, arena, shape, rows)?;
    rig.prefill(clock)?;
    let unwritten = |error: std::io::Error| format!("the samples file is not written: {error}");
    writeln!(out, "{header}").map_err(unwritten)?;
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
        if rig.rows.len() == rig.rows.capacity() {
            return Err(format!(
                "the part {name} filled the storage of its {rows} rows"
            ));
        }
        part(out, (name, depth), span, &rig.rows, None).map_err(unwritten)?;
    }
    out.flush().map_err(unwritten)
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

/// Whether `commit` is the 40 lowercase hexadecimal digits of a commit.
fn names_a_commit(commit: &str) -> bool {
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    commit.len() == 40 && commit.bytes().all(digit)
}

/// Checks the samples path ahead of the attach: an absolute path with no entry, in a directory that root and
/// the running user alone can write, so no other user can replace an entry on the path before the file's
/// creation.
///
/// # Errors
///
/// The sentence of the first check the path fails.
fn placed(samples: &Path) -> Result<(), String> {
    if !samples.is_absolute() {
        return Err("KESTRIKE_RAW_SAMPLES is no absolute path".to_owned());
    }
    let parent = samples.parent().unwrap_or(samples);
    // SAFETY: reads the effective user ID.
    let private = private_state_dir(parent, unsafe { libc::geteuid() });
    if let Err(shared) = private {
        return Err(format!(
            "KESTRIKE_RAW_SAMPLES lies under {shared:?}, which is unread or another user can write"
        ));
    }
    match samples.symlink_metadata() {
        Ok(_) => Err("KESTRIKE_RAW_SAMPLES names a path that holds an entry".to_owned()),
        Err(_) => Ok(()),
    }
}

/// Creates the samples file at `path` for its owner alone. The open fails for an existing entry, a link at the
/// path included, so an earlier run's file keeps its bytes.
fn created(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// The volume's raw part of the ceiling run: after one prefill of the span, the tape's open section and the four
/// rate parts run against the driver alone, and the samples file holds a row for each object. The case reads its
/// inputs and checks the samples path, a path with no entry in a directory no other user can write, before it
/// attaches the volume. It refuses a plan the driver cannot run and a volume without durable completions, and
/// behind the last of these refusals it creates the samples file, ahead of the prefill. A panic while a command
/// may be outstanding aborts the process, so every buffer the device may still write stays mapped.
#[test]
#[ignore = "needs a cell: root, the owner host's io2 volume, which the prefill overwrites, bound by kestrike-bind and named by KESTRIKE_MAPPINGS, and the KESTRIKE_RAW_* values of the module's text"]
fn the_raw_volume_is_timed() {
    let var = |name: &str| {
        std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the module's text"))
    };
    let text = |name: &str| {
        std::fs::read_to_string(var(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    };
    let plan = Plan::read(&text("KESTRIKE_RAW_PLAN")).unwrap_or_else(|reason| panic!("{reason}"));
    let steady_us = plan.steady_s.saturating_mul(1_000_000);
    let tape = Tape::read(&text("KESTRIKE_RAW_TAPE"), steady_us);
    let tape = tape.unwrap_or_else(|reason| panic!("{reason}"));
    let commit = var("KESTRIKE_RAW_COMMIT");
    assert!(
        names_a_commit(&commit),
        "KESTRIKE_RAW_COMMIT is 40 lowercase hexadecimal digits"
    );
    assert!(
        !plan.raw_flush,
        "the plan sets raw_flush, and the driver holds no flush command"
    );
    let samples = var("KESTRIKE_RAW_SAMPLES");
    let samples = Path::new(&samples);
    placed(samples).unwrap_or_else(|reason| panic!("{reason}"));
    let (lock, env) = bound();
    let depth = u32::try_from(plan.concurrency.saturating_mul(4)).unwrap_or(u32::MAX);
    let depth = depth.max(QUEUE);
    let arena = arena(TestPlatform::linux(), depth);
    let config = SpdkConfig {
        queue_depth: depth,
        ..CONFIG
    };
    let (registration, mut disk) = start_with(&lock, &env, &arena, config);
    let facts = disk
        .attach_facts()
        .expect("the driver captured the volume's facts");
    let durable = completion_is_durable(facts.identify.raw().record(), &facts.identity);
    assert_eq!(
        durable,
        Ok(()),
        "the volume's completions are not durable, and the driver holds no flush command"
    );
    let shape =
        Shape::of(&plan, &tape, disk.geometry()).unwrap_or_else(|reason| panic!("{reason}"));
    let file = created(samples).expect("the samples file is created new");
    let guard = AbortOnUnwind;
    let start = Instant::now();
    let clock = || start.elapsed().as_micros() as u64;
    let mut out = std::io::BufWriter::new(file);
    run(
        &mut disk,
        &arena,
        shape,
        (&plan, &tape, &commit),
        &clock,
        &mut out,
    )
    .unwrap_or_else(|reason| panic!("{reason}"));
    drop(guard);
    let file = out.into_inner().expect("the samples file is flushed");
    file.sync_all().expect("the samples file is synced");
    eprintln!("observe: raw-volume samples written");
    stop(&mut disk);
    teardown(registration, disk);
}

#[path = "raw_volume_tests.rs"]
mod tests;
