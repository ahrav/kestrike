//! The raw wire cases of a device kind's ceiling run: each object's datagrams between the pair's dataplane ports,
//! sent from prepared buffers, each one handed to the port's transport and taken from it by the case itself.
//!
//! [`the_owner_answers_prepared_datagrams`] runs on the owner host and [`the_client_times_prepared_datagrams`] on
//! the client host, each as root and alone in its process with `KESTRIKE_MAPPINGS` and `KESTRIKE_PEER`, the other
//! host's ENI address, as the port cases of `ena_hardware_tests` run. `KESTRIKE_MAPPINGS` names the `mappings`
//! file of the binder's state directory. A case writes each of its lines to standard error itself, past the test
//! harness's capture of a case's output, so a launcher reads them under the harness's own options. The responder
//! writes the line [`READY`] once its port is started and serves until a SIGTERM or until
//! `KESTRIKE_SERVE_SECONDS` pass (3,600 by default). The pinger starts behind that line and reads four more
//! environment values: `KESTRIKE_RAW_PLAN`, the file `measure-raw-pair plan` printed for the workload;
//! `KESTRIKE_RAW_TAPE`, the tape of the workload and the run's seed; `KESTRIKE_RAW_COMMIT`, the 40 lowercase
//! hexadecimal digits of the commit the executable was built from; and `KESTRIKE_RAW_SAMPLES`, an
//! absolute path that holds no entry and whose every directory, from the root down, root or the running user
//! owns and no other user can write (a directory under a shared `/tmp` is none), where the pinger creates the
//! raw samples file. A case fails, behind its port's teardown, where its transport started a recovery of the
//! port: the restart's pause stood inside the run's spans, the responder's as much as the pinger's. The pinger
//! writes `observe: raw-wire samples written` behind that check. So a samples file is a run's result only where
//! the pinger wrote that line and both cases passed, the responder closed behind the pinger. Each case writes at
//! its close its transport's report and the port's allowance counters as they stood before its first turn and
//! behind its last, both read outside every span.
//!
//! The rules the cases keep:
//!
//! - RAW-NO-CACHE: the port's transport is the one layer between a case and the wire. Each case brings its port
//!   up as the port cases do, hands the transport every datagram and reads every received one itself.
//! - EXCHANGE: a hit is one request datagram from the pinger and the object's DATA datagrams back. A fill is the
//!   request and one reply back, the object's DATA datagrams from the pinger, and one acknowledging datagram back.
//!   A request, a reply and an acknowledgment are [`HEADER_LEN`] bytes. An object of `body + metadata` bytes is
//!   `ceil((body + metadata) / 8192)` DATA datagrams, each the header and at most 8,192 bytes, the last one the
//!   rest. A DATA datagram's header names its place among its object's DATA datagrams, and an end counts each
//!   place once, at its place's length alone, and reads no order among them: an exchange is whole when every
//!   DATA datagram of its object arrived, and a datagram the path doubled or cut counts for nothing. The
//!   responder holds one exchange a slot and takes a request only where it is newer than the last one its slot
//!   took: of a later sequence of the same pinger, or of another pinger, which a request names by a word of
//!   eight bytes its pinger drew from the system's randomness at its start. So a second copy of a request and a
//!   request the path delivers behind a later one of its slot move nothing, a newer request replaces the slot's
//!   exchange, and a second pinger started against one responder is served. The word tells pingers apart and
//!   orders none: a request of an earlier pinger that the path delivers into a later pinger's run replaces its
//!   slot's exchange, which then ends as a row `lost` unless the responder had sent its last datagram. A
//!   pinger's sequences rise from one and do not wrap: each of a run's five parts holds [`PART_ROWS`] rows at
//!   most. The responder drops a request whose object is empty or longer than [`STRIPE`] DATA datagrams. The
//!   pinger takes a datagram only under its own word, its slot's sequence and the kind its slot awaits.
//! - PREPARED: every datagram leaves a header buffer that stood before the part: a request its slot's own, and
//!   a datagram of a queued run one of the end's [`BATCH`] batch headers, a copy of its slot's header that takes
//!   a DATA datagram's place at the send. A DATA datagram carries a range of one arena buffer filled before the
//!   part. A request's header takes its exchange's kind, sequence and object bytes at the send and holds its
//!   pinger's word from before the first part, and the responder answers under the header it received, with the
//!   answer's kind.
//! - FLOW: a header also holds its slot where the transport reads a request's wire slot, so an exchange's
//!   datagrams leave from the source port the transport gives that slot, in both directions. An exchange takes
//!   the lowest free slot, as a request of the cache does, so a rate part at depth `d` runs on the slots below
//!   `d`, the open part on the slots below its largest count in flight, and a part's exchanges leave over the
//!   source ports the transport gives the cache's requests at that depth. The match is by slot alone: each raw
//!   request is a datagram of its own, where the cache packs the GETs of one turn into datagrams that leave from
//!   their first GET's port. An exchange stays on one flow. So does a PUT of the cache, and a GET of the cache
//!   whose response is at most [`STRIPE`] DATA datagrams; the response of a longer GET changes its port from
//!   stripe to stripe, and the pinger refuses a plan with a longer object.
//! - SPAN: a row's `start_us` is the clock read at the send of its request, and its `end_us` the clock read
//!   behind the receive that returned the exchange's last datagram. A request the transport or the slots cannot
//!   take waits and keeps its intended send. Where [`PATIENCE_US`] pass in the open part with no exchange in
//!   flight and the due request still not taken, the run ends with that reason, behind its header line alone.
//!   An exchange that is not complete [`LOST_US`] after its send is a row `lost`: it ends at the turn that found
//!   it so, or at the datagram that arrives [`LOST_US`] or more behind the send, its last one or a fill's reply,
//!   behind which the pinger sends none of the fill's DATA datagrams. The slots, the batch headers and the rows'
//!   storage are reserved and touched before a part starts, the rows' storage before the port is brought up, and
//!   a part runs inside that memory.
//!
//! The samples file opens with one header line, which repeats the tape header's kind, seed and workload digest,
//! names the commit under `built_from` and states under `facts` each class's DATA datagrams and, as
//! `plan_sha256`, the SHA-256 of the plan file's bytes as the pinger read them, so a reader that holds the
//! workload tells a samples file made under its plan from one made under another. Behind it, as `tape_sha256`,
//! stands the SHA-256 of the tape file's bytes as the pinger read them, whole, before any section is cut: a
//! row carries its class and no key, so the plan's digest binds the sizes and the spans and the tape's binds
//! the keys, and a reader that builds the workload's tape tells a file made under a tape of other keys.
//!
//! The parts `open`, `hit-1`, `hit`, `fill-1` and `fill` follow the header, each opened by
//! `{"part":NAME,"depth":D,"begin_us":N}` and closed by `{"part":NAME,"end_us":N}` around its rows
//! `[intended_us,start_us,end_us,op,class,outcome]`. `open` holds the tape's open section for `steady_s` in the
//! tape's order, a key of the population as a hit and a key above it as a fill. A rate part holds its depth in
//! flight for `saturation_s`, hits over the saturation section's keys and fills over the load section's, and
//! holds its rows in the order they started, each intended at its start. It starts an exchange only on a turn
//! whose first clock read stands below `saturation_s` from its begin, a row's `start_us` being a later read of
//! that turn, and its `end_us` is read behind the end of the last exchange in flight, a lost one included, so
//! the depth holds over the first `saturation_s` of the part alone.
//!
//! One storage holds a part's rows: the rows of `saturation_s` at [`ROWS_PER_SECOND`] or the open part's rows,
//! whichever are more, and [`PART_ROWS`] rows at most, the most rows the tool `measure-raw-pair` reads of a
//! part, which are 512 MiB at the 16 bytes of a row. The pinger refuses, before it brings its port up, a tape
//! whose open section holds more rows inside `steady_s`, and refuses a rate part that fills the storage once the
//! part ends. Above a `saturation_s` of 111 seconds the [`PART_ROWS`] rows of a part, and not the reserve of
//! [`ROWS_PER_SECOND`], bound the rate a rate part can hold: [`PART_ROWS`] rows divided by `saturation_s`.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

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

