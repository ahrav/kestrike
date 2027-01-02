//! The production physical-clock provider: a reader of the bounded-clock daemon's protocol v2 segment, a file of 80 bytes the daemon rewrites in place.
//!
//! The segment: a 16-byte header of magic (8 bytes), segment size (`u32`), layout version (`u16`) and a 16-bit generation, then a 64-byte body of the `as_of` and `void_after` instants on `CLOCK_MONOTONIC_COARSE` (each `i64` seconds and `i64` nanoseconds), the bound on `CLOCK_REALTIME`'s error at `as_of` (`i64` nanoseconds), the hypervisor's disruption marker (`u64`), the drift rate in parts per billion (`u32`), the clock status (`i32`), the disruption-support flag (`u8`) and seven bytes of padding. The reader decodes it as little-endian, as the daemon writes it on x86-64 and little-endian AArch64 hosts; on a big-endian AArch64 host the magic never matches, so every header reads as rewriting and no reading is trusted.
//! The daemon writes the body between two generation stores, odd before and even after, skips zero on rollover, writes zero when it wipes the file, and rewrites the same path in place on restart, so a descriptor opened once stays valid.
//!
//! Each attempt reads the header, the body and the header again, three `pread` calls into stack buffers, and accepts the body only when both generations are equal, even and nonzero; it then reads `CLOCK_MONOTONIC` (m0), `CLOCK_REALTIME` and the suspend bracket `CLOCK_MONOTONIC` (m1), `CLOCK_BOOTTIME` (b), `CLOCK_MONOTONIC` (m2), which places the boot offset in `[b - m2, b - m1]`, with the lower bound raised to zero because boot time never runs behind monotonic time; a short read, a torn or rewritten body or a bracket wider than the validated limit fails the attempt. After at most `read_attempts` failed attempts the reader re-evaluates its cached snapshot with one more clock read. The snapshot is the last consistent header and body any attempt read, so a restarted daemon's sequence that returns to a cached generation still replaces the body.
//! Every bracket since construction, the one construction takes included, is compared with the one before it: a lower bound above the previous upper bound shows a suspend between them. Behind such a bracket, and behind the first one, the reader samples `CLOCK_REALTIME` and then `CLOCK_MONOTONIC` (m3) once more, which stand for the realtime sample, m1 and m2 of that reading. From then on only a snapshot whose `as_of` lies at or after m3 is trusted, so before any suspend shows it is one the daemon wrote after the reader was constructed. Jitter between the three clock reads, within the validated limit, only widens a bracket and never marks a reading untrusted.
//! The daemon's bound speaks of the realtime clock at `as_of`, and the reading lays it around a later realtime sample, so a realtime clock that somebody set between the two makes the reading wrong by the whole step. `clock_gettime(2)` says which adjustments reach which clock: the incremental ones of adjtime(3) and NTP reach `CLOCK_REALTIME` and `CLOCK_MONOTONIC` alike, and a discontinuous jump reaches the first alone. So a step or a suspend moves the distance of the two. That a time service's steering leaves it still to the nanosecond is how Linux was seen to behave, and no promise of that page; where the distance moves in any other way the brackets may cease to meet as well, and the reader trusts less often. The samples m0 and m1 stand around the realtime one and place that distance in `[real - m1, real - m0]`, the realtime bracket. One that shares no value with what the earlier ones share shows a step, and from then on only a snapshot whose `as_of` lies after that bracket's m2 is trusted: one of that very nanosecond can precede the step. Where every older check passes, a snapshot that the step's floor alone refuses reads `NoWriterUpdate`. A snapshot that the floor of the construction, of a suspend or of a writer's admission refuses, or that is the remembered one found ahead of the clock, keeps the name it has without a step: `Suspended` where a bracket has shown a suspend, and `NoWriterUpdate` otherwise. `Reader::clocks` states which steps stay unseen, and `Reader::unseen` what a trusted reading adds to its error for them.
//! The validated limit holds for the realtime bracket as for the suspend bracket: an attempt whose realtime bracket is wider fails, and the next one samples anew. The limits on the snapshot's age and on the attempt's time hold as they do without it. An `as_of` says when the daemon wrote, and not when its source measured. A snapshot behind a step can therefore carry a bound of before it, and the reader trusts that: behind a step that showed, it is the one thing that the comparison does not reach.
//! A reading is trusted only when the snapshot's status is synchronized or free-running, its `as_of` lies at or before m1 and its void-after instant at or after it, disruption support is on, the hypervisor's marker equals the snapshot's, neither construction nor a detected suspend or step separates `as_of` from now, the snapshot is not the last one that a reading found ahead of the clock, and `Host::writer_stores_ordered` returned `true` at both ends of the attempt that read the snapshot; the bound then grows from `as_of` to m1 by the drift rate with integer ceiling arithmetic in `u128`, and by what the realtime brackets can hide of a step. The fine m1, read after the realtime sample, lies at or after the coarse clock the daemon's instants use, so the growth covers the realtime sample.
//! The reader keeps the generation and body of the last snapshot that a reading found ahead of the clock, and no later reading trusts that generation and body. A reading finds a snapshot ahead where an attempt yields the body and the monotonic sample the attempt takes behind its three reads lies before the body's `as_of`. The attempt keeps the pair whatever the reading then returns: a reading whose every bracket fails returns `UnboundedBracket`, a reading that reaches the `as_of` check with m1 before `as_of` returns `Malformed`, and a reading whose thread stood still until m1 had passed `as_of` returns the cause that the remembered pair reports. Every m1 is sampled behind the attempt that yielded the snapshot it judges, so a snapshot that reads `Malformed` at the `as_of` check is the pair the reader keeps. The daemon stamps `as_of` on the coarse clock, which never leads the fine one, so an `as_of` after a sample taken behind the body's reads does not date the body's write and shows no writer update since construction. At a reading whose m1 has passed that `as_of`, the remembered generation and body report `Suspended` where a bracket has shown a suspend and `NoWriterUpdate` otherwise, where every earlier check passes. A snapshot that differs in its generation or in one field of its body is judged by its own `as_of`, also one below the remembered `as_of`. A restarted daemon that publishes the remembered generation with every field of the remembered body is not told from the refused bytes: every reading of that publication reports `NoWriterUpdate` or `Suspended`, until a publication that differs in the generation or in one field. The memory stands outside the bracket chain, and a detected suspend keeps it. The reader keeps one pair, and nothing but a later snapshot found ahead replaces it. Two limits. A snapshot found ahead and then displaced by a later one found ahead is judged by its `as_of` alone if it returns. A snapshot whose `as_of` lay ahead of the clock when the reader set its floor, at construction, at a detected suspend or step or at the admission of a writer, and that no reading read while it was ahead, is judged by its `as_of` alone; an attempt that yields no body, one longer than one second among them, reads no snapshot.
//! A reading names only the first check that fails. `Reader::inputs` answers for the two inputs apart from that verdict: whether a snapshot stands, and whether the marker device gives the snapshot's marker. It reads the marker device once and changes neither the snapshot nor the bracket chain, so every reading is the one the reader takes without it.
//!
//! On 64-bit Linux, x86-64 and AArch64 construct a reader, and every other architecture refuses. The consistency check rests on one fact per target: the executing CPU observes the kernel's loads inside the three `pread` calls in system-call order. x86-64 orders loads with loads. On AArch64 `Reader::attempt` calls `order_loads`, a `dmb ishld`, after the first header read and after the body read, and `dmb ishld` orders the executing CPU's loads inside one `pread` before its loads inside the next. The system-call entry and the exception return are context-synchronization events; the barrier alone supplies the memory order between the calls.
//!
//! On x86-64 the reader assumes every CPU observes the daemon's stores in order: odd generation, body, even generation. A violation can let an attempt accept parts of two updates between equal even generations. On AArch64 `LinuxHost::writer_stores_ordered` returns `true` only while [`Writer::ordered`](super::clock_writer::Writer::ordered) admits the segment's writer: a root-owned record names a living process, and the SHA-256 of that process's executable matches an entry of `AUDITED_WRITERS`. An audited writer executes a barrier between its odd generation store and its body stores and stores the even generation with release ordering. A reader that loads a store of a new body and then loads the generation after `order_loads` observes the odd generation or a later one. A reader that loads an even generation and then loads the body after `order_loads` observes every body store of that generation. Two equal even generations around a body therefore bracket one whole publication. `Reader::attempt` calls `writer_stores_ordered` before the first header read and, after a third `order_loads`, after the last. When either call returns `false`, the attempt marks its body unordered and drops a snapshot from an ordered attempt; a reading over an unordered snapshot reports `UnorderedWriter` when every other check passes. On both targets the reader assumes, as the Linux scheduler's program-order notes state, that a task's release and acquire chain across a CPU migration, through the runqueue locks for a runnable task and through the `on_cpu` store and load for a woken one, keeps the program order of two reads the migration separates, since each attempt runs on one OS thread. It assumes the counter read behind `clock_gettime` is ordered with the reader's loads: on AArch64, after earlier loads by the read barrier that opens the vDSO's seqcount read and the control dependency from the vDSO's later clock-mode load into the instruction barrier before the counter read, or into the counter read itself on hardware whose counter read is self-synchronizing, and before later loads by the address dependency after it together with the read barrier of the seqcount retry; on x86-64, by the vDSO's ordered `rdtsc` read; and on either target by the kernel's own counter read when `clock_gettime` falls back to the system call. It assumes `pread` on the segment's tmpfs file copies with explicit loads from the shared page on the executing CPU. On x86-64 it assumes that each header read takes the 16-bit generation from one daemon store. On AArch64 a kernel may copy the header byte by byte, so a header read may take the generation's two bytes from two stores. The generation steps from 65,535 to 2 and skips 0, so its low byte repeats after 127 updates at the earliest. An attempt that yields a body lasts at most one second, and the reader assumes that the daemon, which updates about ten times a second, updates fewer than 127 times in that second; equal low bytes in the two header reads then come from one store. For a reader that loads one generation byte, herd7's `aarch64.cat` with mixed-size accesses reads `Never` for a mixed body across one update of the audited writer; two or more updates inside one attempt rest on this argument. On x86-64 it assumes that the daemon updates fewer than 32,767 times, the number of nonzero even generations, within the one second that an attempt yielding a body lasts, so a 16-bit generation cannot return to its first value inside such an attempt. On both targets `Reader::attempt` samples `CLOCK_MONOTONIC` before its first call of `writer_stores_ordered` and after its second. An attempt that took longer than one second yields no body: it returns `Attempt::Retry` where a shorter attempt returns `Attempt::Fresh` or `Attempt::Unordered`, and it returns a short read or a refusal as a shorter attempt does. On both targets it assumes that every suspend lasts longer than twice the bracket limit, the shortest a bracket pair detects. The segment names no time scale, so the caller names the scale the host's realtime clock follows, which the host's time source fixes.
//!
//! On x86-64, `LinuxHost::writer_stores_ordered` returns `false` when the stamp equals the clock sample because a later change in the same clock tick can carry the same stamp. `Reader::attempt` handles a whole header with another magic number or generation zero as it handles a `false` call: it drops a snapshot from an ordered attempt, and the next ordered attempt sets the trust floor.
//!
//! On AArch64, after a trusted reading, `Reader::read` reevaluates the held snapshot with fresh clock samples and a fresh marker read if less than 100 ms has elapsed since the monotonic sample that the snapshot's attempt took before its opening call of `writer_stores_ordered`. At 100 ms or later, or after an untrusted reading, `Reader::read` takes a new attempt. The reader's first ordered attempt and the first ordered attempt after an unordered one set the trust floor to the following bracket's m2: a trusted snapshot must have `as_of` at or after that floor. The opening call of `writer_stores_ordered` has no barrier between it and the first header read, so the first header read can observe a store that an earlier writer made; the floor rejects that writer's body.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::os::order_loads;
use super::clock::{
    ClockScale, PhysicalClock, ProviderShape, Reading, StartReading, Trust, Untrusted,
};
use super::clock_writer::{ClockWriter, FileId, LinuxFacts, Writer, file_id, open_input};
use super::contract::ClockContract;
use super::expiry::NANOS_PER_SECOND;

