//! Alternates full fill and full verification phases, with at most two operations in flight.

use std::time::{Duration, Instant};

use kestrike::index::ShardIndex;
use kestrike::storage::*;
use serde_json::json;

use crate::device::Device;
use crate::plan::{CONCURRENCY, KEYS};

type Attached<'s, 'a, 'd> = Volume<'s, 'a, LinuxPlatform, Device<'d, 'a>>;
const TRIES: usize = 2;
const PHASE_LIMIT: Duration = Duration::from_secs(60);

struct Filling<'s, 'a> {
    key: usize,
    fill: WritableFill<'s, 'a, LinuxPlatform>,
    taken: usize,
    start: Instant,
}
struct Reading {
    key: usize,
    op: ReadOp,
    seen: usize,
    start: Instant,
}

fn budget() -> WorkBudget {
    WorkBudget::new(1 << 20)
}

fn alive(volume: &Attached<'_, '_, '_>, start: Instant) -> Result<(), String> {
    if crate::interrupted() {
        return Err("signal requested a proven stop".into());
    }
    if volume.is_lost() || volume.readiness() != Readiness::Live || start.elapsed() >= PHASE_LIMIT {
        return Err(format!(
            "workload stopped: readiness={:?} lost={} elapsed={:?}",
            volume.readiness(),
            volume.is_lost(),
            start.elapsed()
        ));
    }
    Ok(())
}

fn fills<'s, 'a>(
    storage: &'s Storage<LinuxPlatform>,
    volume: &mut Attached<'s, 'a, '_>,
    clock: Instant,
    payloads: &[(usize, Vec<u8>)],
    round: u64,
    output: &mut Vec<u64>,
    start: Instant,
) -> Result<(), String> {
    let mut fills = Vec::<Filling<'s, 'a>>::with_capacity(CONCURRENCY);
    let mut events = Vec::with_capacity(16);
    let (mut next, mut acked) = (0, 0);
    let mut departed = true;
    let mut begin = Instant::now();
    while acked < KEYS {
        alive(volume, start)?;
        while fills.len() < CONCURRENCY && next < KEYS {
            if departed {
                departed = !storage
                    .service_fills(ShardIndex(0), TRIES, &mut budget())
                    .is_ok_and(|report| !report.budget_exhausted);
            }
            let (metadata, payload) = &payloads[next];
            let (metadata, body) = (Some(*metadata), Some(payload.len() - metadata));
            let attempt = match storage.begin_fill(
                &crate::plan::key(next),
                CacheVersion(round + 1),
                TRIES,
                &mut budget(),
            ) {
                Ok(attempt) => attempt,
                Err(BeginError::Contended | BeginError::InProgress | BeginError::FillSlotsFull) => {
                    break;
                }
                Err(error) => {
                    return Err(format!("begin_fill key={next} round={round}: {error:?}"));
                }
            };
            let Decision::Admit(admitted) = storage.decide_admission(metadata, body) else {
                return Err(format!("admission refused key={next} round={round}"));
            };
            match attempt.reserve_storage(admitted, metadata, body, TRIES, &mut budget()) {
                Ok(fill) => fills.push(Filling {
                    key: next,
                    fill,
                    taken: 0,
                    start: begin,
                }),
                Err(
                    FillReserveError::BudgetExhausted
                    | FillReserveError::Contended
                    | FillReserveError::ObjectSlotsFull
                    | FillReserveError::PayloadFull
                    | FillReserveError::CleanReserve
                    | FillReserveError::IndexFull
                    | FillReserveError::RetiredPressure
                    | FillReserveError::LeaseLimit,
                ) => {
                    departed = true;
                    break;
                }
                Err(error) => {
                    return Err(format!(
                        "reserve_storage key={next} round={round}: {error:?}"
                    ));
                }
            }
            next += 1;
            begin = Instant::now();
        }
        volume.poll_storage(crate::nanos(clock), &mut events);
        events.clear();
        let mut at = 0;
        while at < fills.len() {
            let progress = fills[at].fill.progress(volume);
            if progress.failed {
                return Err(format!("write failed key={} round={round}", fills[at].key));
            }
            if !progress.is_ready() {
                if progress.submitted_units < progress.len_units {
                    let filling = &mut fills[at];
                    match filling.fill.receive(
                        volume,
                        &payloads[filling.key].1[filling.taken..],
                        &mut WorkBudget::with_io(0, usize::MAX, usize::MAX),
                    ) {
                        Ok(count) => filling.taken += count,
                        Err(
                            ReceiveError::PoolExhausted
                            | ReceiveError::TableFull
                            | ReceiveError::Budget(_),
                        ) => {}
                        Err(error) => {
                            return Err(format!(
                                "receive key={} round={round}: {error:?}",
                                filling.key
                            ));
                        }
                    }
                }
                at += 1;
                continue;
            }

            let Filling {
                key, fill, start, ..
            } = fills.swap_remove(at);
            let lease = fill
                .publish(volume, u64::MAX, TRIES, &mut budget())
                .map_err(|error| format!("publish key={key} round={round}: {error:?}"))?;
            output.push(crate::nanos(start));
            drop(lease);
            departed = true;
            acked += 1;
        }
        if departed {
            departed = !storage
                .service_fills(ShardIndex(0), TRIES, &mut budget())
                .is_ok_and(|report| !report.budget_exhausted);
        }
        let _ = storage.certify(&mut budget());
        let _ = storage.service(&mut budget());
    }
    alive(volume, start)
}

