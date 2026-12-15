//! The raw wire cases of a device kind's ceiling run: each object's datagrams between the pair's dataplane ports,
//! sent from prepared buffers, each one handed to the port's transport and taken from it by the case itself.
//!
//! [`the_owner_answers_prepared_datagrams`] runs on the owner host and [`the_client_times_prepared_datagrams`] on
//! the client host, each as root and alone in its process with `KESTRIKE_MAPPINGS` and `KESTRIKE_PEER`, the other
//! host's ENI address, as the port cases of `ena_hardware_tests` run. The responder prints the line [`READY`] once
//! its port is started, and serves until a SIGTERM or until `KESTRIKE_SERVE_SECONDS` pass (3,600 by default). The
//! pinger starts behind that line and reads four more environment values: `KESTRIKE_RAW_PLAN`, the file
//! `measure-raw-pair plan` printed for the workload; `KESTRIKE_RAW_TAPE`, the tape of the workload and the run's
//! seed; `KESTRIKE_RAW_COMMIT`, the 40 hexadecimal digits of the commit the executable was built from; and
//! `KESTRIKE_RAW_SAMPLES`, an absolute path that holds no entry, in a directory that root and the running user
//! alone can write, where the pinger creates the raw samples file.
//!
//! The rules the cases keep:
//!
//! - RAW-NO-CACHE: the port's transport is the one layer between a case and the wire. Each case brings its port
//!   up as the port cases do, hands the transport every datagram and reads every received one itself.
//! - EXCHANGE: a hit is one request datagram from the pinger and the object's DATA datagrams back. A fill is the
//!   request and one reply back, the object's DATA datagrams from the pinger, and one acknowledging datagram back.
//!   A request, a reply and an acknowledgment are [`HEADER_LEN`] bytes. An object of `body + metadata` bytes is
//!   `ceil((body + metadata) / 8192)` DATA datagrams, each the header and at most 8,192 bytes, the last one the
//!   rest.
//! - PREPARED: every datagram leaves its slot's header buffer, which stood before the part, and a DATA datagram
//!   carries a range of one arena buffer filled before the part. A request's header takes its exchange's kind,
//!   sequence and object bytes at the send, and the responder answers under the header it received, with the
//!   answer's kind.
//! - FLOW: a header also holds its slot where the transport reads a request's wire slot, so an exchange's
//!   datagrams leave from the source port the transport gives that slot, in both directions. An exchange takes
//!   the lowest free slot, as a request of the cache does, so a rate part at depth `d` runs on the slots below
//!   `d`, the open part on the slots below its largest count in flight, and a part spreads over the host's
//!   source ports as the cache's requests at that depth do. An exchange stays on one
//!   flow, as a request of the cache of at most [`STRIPE`] DATA datagrams does, and the pinger refuses a plan
//!   with a longer object.
//! - SPAN: a row's `start_us` is the clock read at the send of its request, and its `end_us` the clock read
//!   behind the receive that returned the exchange's last datagram. A request the transport or the slots cannot
//!   take waits and keeps its intended send. An exchange that is not complete [`LOST_US`] after its send is a row
//!   `lost`: it ends at the turn that found it so, or at its last datagram where that arrives [`LOST_US`] or more
//!   behind the send. An end counts the datagrams of an exchange and reads no order among them: the transport
//!   sends each datagram once, and a datagram the path doubled would end its row one datagram early. The slots
//!   and the rows' storage are reserved and touched before a part starts, and a part runs inside that memory.
//!
//! The samples file opens with one header line, which repeats the tape header's kind, seed and workload digest,
//! names the commit under `built_from` and states under `facts` each class's DATA datagrams. The parts `open`,
//! `hit-1`, `hit`, `fill-1` and `fill` follow, each
//! opened by `{"part":NAME,"depth":D,"begin_us":N}` and closed by `{"part":NAME,"end_us":N}` around its rows
//! `[intended_us,start_us,end_us,op,class,outcome]`. `open` holds the tape's open section for `steady_s` in the
//! tape's order, a key of the population as a hit and a key above it as a fill. A rate part holds its depth in
//! flight for `saturation_s`, hits over the saturation section's keys and fills over the load section's, and
//! holds its rows in the order they started, each intended at its start. It starts an exchange only on a turn
//! whose first clock read stands below `saturation_s` from its begin, a row's `start_us` being a later read of
//! that turn, and its `end_us` is read behind the end of the last exchange in flight, a lost one included, so
//! the depth holds over the first `saturation_s` of the part alone.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

