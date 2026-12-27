//! The client sends PUTs over an in-memory link. The owner writes to a volume backed by the simulated disk.
//! The disk records processor-counter stamps. A transport double records stamps for `receive`, `reclaim`, and
//! `send` on the side the pass measures: the owner's, or the client's.

use std::collections::BTreeMap;

use crate::storage::device::stamps::{self, Point, Stamp};
use crate::storage::owner_fixture::{
    Device, Shape, SimControl, SimDisk, TestPlatform, publish, storage_for_hits,
};
use crate::storage::{BufferArena, CacheVersion, EngineBudget, Storage};

use super::client::{Client, ClientMemory, SessionState};
use super::datagram::{DatagramError, Datagrams, Outgoing, Received};
use super::fetch::Releases;
use super::link::{Faults, LinkEnd, Net, network};
use super::outside_hit_path_tests::{batch_ticks, clocks, kind_bit, setting};
use super::owner::{Bundle, Keys, Owner, OwnerConfig};
use super::owner_tests::{Mux, OWNER, PRINCIPALS, client_config, entries, key, payload, pool};
use super::packet::{PacketLease, PacketPool};
use super::requests::{RequestId, RequestTable};
use super::upload::{PrepareRefused, UploadOutcome};

/// Each object class specifies `(body_bytes, metadata_bytes)`.
const CLASSES: [(usize, usize); 4] = [(3_900, 48), (8_076, 0), (15_743, 48), (241_011, 48)];

const FRAGMENT: usize = super::geometry::FRAGMENT_LEN as usize;
const TTL_MS: u32 = 60_000;

struct Stamping<T> {
    inner: T,
    live: bool,
}

impl<'a, T: Datagrams<'a>> Datagrams<'a> for Stamping<T> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let entered = if self.live { stamps::entered() } else { None };
        let result = self.inner.receive(pool, into, meta);
        if entered.is_some() {
            let count = result.as_ref().map_or(0, |count| *count);
            let leases = into.iter().take(count).flatten();
            let kinds = leases.fold(0, |kinds, lease| kinds | kind_bit(lease.bytes()));
            stamps::left(Point::Receive, count as u32, kinds, entered);
        }
        result
    }

    fn rx_ring(&self) -> u32 {
        self.inner.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.inner.rx_drawn()
    }

    fn reclaim(&mut self) {
        let entered = if self.live { stamps::entered() } else { None };
        self.inner.reclaim();
        stamps::left(Point::Reclaim, 0, 0, entered);
    }

    fn egress_exceeded(&mut self) -> Option<u64> {
        self.inner.egress_exceeded()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let entered = if self.live { stamps::entered() } else { None };
        let result = self.inner.send(batch);
        if entered.is_some() {
            let count = result.as_ref().map_or(0, |count| *count);
            let taken = batch.iter().take(count);
            let kinds = taken.fold(0, |kinds, datagram| kinds | kind_bit(datagram.header));
            stamps::left(Point::Send, count as u32, kinds, entered);
        }
        result
    }
}

type PutOwner<'s, 'a, 'm> = Owner<'s, 'a, 'm, TestPlatform, SimDisk, Stamping<Mux<'a>>>;

fn config(flight: u32) -> OwnerConfig {
    if flight <= 1 {
        return OWNER;
    }
    let slots = 2 * flight;
    OwnerConfig {
        caps: super::session::Caps {
            slots,
            window: OWNER.caps.window,
        },
        serve: super::serve::ServeConfig {
            slots,
            ..OWNER.serve
        },
        request_slots: slots,
        peer_requests: slots,
        put: super::put::PutConfig {
            puts: flight,
            peer_puts: flight,
            run_waiters: flight,
            ..OWNER.put
        },
        ..OWNER
    }
}

struct Scene<'s, 'm> {
    owner: PutOwner<'s, 'm, 'm>,
    control: SimControl,
    client: Client<'m, Stamping<LinkEnd<'m>>>,
    net: std::rc::Rc<std::cell::RefCell<Net<'m>>>,
    turn: u64,
    owner_side: bool,
}