fn hits<'s>(
    storage: &'s Storage<LinuxPlatform>,
    volume: &mut Attached<'s, '_, '_>,
    clock: Instant,
    payloads: &[(usize, Vec<u8>)],
    output: &mut Vec<u64>,
    start: Instant,
) -> Result<(), String> {
    let mut reader = storage.register().map_err(crate::debug)?;
    let mut reads = Vec::<Reading>::with_capacity(CONCURRENCY);
    let mut events = Vec::with_capacity(16);
    let (mut next, mut hit) = (0, 0);
    let mut begin = Instant::now();
    while hit < KEYS {
        alive(volume, start)?;
        while reads.len() < CONCURRENCY && next < KEYS {
            let lease = match reader.lookup(&crate::plan::key(next), TRIES, &mut budget()) {
                Ok(lease) => lease,
                Err(
                    LookupError::Contended | LookupError::LeaseLimit | LookupError::RetainLimit,
                ) => break,
                Err(error) => return Err(format!("lookup key={next}: {error:?}")),
            };
            match volume.read(lease, u64::MAX) {
                Ok(op) => reads.push(Reading {
                    key: next,
                    op,
                    seen: 0,
                    start: begin,
                }),
                Err(refused) => match refused.refusal {
                    ReadRefusal::PoolExhausted | ReadRefusal::OpsExhausted => break,
                    refusal => return Err(format!("read key={next}: {refusal:?}")),
                },
            }
            next += 1;
            begin = Instant::now();
        }
        volume.poll_storage(crate::nanos(clock), &mut events);
        for event in events.drain(..) {
            match event {
                ReadEvent::Chunk { op, chunk, .. } => {
                    let read = reads
                        .iter_mut()
                        .find(|read| read.op == op)
                        .ok_or("foreign chunk")?;
                    let bytes = chunk.bytes();
                    let end = read
                        .seen
                        .checked_add(bytes.len())
                        .ok_or("byte count overflow")?;
                    if payloads[read.key].1.get(read.seen..end) != Some(bytes) {
                        return Err(format!(
                            "byte mismatch key={} offset={}",
                            read.key, read.seen
                        ));
                    }
                    read.seen = end;
                    drop(chunk);
                    let _ = volume.grant_read(op);
                }
                ReadEvent::Done { op, status, .. } => {
                    let at = reads
                        .iter()
                        .position(|read| read.op == op)
                        .ok_or("foreign read terminal")?;
                    let read = reads.swap_remove(at);
                    if status != ReadStatus::Complete || read.seen != payloads[read.key].1.len() {
                        return Err(format!(
                            "read key={} status={status:?} bytes={}",
                            read.key, read.seen
                        ));
                    }
                    output.push(crate::nanos(read.start));
                    hit += 1;
                }
            }
        }
        let _ = storage.certify(&mut budget());
        let _ = storage.service(&mut budget());
    }
    alive(volume, start)
}