// The expansion of `dataplane!` names, at its call site, `Arc`, `ArenaRegistration`, `DmaPolicy`,
// `EngineBudget`, `Host`, `PacketMempool`, `PacketPool`, `RECEIVE`, `RESERVE`, `Unexpected`, `arena`,
// `attach_port`, `check_page_edges`, `check_report`, `environment` and `start_port`, so the items below hold
// them beside the names the file's own text uses.
use super::{over, release, route};
use crate::bind::{Host, private_state_dir};
use crate::native::{ArenaRegistration, DmaPolicy, PacketMempool, attach_port, start_port};
use crate::net::REQUEST_AT;
use crate::net::datagram::{Datagrams, HEADER_LEN, Outgoing, Payload, PeerId, Received};
use crate::net::ena_hardware_tests::{
    BATCH, CLIENT_PORT, OWNER_PORT, RECEIVE, RESERVE, Unexpected, arena, check_page_edges,
    check_report, dataplane, environment, finish, mappings, peer, teardown,
};
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::packet::{PacketLease, PacketPool};
use crate::net::serving::Serving;
use crate::storage::{Buffer, EngineBudget, PoolKind};

/// The line the responder prints once its port answers.
const READY: &str = "observe: raw-wire responder ready";
/// The exchanges one end holds in flight at most, and the slots a request names.
const SLOTS: u32 = 1024;
/// How long behind its send an exchange that is not complete is lost.
const LOST_US: u64 = 1_000_000;
/// The slots one turn's loss scan reads at most.
const SCAN: u32 = 16;
/// The DATA datagrams of one stripe of the transport: the cache's request of a longer object changes its source
/// port from stripe to stripe, which a raw exchange on one port would not follow.
const STRIPE: u32 = 64;
/// The rows a rate part reserves for each second it runs.
const ROWS_PER_SECOND: u64 = 300_000;
/// The longest payload of a DATA datagram.
const DATA_LEN: u32 = FRAGMENT_LEN;
/// Where a raw header holds its slot, its sequence and its object's bytes, each four bytes in little-endian
/// order, and its kind. The slot's low 16 bits also stand, in big-endian order, at [`REQUEST_AT`], where the
/// transport reads the wire slot it picks a datagram's source port by. Every other byte is zero: the transport
/// reads a raw datagram as no DATA fragment of the cache, so no stripe moves its port.
const SLOT_AT: usize = 16;
const SEQUENCE_AT: usize = 20;
const TOTAL_AT: usize = 24;
const KIND: usize = 28;
/// The kinds of a raw datagram.
const HIT: u8 = 1;
const FILL: u8 = 2;
const REPLY: u8 = 3;
const DATA: u8 = 4;
const ACK: u8 = 5;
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

/// The figures of the plan the wire runs by: each class's object and metadata bytes, the population, the depth of
/// the rate parts and the parts' seconds. The plan is one line for each name of [`PLAN`], the name and its values
/// separated by single spaces.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    object_bytes: Vec<u64>,
    metadata_bytes: Vec<u64>,
    population_objects: u64,
    concurrency: u64,
    steady_s: u64,
    saturation_s: u64,
}

impl Plan {
    /// # Errors
    ///
    /// The first line that carries another name than its place's or a value of another form, a plan of another
    /// count of lines, and a plan whose sizes name no class, more than 255 classes or another count of metadata
    /// sizes, or whose concurrency is zero or above [`SLOTS`]. The reader checks the form of `volume_gib` and
    /// `raw_flush` and keeps neither.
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
            concurrency: {
                // Line 4, `volume_gib`, is read for its form alone.
                number(3)?;
                number(4)?
            },
            steady_s: number(5)?,
            saturation_s: number(6)?,
        };
        if !matches!(value(7)?, "true" | "false") {
            return Err("the plan's raw_flush is neither true nor false".to_owned());
        }
        let classes = plan.object_bytes.len();
        let formed = lines.len() == PLAN.len()
            && (1..=255).contains(&classes)
            && plan.metadata_bytes.len() == classes
            && (1..=u64::from(SLOTS)).contains(&plan.concurrency);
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