/// The segment's default path.
#[cfg(not(target_arch = "aarch64"))]
pub const DEFAULT_SEGMENT: &str = "/var/run/clockbound/shm0";
#[cfg(target_arch = "aarch64")]
pub const DEFAULT_SEGMENT: &str = "/run/kestrike-clock/shm0";
/// The hypervisor clock device's default path, whose disruption marker the reader compares with the segment's.
pub const DEFAULT_MARKER: &str = "/dev/vmclock0";
/// The AArch64 reader uses this record to identify the running clock daemon for writer admission.
pub const DEFAULT_WRITER_RECORD: &str = "/run/kestrike-clock-writer";
pub const START_WAIT: Duration = Duration::from_secs(30);
pub const READ_ATTEMPTS_MAX: u32 = 16;
const START_PAUSE: Duration = Duration::from_millis(10);
/// [`opened_waiting`] ends when either idle timer reaches `START_IDLE_NS`. A new snapshot generation resets one timer; observing `ClockWriter::Target` or `ClockWriter::Admitted` resets the other.
pub(crate) const START_IDLE_NS: u64 = NANOS_PER_SECOND;
const SAMPLE_SPACING_NS: u64 = 100_000_000;
const SAMPLE_LIMIT_NS: u64 = NANOS_PER_SECOND;

/// The magic number as the daemon writes it: two native-endian `u32` values, `0x414D_5A4E` and `0x4342_0200`, laid out little-endian on x86-64 and little-endian AArch64 hosts.
const MAGIC: [u8; 8] = [0x4E, 0x5A, 0x4D, 0x41, 0x00, 0x02, 0x42, 0x43];
pub(crate) const HEADER_LEN: usize = 16;
pub(crate) const BODY_LEN: usize = 64;
const SEGMENT_LEN: u32 = 80;
const VERSION: u16 = 2;
const MARKER_MAGIC: u32 = 0x4B4C_4356;
pub(crate) const MARKER_LEN: usize = 24;