/// The line the responder writes to standard error once its port answers.
const READY: &str = "observe: raw-wire responder ready";
/// The exchanges one end holds in flight at most, and the slots a request names.
const SLOTS: u32 = 1024;
/// How long behind its send an exchange that is not complete is lost.
const LOST_US: u64 = 1_000_000;
/// How long the open part waits, with no exchange in flight, for the transport to take its due request.
const PATIENCE_US: u64 = 60_000_000;
/// The slots one turn's loss scan reads at most.
const SCAN: u32 = 16;
/// The DATA datagrams of one stripe of the transport: the response of a GET of the cache to a longer object
/// changes its source port from stripe to stripe, which a raw exchange on one port would not follow. An end
/// also counts the DATA datagrams of an exchange in the 64 bits of one word.
const STRIPE: u32 = 64;
/// The rows a rate part reserves for each second it runs, [`PART_ROWS`] at most: the figure the raw volume case
/// reserves a second for the volume's commands, and no measured bound of the pair's ports. A rate part that
/// fills the storage ends the run with that reason, so a pair whose ports carry more exchanges a second shows
/// it.
const ROWS_PER_SECOND: u64 = 300_000;
/// The rows one part holds at most: the most rows the tool `measure-raw-pair` reads of a part, so the pinger
/// writes no part its reader refuses for its length.
const PART_ROWS: u64 = 1 << 25;
/// The longest `steady_s` and `saturation_s` of a plan, the longest duration of the workload's form.
const DURATION_MAX_S: u64 = 86_400;
// A row's stamp is 16 bytes, the figure the module's text states the storage of a part by.
const _: () = assert!(size_of::<Stamp>() == 16);
// A pinger's sequence is a `u32` that rises by one for each row of a run's five parts.
const _: () = assert!(5 * PART_ROWS < u32::MAX as u64);
/// The longest payload of a DATA datagram.
const DATA_LEN: u32 = FRAGMENT_LEN;
/// Where a raw header holds its slot, its sequence and its object's bytes, each four bytes in little-endian
/// order, its kind, a DATA datagram's place among its object's DATA datagrams, counted from zero, and its
/// pinger's word, eight bytes in little-endian order. The slot's low 16 bits also stand, in big-endian order, at
/// [`REQUEST_AT`], where the transport reads the wire slot it picks a datagram's source port by. Every other
/// byte is zero: the transport reads a raw datagram as no DATA fragment of the cache, so no stripe moves its
/// port.
const SLOT_AT: usize = 16;
const SEQUENCE_AT: usize = 20;
const TOTAL_AT: usize = 24;
const KIND: usize = 28;
const PLACE: usize = 29;
const PINGER_AT: usize = 32;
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
/// separated by single spaces. `sha256` is the SHA-256 of the plan's text as the reader was handed it, in 64
/// lowercase hexadecimal digits, which the samples header states.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    object_bytes: Vec<u64>,
    metadata_bytes: Vec<u64>,
    population_objects: u64,
    concurrency: u64,
    steady_s: u64,
    saturation_s: u64,
    sha256: String,
}