/// The rows of a tape the pinger runs. `members` is the header's text between `"form":1,` and its closing brace:
/// the kind, the seed and the workload's digest, which the samples header repeats byte for byte.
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

/// The DATA datagrams of an object of `total` bytes.
fn datagrams(total: u32) -> u32 {
    total.div_ceil(DATA_LEN)
}

/// Writes an exchange's kind, slot, sequence and object bytes into `header`, whose other bytes stay zero.
fn stamp(header: &mut [u8; HEADER_LEN], kind: u8, slot: u32, sequence: u32, total: u32) {
    header[SLOT_AT..SLOT_AT + 4].copy_from_slice(&slot.to_le_bytes());
    header[REQUEST_AT..REQUEST_AT + 2].copy_from_slice(&(slot as u16).to_be_bytes());
    header[SEQUENCE_AT..SEQUENCE_AT + 4].copy_from_slice(&sequence.to_le_bytes());
    header[TOTAL_AT..TOTAL_AT + 4].copy_from_slice(&total.to_le_bytes());
    header[KIND] = kind;
}

/// The kind, slot, sequence and object bytes of a raw datagram, or `None` for one shorter than a header.
fn stamped(datagram: &[u8]) -> Option<(u8, u32, u32, u32)> {
    let header = datagram.first_chunk::<HEADER_LEN>()?;
    let word = |at: usize| {
        u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    Some((
        header[KIND],
        word(SLOT_AT),
        word(SEQUENCE_AT),
        word(TOTAL_AT),
    ))
}

/// What one end holds for one slot: the header of the exchange the slot serves and the run of datagrams the end
/// still sends and awaits for it.
#[derive(Debug, Clone, Copy)]
struct Slot {
    header: [u8; HEADER_LEN],
    sequence: u32,
    /// The datagrams of the slot's run the end has still to send, and the payload bytes they carry in all.
    out: u32,
    out_bytes: u32,
    /// Whether the slot stands in the sending order.
    queued: bool,
    /// The kind the end awaits for the slot, zero for none, and how many datagrams of it.
    awaits: u8,
    awaited: u32,
    /// The pinger's row of the slot's exchange.
    row: usize,
}

/// One end of the raw wire: the transport, its receive pool, the buffer every DATA payload is a range of, and its
/// slots with the order in which their runs leave.
struct End<'p, 'a, D> {
    link: D,
    pool: &'p PacketPool<'a>,
    source: Buffer<'a>,
    slots: Vec<Slot>,
    sending: VecDeque<u32>,
}

impl<'p, 'a, D: Datagrams<'a>> End<'p, 'a, D> {
    /// An end over `link` with [`SLOTS`] idle slots, each header stamped with its slot, whose DATA payloads are
    /// ranges of `source`, which the end fills with a pattern.
    ///
    /// # Panics
    ///
    /// When `source` is shorter than a DATA payload.
    fn new(link: D, pool: &'p PacketPool<'a>, mut source: Buffer<'a>) -> Self {
        for (at, byte) in source.bytes_mut().iter_mut().enumerate() {
            *byte = (at % 251) as u8;
        }
        assert!(
            source.source(0..DATA_LEN as usize).is_some(),
            "the source buffer holds a DATA payload"
        );
        let idle = |slot: u32| {
            let mut header = [0; HEADER_LEN];
            stamp(&mut header, 0, slot, 0, 0);
            Slot {
                header,
                sequence: 0,
                out: 0,
                out_bytes: 0,
                queued: false,
                awaits: 0,
                awaited: 0,
                row: 0,
            }
        };
        Self {
            link,
            pool,
            source,
            slots: (0..SLOTS).map(idle).collect(),
            sending: VecDeque::with_capacity(SLOTS as usize),
        }
    }

    /// The transport and the source buffer, for the teardown behind the last turn.
    fn into_parts(self) -> (D, Buffer<'a>) {
        (self.link, self.source)
    }

    /// Gives `slot` a run of `out` datagrams of `kind` that carry `out_bytes` payload bytes in all, behind the
    /// runs queued before it. A slot that still stands in the sending order keeps its place with the new run.
    fn queue(&mut self, slot: u32, kind: u8, out: u32, out_bytes: u32) {
        let run = &mut self.slots[slot as usize];
        run.header[KIND] = kind;
        (run.out, run.out_bytes) = (out, out_bytes);
        if !run.queued {
            run.queued = true;
            self.sending.push_back(slot);
        }
    }

    /// Hands the transport up to [`BATCH`] datagrams of the queued runs, in order, and moves each run by what the
    /// transport took. A DATA datagram carries the first bytes of the source, [`DATA_LEN`] of them or the run's
    /// rest.
    ///
    /// # Panics
    ///
    /// When the transport fails the send.
    fn flush(&mut self) {
        let header: &[u8] = &[];
        let mut batch = [Outgoing {
            peer: PeerId(0),
            header,
            payload: [Payload::EMPTY; 2],
        }; BATCH];
        let mut count = 0;
        'runs: for &slot in &self.sending {
            let run = &self.slots[slot as usize];
            let mut bytes = run.out_bytes;
            for _ in 0..run.out {
                if count == BATCH {
                    break 'runs;
                }
                let len = bytes.min(DATA_LEN);
                bytes -= len;
                batch[count].header = &run.header;
                if let Some(range) = self.source.source(0..len as usize).filter(|_| len > 0) {
                    batch[count].payload[0] = Payload::Retained(range);
                }
                count += 1;
            }
        }
        if count == 0 {
            return;
        }
        let sent = self.link.send(&batch[..count]);
        let mut taken =
            sent.unwrap_or_else(|error| panic!("the transport failed a send: {error:?}"));
        while let Some(&slot) = self.sending.front() {
            let run = &mut self.slots[slot as usize];
            let moved = taken.min(run.out as usize);
            for _ in 0..moved {
                run.out_bytes -= run.out_bytes.min(DATA_LEN);
            }
            run.out -= moved as u32;
            taken -= moved;
            if run.out > 0 {
                break;
            }
            run.queued = false;
            self.sending.pop_front();
        }
    }

    /// One turn of the responder: it receives a batch, queues the answer of each datagram and sends what the
    /// transport takes. A hit request is answered with the object's DATA datagrams under the request's header; a
    /// fill request with a reply, and with an acknowledgment once the slot has received the object's DATA
    /// datagrams of the request's sequence. Any other datagram is dropped.
    ///
    /// # Panics
    ///
    /// When the transport fails the receive or the send.
    fn answer(&mut self) {
        self.link.reclaim();
        let mut into: [Option<PacketLease<'_>>; BATCH] = [const { None }; BATCH];
        let mut meta = [Received::default(); BATCH];
        let got = self.link.receive(self.pool, &mut into, &mut meta);
        let got = got.unwrap_or_else(|error| panic!("the transport failed a receive: {error:?}"));
        for lease in into.iter_mut().take(got) {
            let Some(lease) = lease.take() else { continue };
            let Some((kind, slot, sequence, total)) = stamped(lease.bytes()) else {
                continue;
            };
            let Some(run) = self.slots.get_mut(slot as usize) else {
                continue;
            };
            match kind {
                HIT | FILL => {
                    run.header.copy_from_slice(&lease.bytes()[..HEADER_LEN]);
                    run.sequence = sequence;
                    let data = datagrams(total);
                    if kind == HIT {
                        (run.awaits, run.awaited) = (0, 0);
                        self.queue(slot, DATA, data, total);
                    } else {
                        (run.awaits, run.awaited) = (DATA, data);
                        self.queue(slot, REPLY, 1, 0);
                    }
                }
                DATA if run.sequence == sequence && run.awaits == DATA && run.awaited > 0 => {
                    run.awaited -= 1;
                    if run.awaited == 0 {
                        run.awaits = 0;
                        self.queue(slot, ACK, 1, 0);
                    }
                }
                _ => {}
            }
        }
        self.flush();
    }
}