const SYNCHRONIZED: i32 = 1;
const FREE_RUNNING: i32 = 2;
const DISRUPTED: i32 = 3;

/// A clock the reader samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClockId {
    Realtime,
    Monotonic,
    Boottime,
}

/// What a reader reads from its host: positioned reads of the segment and the marker device, and clock samples in nanoseconds.
pub(crate) trait Host {
    /// Reads into `bytes` from offset `at` of the segment; the byte count, or `None` when the segment is absent or the read fails.
    fn segment(&mut self, at: u64, bytes: &mut [u8]) -> Option<usize>;
    /// Reads the marker device's first bytes into `bytes`; the byte count, or `None` when the device is absent or the read fails.
    fn marker(&mut self, bytes: &mut [u8]) -> Option<usize>;
    fn clock(&mut self, clock: ClockId) -> Option<u64>;
    /// A trusted snapshot requires every CPU to observe the writer's odd generation store before its body stores. On x86-64, `writer_stores_ordered` returns `true` when the segment file's status-change time matches the previous call's reading and differs from the `CLOCK_REALTIME_COARSE` sample.
    fn writer_stores_ordered(&mut self) -> bool;
    fn writer(&self) -> ClockWriter;
    fn admits_none(&self) -> bool;
    fn opened(&self) -> bool;
    fn awaits(&self) -> bool;
    fn renamed(&mut self) -> bool;
}

/// The segment's body fields, times in nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Body {
    pub(crate) as_of: u64,
    pub(crate) void_after: u64,
    pub(crate) bound: u64,
    pub(crate) marker: u64,
    pub(crate) drift_ppb: u32,
    pub(crate) status: i32,
    pub(crate) disruption_support: bool,
}

/// What one segment header shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Header {
    Generation(u16),
    /// Another magic number or generation zero, as a wiped or rewritten file shows while the daemon restarts; the attempt fails.
    Rewriting,
    /// A cause the reading reports at once.
    Refused(Untrusted),
}

pub(crate) fn header(bytes: &[u8; HEADER_LEN]) -> Header {
    let generation = u16::from_le_bytes(field(bytes, 14));
    if bytes[..8] != MAGIC || generation == 0 {
        return Header::Rewriting;
    }
    if u16::from_le_bytes(field(bytes, 12)) != VERSION {
        return Header::Refused(Untrusted::Unsupported);
    }
    if u32::from_le_bytes(field(bytes, 8)) < SEGMENT_LEN {
        return Header::Refused(Untrusted::Missing);
    }
    Header::Generation(generation)
}

/// The `N` bytes of `bytes` from offset `at`.
fn field<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    let mut field = [0; N];
    field.copy_from_slice(&bytes[at..at + N]);
    field
}

/// The body's fields; `Malformed` for a negative or invalid time, a negative bound, a drift rate of `1e9` parts per billion or more, or a support flag other than 0 or 1.
pub(crate) fn body(bytes: &[u8; BODY_LEN]) -> Result<Body, Untrusted> {
    let word = |at: usize| i64::from_le_bytes(field(bytes, at));
    let instant = |at: usize| {
        let (seconds, nanos) = (word(at), word(at + 8));
        let seconds = u64::try_from(seconds).ok()?;
        let nanos = u64::try_from(nanos)
            .ok()
            .filter(|n| *n < NANOS_PER_SECOND)?;
        seconds.checked_mul(NANOS_PER_SECOND)?.checked_add(nanos)
    };
    let drift_ppb = u32::from_le_bytes(field(bytes, 48));
    let (Some(as_of), Some(void_after), Ok(bound)) =
        (instant(0), instant(16), u64::try_from(word(32)))
    else {
        return Err(Untrusted::Malformed);
    };
    if u64::from(drift_ppb) >= NANOS_PER_SECOND {
        return Err(Untrusted::Malformed);
    }
    let disruption_support = match bytes[56] {
        0 => false,
        1 => true,
        _ => return Err(Untrusted::Malformed),
    };
    Ok(Body {
        as_of,
        void_after,
        bound,
        marker: word(40) as u64,
        drift_ppb,
        status: i32::from_le_bytes(field(bytes, 52)),
        disruption_support,
    })
}

/// One attempt's segment read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attempt {
    Fresh(u16, Body),
    Unordered(u16, Body),
    /// A short read, another magic number, or generations unequal, odd or zero; `short` for a short or failed read.
    Retry {
        short: bool,
    },
    Refused(Untrusted),
}

/// The clock samples of one attempt: realtime, then the suspend bracket's two monotonic samples around the boot-time sample, which place the boot offset in `[offset_low, offset_high]`. Where the chain begins or that offset shows a suspend, `real` is a second realtime sample behind the bracket, and `mono` and `after` are both the monotonic sample behind it. `spread` is the width of the realtime bracket around `real`.
#[derive(Debug, Clone, Copy)]
struct Clocks {
    real: u64,
    /// The first monotonic sample after the realtime sample; the bound grows from `as_of` to it.
    mono: u64,
    after: u64,
    offset_low: u64,
    offset_high: u64,
    spread: u64,
}

/// The suspend and step evidence of every bracket since construction: the latest bracket's upper bound on the boot offset, the lower and the upper bound that every realtime bracket since the last suspend or step shares on the realtime clock's distance ahead of the monotonic one, the earliest `as_of` that neither construction nor a detected suspend separates from now, whether a suspend was detected, the last monotonic sample of the last bracket that showed a step, which an `as_of` has to lie after, whether a realtime bracket lay apart from the share that stands, and the widest realtime bracket from each of two brackets on, the older one first, beside that bracket's last monotonic sample.
#[derive(Debug, Clone, Copy)]
struct Chain {
    offset_high: u64,
    real_low: i128,
    real_high: i128,
    clean_since: u64,
    suspended: bool,
    stepped_at: Option<u64>,
    parted: bool,
    widest: [(u64, u64); 2],
}

/// Why a reader cannot be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentV2Error {
    /// Returned on a 64-bit Linux architecture other than x86-64 and AArch64.
    UnsupportedTarget,
    ZeroReadAttempts,
    ReadAttemptsAboveMax,
    ZeroBracketLimit,
}

/// What one read of the marker device gives beside the reader's snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerRead {
    /// The device is absent, its read failed or fell short, or its magic number differs.
    Unreadable,
    /// The device gave a marker and the reader holds no snapshot to compare it with.
    Unjudged,
    /// The device's marker equals the one the snapshot records.
    Equal,
    /// The device's marker differs from the one the snapshot records.
    Mismatch,
}

/// What a reader's two inputs give, apart from a reading's verdict, which names only the first check that fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmentV2Inputs {
    /// True when the reader holds both the segment and the marker device open.
    pub opened: bool,
    /// Whether the segment gave the snapshot the reader holds: the last consistent header and body an attempt read.
    pub snapshot: bool,
    /// What the marker device gives beside that snapshot.
    pub marker: MarkerRead,
}