struct Flight<'o> {
    ids: Vec<RequestId>,
    prepared: Vec<bool>,
    next: Vec<u32>,
    object: &'o [u8],
    metadata: u32,
}

impl Scene<'_, '_> {
    fn turn(&mut self, flight: Option<&mut Flight<'_>>) {
        let now = self.turn * 100;
        self.net.borrow_mut().advance(self.turn);
        if !self.owner_side {
            stamps::turn(Point::TurnBegins);
        }
        let _ = self.client.poll(now);
        if let Some(flight) = flight {
            self.feed(flight);
        }
        if !self.owner_side {
            stamps::turn(Point::TurnEnds);
        }
        self.control.tick(64);
        if self.owner_side {
            stamps::turn(Point::TurnBegins);
        }
        self.owner.poll(now);
        if self.owner_side {
            stamps::turn(Point::TurnEnds);
        }
        self.turn += 1;
    }

    fn feed(&mut self, flight: &mut Flight<'_>) {
        let count = flight.object.len().div_ceil(FRAGMENT) as u32;
        let body = flight.object.len() as u32 - flight.metadata;
        for at in 0..flight.ids.len() {
            let id = flight.ids[at];
            if !flight.prepared[at] {
                match self.client.prepare(id, flight.metadata, body, TTL_MS) {
                    Ok(()) => flight.prepared[at] = true,
                    Err(PrepareRefused::Phase) => continue,
                    Err(refused) => panic!("prepare {refused:?}"),
                }
            }
            while flight.next[at] < count {
                let start = flight.next[at] as usize * FRAGMENT;
                let piece = &flight.object[start..flight.object.len().min(start + FRAGMENT)];
                if self.client.supply(id, flight.next[at], piece).is_err() {
                    break;
                }
                flight.next[at] += 1;
            }
        }
    }

    fn puts(&mut self, keys: &[[u8; 32]], version: u64, object: &[u8], metadata: u32) -> u64 {
        let now = self.turn * 100;
        if !self.owner_side {
            stamps::turn(Point::TurnBegins);
        }
        let ids: Vec<RequestId> = (keys.iter())
            .map(|key| {
                let version = CacheVersion(version);
                self.client.put(*key, version, now, 30_000_000).unwrap()
            })
            .collect();
        if !self.owner_side {
            stamps::turn(Point::TurnEnds);
        }
        let mut flight = Flight {
            prepared: vec![false; ids.len()],
            next: vec![0; ids.len()],
            ids,
            object,
            metadata,
        };
        let first = self.turn;
        for _ in 0..50_000 {
            self.turn(Some(&mut flight));
            let ended = (flight.ids.iter()).all(|id| self.client.put_outcome(*id).is_some());
            let census = self.owner.census();
            if ended && census.active + census.draining == 0 {
                break;
            }
        }
        for id in &flight.ids {
            let outcome = self.client.put_outcome(*id);
            let said = format!("version {version} {:?}", self.owner.report());
            assert_eq!(outcome, Some(UploadOutcome::Published), "{said}");
            assert!(self.client.retire(*id));
        }
        self.turn - first
    }
}

const BEGIN: u8 = 0;
const END: u8 = 1;
const RECEIVED: u8 = 32;
const SENT: u8 = 64;

fn lead(kinds: u32) -> u8 {
    let put = kinds & 0x001F_F000;
    let of = if put != 0 { put } else { kinds };
    of.trailing_zeros() as u8
}

fn edge(stamp: &Stamp) -> Option<u8> {
    Some(match stamp.point {
        Point::TurnBegins => BEGIN,
        Point::TurnEnds => END,
        Point::Receive | Point::Send | Point::Pick if stamp.count == 0 => return None,
        Point::SubmitWrite => 2,
        Point::SubmitRead => 3,
        Point::Pick => 4,
        Point::Receive => RECEIVED + lead(stamp.detail),
        Point::Send => SENT + lead(stamp.detail),
        Point::Reclaim | Point::Crc | Point::CrcCopy | Point::Digest | Point::Sha | Point::Copy => {
            return None;
        }
    })
}