/// One row's stamps, while its exchange is in flight and once it ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Stamp {
    start_us: u64,
    /// The microseconds from `start_us` to the row's end, set at its last datagram or when it is found lost.
    span_us: u32,
    class: u8,
    fill: bool,
    lost: bool,
}

/// The pinger above its end: the free slots, the exchanges in flight and the storage of one part's rows.
struct Pinger<'e, 'p, 'a, D> {
    end: &'e mut End<'p, 'a, D>,
    /// Each class's object bytes, body and metadata.
    totals: Vec<u32>,
    /// The free slots, the lowest on top.
    free: BinaryHeap<Reverse<u32>>,
    /// One above the highest slot the part has taken, and the next slot below it the loss scan reads.
    used: u32,
    scan: u32,
    rows: Vec<Stamp>,
    sequence: u32,
    /// The exchanges in flight.
    live: usize,
}

impl<'e, 'p, 'a, D: Datagrams<'a>> Pinger<'e, 'p, 'a, D> {
    /// A pinger over `end` with every slot free, which reserves and touches the storage of `rows` rows.
    ///
    /// # Errors
    ///
    /// No memory for the rows.
    fn new(end: &'e mut End<'p, 'a, D>, totals: Vec<u32>, rows: usize) -> Result<Self, String> {
        let mut stamps = Vec::new();
        let reserved = stamps.try_reserve_exact(rows);
        reserved.map_err(|_| format!("no memory for the {rows} rows of a part"))?;
        stamps.resize(rows, Stamp::default());
        stamps.clear();
        Ok(Self {
            end,
            totals,
            free: (0..SLOTS).map(Reverse).collect(),
            used: 0,
            scan: 0,
            rows: stamps,
            sequence: 0,
            live: 0,
        })
    }

    /// Sends the request of one exchange from the lowest free slot and opens its row, or returns `false` with
    /// nothing sent while no slot is free, the transport takes no datagram or the rows' storage is full. The
    /// clock is read at the send.
    ///
    /// # Panics
    ///
    /// When the transport fails the send.
    fn start(&mut self, fill: bool, class: usize, clock: &impl Fn() -> u64) -> bool {
        let room = self.rows.len() < self.rows.capacity();
        let Some(&Reverse(slot)) = self.free.peek().filter(|_| room) else {
            return false;
        };
        let (total, sequence) = (self.totals[class], self.sequence.wrapping_add(1));
        let run = &mut self.end.slots[slot as usize];
        stamp(
            &mut run.header,
            if fill { FILL } else { HIT },
            slot,
            sequence,
            total,
        );
        let request = Outgoing {
            peer: PeerId(0),
            header: &run.header,
            payload: [Payload::EMPTY; 2],
        };
        let start_us = clock();
        let sent = self.end.link.send(&[request]);
        if sent.unwrap_or_else(|error| panic!("the transport failed a send: {error:?}")) == 0 {
            return false;
        }
        let run = &mut self.end.slots[slot as usize];
        (run.sequence, run.row, run.out) = (sequence, self.rows.len(), 0);
        (run.awaits, run.awaited) = match fill {
            true => (REPLY, 1),
            false => (DATA, datagrams(total)),
        };
        self.sequence = sequence;
        self.free.pop();
        self.used = self.used.max(slot + 1);
        self.rows.push(Stamp {
            start_us,
            span_us: 0,
            class: class as u8,
            fill,
            lost: false,
        });
        self.live += 1;
        true
    }

    /// Ends the exchange of `slot` at `end_us`, lost or complete, and frees the slot.
    fn close(&mut self, slot: u32, end_us: u64, lost: bool) {
        let run = &mut self.end.slots[slot as usize];
        (run.awaits, run.awaited, run.out) = (0, 0, 0);
        let row = &mut self.rows[run.row];
        row.span_us = u32::try_from(end_us - row.start_us).unwrap_or(u32::MAX);
        row.lost = lost;
        self.free.push(Reverse(slot));
        self.live -= 1;
    }

    /// Ends as lost each exchange, of up to [`SCAN`] slots read in turn over the taken slots, that is in flight
    /// [`LOST_US`] behind its send at `now_us`.
    fn expire(&mut self, now_us: u64) {
        for _ in 0..SCAN.min(self.used) {
            let slot = self.scan;
            self.scan = (slot + 1) % self.used;
            let run = &self.end.slots[slot as usize];
            if run.awaits != 0 && now_us.saturating_sub(self.rows[run.row].start_us) >= LOST_US {
                self.close(slot, now_us, true);
            }
        }
    }

    /// Receives one batch. The clock is read behind a receive that returned a datagram, and that reading ends
    /// each exchange whose last datagram the batch held: the last DATA datagram of a hit, the acknowledgment of a
    /// fill. Such an exchange is lost where the reading stands [`LOST_US`] or more behind its send. A fill's
    /// reply queues the object's DATA datagrams. A datagram of no exchange in flight is dropped.
    ///
    /// # Panics
    ///
    /// When the transport fails the receive.
    fn receive(&mut self, clock: &impl Fn() -> u64) {
        self.end.link.reclaim();
        let mut into: [Option<PacketLease<'_>>; BATCH] = [const { None }; BATCH];
        let mut meta = [Received::default(); BATCH];
        let got = self.end.link.receive(self.end.pool, &mut into, &mut meta);
        let got = got.unwrap_or_else(|error| panic!("the transport failed a receive: {error:?}"));
        if got == 0 {
            return;
        }
        let end_us = clock();
        for lease in into.iter_mut().take(got) {
            let read = lease.take().and_then(|lease| stamped(lease.bytes()));
            let Some((kind, slot, sequence, _)) = read else {
                continue;
            };
            let Some(run) = self.end.slots.get_mut(slot as usize) else {
                continue;
            };
            if run.sequence != sequence || run.awaits != kind || run.awaited == 0 {
                continue;
            }
            run.awaited -= 1;
            if run.awaited > 0 {
                continue;
            }
            if kind == REPLY {
                (run.awaits, run.awaited) = (ACK, 1);
                let total = self.totals[usize::from(self.rows[run.row].class)];
                self.end.queue(slot, DATA, datagrams(total), total);
            } else {
                let late = end_us.saturating_sub(self.rows[run.row].start_us) >= LOST_US;
                self.close(slot, end_us, late);
            }
        }
    }

    /// Runs the open part: row `i` of `rows` is sent at the first turn at or behind its intended send, the part's
    /// begin plus its offset, on which a slot and the transport take it, a key below `population` as a hit and
    /// any other as a fill. Returns the part's begin and end, with the rows in `self.rows` in the tape's order.
    fn open(&mut self, population: u64, rows: &[Request], clock: &impl Fn() -> u64) -> (u64, u64) {
        self.rows.clear();
        (self.used, self.scan) = (0, 0);
        let begin_us = clock();
        let mut next = 0;
        while next < rows.len() || self.live > 0 {
            let now_us = clock();
            self.expire(now_us);
            while next < rows.len() && begin_us + rows[next].offset_us <= now_us {
                if !self.start(rows[next].key >= population, rows[next].class, clock) {
                    break;
                }
                next += 1;
            }
            self.end.flush();
            self.receive(clock);
        }
        (begin_us, clock())
    }

    /// Runs a rate part: `depth` exchanges stay in flight for `duration_us`, each started as one before it ends,
    /// over the keys of `section` in order and from its first key again behind its last. Returns the part's
    /// begin and end, with the rows in `self.rows` in the order they started. A part that fills the rows' storage
    /// starts no further exchange.
    fn closed(
        &mut self,
        section: &[Request],
        fill: bool,
        depth: usize,
        duration_us: u64,
        clock: &impl Fn() -> u64,
    ) -> (u64, u64) {
        self.rows.clear();
        (self.used, self.scan) = (0, 0);
        let begin_us = clock();
        loop {
            let now_us = clock();
            self.expire(now_us);
            let running = now_us - begin_us < duration_us;
            if !running && self.live == 0 {
                break;
            }
            while running && self.live < depth {
                let class = section[self.rows.len() % section.len()].class;
                if !self.start(fill, class, clock) {
                    break;
                }
            }
            self.end.flush();
            self.receive(clock);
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
        let op = if row.fill { "fill" } else { "hit" };
        let outcome = if row.lost { "lost" } else { "ok" };
        let class = row.class;
        writeln!(
            out,
            "[{intended_us},{start_us},{ended_us},\"{op}\",{class},\"{outcome}\"]"
        )?;
    }
    writeln!(out, "{{\"part\":\"{name}\",\"end_us\":{end_us}}}")
}

/// Each class's object bytes, body and metadata, of a plan the tape's rows fit.
///
/// # Errors
///
/// A class whose object is empty, above `u32` bytes or longer than [`STRIPE`] DATA datagrams, and a tape with an
/// empty section or a row of no class of the plan.
fn totals(plan: &Plan, tape: &Tape) -> Result<Vec<u32>, String> {
    let sizes = plan.object_bytes.iter().zip(&plan.metadata_bytes);
    let totals = sizes
        .map(|(body, metadata)| {
            let total = body.checked_add(*metadata)?;
            u32::try_from(total).ok().filter(|total| *total > 0)
        })
        .collect::<Option<Vec<u32>>>()
        .ok_or("a class's object is empty or above u32 bytes")?;
    if totals.iter().any(|total| datagrams(*total) > STRIPE) {
        return Err(format!(
            "a class's object takes more than the {STRIPE} DATA datagrams of one stripe"
        ));
    }
    let rows = tape.load.iter().chain(&tape.open).chain(&tape.saturation);
    if tape.load.is_empty()
        || tape.saturation.is_empty()
        || rows.clone().any(|row| row.class >= totals.len())
    {
        return Err("the tape holds an empty section or a row of no class of the plan".to_owned());
    }
    Ok(totals)
}

/// Runs the five parts in the file's order from `end` and writes the samples file to `out`, each part's rows
/// behind the part.
///
/// # Errors
///
/// What [`totals`] refuses, no memory for the rows, a rate part that filled the storage of its rows, and a
/// failed write to `out`.
fn run<'a, D: Datagrams<'a>>(
    end: &mut End<'_, 'a, D>,
    (plan, tape, commit): (&Plan, &Tape, &str),
    clock: &impl Fn() -> u64,
    out: &mut impl Write,
) -> Result<(), String> {
    let totals = totals(plan, tape)?;
    let counts: Vec<String> = totals
        .iter()
        .map(|total| datagrams(*total).to_string())
        .collect();
    let header = format!(
        "{{\"raw\":\"wire\",{},\"built_from\":\"{commit}\",\"facts\":{{\"data_datagrams\":[{}]}}}}",
        tape.members,
        counts.join(",")
    );
    let rate_rows = plan.saturation_s.saturating_mul(ROWS_PER_SECOND);
    let rows = usize::try_from(rate_rows)
        .unwrap_or(usize::MAX)
        .max(tape.open.len());
    let mut pinger = Pinger::new(end, totals, rows)?;
    let unwritten = |error: std::io::Error| format!("the samples file is not written: {error}");
    writeln!(out, "{header}").map_err(unwritten)?;
    let steady = pinger.open(plan.population_objects, &tape.open, clock);
    part(out, ("open", 0), steady, &pinger.rows, Some(&tape.open)).map_err(unwritten)?;
    let duration_us = plan.saturation_s.saturating_mul(1_000_000);
    for (name, section, fill, depth) in [
        ("hit-1", &tape.saturation, false, 1),
        ("hit", &tape.saturation, false, plan.concurrency),
        ("fill-1", &tape.load, true, 1),
        ("fill", &tape.load, true, plan.concurrency),
    ] {
        let span = pinger.closed(section, fill, depth as usize, duration_us, clock);
        if pinger.rows.len() == pinger.rows.capacity() {
            return Err(format!(
                "the part {name} filled the storage of its {rows} rows"
            ));
        }
        part(out, (name, depth), span, &pinger.rows, None).map_err(unwritten)?;
    }
    out.flush().map_err(unwritten)
}

/// Whether `commit` is the 40 lowercase hexadecimal digits of a commit.
fn names_a_commit(commit: &str) -> bool {
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    commit.len() == 40 && commit.bytes().all(digit)
}

/// Checks the samples path ahead of the port's start: an absolute path with no entry, in a directory that root
/// and the running user alone can write, so no other user can replace an entry on the path before the file's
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
/// path included, so no earlier run's file is truncated and no link is followed.
fn created(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// The responder of the raw wire: it brings the owner host's port up, prints [`READY`] and answers each request
/// of the pinger from prepared buffers until a SIGTERM or the serving time ends it, then stops the port with its
/// proof and tears down in order.
#[test]
#[ignore = "needs a cell: root, the owner host's dataplane ENI bound by kestrike-bind and named by KESTRIKE_MAPPINGS, and KESTRIKE_PEER"]
fn the_owner_answers_prepared_datagrams() {
    let seconds: u64 =
        std::env::var("KESTRIKE_SERVE_SECONDS").map_or(3600, |text| text.parse().unwrap());
    let (mappings, _lock) = mappings();
    dataplane!(mappings, env, arena, registration, view, pools, port);
    let stations = route(&mappings, OWNER_PORT, &[(peer(), CLIENT_PORT)]);
    let burst = over(port, stations, &pools, &registration);
    let source = arena.acquire(PoolKind::ReadResponse);
    let mut end = End::new(
        burst,
        &view,
        source.expect("a buffer for the DATA payloads"),
    );
    let mut serving = Serving::start(Duration::from_secs(seconds));
    eprintln!("{READY}");
    while serving.keep() {
        end.answer();
    }
    drop(serving);
    let (link, source) = end.into_parts();
    drop(source);
    eprintln!("observe: raw-wire transport {:?}", link.report());
    let _undone = teardown(link.into_port(), pools, registration, &arena);
    finish(env);
    drop(view);
    release(arena);
}

/// The pinger of the raw wire: against the responder, the tape's open section and the four rate parts run from
/// prepared buffers, and the samples file holds a row for each exchange. The case reads its inputs, refuses a
/// plan and a tape the run would refuse and checks the samples path, a path with no entry in a directory no
/// other user can write, before it brings its port up, and creates the samples file once the port is started.
#[test]
#[ignore = "needs a cell: root, the client host's dataplane ENI bound by kestrike-bind and named by KESTRIKE_MAPPINGS, KESTRIKE_PEER, the responder's readiness line and the KESTRIKE_RAW_* values of the module's text"]
fn the_client_times_prepared_datagrams() {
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
    let samples = var("KESTRIKE_RAW_SAMPLES");
    let samples = Path::new(&samples);
    placed(samples).unwrap_or_else(|reason| panic!("{reason}"));
    totals(&plan, &tape).unwrap_or_else(|reason| panic!("{reason}"));
    let (mappings, _lock) = mappings();
    dataplane!(mappings, env, arena, registration, view, pools, port);
    let stations = route(&mappings, CLIENT_PORT, &[(peer(), OWNER_PORT)]);
    let burst = over(port, stations, &pools, &registration);
    let source = arena.acquire(PoolKind::ReadResponse);
    let mut end = End::new(
        burst,
        &view,
        source.expect("a buffer for the DATA payloads"),
    );
    let file = created(samples).expect("the samples file is created new");
    let start = Instant::now();
    let clock = || start.elapsed().as_micros() as u64;
    let mut out = std::io::BufWriter::new(file);
    run(&mut end, (&plan, &tape, &commit), &clock, &mut out)
        .unwrap_or_else(|reason| panic!("{reason}"));
    let file = out.into_inner().expect("the samples file is flushed");
    file.sync_all().expect("the samples file is synced");
    eprintln!("observe: raw-wire samples written");
    let (link, source) = end.into_parts();
    drop(source);
    eprintln!("observe: raw-wire transport {:?}", link.report());
    let _undone = teardown(link.into_port(), pools, registration, &arena);
    finish(env);
    drop(view);
    release(arena);
}

#[path = "raw_wire_tests.rs"]
mod tests;
