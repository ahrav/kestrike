//! Composed tests run the production [`Reader`] against a simulated host whose segment updates periodically on the host's monotonic clock.
//!
//! The test advances the host's shared monotonic clock in nanoseconds. The segment holds generation zero until the first update. Writer update `k` occurs at `phase_ns + k * period_ns` when that instant is at or before `stops_ns`. The writer rounds the update instant down to a coarse tick for `as_of` and sets the void-after instant to `as_of + VOID_NS`. Each update carries synchronized status, the device's marker, and an even, nonzero generation. Realtime leads monotonic time by [`REAL_NS`]; the boot offset stays fixed at `BOOT_OFFSET_NS`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::clock::{ClockScale, PhysicalClock, Reading};
use super::expiry::NANOS_PER_SECOND;
use super::scripted::TEST_EARLIEST;
use super::segment_v2::{BODY_LEN, ClockId, HEADER_LEN, Host, MARKER_LEN, Reader};

pub(crate) const REAL_NS: u64 = TEST_EARLIEST;
const VOID_NS: u64 = 1_000 * NANOS_PER_SECOND;
const BOOT_OFFSET_NS: u64 = 7 * NANOS_PER_SECOND;
const MARKER: u64 = 0xD15C;
const BOUND_NS: i64 = 200_000;
const DRIFT_PPB: u32 = 50_000;
const ATTEMPTS: u32 = 3;
const BRACKET_NS: u64 = 50_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Writer {
    pub(crate) period_ns: u64,
    /// The monotonic instant of update zero.
    pub(crate) phase_ns: u64,
    /// The writer includes updates scheduled at or before `stops_ns`; `u64::MAX` admits every representable instant.
    pub(crate) stops_ns: u64,
    /// The coarse clock's tick.
    pub(crate) tick_ns: u64,
    /// The answer of [`Host::writer_stores_ordered`].
    pub(crate) ordered: bool,
}

pub(crate) struct SimHost {
    now: Arc<AtomicU64>,
    writer: Writer,
}

impl SimHost {
    /// The segment's 80 bytes at the host's monotonic instant.
    fn image(&self) -> [u8; HEADER_LEN + BODY_LEN] {
        let mut bytes = [0; HEADER_LEN + BODY_LEN];
        bytes[..8].copy_from_slice(&[0x4E, 0x5A, 0x4D, 0x41, 0x00, 0x02, 0x42, 0x43]);
        bytes[8..12].copy_from_slice(&80_u32.to_le_bytes());
        bytes[12..14].copy_from_slice(&2_u16.to_le_bytes());
        let now = self.now.load(Ordering::Relaxed).min(self.writer.stops_ns);
        let Some(since) = now.checked_sub(self.writer.phase_ns) else {
            return bytes;
        };
        let update = since / self.writer.period_ns;
        let written = self.writer.phase_ns + update * self.writer.period_ns;
        let as_of = written / self.writer.tick_ns * self.writer.tick_ns;
        let generation = 2 + 2 * (update % 16_000) as u16;
        bytes[14..16].copy_from_slice(&generation.to_le_bytes());
        let instant = |bytes: &mut [u8], at: usize, nanos: u64| {
            let (seconds, rest) = (nanos / NANOS_PER_SECOND, nanos % NANOS_PER_SECOND);
            bytes[at..at + 8].copy_from_slice(&(seconds as i64).to_le_bytes());
            bytes[at + 8..at + 16].copy_from_slice(&(rest as i64).to_le_bytes());
        };
        instant(&mut bytes, 16, as_of);
        instant(&mut bytes, 32, as_of + VOID_NS);
        bytes[48..56].copy_from_slice(&BOUND_NS.to_le_bytes());
        bytes[56..64].copy_from_slice(&MARKER.to_le_bytes());
        bytes[64..68].copy_from_slice(&DRIFT_PPB.to_le_bytes());
        bytes[68..72].copy_from_slice(&1_i32.to_le_bytes());
        bytes[72] = 1;
        bytes
    }
}

impl Host for SimHost {
    fn segment(&mut self, at: u64, bytes: &mut [u8]) -> Option<usize> {
        let image = self.image();
        let at = usize::try_from(at).ok()?.min(image.len());
        let count = bytes.len().min(image.len() - at);
        bytes[..count].copy_from_slice(&image[at..at + count]);
        Some(count)
    }

    fn marker(&mut self, bytes: &mut [u8]) -> Option<usize> {
        bytes[..4].copy_from_slice(&0x4B4C_4356_u32.to_le_bytes());
        bytes[16..24].copy_from_slice(&MARKER.to_le_bytes());
        Some(MARKER_LEN)
    }

    fn clock(&mut self, clock: ClockId) -> Option<u64> {
        let now = self.now.load(Ordering::Relaxed);
        Some(match clock {
            ClockId::Realtime => REAL_NS + now,
            ClockId::Monotonic => now,
            ClockId::Boottime => now + BOOT_OFFSET_NS,
        })
    }

    fn writer_stores_ordered(&self) -> bool {
        self.writer.ordered
    }
}

pub(crate) struct DaemonClock(Reader<SimHost>);

impl DaemonClock {
    /// The reader shares the test's monotonic clock, so advancing `now` advances simulated time for the reader.
    pub(crate) fn constructed(now: &Arc<AtomicU64>, writer: Writer) -> Box<dyn PhysicalClock> {
        let host = SimHost {
            now: Arc::clone(now),
            writer,
        };
        let reader = Reader::new(host, ClockScale::UtcSmeared, ATTEMPTS, BRACKET_NS);
        Box::new(Self(reader.expect("a reader on a supported target")))
    }
}

impl super::clock::sealed::Sealed for DaemonClock {}

impl PhysicalClock for DaemonClock {
    fn scale(&self) -> ClockScale {
        ClockScale::UtcSmeared
    }

    fn read(&mut self) -> Reading {
        self.0.read()
    }
}