fn name(edge: u8) -> String {
    match edge {
        BEGIN => "begin".into(),
        END => "end".into(),
        2 => "write".into(),
        3 => "read".into(),
        4 => "picked".into(),
        RECEIVED..SENT => format!("rx{}", edge - RECEIVED),
        _ => format!("tx{}", edge - SENT),
    }
}

#[derive(Debug, Default, Clone)]
struct Tally {
    cells: BTreeMap<(u8, u8), (u64, u64)>,
    passes: [(u64, u64); 4],
    doubles: u64,
    writes: u64,
    write_bytes: u64,
    reads: u64,
    received: u64,
    sent: u64,
    turns: u64,
    busy_turns: u64,
}

impl Tally {
    fn add(&mut self, trace: &[Stamp]) {
        let clocks = clocks(trace);
        let mut last: Option<(u8, u64)> = None;
        let (mut inside, mut carried) = (false, false);
        for (stamp, clock) in trace.iter().zip(clocks) {
            let count = u64::from(stamp.count);
            let pass = match stamp.point {
                Point::Crc => Some(0),
                Point::CrcCopy => Some(1),
                Point::Digest => Some(2),
                Point::Sha => Some(3),
                _ => None,
            };
            if let Some(pass) = pass.filter(|_| inside) {
                let (calls, bytes) = self.passes[pass];
                self.passes[pass] = (calls + 1, bytes + count);
            }
            let ends = stamp.point == Point::TurnEnds;
            match stamp.point {
                Point::TurnBegins => {
                    (inside, carried) = (true, false);
                    self.turns += 1;
                }
                Point::TurnEnds => self.busy_turns += u64::from(carried),
                Point::SubmitWrite => {
                    self.writes += count;
                    self.write_bytes += count * u64::from(stamp.detail);
                }
                Point::SubmitRead => self.reads += count,
                Point::Receive if inside => self.received += count,
                Point::Send if inside => self.sent += count,
                _ => {}
            }
            if inside {
                self.doubles += stamp.left - stamp.entered;
            }
            let Some(edge) = edge(stamp).filter(|_| inside) else {
                continue;
            };
            carried |= edge > END;
            if let Some((from, since)) = last.filter(|last| last.0 != END) {
                let cell = self.cells.entry((from, edge)).or_default();
                *cell = (cell.0 + 1, cell.1 + clock - since);
            }
            last = Some((edge, clock));
            inside = !ends;
        }
    }

    fn busy(&self) -> u64 {
        let all: u64 = self.cells.values().map(|cell| cell.1).sum();
        all - self.cells.get(&(BEGIN, END)).map_or(0, |cell| cell.1)
    }
}

fn stack() -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    let body = CLASSES.iter().map(|class| class.0).max().unwrap();
    let shape = Shape {
        units: 960,
        slots: 32,
    };
    let storage = storage_for_hits(body, (4, 4), 8, shape);
    let receive = shape.slots as u32 + 1;
    let buffers = crate::storage::volume_fixture::arena_sized(16, 16_384, receive);
    (storage, buffers)
}