/// The reading logic over a [`Host`].
pub(crate) struct Reader<H> {
    host: H,
    scale: ClockScale,
    attempts: u32,
    bracket_limit_ns: u64,
    snapshot: Option<(u16, Body, bool)>,
    chain: Option<Chain>,
    admitting: bool,
    sampled_at: Option<u64>,
    /// The monotonic sample that precedes the opening `writer_stores_ordered` call of the latest attempt.
    began: Option<u64>,
    /// The generation and body of the last snapshot that a reading found ahead of the clock: an attempt yielded it, and the monotonic sample the attempt took behind its three reads lay before its `as_of`. `attempt` alone sets the pair. That is enough: the snapshot a verdict judges is the one the last yielding attempt gave, and the verdict's sample is taken behind that attempt's closing sample, so a verdict that finds its snapshot ahead judges the pair this field holds. No later reading trusts that generation and body, and nothing but a later snapshot found ahead replaces the pair.
    ahead: Option<(u16, Body)>,
}

impl<H: Host> Reader<H> {
    /// A reader on `scale` making at most `attempts` attempts a reading, whose suspend and realtime brackets admit at most `bracket_limit_ns` between their two monotonic samples; construction takes the first bracket.
    pub(crate) fn new(
        host: H,
        scale: ClockScale,
        attempts: u32,
        bracket_limit_ns: u64,
    ) -> Result<Self, SegmentV2Error> {
        admitted_settings(attempts, bracket_limit_ns)?;
        let admitting = host.writer() != ClockWriter::Target;
        let mut reader = Self {
            host,
            scale,
            attempts,
            bracket_limit_ns,
            snapshot: None,
            chain: None,
            admitting,
            sampled_at: None,
            began: None,
            ahead: None,
        };
        let _ = reader.clocks();
        Ok(reader)
    }

    #[cfg(test)]
    pub(crate) fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    /// Whether a snapshot stands, and what one read of the marker device gives beside it. The device is judged as a reading's verdict judges it: it gives a marker where its read is whole and its magic number matches. The call reads the marker device and nothing else, and changes neither the snapshot nor the bracket chain, so every reading is the one the reader takes without it.
    pub(crate) fn inputs(&mut self) -> (bool, MarkerRead) {
        let mut device = [0; MARKER_LEN];
        let gave = self.host.marker(&mut device) == Some(MARKER_LEN)
            && u32::from_le_bytes(field(&device, 0)) == MARKER_MAGIC;
        let marker = match self.snapshot {
            _ if !gave => MarkerRead::Unreadable,
            None => MarkerRead::Unjudged,
            Some((_, body, _)) if u64::from_le_bytes(field(&device, 16)) == body.marker => {
                MarkerRead::Equal
            }
            Some(_) => MarkerRead::Mismatch,
        };
        (self.snapshot.is_some(), marker)
    }

    pub(crate) fn read(&mut self) -> Reading {
        let mut short = false;
        let mut clocks = None;
        let mut fresh_at = None;
        let sampled_at = self.sampled_at.take();
        if let Some(sampled_at) = sampled_at
            && let Some(read) = self.clocks()
            && read
                .mono
                .checked_sub(sampled_at)
                .is_some_and(|age| age < SAMPLE_SPACING_NS)
        {
            clocks = Some(read);
            fresh_at = Some(sampled_at);
        }
        for _ in 0..self.attempts {
            if clocks.is_some() {
                break;
            }
            match self.attempt() {
                Attempt::Fresh(generation, body) => {
                    self.snapshot = Some((generation, body, true));
                    if let Some(read) = self.clocks() {
                        fresh_at = self.began;
                        clocks = Some(read);
                    }
                }
                Attempt::Unordered(generation, body) => {
                    self.snapshot = Some((generation, body, false));
                    clocks = self.clocks();
                }
                Attempt::Retry { short: failed } => short |= failed,
                Attempt::Refused(cause) => {
                    // A refused read is newer than the snapshot and yields no body, so no later reading trusts the older one.
                    self.snapshot = None;
                    return Reading::untrusted(cause);
                }
            }
        }
        let Some(snapshot) = self.snapshot else {
            return Reading::untrusted(if short {
                Untrusted::Missing
            } else {
                Untrusted::NoSnapshot
            });
        };
        let Some(clocks) = clocks.or_else(|| self.clocks()) else {
            return Reading::untrusted(Untrusted::UnboundedBracket);
        };
        if snapshot.2
            && std::mem::take(&mut self.admitting)
            && let Some(chain) = &mut self.chain
        {
            chain.clean_since = clocks.after;
        }
        match self.verdict(snapshot, &clocks) {
            Some(cause) => Reading::untrusted(cause),
            None => {
                let unseen = self.unseen(snapshot.1.as_of, &clocks);
                let reading = bounded(&snapshot.1, &clocks, unseen);
                if reading.trust == Trust::Trusted && self.host.writer() != ClockWriter::Target {
                    self.sampled_at = fresh_at;
                }
                reading
            }
        }
    }

    pub(crate) fn settled(&self, reading: &Reading) -> bool {
        let cause = match reading.trust {
            Trust::Trusted => return false,
            Trust::Untrusted(cause) => cause,
        };
        !self.host.awaits()
            || (self.host.admits_none()
                && (self.host.writer() != ClockWriter::Target
                    || cause == Untrusted::UnorderedWriter))
            || self.host.writer() == ClockWriter::Unaudited
            || matches!(
                cause,
                Untrusted::Unsupported | Untrusted::DisruptionSupportOff
            )
    }

    /// Always inlined, as `order_loads` is, so both barriers land in the extent of the `inline(never)` caller the barrier scan inspects; `pub(super)` for that caller in the sibling barrier test module.
    #[inline(always)]
    pub(super) fn attempt(&mut self) -> Attempt {
        let mut first = [0; HEADER_LEN];
        let mut payload = [0; BODY_LEN];
        let mut last = [0; HEADER_LEN];
        let began = self.host.clock(ClockId::Monotonic);
        self.began = began;
        let opened_ordered = self.host.writer_stores_ordered();
        let first_whole = self.host.segment(0, &mut first) == Some(HEADER_LEN);
        order_loads();
        let body_whole = self.host.segment(HEADER_LEN as u64, &mut payload) == Some(BODY_LEN);
        order_loads();
        let last_whole = self.host.segment(0, &mut last) == Some(HEADER_LEN);
        order_loads();
        let closed_ordered = self.host.writer_stores_ordered();
        let (opening, closing) = (header(&first), header(&last));
        let wiped = (first_whole && opening == Header::Rewriting)
            || (last_whole && closing == Header::Rewriting);
        let ordered = opened_ordered && closed_ordered;
        if !ordered || wiped {
            self.admitting = true;
            if matches!(self.snapshot, Some((_, _, true))) {
                self.snapshot = None;
            }
        }
        let ended = self.host.clock(ClockId::Monotonic);
        let inside = began
            .zip(ended)
            .and_then(|(began, ended)| ended.checked_sub(began))
            .is_some_and(|took| took <= SAMPLE_LIMIT_NS);
        if !(first_whole && body_whole && last_whole) {
            return Attempt::Retry { short: true };
        }
        let (opened, closed) = match (opening, closing) {
            (Header::Generation(opened), Header::Generation(closed)) => (opened, closed),
            (Header::Refused(cause), _) | (_, Header::Refused(cause)) => {
                return Attempt::Refused(cause);
            }
            _ => return Attempt::Retry { short: false },
        };
        if opened != closed || opened % 2 == 1 {
            return Attempt::Retry { short: false };
        }
        match body(&payload) {
            Err(cause) => Attempt::Refused(cause),
            Ok(_) if !inside => Attempt::Retry { short: false },
            Ok(body) => {
                // `ended` was sampled behind the three reads, and the coarse clock that stamps `as_of` never leads it, so an `as_of` after it dates no write.
                if ended.is_some_and(|ended| ended < body.as_of) {
                    self.ahead = Some((opened, body));
                }
                match ordered {
                    true => Attempt::Fresh(opened, body),
                    false => Attempt::Unordered(opened, body),
                }
            }
        }
    }