struct Counter(i32);

impl Counter {
    fn open() -> Option<Self> {
        let mut attr = [0u64; 8];
        attr[0] = 64 << 32;
        attr[1] = 1;
        attr[4] = 3;
        attr[5] = (1 << 5) | (1 << 6);
        // SAFETY: the initialized 64-byte block is a version-zero perf event attribute.
        let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 0) };
        if fd < 0 {
            eprintln!(
                "user instruction counter unavailable: {}",
                std::io::Error::last_os_error()
            );
            return None;
        }
        Some(Self(fd as i32))
    }

    fn sample(&self) -> Option<[u64; 3]> {
        let mut sample = [0u64; 3];
        // SAFETY: this fd belongs to the counter and sample has 24 writable bytes.
        let n = unsafe { libc::read(self.0, sample.as_mut_ptr().cast(), 24) };
        (n == 24).then_some(sample)
    }
}
impl Drop for Counter {
    fn drop(&mut self) {
        // SAFETY: the counter owns the descriptor.
        unsafe { libc::close(self.0) };
    }
}

#[derive(Default)]
struct Phase {
    ns: u64,
    latency: Vec<u64>,
    instructions: Option<u64>,
}
impl Phase {
    fn values(mut self, bytes_per_round: usize, rounds: u64) -> serde_json::Value {
        self.latency.sort_unstable();
        let ops = self.latency.len();
        let bytes = bytes_per_round as u64 * rounds;
        let percentile = |p: usize| self.latency[(ops * p).div_ceil(100) - 1];
        json!({"ops":ops,"bytes":bytes,"ns":self.ns,
            "ops_s":ops as f64 * 1e9 / self.ns as f64,
            "bytes_s":bytes as f64 * 1e9 / self.ns as f64,
            "p50_ns":percentile(50),"p90_ns":percentile(90),"p99_ns":percentile(99),
            "instructions":self.instructions})
    }
}

fn measure(
    phase: &mut Phase,
    counter: Option<&Counter>,
    run: impl FnOnce(Instant, &mut Vec<u64>) -> Result<(), String>,
) -> Result<(), String> {
    let before = counter.and_then(Counter::sample);
    let start = Instant::now();
    run(start, &mut phase.latency)?;
    phase.ns += crate::nanos(start).max(1);
    let after = counter.and_then(Counter::sample);
    phase.instructions =
        phase
            .instructions
            .zip(before.zip(after))
            .and_then(|(total, (start, end))| {
                if end[1].checked_sub(start[1])? != end[2].checked_sub(start[2])? {
                    return None;
                }
                total.checked_add(end[0].checked_sub(start[0])?)
            });
    Ok(())
}

pub(crate) fn run<'s>(
    storage: &'s Storage<LinuxPlatform>,
    volume: &mut Attached<'s, '_, '_>,
    clock: Instant,
    first: u64,
    rounds: u64,
    payloads: &mut [(usize, Vec<u8>)],
    timed: bool,
) -> Result<serde_json::Value, String> {
    let counter = timed.then(Counter::open).flatten();
    let phase = || Phase {
        instructions: counter.as_ref().map(|_| 0),
        latency: Vec::with_capacity(rounds as usize * KEYS),
        ..Phase::default()
    };
    let (mut fill, mut hit) = (phase(), phase());
    for round in first..first + rounds {
        for (key, (_, bytes)) in payloads.iter_mut().enumerate() {
            bytes[..8].copy_from_slice(&(round << 32 | key as u64).to_le_bytes());
        }
        measure(&mut fill, counter.as_ref(), |start, samples| {
            fills(storage, volume, clock, payloads, round, samples, start)
        })?;
        measure(&mut hit, counter.as_ref(), |start, samples| {
            hits(storage, volume, clock, payloads, samples, start)
        })?;
    }
    let bytes = payloads.iter().map(|(_, bytes)| bytes.len()).sum();
    Ok(json!({"fill":fill.values(bytes, rounds),"hit":hit.values(bytes, rounds)}))
}