fn run(
    rounds: usize,
    flight: usize,
    owner_side: bool,
    fresh: bool,
    mut each: impl FnMut(usize, usize, u64, &[Stamp]),
) {
    let (storage, buffers) = stack();
    let receive = pool();
    let client_pool = pool();
    let slots = (2 * flight).max(4) as u32;
    let sources = 32 * flight as u32;
    let releases = Releases::new(slots, &mut EngineBudget::new(1 << 20)).unwrap();
    let sourcing = crate::storage::owner_fixture::arena(sources);
    let (client_end, owner_end, net) = network(256, 8384, 11, [Faults::default(); 2]);
    let mut device = Device::new(&storage, &buffers);
    publish(&storage, &mut device, &key(200), 0, &payload(100, 5));
    let Device { volume, control } = device;
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let keys = Keys {
        principals: &PRINCIPALS[..1],
        entries: &entries()[..1],
        epoch: 1,
        put: &PRINCIPALS[..1],
    };
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let transport = Stamping {
        inner: Mux::new(vec![owner_end]),
        live: owner_side,
    };
    let mut budget = EngineBudget::new(1 << 26);
    let owner = Owner::start(
        config(flight as u32),
        bundle,
        keys,
        transport,
        &receive,
        &mut budget,
    )
    .map_err(|refused| refused.error)
    .unwrap();
    let mut client_config = client_config(0);
    client_config.caps.slots = slots;
    let memory = ClientMemory {
        receive: &client_pool,
        releases: &releases,
        requests: RequestTable::new(slots, 1, slots),
        sources: super::memory::sources(&sourcing, sources, &mut EngineBudget::new(1 << 20))
            .unwrap(),
        routes: super::client_tests::routes(),
    };
    let key_entry = [entries()[0]];
    let transport = Stamping {
        inner: client_end,
        live: !owner_side,
    };
    let mut budget = EngineBudget::new(1 << 24);
    let client = Client::initialize(client_config, memory, transport, &key_entry, 1, &mut budget)
        .map_err(|refused| refused.error)
        .unwrap();
    let mut scene = Scene {
        owner,
        control,
        client,
        net,
        turn: 0,
        owner_side,
    };
    scene.client.session(0);
    while scene.client.state() != SessionState::Active && scene.turn < 5_000 {
        scene.turn(None);
    }
    assert_eq!(scene.client.state(), SessionState::Active);
    let objects: Vec<Vec<u8>> = (CLASSES.iter().enumerate())
        .map(|(at, (body, metadata))| payload(body + metadata, 11 + at as u64))
        .collect();
    for round in 0..rounds {
        for (class, object) in objects.iter().enumerate() {
            let keys: Vec<[u8; 32]> = (0..flight)
                .map(|at| key((class * flight + at + 1) as u8))
                .collect();
            if fresh && round > 0 {
                for key in &keys {
                    let mut budget = crate::storage::WorkBudget::new(1024);
                    scene.owner.invalidate(key, 4, &mut budget).unwrap();
                }
                for _ in 0..4 {
                    scene.turn(None);
                }
            }
            stamps::arm(1 << 16);
            let turns = scene.puts(&keys, round as u64 + 1, object, CLASSES[class].1 as u32);
            let trace = stamps::disarm();
            assert!(trace.len() < 1 << 16, "the trace kept every stamp");
            each(round, class, turns, &trace);
        }
    }
}

fn kernels(len: usize) {
    let crc = crate::storage::Crc32c::detect();
    let hash = super::data_hash::DataHash::new([0x5A; 16]);
    let resend = super::data_hash::DataHash::new([0xA5; 16]);
    let far = payload(1 << 28, 3);
    let mut to = vec![0u8; 1 << 19];
    let mut sink = 0u64;
    let slot = |call: usize| (call % ((1 << 19) / len)) * len;
    for (label, span) in [("near", len), ("ring", 1 << 19), ("far", 1 << 28)] {
        let strides = span / len;
        let batches = (strides / 100).clamp(201, 2_001);
        let at = |call: usize| (call % strides) * len;
        let check = batch_ticks(batches, |call| {
            sink ^= u64::from(crc.checksum(&far[at(call)..][..len]));
        });
        let copy = batch_ticks(batches, |call| {
            let to = &mut to[slot(call)..][..len];
            to.copy_from_slice(&far[at(call)..][..len]);
            sink ^= u64::from(to[0]);
        });
        let both = batch_ticks(batches, |call| {
            let mut running = crc.start();
            running.update_and_copy(&far[at(call)..][..len], &mut to[slot(call)..][..len]);
            sink ^= u64::from(running.finish());
        });
        let digest = batch_ticks(batches, |call| {
            sink ^= u64::from(hash.digest([&far[at(call)..][..len], &[]])[0]);
        });
        let four = batch_ticks(batches, |call| {
            let from = &far[at(call)..][..len];
            sink ^= u64::from(hash.digest([from, &[]])[0]);
            sink ^= u64::from(crc.checksum(from));
            sink ^= u64::from(resend.digest([from, &[]])[0]);
            to[slot(call)..][..len].copy_from_slice(from);
        });
        let three = batch_ticks(batches, |call| {
            let from = &far[at(call)..][..len];
            sink ^= u64::from(hash.digest([from, &[]])[0]);
            sink ^= u64::from(crc.checksum(from));
            to[slot(call)..][..len].copy_from_slice(from);
        });
        let two = batch_ticks(batches, |call| {
            let from = &far[at(call)..][..len];
            sink ^= u64::from(hash.digest([from, &[]])[0]);
            let mut running = crc.start();
            running.update_and_copy(from, &mut to[slot(call)..][..len]);
            sink ^= u64::from(running.finish());
        });
        println!(
            "kernels len {len} {label} crc {check:.1} copy {copy:.1} crc_copy {both:.1} digest {digest:.1} \
             four {four:.1} three {three:.1} two {two:.1} sink {sink}"
        );
    }
}