    /// The realtime sample between two monotonic ones and the suspend bracket, which the second of them opens, or `None` when a sample fails, one of the two brackets is wider than the limit, the monotonic clock reads backward, or boot time reads below the bracket's first monotonic sample.
    ///
    /// A suspend bracket whose lower bound exceeds the previous one's upper bound shows a suspend between them. The realtime sample ahead of that bracket can be one of before the suspend, and the first bracket's can be one of before a suspend that no earlier bracket shows. In both the realtime clock is sampled anew behind the bracket, between its last monotonic sample and one more. The share begins from these three, and only a snapshot written at or after the last of them is trusted: a step between an earlier snapshot and the new share would show in no bracket. Where one of the two samples fails, or the new bracket is wider than the limit, the chain stays as it was, and the next bracket stands in this one's place.
    ///
    /// A realtime bracket that shares no value with what the earlier ones share shows that the realtime clock was set. Only a snapshot written after this bracket is trusted then, since one of the same nanosecond can precede the step, and the share begins anew from this bracket. A realtime bracket that is wider than the limit shows the step as well, and so does one whose suspend bracket fails. The attempt then fails with the share and the floors as they were, and the next bracket that holds begins the share anew and sets the step's floor at its own last sample, even where it meets the old share. Where that bracket shows a suspend, the suspend goes first.
    ///
    /// Every realtime bracket since the share began holds a value that all of them hold, so the distances at any two of their realtime samples lie no further apart than the two brackets are wide together. The comparison shows no more than that: a step that comes back before the next bracket that holds is not seen, however long it was, also where the daemon measured between the two.
    fn clocks(&mut self) -> Option<Clocks> {
        let mut before = self.host.clock(ClockId::Monotonic)?;
        let real = self.host.clock(ClockId::Realtime)?;
        let mono = self.host.clock(ClockId::Monotonic)?;
        let spread = mono.checked_sub(before)?;
        let ahead_of = |real: u64, mono: u64| i128::from(real) - i128::from(mono);
        if let Some(chain) = &mut self.chain {
            chain.parted |=
                ahead_of(real, mono) > chain.real_high || ahead_of(real, before) < chain.real_low;
        }
        let boot = self.host.clock(ClockId::Boottime)?;
        let after = self.host.clock(ClockId::Monotonic)?;
        if spread > self.bracket_limit_ns || after.checked_sub(mono)? > self.bracket_limit_ns {
            return None;
        }
        let mut clocks = Clocks {
            real,
            mono,
            after,
            // The boot offset is nonnegative, so saturating `boot - after` at zero keeps a lower bound when the read gap exceeds the offset, as on a host that never suspended.
            offset_low: boot.saturating_sub(after),
            offset_high: boot.checked_sub(mono)?,
            spread,
        };
        let resumed = (self.chain).is_some_and(|chain| clocks.offset_low > chain.offset_high);
        if resumed || self.chain.is_none() {
            before = after;
            clocks.real = self.host.clock(ClockId::Realtime)?;
            clocks.mono = self.host.clock(ClockId::Monotonic)?;
            clocks.after = clocks.mono;
            clocks.spread = clocks.mono.checked_sub(before)?;
            if clocks.spread > self.bracket_limit_ns {
                return None;
            }
        }
        let real_low = ahead_of(clocks.real, clocks.mono);
        let real_high = ahead_of(clocks.real, before);
        let offset_high = clocks.offset_high;
        let widest = [(clocks.after, clocks.spread); 2];
        self.chain = Some(match self.chain {
            None => Chain {
                offset_high,
                real_low,
                real_high,
                clean_since: clocks.after,
                suspended: false,
                stepped_at: None,
                parted: false,
                widest,
            },
            Some(chain) if resumed => Chain {
                offset_high,
                real_low,
                real_high,
                clean_since: clocks.after,
                suspended: true,
                parted: false,
                widest,
                ..chain
            },
            Some(chain) if chain.parted => Chain {
                offset_high,
                real_low,
                real_high,
                stepped_at: Some(clocks.after),
                parted: false,
                widest,
                ..chain
            },
            Some(chain) => Chain {
                offset_high,
                real_low: real_low.max(chain.real_low),
                real_high: real_high.min(chain.real_high),
                widest: (chain.widest).map(|(since, width)| (since, width.max(clocks.spread))),
                ..chain
            },
        });
        Some(clocks)
    }

    /// The most by which a step that no bracket shows can have moved the realtime clock between a snapshot dated `as_of` and the realtime sample of `clocks`.
    ///
    /// Where each step is in force at the realtime sample of some bracket that holds, the distance at `as_of` is the one at the last of these samples before it or at the first behind it. It lies no further from the distance at this bracket's sample than the two brackets are wide together. So the answer is the width of the widest bracket from the last one before `as_of` on, and the width of this one. The share's width would say less: the first bracket behind a step narrows the share, and the snapshot of before the step is judged again.
    ///
    /// The chain keeps the widest bracket from two marks on. Once a snapshot dated at or after the newer mark is judged, the older mark takes its place and the newer one moves to this bracket, so a wide bracket leaves the answer with the snapshots of its time. A snapshot dated before both marks is answered by the limit, which no bracket exceeds.
    fn unseen(&mut self, as_of: u64, clocks: &Clocks) -> u64 {
        let mut earlier = self.bracket_limit_ns;
        if let Some(Chain { widest, .. }) = &mut self.chain {
            if as_of >= widest[1].0 {
                *widest = [widest[1], (clocks.after, clocks.spread)];
            }
            if as_of >= widest[0].0 {
                earlier = widest[0].1;
            }
        }
        earlier.saturating_add(clocks.spread)
    }