impl Plan {
    /// # Errors
    ///
    /// The first line that carries another name than its place's or a value of another form, a plan of another
    /// count of lines, a plan whose sizes name no class, more than 255 classes or another count of metadata
    /// sizes, or whose concurrency is zero, a plan whose concurrency is above [`SLOTS`], with that bound, and a
    /// plan whose `steady_s` or `saturation_s` lies outside 1 to [`DURATION_MAX_S`], with its name.
    /// The reader checks the form of `volume_gib` and `raw_flush` and keeps neither.
    fn read(text: &str) -> Result<Self, String> {
        let lines: Vec<&str> = text.lines().collect();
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
            sha256: {
                let digest = Sha256::digest(text.as_bytes());
                digest.iter().map(|byte| format!("{byte:02x}")).collect()
            },
        };
        if !matches!(value(7)?, "true" | "false") {
            return Err("the plan's raw_flush is neither true nor false".to_owned());
        }
        let classes = plan.object_bytes.len();
        let formed = lines.len() == PLAN.len()
            && (1..=255).contains(&classes)
            && plan.metadata_bytes.len() == classes
            && plan.concurrency > 0;
        if !formed {
            return Err("the plan's lines, classes or concurrency are outside its form".to_owned());
        }
        if plan.concurrency > u64::from(SLOTS) {
            return Err(format!(
                "the plan's concurrency is above the {SLOTS} slots of the raw wire"
            ));
        }
        for (at, seconds) in [(5, plan.steady_s), (6, plan.saturation_s)] {
            if !(1..=DURATION_MAX_S).contains(&seconds) {
                return Err(format!(
                    "the plan's {} is outside 1 to {DURATION_MAX_S} seconds",
                    PLAN[at]
                ));
            }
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

/// The rows of a tape the pinger runs. `members` is the header's text between `"form":1,` and its closing brace:
/// the kind, the seed and the workload's digest, which the samples header repeats byte for byte. `sha256` is the
/// SHA-256 of the tape's whole text as the reader was handed it, in 64 lowercase hexadecimal digits, which the
/// samples header states.
#[derive(Debug, PartialEq, Eq)]
struct Tape {
    members: String,
    load: Vec<Request>,
    open: Vec<Request>,
    saturation: Vec<Request>,
    sha256: String,
}

impl Tape {
    /// Reads a tape of form 1 and keeps, of its open section, the rows whose offset lies below `steady_us`.
    ///
    /// # Errors
    ///
    /// A first line that does not open with `{"form":1,` and close with a brace, whose members between the two
    /// the reader keeps as they stand; a section that does not open in the tape's order; a row of another form
    /// than its section's, or another count of rows than its section states; and a line behind the last
    /// section's rows.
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
                .ok_or_else(|| format!("the tape's section {name} does not open"))?;
            for _ in 0..count {
                let row = lines.next().and_then(|line| request(line, name));
                let row =
                    row.ok_or_else(|| format!("a row of the tape's section {name} does not read"))?;
                if name != "open" || row.offset_us < steady_us {
                    rows.push(row);
                }
            }
        }
        if lines.next().is_some() {
            return Err("a line stands behind the tape's last section".to_owned());
        }
        let [load, open, saturation] = sections;
        let digest = Sha256::digest(text.as_bytes());
        Ok(Self {
            members: members.to_owned(),
            load,
            open,
            saturation,
            sha256: digest.iter().map(|byte| format!("{byte:02x}")).collect(),
        })
    }
}

/// Reads a row of the tape's section `section` in form 1: `[null,"fill",key,class,1]` in `load`,
/// `[offset,"get",key,class,1]` in `open` and `[null,"get",key,class,1]` in `saturation`, each number in
/// digits alone. A row of another count of members, another operation, another last member or an offset of
/// the other form reads as none.
fn request(line: &str, section: &str) -> Option<Request> {
    let mut fields = line.strip_prefix('[')?.strip_suffix(']')?.split(',');
    let (offset, op, key, class, one) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    let operation = if section == "load" {
        "\"fill\""
    } else {
        "\"get\""
    };
    if op != operation || one != "1" || fields.next().is_some() {
        return None;
    }
    let number = |text: &str| {
        let digits = text.bytes().all(|byte| byte.is_ascii_digit());
        digits.then(|| text.parse::<u64>().ok()).flatten()
    };
    Some(Request {
        offset_us: match (section == "open", offset) {
            (true, digits) => number(digits)?,
            (false, "null") => 0,
            (false, _) => return None,
        },
        key: number(key)?,
        class: usize::try_from(number(class)?).ok()?,
    })
}

/// The DATA datagrams of an object of `total` bytes.
fn datagrams(total: u32) -> u32 {
    total.div_ceil(DATA_LEN)
}