#[test]
fn outside_probe_prints_the_clock_of_a_put() {
    if std::env::var_os("OUTSIDE_PUT").is_none() {
        return;
    }
    let rounds = setting("OUTSIDE_PUT_ROUNDS", 2_000);
    let flight = setting("OUTSIDE_PUT_FLIGHT", 1);
    let owner_side = std::env::var("OUTSIDE_PUT_SIDE").map_or(true, |side| side != "client");
    let side = if owner_side { "owner" } else { "client" };
    let skip = rounds / 10;
    let mut tallies = vec![Tally::default(); CLASSES.len()];
    let mut busy = vec![Vec::with_capacity(rounds); CLASSES.len()];
    let mut turns = vec![0u64; CLASSES.len()];
    let fresh = std::env::var_os("OUTSIDE_PUT_FRESH").is_some();
    run(
        rounds,
        flight,
        owner_side,
        fresh,
        |round, class, took, trace| {
            if round < skip {
                return;
            }
            let mut one = Tally::default();
            one.add(trace);
            busy[class].push(one.busy());
            tallies[class].add(trace);
            turns[class] += took;
            if round == skip && std::env::var_os("OUTSIDE_PUT_TRACE").is_some() {
                let clocks = clocks(trace);
                let line: Vec<String> = (trace.iter().zip(&clocks))
                    .map(|(stamp, clock)| {
                        let inside = stamp.left - stamp.entered;
                        let (point, count, detail) = (stamp.point, stamp.count, stamp.detail);
                        format!("{point:?}:{count}:{detail:x}@{clock}+{inside}")
                    })
                    .collect();
                println!("trace class {class} flight {flight}: {}", line.join(" "));
            }
        },
    );
    println!("counter {} ticks a second", stamps::frequency());
    for (class, tally) in tallies.iter().enumerate() {
        let (body, metadata) = CLASSES[class];
        let flights = busy[class].len();
        let puts = (flights * flight) as f64;
        busy[class].sort_unstable();
        let median = busy[class][flights / 2] as f64 / flight as f64;
        let cells: Vec<String> = (tally.cells.iter())
            .map(|((from, to), (count, ticks))| {
                let (count, ticks) = (*count as f64 / puts, *ticks as f64 / puts);
                format!("{}>{} {count:.2} {ticks:.0}", name(*from), name(*to))
            })
            .collect();
        let names = ["crc", "crc_copy", "digest", "sha"];
        let passes: Vec<String> = (names.iter().zip(tally.passes))
            .map(|(name, (calls, bytes))| {
                format!(
                    "{name} {:.2} {:.0}",
                    calls as f64 / puts,
                    bytes as f64 / puts
                )
            })
            .collect();
        let idle = tally.cells.get(&(BEGIN, END)).map_or(0, |cell| cell.1);
        println!(
            "class {class} body {body} metadata {metadata} flight {flight} side {side} puts {puts} \
             busy {:.0} median {median:.0} idle {:.0} doubles {:.0} turns {:.1} measured_turns {:.1} \
             busy_turns {:.1} writes {:.2} write_bytes {:.0} reads {:.2} received {:.2} sent {:.2} | {} | {}",
            tally.busy() as f64 / puts,
            idle as f64 / puts,
            tally.doubles as f64 / puts,
            turns[class] as f64 / flights as f64,
            tally.turns as f64 / flights as f64,
            tally.busy_turns as f64 / flights as f64,
            tally.writes as f64 / puts,
            tally.write_bytes as f64 / puts,
            tally.reads as f64 / puts,
            tally.received as f64 / puts,
            tally.sent as f64 / puts,
            cells.join("; "),
            passes.join("; "),
        );
    }
    if std::env::var_os("OUTSIDE_PUT_KERNELS").is_some() {
        for len in [232, 3_948, 8_192, 16_384] {
            kernels(len);
        }
    }
}