    /// The first cause that leaves `snapshot` untrusted at `clocks`, in the order the module states. The writer-update check passes no snapshot whose generation and body `ahead` holds.
    fn verdict(&mut self, snapshot: (u16, Body, bool), clocks: &Clocks) -> Option<Untrusted> {
        let body = &snapshot.1;
        match body.status {
            SYNCHRONIZED | FREE_RUNNING => {}
            #[cfg(test)]
            DISRUPTED if super::plant::planted(super::plant::Plant::TrustDisrupted) => {}
            DISRUPTED => return Some(Untrusted::Disrupted),
            _ => return Some(Untrusted::Unknown),
        }
        // The coarse clock `as_of` was read on lags the fine one, so a fine sample below it breaks causality.
        if clocks.mono < body.as_of {
            return Some(Untrusted::Malformed);
        }
        if clocks.mono > body.void_after {
            return Some(Untrusted::Stale);
        }
        if !body.disruption_support {
            return Some(Untrusted::DisruptionSupportOff);
        }
        let mut marker = [0; MARKER_LEN];
        if self.host.marker(&mut marker) != Some(MARKER_LEN)
            || u32::from_le_bytes(field(&marker, 0)) != MARKER_MAGIC
        {
            return Some(Untrusted::MarkerUnavailable);
        }
        if u64::from_le_bytes(field(&marker, 16)) != body.marker {
            return Some(Untrusted::MarkerMismatch);
        }
        let refused = self.ahead == Some((snapshot.0, *body));
        match self.chain {
            Some(chain)
                if body.as_of >= chain.clean_since
                    && chain.stepped_at.is_none_or(|at| body.as_of > at)
                    && !refused => {}
            Some(chain) if chain.suspended && (body.as_of < chain.clean_since || refused) => {
                return Some(Untrusted::Suspended);
            }
            _ => return Some(Untrusted::NoWriterUpdate),
        }
        (!snapshot.2).then_some(Untrusted::UnorderedWriter)
    }
}

/// The trusted reading around `clocks.real`: the snapshot's bound grown from `as_of` to the monotonic sample after the realtime one by the drift rate, rounded up, and by `unseen`; `Malformed` when the bound passes `u64`.
fn bounded(body: &Body, clocks: &Clocks, unseen: u64) -> Reading {
    let elapsed = u128::from(clocks.mono - body.as_of);
    let grown = (elapsed * u128::from(body.drift_ppb)).div_ceil(u128::from(NANOS_PER_SECOND));
    // The drift rate is below one part per one, so the growth is below the elapsed time and fits.
    match body
        .bound
        .checked_add(grown as u64)
        .and_then(|bound| bound.checked_add(unseen))
        .and_then(|bound| Some((bound, clocks.real.checked_add(bound)?)))
    {
        Some((bound, latest)) => Reading {
            earliest: clocks.real.saturating_sub(bound),
            latest,
            trust: Trust::Trusted,
        },
        None => Reading::untrusted(Untrusted::Malformed),
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the wait of a start runs on the host ahead of the volume's attach and on no simulated path"
)]
fn pause(time: Duration) {
    std::thread::sleep(time);
}

fn admitted_settings(attempts: u32, bracket_limit_ns: u64) -> Result<(), SegmentV2Error> {
    if !cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
        return Err(SegmentV2Error::UnsupportedTarget);
    }
    if attempts == 0 {
        return Err(SegmentV2Error::ZeroReadAttempts);
    }
    if attempts > READ_ATTEMPTS_MAX {
        return Err(SegmentV2Error::ReadAttemptsAboveMax);
    }
    if bracket_limit_ns == 0 {
        return Err(SegmentV2Error::ZeroBracketLimit);
    }
    Ok(())
}

pub(crate) struct Wait {
    bound_ns: u64,
    width_ns: u64,
    began: Option<u64>,
    written: Option<u64>,
    admitted: Option<u64>,
    generation: Option<u16>,
}

impl Wait {
    pub(crate) fn begin<H: Host>(reader: &mut Reader<H>, bound: Duration, width_ns: u64) -> Self {
        let began = reader.host.clock(ClockId::Monotonic);
        Self {
            bound_ns: u64::try_from(bound.as_nanos()).unwrap_or(u64::MAX),
            width_ns,
            began,
            written: began,
            admitted: began,
            generation: None,
        }
    }

    fn rounds(&self) -> u64 {
        self.bound_ns / START_PAUSE.as_nanos() as u64 + 1
    }

    pub(crate) fn round<H: Host>(&mut self, reader: &mut Reader<H>) -> (Reading, bool) {
        let reading = reader.read();
        if self.meets(&reading) || reader.settled(&reading) {
            return (reading, false);
        }
        let now = reader.host.clock(ClockId::Monotonic);
        let seen = reader.snapshot.map(|(generation, ..)| generation);
        if seen.is_some() && seen != self.generation {
            self.generation = seen;
            self.written = now;
        }
        if matches!(
            reader.host.writer(),
            ClockWriter::Target | ClockWriter::Admitted
        ) {
            self.admitted = now;
        }
        let since = |from: Option<u64>| from.zip(now).and_then(|(from, now)| now.checked_sub(from));
        let lives = [self.written, self.admitted]
            .into_iter()
            .all(|shown| since(shown).is_some_and(|idle| idle < START_IDLE_NS));
        let waiting = since(self.began).is_some_and(|waited| waited < self.bound_ns);
        (reading, lives && waiting)
    }

    fn meets(&self, reading: &Reading) -> bool {
        let inside = reading
            .latest
            .checked_sub(reading.earliest)
            .is_some_and(|width| width <= self.width_ns);
        reading.trust == Trust::Trusted && inside
    }
}

pub(crate) fn opened_waiting<H: Host>(
    mut reader: Reader<H>,
    bound: Duration,
    mut pause: impl FnMut(Duration),
    mut stopped: impl FnMut() -> bool,
    width_ns: u64,
) -> Reader<H> {
    let mut wait = Wait::begin(&mut reader, bound, width_ns);
    for _ in 0..wait.rounds() {
        let (_, continues) = wait.round(&mut reader);
        if !continues || stopped() {
            break;
        }
        pause(START_PAUSE);
    }
    reader
}

pub(crate) struct Awaited<H> {
    reader: Reader<H>,
    wait: Wait,
    read_at: Option<u64>,
    met: bool,
}

impl<H: Host> Awaited<H> {
    pub(crate) fn new(mut reader: Reader<H>, bound: Duration, contract: &ClockContract) -> Self {
        let wait = Wait::begin(&mut reader, bound, contract.max_uncertainty_ns);
        Self {
            reader,
            read_at: wait.began,
            wait,
            met: false,
        }
    }

    pub(crate) fn read(&mut self) -> StartReading {
        let sample = self.reader.host.clock(ClockId::Monotonic);
        let (reading, waits) = self.wait.round(&mut self.reader);
        (self.read_at, self.met) = (sample, self.wait.meets(&reading));
        StartReading {
            sample,
            reading,
            waits,
        }
    }

    fn stands(&mut self) -> bool {
        if self.reader.host.renamed() {
            return false;
        }
        let now = match self.met {
            true => return true,
            false => self.reader.host.clock(ClockId::Monotonic),
        };
        let idle = (self.read_at.zip(now)).and_then(|(read_at, now)| now.checked_sub(read_at));
        idle.is_some_and(|idle| idle <= START_IDLE_NS)
    }

    fn keeps(&self, read: &StartReading) -> bool {
        read.waits || (self.wait.meets(&read.reading) && self.lives(read.sample))
    }

    fn lives(&self, sample: Option<u64>) -> bool {
        let as_of = self.reader.snapshot.map(|(_, body, _)| body.as_of);
        (sample.zip(as_of)).is_some_and(|(now, as_of)| now.saturating_sub(as_of) < START_IDLE_NS)
    }
}