/// Writes an exchange's kind, slot, sequence and object bytes into `header` and leaves its other bytes as they
/// stand: zero, but for the pinger's word of a pinger's header.
fn stamp(header: &mut [u8; HEADER_LEN], kind: u8, slot: u32, sequence: u32, total: u32) {
    header[SLOT_AT..SLOT_AT + 4].copy_from_slice(&slot.to_le_bytes());
    header[REQUEST_AT..REQUEST_AT + 2].copy_from_slice(&(slot as u16).to_be_bytes());
    header[SEQUENCE_AT..SEQUENCE_AT + 4].copy_from_slice(&sequence.to_le_bytes());
    header[TOTAL_AT..TOTAL_AT + 4].copy_from_slice(&total.to_le_bytes());
    header[KIND] = kind;
}

/// What a raw datagram's header states: its kind, slot, sequence and object bytes, a DATA datagram's place
/// among its object's DATA datagrams, and its pinger's word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamped {
    kind: u8,
    slot: u32,
    sequence: u32,
    total: u32,
    place: u8,
    pinger: u64,
}

/// What the header of a raw datagram states, or `None` for one shorter than a header.
fn stamped(datagram: &[u8]) -> Option<Stamped> {
    let header = datagram.first_chunk::<HEADER_LEN>()?;
    let word = |at: usize| {
        u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    Some(Stamped {
        kind: header[KIND],
        slot: word(SLOT_AT),
        sequence: word(SEQUENCE_AT),
        total: word(TOTAL_AT),
        place: header[PLACE],
        pinger: u64::from(word(PINGER_AT)) | (u64::from(word(PINGER_AT + 4)) << 32),
    })
}

/// What one end holds for one slot: the header of the exchange the slot serves and the run of datagrams the end
/// still sends and awaits for it.
#[derive(Debug, Clone, Copy)]
struct Slot {
    header: [u8; HEADER_LEN],
    /// The pinger's word, the sequence and the object bytes of the slot's exchange: on the responder, of the
    /// request the slot took last.
    pinger: u64,
    sequence: u32,
    total: u32,
    /// The datagrams of the slot's run the end has still to send, and the payload bytes they carry in all.
    out: u32,
    out_bytes: u32,
    /// Whether the slot stands in the sending order.
    queued: bool,
    /// The kind the end awaits for the slot, zero for none, and how many datagrams of it.
    awaits: u8,
    awaited: u32,
    /// The places of the awaited DATA datagrams that arrived, one bit each.
    seen: u64,
    /// The pinger's row of the slot's exchange.
    row: usize,
}

impl Slot {
    /// Makes the slot await `awaited` datagrams of `kind`, none of them arrived.
    fn await_run(&mut self, kind: u8, awaited: u32) {
        (self.awaits, self.awaited, self.seen) = (kind, awaited, 0);
    }

    /// Counts one arrived datagram of the awaited kind, of `len` bytes, and returns whether the awaited run is
    /// whole. A datagram counts at its own length alone: a reply and an acknowledgment at a header's, a DATA
    /// datagram at the header and its place's payload, [`DATA_LEN`] bytes or the object's rest. A DATA datagram
    /// counts once for its place: a second one of a place, and one of a place past the run's datagrams, counts
    /// for nothing. The awaited DATA datagrams are [`STRIPE`] at most, one bit of `seen` each.
    fn arrived(&mut self, place: u8, len: usize) -> bool {
        let mut payload = 0;
        if self.awaits == DATA {
            let places = (self.awaited + self.seen.count_ones()).min(u64::BITS);
            if u32::from(place) >= places || self.seen & (1 << place) != 0 {
                return false;
            }
            let before = u32::from(place) * DATA_LEN;
            payload = self.total.saturating_sub(before).min(DATA_LEN) as usize;
        }
        if len != HEADER_LEN + payload {
            return false;
        }
        if self.awaits == DATA {
            self.seen |= 1 << place;
        }
        self.awaited -= 1;
        self.awaited == 0
    }
}

/// One end of the raw wire: the transport, its receive pool, the buffer every DATA payload is a range of, its
/// slots with the order in which their runs leave, and the headers of one batch of a queued run's datagrams.
struct End<'p, 'a, D> {
    link: D,
    pool: &'p PacketPool<'a>,
    source: Buffer<'a>,
    slots: Vec<Slot>,
    sending: VecDeque<u32>,
    heads: [[u8; HEADER_LEN]; BATCH],
}

impl<'p, 'a, D: Datagrams<'a>> End<'p, 'a, D> {
    /// An end over `link` with [`SLOTS`] idle slots, whose headers a slot's first exchange stamps, and whose
    /// DATA payloads are ranges of `source`, which the end fills with a pattern.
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
        let idle = Slot {
            header: [0; HEADER_LEN],
            pinger: 0,
            sequence: 0,
            total: 0,
            out: 0,
            out_bytes: 0,
            queued: false,
            awaits: 0,
            awaited: 0,
            seen: 0,
            row: 0,
        };
        Self {
            link,
            pool,
            source,
            slots: vec![idle; SLOTS as usize],
            sending: VecDeque::with_capacity(SLOTS as usize),
            heads: [[0; HEADER_LEN]; BATCH],
        }
    }

    /// The transport and the source buffer, for the teardown behind the last turn.
    fn into_parts(self) -> (D, Buffer<'a>) {
        (self.link, self.source)
    }

    /// Makes this end a pinger's: every slot's header holds `word`, which each of its requests then names its
    /// pinger by, and the end takes the datagrams answered under that word alone.
    fn name_pinger(&mut self, word: u64) {
        for slot in &mut self.slots {
            slot.pinger = word;
            slot.header[PINGER_AT..PINGER_AT + 8].copy_from_slice(&word.to_le_bytes());
        }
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

    /// Hands the transport up to [`BATCH`] datagrams of the queued runs, in order, each under a batch header,
    /// and moves each run by what the transport took. A DATA datagram's header names its place, the object's
    /// DATA datagrams less the ones its run has still to send, and the datagram carries the first bytes of the
    /// source, [`DATA_LEN`] of them or the run's rest.
    ///
    /// # Panics
    ///
    /// When the transport fails the send.
    fn flush(&mut self) {
        let mut lens = [0; BATCH];
        let mut count = 0;
        'runs: for &slot in &self.sending {
            let run = &self.slots[slot as usize];
            let first = match stamped(&run.header) {
                Some(header) if header.kind == DATA => {
                    datagrams(header.total).saturating_sub(run.out)
                }
                _ => 0,
            };
            let mut bytes = run.out_bytes;
            for at in 0..run.out {
                if count == BATCH {
                    break 'runs;
                }
                self.heads[count] = run.header;
                self.heads[count][PLACE] = (first + at) as u8;
                lens[count] = bytes.min(DATA_LEN);
                bytes -= lens[count];
                count += 1;
            }
        }
        if count == 0 {
            return;
        }
        let header: &[u8] = &[];
        let mut batch = [Outgoing {
            peer: PeerId(0),
            header,
            payload: [Payload::EMPTY; 2],
        }; BATCH];
        for (at, datagram) in batch.iter_mut().enumerate().take(count) {
            datagram.header = &self.heads[at];
            let len = lens[at] as usize;
            if let Some(range) = self.source.source(0..len).filter(|_| len > 0) {
                datagram.payload[0] = Payload::Retained(range);
            }
        }
        let sent = self.link.send(&batch[..count]);
        let mut taken =
            sent.unwrap_or_else(|error| panic!("the transport failed a send: {error:?}"));
        while let Some(&slot) = self.sending.front() {
            let run = &mut self.slots[slot as usize];
            let moved = taken.min(run.out as usize);
            run.out_bytes = run
                .out_bytes
                .saturating_sub((moved as u32).saturating_mul(DATA_LEN));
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
    /// fill request with a reply, and with an acknowledgment once the slot has received every DATA datagram of
    /// the object under the request's sequence, each place once. A request whose object is empty or longer than
    /// [`STRIPE`] DATA datagrams is dropped, and so is a request that is no newer than the last one its slot
    /// took: one of the same pinger under that sequence or an earlier one, a second copy and a request the path
    /// delivered late among them. A slot that took none takes any, a pinger's first sequence being one. Any
    /// other datagram is dropped.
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
            let Some(read) = stamped(lease.bytes()) else {
                continue;
            };
            let Some(run) = self.slots.get_mut(read.slot as usize) else {
                continue;
            };
            match read.kind {
                HIT | FILL => {
                    let data = datagrams(read.total);
                    let stale = read.pinger == run.pinger && read.sequence <= run.sequence;
                    if data == 0 || data > STRIPE || stale {
                        continue;
                    }
                    run.header.copy_from_slice(&lease.bytes()[..HEADER_LEN]);
                    (run.pinger, run.sequence, run.total) =
                        (read.pinger, read.sequence, read.total);
                    if read.kind == HIT {
                        run.await_run(0, 0);
                        self.queue(read.slot, DATA, data, read.total);
                    } else {
                        run.await_run(DATA, data);
                        self.queue(read.slot, REPLY, 1, 0);
                    }
                }
                DATA if (run.pinger, run.sequence) == (read.pinger, read.sequence)
                    && run.awaits == DATA
                    && run.awaited > 0
                    && run.arrived(read.place, lease.bytes().len()) =>
                {
                    run.awaits = 0;
                    self.queue(read.slot, ACK, 1, 0);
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
    /// The rows a part holds at most: the touched rows of the reserved storage, [`PART_ROWS`] at most.
    room: usize,
    /// The sequence of the last exchange: the count of the run's exchanges so far.
    sequence: u32,
    /// The exchanges in flight.
    live: usize,
}

impl<'e, 'p, 'a, D: Datagrams<'a>> Pinger<'e, 'p, 'a, D> {
    /// A pinger over `end` with every slot free, which keeps a part's rows in the storage of `rows`: as many
    /// rows as `rows` holds, each touched, whatever more its allocation has room for.
    fn new(end: &'e mut End<'p, 'a, D>, totals: Vec<u32>, mut rows: Vec<Stamp>) -> Self {
        let room = room(rows.len());
        rows.clear();
        Self {
            end,
            totals,
            free: (0..SLOTS).map(Reverse).collect(),
            used: 0,
            scan: 0,
            room,
            rows,
            sequence: 0,
            live: 0,
        }
    }

    /// Sends the request of one exchange from the lowest free slot and opens its row, or returns `false` with
    /// nothing sent while no slot is free, the transport takes no datagram or the rows' storage is full. The
    /// clock is read at the send. A request the transport did not take is followed by the transport's own turn,
    /// so no send stands between a post the device left uncertain and the turn that settles it.
    ///
    /// # Panics
    ///
    /// When the transport fails the send.
    fn start(&mut self, fill: bool, class: usize, clock: &impl Fn() -> u64) -> bool {
        let room = self.rows.len() < self.room;
        let Some(&Reverse(slot)) = self.free.peek().filter(|_| room) else {
            return false;
        };
        let (total, sequence) = (self.totals[class], self.sequence + 1);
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
            self.end.link.reclaim();
            return false;
        }
        let run = &mut self.end.slots[slot as usize];
        (run.sequence, run.total, run.row, run.out) = (sequence, total, self.rows.len(), 0);
        match fill {
            true => run.await_run(REPLY, 1),
            false => run.await_run(DATA, datagrams(total)),
        }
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

    /// Ends the exchange of `slot` at `end_us`, lost or complete, takes what is left of its run out of the
    /// sending order and frees the slot.
    fn close(&mut self, slot: u32, end_us: u64, lost: bool) {
        let run = &mut self.end.slots[slot as usize];
        run.await_run(0, 0);
        run.out = 0;
        if std::mem::take(&mut run.queued) {
            self.end.sending.retain(|queued| *queued != slot);
        }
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
    /// each exchange whose last datagram the batch held: the last DATA datagram of a hit, each place counted
    /// once, and the acknowledgment of a fill. A fill's reply queues the object's DATA datagrams. Where the
    /// reading stands [`LOST_US`] or more behind the exchange's send, the exchange is lost at that reading,
    /// at its last datagram or at a fill's reply, which then queues nothing. A datagram of no exchange in flight
    /// is dropped, and so is one of another pinger's word or of another length than its kind's and place's.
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
            let Some(lease) = lease.take() else { continue };
            let Some(read) = stamped(lease.bytes()) else {
                continue;
            };
            let Some(run) = self.end.slots.get_mut(read.slot as usize) else {
                continue;
            };
            let stood = (run.pinger, run.sequence, run.awaits);
            if stood != (read.pinger, read.sequence, read.kind) || run.awaited == 0 {
                continue;
            }
            if !run.arrived(read.place, lease.bytes().len()) {
                continue;
            }
            let late = end_us.saturating_sub(self.rows[run.row].start_us) >= LOST_US;
            if read.kind == REPLY && !late {
                run.await_run(ACK, 1);
                let total = self.totals[usize::from(self.rows[run.row].class)];
                self.end.queue(read.slot, DATA, datagrams(total), total);
            } else {
                self.close(read.slot, end_us, late);
            }
        }
    }

    /// Runs the open part: row `i` of `rows` is sent at the first turn at or behind its intended send, the part's
    /// begin plus its offset, on which a slot and the transport take it, a key below `population` as a hit and
    /// any other as a fill. Returns the part's begin and end, with the rows in `self.rows` in the tape's order.
    ///
    /// # Errors
    ///
    /// [`PATIENCE_US`] of turns on which no exchange was in flight and the due request was not taken. A request
    /// that waits for a slot, with every slot's exchange in flight, and a row that is not yet due do not count.
    fn open(
        &mut self,
        population: u64,
        rows: &[Request],
        clock: &impl Fn() -> u64,
    ) -> Result<(u64, u64), String> {
        self.rows.clear();
        (self.used, self.scan) = (0, 0);
        let begin_us = clock();
        let mut next = 0;
        let mut idle_since = None;
        while next < rows.len() || self.live > 0 {
            let now_us = clock();
            self.expire(now_us);
            let mut due = false;
            while next < rows.len() && begin_us + rows[next].offset_us <= now_us {
                due = !self.start(rows[next].key >= population, rows[next].class, clock);
                if due {
                    break;
                }
                next += 1;
            }
            if due && self.live == 0 {
                let since_us = *idle_since.get_or_insert(now_us);
                if now_us - since_us >= PATIENCE_US {
                    return Err(format!(
                        "the open part's row {next} was not taken for {} seconds with no exchange in flight",
                        PATIENCE_US / 1_000_000
                    ));
                }
            } else {
                idle_since = None;
            }
            self.end.flush();
            self.receive(clock);
        }
        Ok((begin_us, clock()))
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
        || tape.open.is_empty()
        || tape.saturation.is_empty()
        || rows.clone().any(|row| row.class >= totals.len())
    {
        return Err("the tape holds an empty section or a row of no class of the plan".to_owned());
    }
    Ok(totals)
}

/// The rows a part holds at most in a storage of `rows` touched rows: the storage's own, [`PART_ROWS`] at most.
fn room(rows: usize) -> usize {
    rows.min(PART_ROWS as usize)
}

/// The rows of the storage for a plan of `saturation_s` and a tape that holds `open` rows inside `steady_s`:
/// the rows of `saturation_s` at [`ROWS_PER_SECOND`], [`PART_ROWS`] at most, or the open part's rows, whichever
/// are more.
///
/// # Errors
///
/// An open part of more than [`PART_ROWS`] rows.
fn part_rows(saturation_s: u64, open: usize) -> Result<usize, String> {
    let open = open as u64;
    if open > PART_ROWS {
        return Err(format!(
            "the tape's open section holds {open} rows inside steady_s, above the {PART_ROWS} rows of a part"
        ));
    }
    let rate_rows = saturation_s.saturating_mul(ROWS_PER_SECOND).min(PART_ROWS);
    Ok(rate_rows.max(open) as usize)
}

/// Reserves and touches the storage of one part's rows for a plan and a tape [`totals`] takes, and returns it
/// holding the rows [`part_rows`] states, which are the rows a part runs in. The pinger case calls it before it
/// brings its port up, so a plan whose rows find no memory starts no port and creates no file.
///
/// # Errors
///
/// What [`totals`] and [`part_rows`] refuse, and no memory for the rows.
fn reserved(plan: &Plan, tape: &Tape) -> Result<Vec<Stamp>, String> {
    totals(plan, tape)?;
    let rows = part_rows(plan.saturation_s, tape.open.len())?;
    let mut stamps = Vec::new();
    let reserved = stamps.try_reserve_exact(rows);
    reserved.map_err(|_| format!("no memory for the {rows} rows of a part"))?;
    stamps.resize(rows, Stamp::default());
    Ok(stamps)
}

/// Runs the five parts in the file's order from `end`, each part's rows in the storage of `rows`, and writes
/// the samples file to `out`, each part's rows behind the part.
///
/// # Errors
///
/// What [`totals`] refuses, a storage shorter than the open part, an open part whose due request the transport
/// did not take for [`PATIENCE_US`], a rate part that filled the storage of its rows, and a failed write to
/// `out`. Only the first two stand ahead of the header line.
fn run<'a, D: Datagrams<'a>>(
    end: &mut End<'_, 'a, D>,
    (plan, tape, commit): (&Plan, &Tape, &str),
    rows: Vec<Stamp>,
    clock: &impl Fn() -> u64,
    out: &mut impl Write,
) -> Result<(), String> {
    let totals = totals(plan, tape)?;
    let counts: Vec<String> = totals
        .iter()
        .map(|total| datagrams(*total).to_string())
        .collect();
    let header = format!(
        "{{\"raw\":\"wire\",{},\"built_from\":\"{commit}\",\"facts\":{{\"data_datagrams\":[{}],\"plan_sha256\":\"{}\",\"tape_sha256\":\"{}\"}}}}",
        tape.members,
        counts.join(","),
        plan.sha256,
        tape.sha256
    );
    let mut pinger = Pinger::new(end, totals, rows);
    if pinger.room < tape.open.len() {
        return Err(format!(
            "the storage of {} rows is shorter than the open part",
            pinger.room
        ));
    }
    let unwritten = |error: std::io::Error| format!("the samples file is not written: {error}");
    writeln!(out, "{header}").map_err(unwritten)?;
    let steady = pinger.open(plan.population_objects, &tape.open, clock)?;
    part(out, ("open", 0), steady, &pinger.rows, Some(&tape.open)).map_err(unwritten)?;
    let duration_us = plan.saturation_s.saturating_mul(1_000_000);
    for (name, section, fill, depth) in [
        ("hit-1", &tape.saturation, false, 1),
        ("hit", &tape.saturation, false, plan.concurrency),
        ("fill-1", &tape.load, true, 1),
        ("fill", &tape.load, true, plan.concurrency),
    ] {
        let span = pinger.closed(section, fill, depth as usize, duration_us, clock);
        if pinger.rows.len() >= pinger.room {
            return Err(format!(
                "the part {name} filled the storage of its {} rows",
                pinger.room
            ));
        }
        part(out, (name, depth), span, &pinger.rows, None).map_err(unwritten)?;
    }
    out.flush().map_err(unwritten)
}

/// Refuses a run whose transport started a recovery of its port: the restart's pause, and the memory it takes,
/// stood inside the spans of the exchanges then in flight, so the run's rows are no ceiling's.
fn unrecovered(resets: u64) -> Result<(), String> {
    match resets {
        0 => Ok(()),
        resets => Err(format!(
            "the transport started {resets} recoveries of its port inside the run"
        )),
    }
}

/// Whether `commit` is the 40 lowercase hexadecimal digits of a commit.
fn names_a_commit(commit: &str) -> bool {
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    commit.len() == 40 && commit.bytes().all(digit)
}

/// Checks the samples path ahead of the port's start: an absolute path with no entry, whose every directory,
/// from the root down, root or the running user owns and no other user can write, so no other user can replace
/// an entry on the path before the file's creation.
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
    vacant(samples)
}

/// Whether the samples path holds no entry: its lookup, which follows no link at the name, finds nothing there.
///
/// # Errors
///
/// An entry at the path, and a lookup that fails for another reason than a missing entry, a parent that is no
/// directory or a name too long among them, which the file's creation behind the port's start would fail on.
fn vacant(samples: &Path) -> Result<(), String> {
    match samples.symlink_metadata() {
        Ok(_) => Err("KESTRIKE_RAW_SAMPLES names a path that holds an entry".to_owned()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "KESTRIKE_RAW_SAMPLES names a path that does not read: {error}"
        )),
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

/// The word a pinger names itself by: eight bytes of the system's randomness, so two pingers share it only where
/// two such draws are equal, whatever their hosts' clocks and process numbers read.
fn pinger_word() -> std::io::Result<u64> {
    let mut word = [0; 8];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut word)?;
    Ok(u64::from_le_bytes(word))
}

/// Writes `line` to standard error itself, past the test harness's capture of what a case prints through the
/// print macros, so a launcher reads the line while the case runs and behind a case that passed. A write that
/// fails is returned and unwinds nothing, so it stands in no teardown's way.
fn observe(line: std::fmt::Arguments<'_>) -> std::io::Result<()> {
    writeln!(std::io::stderr().lock(), "{line}")
}

/// The responder of the raw wire: it brings the owner host's port up, writes [`READY`] to standard error and
/// answers each request of the pinger from prepared buffers until a SIGTERM or the serving time ends it, then
/// stops the port with its proof and tears down in order. Behind the teardown it fails where one of its lines
/// did not reach standard error, having served no turn and written no further line where the readiness line did
/// not, and where its transport started a recovery of the port.
#[test]
#[ignore = "needs a cell: root, the owner host's dataplane ENI bound by kestrike-bind and named by KESTRIKE_MAPPINGS, and KESTRIKE_PEER"]
fn the_owner_answers_prepared_datagrams() {
    let seconds: u64 =
        std::env::var("KESTRIKE_SERVE_SECONDS").map_or(3600, |text| text.parse().unwrap());
    let (mappings, _lock) = mappings();
    dataplane!(mappings, env, arena, registration, view, pools, port);
    let before = port.allowances();
    let stations = route(&mappings, OWNER_PORT, &[(peer(), CLIENT_PORT)]);
    let burst = over(port, stations, &pools, &registration);
    let source = arena.acquire(PoolKind::ReadResponse);
    let mut end = End::new(
        burst,
        &view,
        source.expect("a buffer for the DATA payloads"),
    );
    let mut serving = Serving::start(Duration::from_secs(seconds));
    let ready = observe(format_args!("{READY}"));
    while ready.is_ok() && serving.keep() {
        end.answer();
    }
    drop(serving);
    let (link, source) = end.into_parts();
    drop(source);
    let report = link.report();
    let port = link.into_port();
    let after = port.allowances();
    let told = match ready {
        Ok(()) => observe(format_args!("observe: raw-wire transport {report:?}")).and_then(|()| {
            observe(format_args!(
                "observe: raw-wire allowances before {before:?} after {after:?}"
            ))
        }),
        Err(_) => Ok(()),
    };
    let _undone = teardown(port, pools, registration, &arena);
    finish(env);
    drop(view);
    release(arena);
    ready
        .and(told)
        .expect("the case's lines reach standard error");
    unrecovered(report.resets).unwrap_or_else(|reason| panic!("{reason}"));
}

/// The pinger of the raw wire: against the responder, the tape's open section and the four rate parts run from
/// prepared buffers, and the samples file holds a row for each exchange. Before it brings its port up, the case
/// reads its inputs, checks the samples path, a path with no entry whose every directory no other user can
/// write, and reserves the rows' storage, which refuses a plan and a tape [`totals`] or [`part_rows`] refuses.
/// It creates the samples file once the port is started. What ends the run behind that, a file that is not
/// created or not written, an open part whose due request the transport does not take and a rate part that
/// fills the rows' storage, fails the case behind the port's teardown, as a recovery of the port inside the run
/// does, and the case writes its last line, `observe: raw-wire samples written`, only where none of them did.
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
    let rows = reserved(&plan, &tape).unwrap_or_else(|reason| panic!("{reason}"));
    let word = pinger_word().unwrap_or_else(|error| panic!("/dev/urandom: {error}"));
    let (mappings, _lock) = mappings();
    dataplane!(mappings, env, arena, registration, view, pools, port);
    let before = port.allowances();
    let stations = route(&mappings, CLIENT_PORT, &[(peer(), OWNER_PORT)]);
    let burst = over(port, stations, &pools, &registration);
    let source = arena.acquire(PoolKind::ReadResponse);
    let mut end = End::new(
        burst,
        &view,
        source.expect("a buffer for the DATA payloads"),
    );
    end.name_pinger(word);
    let file = created(samples);
    let written = file
        .map_err(|error| format!("the samples file is not created new: {error}"))
        .and_then(|file| {
            let start = Instant::now();
            let clock = || start.elapsed().as_micros() as u64;
            let mut out = std::io::BufWriter::new(file);
            run(&mut end, (&plan, &tape, &commit), rows, &clock, &mut out)?;
            let file = out.into_inner();
            let file = file.map_err(|error| format!("the samples file is not flushed: {error}"))?;
            file.sync_all()
                .map_err(|error| format!("the samples file is not synced: {error}"))
        });
    let (link, source) = end.into_parts();
    drop(source);
    let report = link.report();
    let port = link.into_port();
    let after = port.allowances();
    let told = observe(format_args!("observe: raw-wire transport {report:?}")).and_then(|()| {
        observe(format_args!(
            "observe: raw-wire allowances before {before:?} after {after:?}"
        ))
    });
    let _undone = teardown(port, pools, registration, &arena);
    finish(env);
    drop(view);
    release(arena);
    written.unwrap_or_else(|reason| panic!("{reason}"));
    unrecovered(report.resets).unwrap_or_else(|reason| panic!("{reason}"));
    told.and_then(|()| observe(format_args!("observe: raw-wire samples written")))
        .expect("the case's lines reach standard error");
}

#[path = "raw_wire_tests.rs"]
mod tests;