const PASS_NAMES: [&str; 5] = ["tag-digest", "crc", "lane-digest", "crc-copy", "copy"];

fn pass_row(stamp: &Stamp) -> Option<usize> {
    match (stamp.point, stamp.detail) {
        (Point::Digest, 0) => Some(0),
        (Point::Crc, _) => Some(1),
        (Point::Digest, _) => Some(2),
        (Point::CrcCopy, _) => Some(3),
        (Point::Copy, _) => Some(4),
        _ => None,
    }
}

fn unnested(trace: &[Stamp]) {
    for pair in trace.windows(2) {
        let (before, stamp) = (&pair[0], &pair[1]);
        assert!(
            stamp.entered >= before.left,
            "{:?} spans {:?}: the clock takes each stamp's span out once",
            stamp.point,
            before.point
        );
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct PassSum {
    calls: u64,
    bytes: u64,
    ticks: u64,
}

fn pass_sums(trace: &[Stamp], sums: &mut [PassSum; 5]) {
    let mut inside = false;
    for stamp in trace {
        match stamp.point {
            Point::TurnBegins => inside = true,
            Point::TurnEnds => inside = false,
            _ => {}
        }
        if let Some(row) = pass_row(stamp).filter(|_| inside) {
            sums[row].calls += 1;
            sums[row].bytes += u64::from(stamp.count);
            sums[row].ticks += stamp.left - stamp.entered;
        }
    }
}

#[test]
fn outside_probe_prints_a_fill_by_class_and_by_pass() {
    if std::env::var_os("OUTSIDE_FILL").is_none() {
        return;
    }
    let rounds = setting("OUTSIDE_FILL_ROUNDS", 2_000);
    let skip = rounds / 10;
    let ns = |ticks: f64| ticks * 1e9 / stamps::frequency() as f64;
    let mut busy = vec![Vec::with_capacity(rounds); CLASSES.len()];
    stamps::time_passes(false);
    run(rounds, 1, true, true, |round, class, _, trace| {
        if round < skip {
            return;
        }
        unnested(trace);
        let mut one = Tally::default();
        one.add(trace);
        busy[class].push(one.busy());
    });
    let mut rest = vec![0u64; CLASSES.len()];
    let mut sums = vec![[PassSum::default(); 5]; CLASSES.len()];
    stamps::time_passes(true);
    run(rounds, 1, true, true, |round, class, _, trace| {
        if round < skip {
            return;
        }
        unnested(trace);
        let mut one = Tally::default();
        one.add(trace);
        rest[class] += one.busy();
        pass_sums(trace, &mut sums[class]);
    });
    stamps::time_passes(false);
    println!("counter {} ticks a second", stamps::frequency());
    for (class, (body, metadata)) in CLASSES.iter().enumerate() {
        let bytes = body + metadata;
        let fills = busy[class].len() as f64;
        busy[class].sort_unstable();
        let median = ns(busy[class][busy[class].len() / 2] as f64);
        let mean = ns(busy[class].iter().sum::<u64>() as f64 / fills);
        println!("FILL class={class} bytes={bytes} fills={fills} ns={median:.0} mean_ns={mean:.0}");
        let mut timed = rest[class] as f64 / fills;
        for (name, sum) in PASS_NAMES.iter().zip(sums[class]) {
            timed += sum.ticks as f64 / fills;
            println!(
                "PASS class={class} bytes={bytes} pass={name} calls={:.2} pass_bytes={:.0} ns={:.0}",
                sum.calls as f64 / fills,
                sum.bytes as f64 / fills,
                ns(sum.ticks as f64 / fills),
            );
        }
        println!(
            "REST class={class} bytes={bytes} ns={:.0} timed_ns={:.0}",
            ns(rest[class] as f64 / fills),
            ns(timed)
        );
    }
}