pub(crate) struct Reopened<H, O> {
    open: O,
    held: Option<Awaited<H>>,
}

impl<H: Host, O: FnMut() -> Option<Awaited<H>>> Reopened<H, O> {
    pub(crate) fn new(open: O) -> Self {
        Self { open, held: None }
    }

    pub(crate) fn read(&mut self) -> StartReading {
        if self.held.as_mut().is_some_and(|held| !held.stands()) {
            self.held = None;
        }
        if let Some(held) = self.held.as_mut() {
            let met = held.met;
            let read = held.read();
            let turned = met && !held.met;
            if held.keeps(&read) && !turned {
                return read;
            }
            let met = met || held.met;
            self.held = None;
            if !met {
                return read;
            }
        }
        let Some(mut opened) = (self.open)() else {
            return StartReading {
                sample: None,
                reading: Reading::untrusted(Untrusted::Missing),
                waits: false,
            };
        };
        let read = opened.read();
        if opened.keeps(&read) {
            self.held = Some(opened);
        }
        read
    }

    #[cfg(test)]
    pub(crate) fn held_mut(&mut self) -> Option<&mut Awaited<H>> {
        self.held.as_mut()
    }
}

fn open_segment(segment: &Path) -> Option<File> {
    open_input(segment, libc::O_NOATIME, false)
        .or_else(|_| open_input(segment, 0, false))
        .ok()
}

pub(crate) fn replaced(held: Option<Option<FileId>>, named: Option<Option<FileId>>) -> bool {
    match (held, named) {
        (None, None) => false,
        (Some(Some(held)), Some(Some(named))) => held != named,
        _ => true,
    }
}

pub(crate) struct LinuxHost {
    segment: Option<File>,
    marker: Option<File>,
    paths: Option<(PathBuf, PathBuf)>,
    recorded: Option<Recorded>,
    stamp: Option<Stamp>,
}

struct Recorded {
    writer: Writer,
    record: PathBuf,
    process: Option<File>,
}

/// `Stamp` holds the segment file's status-change time in nanoseconds from the last call to `unchanged` with both samples present.
#[derive(Default)]
pub(crate) struct Stamp(Option<u64>);

impl Stamp {
    /// `unchanged` returns `true` if `changed` equals the held time and differs from `coarse`. With both samples present, `changed` becomes the held time; if either is `None`, `unchanged` returns `false` and keeps the held time. The caller samples `coarse` from `CLOCK_REALTIME_COARSE`, then reads `changed`.
    pub(crate) fn unchanged(&mut self, changed: Option<u64>, coarse: Option<u64>) -> bool {
        let (Some(changed), Some(coarse)) = (changed, coarse) else {
            return false;
        };
        self.0.replace(changed) == Some(changed) && changed != coarse
    }
}

/// `changed_at` returns the status-change time of `file` in nanoseconds, or `None` if the metadata read fails or the time does not fit `u64`.
fn changed_at(file: &File) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().ok()?;
    u64::try_from(meta.ctime())
        .ok()?
        .checked_mul(NANOS_PER_SECOND)?
        .checked_add(u64::try_from(meta.ctime_nsec()).ok()?)
}

fn on_tmpfs(file: &File) -> bool {
    use std::os::fd::AsFd;
    crate::bind::local_fs::type_of(file.as_fd()).is_ok_and(|kind| kind == libc::TMPFS_MAGIC)
}

impl LinuxHost {
    fn new(segment: Option<File>, marker: Option<File>) -> Self {
        let recorded = cfg!(target_arch = "aarch64").then(|| Recorded {
            writer: Writer::production(),
            record: PathBuf::from(DEFAULT_WRITER_RECORD),
            process: None,
        });
        Self::vouching(segment, marker, recorded)
    }

    /// With `recorded` set, the host uses the writer record to vouch for store ordering.
    fn vouching(segment: Option<File>, marker: Option<File>, recorded: Option<Recorded>) -> Self {
        let stamped = recorded.is_none() && segment.as_ref().is_some_and(on_tmpfs);
        let mut host = Self {
            segment,
            marker,
            paths: None,
            stamp: stamped.then(Stamp::default),
            recorded,
        };
        host.unchanged();
        host
    }

    fn unchanged(&mut self) -> bool {
        let Some(stamp) = &mut self.stamp else {
            return false;
        };
        let coarse = super::super::os::clock_ticks(libc::CLOCK_REALTIME_COARSE);
        let changed = self.segment.as_ref().and_then(changed_at);
        stamp.unchanged(changed, coarse)
    }
}

impl Host for LinuxHost {
    fn segment(&mut self, at: u64, bytes: &mut [u8]) -> Option<usize> {
        super::super::os::read_at(self.segment.as_ref()?, bytes, at)
    }

    fn marker(&mut self, bytes: &mut [u8]) -> Option<usize> {
        super::super::os::read_at(self.marker.as_ref()?, bytes, 0)
    }

    fn clock(&mut self, clock: ClockId) -> Option<u64> {
        super::super::os::clock_ticks(match clock {
            ClockId::Realtime => libc::CLOCK_REALTIME,
            ClockId::Monotonic => libc::CLOCK_MONOTONIC,
            ClockId::Boottime => libc::CLOCK_BOOTTIME,
        })
    }

    #[inline(always)]
    fn writer_stores_ordered(&mut self) -> bool {
        let Some(recorded) = &mut self.recorded else {
            return self.unchanged();
        };
        recorded.writer.ordered(&mut LinuxFacts {
            segment: &mut self.segment,
            marker: &mut self.marker,
            paths: self.paths.as_ref(),
            record: &recorded.record,
            process: &mut recorded.process,
        })
    }

    #[inline(always)]
    fn writer(&self) -> ClockWriter {
        match &self.recorded {
            Some(recorded) => recorded.writer.standing(),
            None => ClockWriter::Target,
        }
    }

    fn admits_none(&self) -> bool {
        match &self.recorded {
            Some(recorded) => recorded.writer.admits_none(),
            None => self.stamp.is_none(),
        }
    }

    fn opened(&self) -> bool {
        self.segment.is_some() && self.marker.is_some()
    }

    fn awaits(&self) -> bool {
        let reopens = self.recorded.is_some() && self.paths.is_some();
        self.segment.is_some() && (self.marker.is_some() || reopens)
    }

    fn renamed(&mut self) -> bool {
        let Some((segment, marker)) = &self.paths else {
            return false;
        };
        let differs = |held: &Option<File>, named: Option<File>| {
            replaced(held.as_ref().map(file_id), named.as_ref().map(file_id))
        };
        differs(&self.segment, open_segment(segment))
            || differs(&self.marker, open_input(marker, 0, true).ok())
    }
}

/// The production provider over the protocol v2 segment at one path and the marker device at another.
pub struct SegmentV2(Reader<LinuxHost>);

impl SegmentV2 {
    /// The reader takes its first suspend bracket at construction. On x86-64, failure to open either `segment` or `marker` makes every reading from that reader untrusted.
    ///
    /// The segment opens with `O_NOATIME`, which suppresses access-time updates on its reads; when that open fails, as it does for a caller that neither owns the file nor holds `CAP_FOWNER`, the reader opens it again without `O_NOATIME`.
    ///
    /// `scale` is the scale the host's realtime clock follows, `read_attempts` the attempts a reading makes, and `bracket_limit_ns` the widest suspend bracket and the widest realtime bracket an attempt admits.
    pub fn open(
        segment: &Path,
        marker: &Path,
        scale: ClockScale,
        read_attempts: u32,
        bracket_limit_ns: u64,
    ) -> Result<Self, SegmentV2Error> {
        let mut reader = Self::from_files(
            open_segment(segment),
            open_input(marker, 0, true).ok(),
            scale,
            read_attempts,
            bracket_limit_ns,
        )?;
        reader.0.host.paths = Some((segment.to_path_buf(), marker.to_path_buf()));
        Ok(reader)
    }

    /// Constructs the reader over a segment and a marker device that its caller opened for reading, and takes the first suspend bracket. A file the caller gives as `None` stays absent for the reader's life. The reader reads each file by positioned reads through the descriptor it is given.
    ///
    /// `scale`, `read_attempts` and `bracket_limit_ns` are [`Self::open`]'s.
    pub fn from_files(
        segment: Option<File>,
        marker: Option<File>,
        scale: ClockScale,
        read_attempts: u32,
        bracket_limit_ns: u64,
    ) -> Result<Self, SegmentV2Error> {
        let host = LinuxHost::new(segment, marker);
        Reader::new(host, scale, read_attempts, bracket_limit_ns).map(Self)
    }

    /// The reader opens via [`Self::open`] and takes at most `bound_ns / 10_000_000 + 1` readings, where `bound_ns` is `bound` in nanoseconds capped at `u64::MAX`. A trusted reading at most `width_ns` wide or a reading satisfying [`Self::settled`] ends the wait. Otherwise, the wait sleeps 10 ms if monotonic elapsed time since the initial clock read is available and below `bound_ns`, less than one second has passed since the snapshot's generation last changed and since the writer last read `ClockWriter::Target` or `ClockWriter::Admitted`, and `stopped()` returns `false`; it ends otherwise. The final round can also sleep.
    #[expect(
        clippy::too_many_arguments,
        reason = "the wait takes the reader's five inputs with its bound, its stop and its width"
    )]
    pub fn open_waiting(
        segment: &Path,
        marker: &Path,
        scale: ClockScale,
        read_attempts: u32,
        bracket_limit_ns: u64,
        bound: Duration,
        stopped: impl FnMut() -> bool,
        width_ns: u64,
    ) -> Result<Self, SegmentV2Error> {
        let reader = Self::open(segment, marker, scale, read_attempts, bracket_limit_ns)?;
        Ok(Self(opened_waiting(
            reader.0, bound, pause, stopped, width_ns,
        )))
    }

    pub fn writer(&self) -> ClockWriter {
        self.0.host.writer()
    }

    pub fn settled(&self, reading: &Reading) -> bool {
        self.0.settled(reading)
    }

    #[cfg(test)]
    pub(super) fn attempt(&mut self) -> Attempt {
        self.0.attempt()
    }

    #[cfg(test)]
    pub(super) fn host_mut(&mut self) -> &mut LinuxHost {
        self.0.host_mut()
    }

    #[cfg(test)]
    pub(super) fn unrecorded(mut self) -> Self {
        self.0.host.recorded = None;
        self
    }

    #[cfg(test)]
    pub(super) fn stamped(
        segment: Option<File>,
        marker: Option<File>,
        read_attempts: u32,
        bracket_limit_ns: u64,
    ) -> Self {
        let host = LinuxHost::vouching(segment, marker, None);
        Reader::new(
            host,
            ClockScale::UtcSmeared,
            read_attempts,
            bracket_limit_ns,
        )
        .map(Self)
        .expect("a reader on an admitted target with attempts and a limit above zero")
    }

    #[cfg(test)]
    pub(crate) fn recorded(
        (segment, marker): (Option<File>, Option<File>),
        paths: Option<(PathBuf, PathBuf)>,
        record: &Path,
        owner: u32,
        audited: &[[u8; 64]],
        read_attempts: u32,
        bracket_limit_ns: u64,
    ) -> Self {
        let host = LinuxHost {
            segment,
            marker,
            paths,
            stamp: None,
            recorded: Some(Recorded {
                writer: Writer::new(owner, audited.iter().copied()),
                record: record.to_path_buf(),
                process: None,
            }),
        };
        Reader::new(
            host,
            ClockScale::UtcSmeared,
            read_attempts,
            bracket_limit_ns,
        )
        .map(Self)
        .expect("a reader on an admitted target with attempts and a limit above zero")
    }

    /// The `sha256` field of the writer record the reader's last admission parsed.
    pub fn writer_digest(&self) -> Option<[u8; 64]> {
        self.0
            .host
            .recorded
            .as_ref()
            .and_then(|recorded| recorded.writer.seen())
    }

    /// Regardless of the last reading's verdict, `inputs` reports whether the reader holds both files open, whether a snapshot exists, and whether the device marker matches the snapshot's marker. A reading names only the first check that fails, and the marker's check stands behind the status, age and support checks; this call answers for the two inputs whatever that verdict was. It reads the marker device once, writes nothing and leaves every later reading as the reader takes it without the call.
    pub fn inputs(&mut self) -> SegmentV2Inputs {
        let opened = self.0.host.opened();
        let (snapshot, marker) = self.0.inputs();
        SegmentV2Inputs {
            opened,
            snapshot,
            marker,
        }
    }
}

impl super::clock::sealed::Sealed for SegmentV2 {}

type Opens = Box<dyn FnMut() -> Option<Awaited<LinuxHost>>>;

pub struct StartClock {
    scale: ClockScale,
    reopened: Reopened<LinuxHost, Opens>,
}

impl StartClock {
    pub fn new(
        segment: &Path,
        marker: &Path,
        contract: &ClockContract,
        read_attempts: u32,
        bracket_limit_ns: u64,
        bound: Duration,
    ) -> Result<Self, SegmentV2Error> {
        admitted_settings(read_attempts, bracket_limit_ns)?;
        let (segment, marker) = (segment.to_path_buf(), marker.to_path_buf());
        let (scale, contract) = (contract.scale, *contract);
        let open: Opens = Box::new(move || {
            let reader =
                SegmentV2::open(&segment, &marker, scale, read_attempts, bracket_limit_ns).ok()?;
            Some(Awaited::new(reader.0, bound, &contract))
        });
        Ok(Self {
            scale,
            reopened: Reopened::new(open),
        })
    }

    pub fn provider(&self) -> ProviderShape {
        ProviderShape {
            scale: self.scale,
            bytes: size_of::<SegmentV2>(),
        }
    }

    pub fn read(&mut self) -> StartReading {
        self.reopened.read()
    }
}

impl PhysicalClock for SegmentV2 {
    fn scale(&self) -> ClockScale {
        self.0.scale
    }

    fn read(&mut self) -> Reading {
        self.0.read()
    }
}
