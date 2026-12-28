//! The client sends GETs over an in-memory link. The owner reads from a volume backed by the simulated disk.
//! The disk records processor-counter stamps. The owner's transport records stamps for `receive`, `reclaim`, and `send`.

use crate::storage::device::stamps::{self, Point, Stamp};
use crate::storage::owner_fixture::{
    Device, Shape, SimControl, SimDisk, TestPlatform, publish, storage_for_hits,
    storage_for_population,
};
use crate::storage::{BufferArena, EngineBudget, Storage};

use super::KIND_AT;
use super::client::{Client, ClientMemory, SessionState};
use super::datagram::{DatagramError, Datagrams, Outgoing, Received};
use super::fetch::{Outcome, Releases};
use super::frame::Kind;
use super::link::{Faults, LinkEnd, Net, network};
use super::owner::{Bundle, Keys, Owner, OwnerConfig};
use super::owner_tests::{Mux, OWNER, PRINCIPALS, client_config, entries, key, payload, pool};
use super::packet::{PacketLease, PacketPool};
use super::requests::{RequestId, RequestTable};

const CLASSES: [(usize, usize); 5] = [
    (8_192, 48),
    (15_743, 48),
    (241_011, 48),
    (8_076, 0),
    (3_900, 48),
];

const READ_BUFFERS: u32 = 16;

pub(super) fn kind_bit(frame: &[u8]) -> u32 {
    frame.get(KIND_AT).map_or(0, |kind| 1 << (kind & 31))
}

fn bit(kind: Kind) -> u32 {
    1 << (kind as u8 & 31)
}

struct Stamped<'a>(Mux<'a>);

impl<'a> Datagrams<'a> for Stamped<'a> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let entered = stamps::entered();
        let result = self.0.receive(pool, into, meta);
        if entered.is_some() {
            let count = result.as_ref().map_or(0, |count| *count);
            let leases = into.iter().take(count).flatten();
            let kinds = leases.fold(0, |kinds, lease| kinds | kind_bit(lease.bytes()));
            stamps::left(Point::Receive, count as u32, kinds, entered);
        }
        result
    }

    fn rx_ring(&self) -> u32 {
        self.0.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.0.rx_drawn()
    }

    fn reclaim(&mut self) {
        let entered = stamps::entered();
        self.0.reclaim();
        stamps::left(Point::Reclaim, 0, 0, entered);
    }

    fn egress_exceeded(&mut self) -> Option<u64> {
        self.0.egress_exceeded()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let entered = stamps::entered();
        let result = self.0.send(batch);
        if entered.is_some() {
            let count = result.as_ref().map_or(0, |count| *count);
            let taken = batch.iter().take(count);
            let kinds = taken.fold(0, |kinds, datagram| kinds | kind_bit(datagram.header));
            stamps::left(Point::Send, count as u32, kinds, entered);
        }
        result
    }
}

type StampedOwner<'s, 'a, 'm> = Owner<'s, 'a, 'm, TestPlatform, SimDisk, Stamped<'a>>;

fn config(flight: u32) -> OwnerConfig {
    let slots = flight.max(4);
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
        ..OWNER
    }
}
struct Scene<'s, 'm> {
    owner: StampedOwner<'s, 'm, 'm>,
    control: SimControl,
    client: Client<'m, LinkEnd<'m>>,
    net: std::rc::Rc<std::cell::RefCell<Net<'m>>>,
    turn: u64,
}

impl Scene<'_, '_> {
    fn turn(&mut self) {
        let now = self.turn * 100;
        self.net.borrow_mut().advance(self.turn);
        let _ = self.client.poll(now);
        self.control.tick(64);
        stamps::turn(Point::TurnBegins);
        self.owner.poll(now);
        stamps::turn(Point::TurnEnds);
        self.turn += 1;
    }

    /// Returns the bytes the client took from `flight` GETs of `key` issued in one turn.
    fn gets(&mut self, key: [u8; 32], flight: usize) -> usize {
        let now = self.turn * 100;
        let ids: Vec<RequestId> = (0..flight)
            .map(|_| self.client.get(key, 64, 1 << 20, now, 30_000_000).unwrap())
            .collect();
        let mut bytes = 0;
        for _ in 0..50_000 {
            self.turn();
            for id in &ids {
                while let Some(fragment) = self.client.take(*id) {
                    bytes += fragment.bytes().len();
                }
            }
            let census = self.owner.census();
            let ended = ids.iter().all(|id| self.client.outcome(*id).is_some());
            if ended && census.active + census.draining == 0 {
                break;
            }
        }
        for id in ids {
            let outcome = self.client.outcome(id);
            let said = format!("key {} flight {flight} {:?}", key[0], self.owner.report());
            assert_eq!(outcome, Some(Outcome::Complete), "{said}");
            assert!(self.client.retire(id));
        }
        bytes
    }
}

const EDGES: [&str; 9] = [
    "begin", "get", "ack", "frame", "submit", "picked", "data", "reply", "end",
];

/// The edge a stamp ends a segment of the owner's clock with: a turn's bound or a call that carried something.
fn edge(stamp: &Stamp) -> Option<usize> {
    let kinds = stamp.detail;
    Some(match stamp.point {
        Point::TurnBegins => 0,
        Point::Receive | Point::Send | Point::Pick if stamp.count == 0 => return None,
        Point::Receive if kinds & bit(Kind::Get) != 0 => 1,
        Point::Receive if kinds & bit(Kind::Ack) != 0 => 2,
        Point::Receive => 3,
        Point::SubmitRead | Point::SubmitWrite => 4,
        Point::Pick => 5,
        Point::Send if kinds & bit(Kind::Data) != 0 => 6,
        Point::Send => 7,
        Point::TurnEnds => 8,
        Point::Reclaim | Point::Crc | Point::CrcCopy | Point::Digest | Point::Sha | Point::Copy => {
            return None;
        }
    })
}

/// The owner's clock at each stamp: the counter's time inside turns and outside stamped calls.
pub(super) fn clocks(trace: &[Stamp]) -> Vec<u64> {
    let mut clock = 0;
    let mut running = None;
    trace
        .iter()
        .map(|stamp| {
            if let Some(from) = running {
                clock += stamp.entered - from;
            }
            running = match stamp.point {
                Point::TurnEnds => None,
                Point::TurnBegins => Some(stamp.left),
                _ => running.map(|_| stamp.left),
            };
            clock
        })
        .collect()
}

/// Sums over traces: each cell holds the segments from one edge to the next, their count and their ticks of the
/// owner's clock; `passes` holds each kernel's calls and bytes.
#[derive(Debug, Default, Clone)]
struct Tally {
    cells: [[(u64, u64); 9]; 9],
    passes: [(u64, u64); 5],
    doubles: u64,
    commands: u64,
    command_bytes: u64,
    received: u64,
    sent: u64,
}

impl Tally {
    fn add(&mut self, trace: &[Stamp]) {
        let clocks = clocks(trace);
        let mut last: Option<(usize, u64)> = None;
        let (mut inside, mut digested) = (false, false);
        for (stamp, clock) in trace.iter().zip(clocks) {
            self.doubles += stamp.left - stamp.entered;
            let count = u64::from(stamp.count);
            let pass = match stamp.point {
                Point::Crc if digested => Some(1),
                Point::Crc => Some(0),
                Point::Digest => Some(2),
                Point::Sha => Some(3),
                Point::CrcCopy => Some(4),
                _ => None,
            };
            if let Some(pass) = pass.filter(|_| inside) {
                let (calls, bytes) = self.passes[pass];
                self.passes[pass] = (calls + 1, bytes + count);
            }
            match stamp.point {
                Point::TurnBegins => (inside, digested) = (true, false),
                Point::TurnEnds => inside = false,
                Point::Digest => digested = true,
                Point::SubmitRead => {
                    self.commands += 1;
                    self.command_bytes += u64::from(stamp.detail);
                }
                Point::Receive => self.received += count,
                Point::Send => self.sent += count,
                _ => {}
            }
            let Some(edge) = edge(stamp) else { continue };
            if let Some((from, since)) = last.filter(|last| last.0 != 8) {
                let cell = &mut self.cells[from][edge];
                *cell = (cell.0 + 1, cell.1 + clock - since);
            }
            last = Some((edge, clock));
        }
    }

    /// Ticks of the owner's clock in turns that carried something.
    fn busy(&self) -> u64 {
        let all: u64 = self.cells.iter().flatten().map(|cell| cell.1).sum();
        all - self.cells[0][8].1
    }
}

fn stack(flight: u32, commands: u32) -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    let body = CLASSES.iter().map(|class| class.0).max().unwrap();
    let ops = flight.max(4);
    let shape = Shape {
        units: 512,
        slots: 8,
    };
    let storage = storage_for_hits(body, (ops, commands), flight.max(8) as usize, shape);
    let receive = shape.slots as u32 + 1;
    let buffers = crate::storage::volume_fixture::arena_sized(READ_BUFFERS, 16_384, receive);
    (storage, buffers)
}

/// Hands `each` the trace of every flight: `rounds` flights of `flight` GETs of each class in turn.
fn run(rounds: usize, flight: usize, commands: u32, mut each: impl FnMut(usize, usize, &[Stamp])) {
    let (storage, buffers) = stack(flight as u32, commands);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(flight.max(4) as u32, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(256, 8384, 11, [Faults::default(); 2]);
    let mut device = Device::new(&storage, &buffers);
    let objects: Vec<Vec<u8>> = (CLASSES.iter().enumerate())
        .map(|(at, (body, metadata))| payload(body + metadata, 11 + at as u64))
        .collect();
    for (at, object) in objects.iter().enumerate() {
        publish(
            &storage,
            &mut device,
            &key(at as u8 + 1),
            CLASSES[at].1,
            object,
        );
    }
    let Device { volume, control } = device;
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let keys = Keys {
        principals: &PRINCIPALS[..1],
        entries: &entries()[..1],
        epoch: 1,
        put: &[],
    };
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let owner = Owner::start(
        config(flight as u32),
        bundle,
        keys,
        Stamped(Mux::new(vec![owner_end])),
        &receive,
        &mut EngineBudget::new(1 << 26),
    )
    .map_err(|refused| refused.error)
    .unwrap();
    let slots = flight.max(4) as u32;
    let mut client_config = client_config(0);
    client_config.caps.slots = slots;
    let memory = ClientMemory {
        receive: &client_pool,
        releases: &releases,
        requests: RequestTable::new(slots, 1, slots),
        sources: Box::default(),
        routes: super::client_tests::routes(),
    };
    let key_entry = [entries()[0]];
    let client = Client::initialize(
        client_config,
        memory,
        client_end,
        &key_entry,
        1,
        &mut EngineBudget::new(1 << 24),
    )
    .unwrap();
    let mut scene = Scene {
        owner,
        control,
        client,
        net,
        turn: 0,
    };
    scene.client.session(0);
    while scene.client.state() != SessionState::Active && scene.turn < 5_000 {
        scene.turn();
    }
    assert_eq!(scene.client.state(), SessionState::Active);
    for round in 0..rounds {
        for (class, object) in objects.iter().enumerate() {
            stamps::arm(1 << 16);
            let bytes = scene.gets(key(class as u8 + 1), flight);
            let trace = stamps::disarm();
            assert_eq!(bytes, flight * object.len(), "class {class}");
            assert!(trace.len() < 1 << 16, "the trace kept every stamp");
            each(round, class, &trace);
        }
    }
}

fn spread_key(n: u64) -> [u8; 32] {
    let mut words = crate::storage::seeded::SplitMix64::new(n);
    let mut key = [0u8; 32];
    for chunk in key.chunks_mut(8) {
        chunk.copy_from_slice(&words.next_u64().to_le_bytes());
    }
    key
}

/// Hands `each` the trace of every GET: `gets` GETs, one at a time, of keys drawn by `seed` from `keys` published
/// objects of `class`.
fn run_population(
    (keys, class): (usize, usize),
    gets: usize,
    commands: u32,
    seed: u64,
    mut each: impl FnMut(usize, &[Stamp]),
) {
    let (body, metadata) = CLASSES[class];
    let unit = crate::storage::IO_UNIT;
    let per = (body + metadata + 256).div_ceil(unit);
    let shape = Shape {
        units: keys * per + 512,
        slots: keys + 16,
    };
    let storage = storage_for_population(body, (4, commands), 8, shape, 8);
    let buffers = crate::storage::volume_fixture::arena_sized(READ_BUFFERS, 16_384, 9);
    let capacity = (((shape.units + 64) * unit) as u64).next_multiple_of(1 << 20);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(256, 8384, 11, [Faults::default(); 2]);
    let (volume, control) = crate::storage::volume_fixture::attach_sized(
        &storage,
        &buffers,
        crate::storage::volume_fixture::DEPTH,
        16_384,
        capacity,
    )
    .map_err(|_| "the attach refused")
    .unwrap();
    let mut device = Device { volume, control };
    let object = payload(body + metadata, 11);
    let filled = std::time::Instant::now();
    for at in 0..keys {
        publish(
            &storage,
            &mut device,
            &spread_key(at as u64),
            metadata,
            &object,
        );
        if at % 4 == 3 {
            crate::storage::owner_fixture::service(&storage);
        }
    }
    println!(
        "pop published {keys} objects of {} bytes in {} ms, units {} capacity {capacity}",
        object.len(),
        filled.elapsed().as_millis(),
        shape.units
    );
    let Device { volume, control } = device;
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let keys_of = Keys {
        principals: &PRINCIPALS[..1],
        entries: &entries()[..1],
        epoch: 1,
        put: &[],
    };
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let owner = Owner::start(
        config(1),
        bundle,
        keys_of,
        Stamped(Mux::new(vec![owner_end])),
        &receive,
        &mut EngineBudget::new(1 << 26),
    )
    .map_err(|refused| refused.error)
    .unwrap();
    let mut client_config = client_config(0);
    client_config.caps.slots = 4;
    let memory = ClientMemory {
        receive: &client_pool,
        releases: &releases,
        requests: RequestTable::new(4, 1, 4),
        sources: Box::default(),
        routes: super::client_tests::routes(),
    };
    let key_entry = [entries()[0]];
    let client = Client::initialize(
        client_config,
        memory,
        client_end,
        &key_entry,
        1,
        &mut EngineBudget::new(1 << 24),
    )
    .unwrap();
    let mut scene = Scene {
        owner,
        control,
        client,
        net,
        turn: 0,
    };
    scene.client.session(0);
    while scene.client.state() != SessionState::Active && scene.turn < 5_000 {
        scene.turn();
    }
    assert_eq!(scene.client.state(), SessionState::Active);
    let mut order = crate::storage::seeded::SplitMix64::new(seed);
    for get in 0..gets {
        let at = order.next_u64() % keys as u64;
        stamps::arm(1 << 16);
        let bytes = scene.gets(spread_key(at), 1);
        let trace = stamps::disarm();
        assert_eq!(bytes, object.len(), "get {get} key {at}");
        assert!(trace.len() < 1 << 16, "the trace kept every stamp");
        each(get, &trace);
    }
}

fn middle(values: &mut [u64], part: usize) -> u64 {
    values.sort_unstable();
    values[(values.len() - 1) * part / 100]
}

/// Runs where `OUTSIDE_POP` is set: `OUTSIDE_POP_GETS` GETs, one at a time, over `OUTSIDE_POP_KEYS` objects of
/// class `OUTSIDE_POP_CLASS` under `OUTSIDE_POP_COMMANDS` read commands, the first tenth left out of the printed
/// figures.
#[test]
fn outside_probe_prints_the_owner_clock_of_a_hit_over_a_population() {
    if std::env::var_os("OUTSIDE_POP").is_none() {
        return;
    }
    let keys = setting("OUTSIDE_POP_KEYS", 1_024);
    let class = setting("OUTSIDE_POP_CLASS", 1);
    let gets = setting("OUTSIDE_POP_GETS", 20_000);
    let commands = setting("OUTSIDE_POP_COMMANDS", 4) as u32;
    let seed = setting("OUTSIDE_POP_SEED", 7) as u64;
    let skip = gets / 10;
    let mut tally = Tally::default();
    let (mut busy, mut doubles) = (Vec::with_capacity(gets), Vec::with_capacity(gets));
    let mut span = (0, 0);
    run_population((keys, class), gets, commands, seed, |get, trace| {
        if get < skip {
            return;
        }
        if get == skip {
            span.0 = stamps::counter();
        }
        let mut one = Tally::default();
        one.add(trace);
        busy.push(one.busy());
        doubles.push(one.doubles);
        tally.add(trace);
        span.1 = stamps::counter();
    });
    let (body, metadata) = CLASSES[class];
    let count = busy.len() as f64;
    let mut both: Vec<u64> = busy.iter().zip(&doubles).map(|(a, b)| a + b).collect();
    let names = ["crc_volume", "crc_frame", "digest", "sha", "crc_copy"];
    let passes: Vec<String> = (names.iter().zip(tally.passes))
        .map(|(name, (calls, bytes))| {
            format!(
                "{name} {:.2} {:.0}",
                calls as f64 / count,
                bytes as f64 / count
            )
        })
        .collect();
    println!(
        "pop keys {keys} class {class} body {body} metadata {metadata} commands {commands} gets {count} \
         busy {:.0} median {} p90 {} doubles {:.0} median {} p90 {} both median {} p90 {} idle {:.0} reads {:.2} \
         read_bytes {:.0} wall {:.0} ticks {} | {}",
        tally.busy() as f64 / count,
        middle(&mut busy, 50),
        middle(&mut busy, 90),
        tally.doubles as f64 / count,
        middle(&mut doubles, 50),
        middle(&mut doubles, 90),
        middle(&mut both, 50),
        middle(&mut both, 90),
        tally.cells[0][8].1 as f64 / count,
        tally.commands as f64 / count,
        tally.command_bytes as f64 / count,
        (span.1 - span.0) as f64 / count,
        stamps::frequency(),
        passes.join("; "),
    );
}

/// Runs where `OUTSIDE_CPUS` is set: samples the thread's processors as an owner's start does, binds the thread to
/// the owner's one and polls for `OUTSIDE_CPUS_MS` milliseconds.
#[test]
fn outside_probe_prints_the_cpus_a_start_takes() {
    if std::env::var_os("OUTSIDE_CPUS").is_none() {
        return;
    }
    let ahead = setting("OUTSIDE_CPUS_AHEAD_MS", 0) as u64;
    let from = std::time::Instant::now();
    let mut sink = 0u64;
    while (from.elapsed().as_millis() as u64) < ahead {
        sink = sink.wrapping_add(stamps::counter());
    }
    let (recovery, owner) = crate::host::plan::recovery_cpus().unwrap();
    let bound = crate::storage::CpuSet::from_cpus(&[owner as usize]).map(|one| one.apply_current());
    let list: Vec<String> = recovery.cpus().map(|cpu| cpu.to_string()).collect();
    println!(
        "cpus owner {owner} bound {} recovery {} list {}",
        matches!(bound, Some(Ok(()))),
        list.len(),
        list.join(",")
    );
    let spin = setting("OUTSIDE_CPUS_MS", 1_000) as u64;
    let from = std::time::Instant::now();
    let mut turns = 0u64;
    while (from.elapsed().as_millis() as u64) < spin {
        turns += 1;
        sink = sink.wrapping_add(stamps::counter());
    }
    println!(
        "cpus owner {owner} turns {turns} now {:?} sink {sink}",
        crate::soak::current_cpu()
    );
}

/// Runs where `OUTSIDE_COLD` is set: for `OUTSIDE_COLD_MS` milliseconds each, the checksum, a copy, a copy with
/// the checksum of the copy, and the data digest, over buffers of `OUTSIDE_COLD_LEN` bytes taken in turn from a
/// region of `OUTSIDE_COLD_MIB` MiB, and prints each pass's bytes a second.
#[test]
fn outside_probe_prints_the_rate_of_a_pass_over_a_region() {
    if std::env::var_os("OUTSIDE_COLD").is_none() {
        return;
    }
    let bytes = setting("OUTSIDE_COLD_MIB", 1_024) << 20;
    let len = setting("OUTSIDE_COLD_LEN", 16_384);
    let ms = setting("OUTSIDE_COLD_MS", 3_000) as u128;
    let mut words = crate::storage::seeded::SplitMix64::new(3);
    let mut far = vec![0u8; bytes];
    for chunk in far.chunks_mut(8) {
        chunk.copy_from_slice(&words.next_u64().to_le_bytes()[..chunk.len()]);
    }
    let crc = crate::storage::Crc32c::detect();
    let hash = super::data_hash::DataHash::new([0x5A; 16]);
    let strides = bytes / len;
    let mut into = vec![0u8; len];
    let mut sink = 0u64;
    let mut rates = [0f64; 4];
    for (pass, rate) in rates.iter_mut().enumerate() {
        let (mut done, mut at) = (0u64, 0usize);
        let from = std::time::Instant::now();
        while from.elapsed().as_millis() < ms {
            for _ in 0..64 {
                let buffer = &far[at * len..][..len];
                match pass {
                    0 => sink ^= u64::from(crc.checksum(buffer)),
                    1 => {
                        into.copy_from_slice(buffer);
                        sink ^= u64::from(into[len / 2]);
                    }
                    2 => {
                        into.copy_from_slice(buffer);
                        sink ^= u64::from(crc.checksum(&into));
                    }
                    _ => sink ^= u64::from(hash.digest([buffer, &[]])[0]),
                }
                at = (at + 1) % strides;
            }
            done += 64 * len as u64;
        }
        *rate = done as f64 / from.elapsed().as_secs_f64() / 1e6;
    }
    println!(
        "cold region {bytes} len {len} crc {:.0} copy {:.0} copy_crc {:.0} digest {:.0} MB a second, sink {sink}",
        rates[0], rates[1], rates[2], rates[3]
    );
}

/// The read commands and the device bytes a hit of each class takes under buffers of 16,384 bytes.
const COMMANDS: [(u64, u64); 5] = [
    (1, 8_704),
    (1, 16_384),
    (15, 241_664),
    (1, 8_192),
    (1, 4_096),
];

/// A hit of each class, one GET at a time and four at once, submits the commands its record spans and sends a
/// datagram for each fragment, and its busy turns hold a segment from the GET to the first submit and one from
/// each completion to a send of DATA.
#[test]
fn a_stamped_hit_submits_its_commands_and_sends_its_fragments() {
    for flight in [1, 4] {
        run(3, flight, 4, |round, class, trace| {
            let mut tally = Tally::default();
            tally.add(trace);
            let said = format!("round {round} class {class} flight {flight}: {tally:?}");
            let (body, metadata) = CLASSES[class];
            let fragments = (body + metadata).div_ceil(8_192) as u64;
            let (commands, bytes) = COMMANDS[class];
            let flight = flight as u64;
            assert_eq!(tally.commands, flight * commands, "{said}");
            assert_eq!(tally.command_bytes, flight * bytes, "{said}");
            assert!(tally.sent >= flight * fragments, "{said}");
            assert!(
                tally.cells[1][4].0 >= 1 && tally.cells[1][4].1 > 0,
                "{said}"
            );
            let answered: u64 = tally.cells.iter().map(|row| row[6].0).sum();
            assert!(
                answered >= 1 && tally.busy() > tally.cells[1][4].1,
                "{said}"
            );
        });
    }
}

pub(super) fn setting(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// The median, over `batches` batches of a hundred calls of `work`, of a batch's ticks for a call.
pub(super) fn batch_ticks(batches: usize, mut work: impl FnMut(usize)) -> f64 {
    let mut ticks: Vec<u64> = (0..batches)
        .map(|batch| {
            let from = stamps::counter();
            for call in 0..100 {
                work(batch * 100 + call);
            }
            stamps::counter() - from
        })
        .collect();
    ticks.sort_unstable();
    ticks[batches / 2] as f64 / 100.0
}

/// The median ticks of `calls` calls of `work`.
fn median_ticks(calls: usize, mut work: impl FnMut(usize)) -> u64 {
    let mut ticks: Vec<u64> = (0..calls)
        .map(|call| {
            let from = stamps::counter();
            work(call);
            stamps::counter() - from
        })
        .collect();
    ticks.sort_unstable();
    ticks[calls / 2]
}

/// Prints a call's ticks of the checksum and of the data digest over `len` bytes: over one buffer again and
/// again, and over each buffer of 256 MiB in turn.
fn kernels(len: usize) {
    let crc = crate::storage::Crc32c::detect();
    let hash = super::data_hash::DataHash::new([0x5A; 16]);
    let far = payload(1 << 28, 3);
    let near = &far[..len];
    let strides = far.len() / len;
    let mut sink = 0u64;
    let crc_near = batch_ticks(201, |_| sink ^= u64::from(crc.checksum(near)));
    let crc_far = batch_ticks(strides / 100, |call| {
        sink ^= u64::from(crc.checksum(&far[call * len..][..len]));
    });
    let digest_near = batch_ticks(201, |_| sink ^= u64::from(hash.digest([near, &[]])[0]));
    let digest_far = batch_ticks(strides / 100, |call| {
        sink ^= u64::from(hash.digest([&far[call * len..][..len], &[]])[0]);
    });
    println!(
        "kernels len {len} crc {crc_near:.1} far {crc_far:.1} digest {digest_near:.1} far {digest_far:.1} sink {sink}"
    );
}

/// Runs where `OUTSIDE_HIT` is set: `OUTSIDE_HIT_ROUNDS` flights of `OUTSIDE_HIT_FLIGHT` GETs of each class under
/// `OUTSIDE_HIT_COMMANDS` read commands, the first tenth of the flights left out of the printed means.
#[test]
fn outside_probe_prints_the_owner_clock_of_a_hit() {
    if std::env::var_os("OUTSIDE_HIT").is_none() {
        return;
    }
    let rounds = setting("OUTSIDE_HIT_ROUNDS", 2_000);
    let flight = setting("OUTSIDE_HIT_FLIGHT", 1);
    let commands = setting("OUTSIDE_HIT_COMMANDS", 4) as u32;
    let skip = rounds / 10;
    let mut tallies = vec![Tally::default(); CLASSES.len()];
    let mut busy = vec![Vec::with_capacity(rounds); CLASSES.len()];
    run(rounds, flight, commands, |round, class, trace| {
        if round < skip {
            return;
        }
        let mut one = Tally::default();
        one.add(trace);
        busy[class].push(one.busy());
        tallies[class].add(trace);
        if round == skip && std::env::var_os("OUTSIDE_HIT_TRACE").is_some() {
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
    });
    stamps::arm(1 << 18);
    stamps::turn(Point::TurnBegins);
    for _ in 0..100_000 {
        let entered = stamps::entered();
        stamps::left(Point::Reclaim, 0, 0, entered);
    }
    stamps::turn(Point::TurnEnds);
    let mut empty = Tally::default();
    empty.add(&stamps::disarm());
    let bias = empty.cells[0][8].1 as f64 / 100_000.0;
    let reading = median_ticks(20_001, |_| {});
    let ticks = stamps::frequency();
    println!(
        "counter {ticks} ticks a second, reading {reading} ticks, stamp bias {bias:.1} ticks a call"
    );
    for (class, tally) in tallies.iter().enumerate() {
        let (body, metadata) = CLASSES[class];
        let flights = busy[class].len();
        let gets = (flights * flight) as f64;
        busy[class].sort_unstable();
        let median = busy[class][flights / 2] as f64 / flight as f64;
        let cells: Vec<String> = (0..9)
            .flat_map(|from| (0..9).map(move |to| (from, to)))
            .filter(|(from, to)| tally.cells[*from][*to].0 > 0)
            .map(|(from, to)| {
                let (count, ticks) = tally.cells[from][to];
                let (count, ticks) = (count as f64 / gets, ticks as f64 / gets);
                format!("{}>{} {count:.2} {ticks:.0}", EDGES[from], EDGES[to])
            })
            .collect();
        let names = ["crc_volume", "crc_frame", "digest", "sha", "crc_copy"];
        let passes: Vec<String> = (names.iter().zip(tally.passes))
            .map(|(name, (calls, bytes))| {
                format!(
                    "{name} {:.2} {:.0}",
                    calls as f64 / gets,
                    bytes as f64 / gets
                )
            })
            .collect();
        println!(
            "class {class} body {body} metadata {metadata} flight {flight} commands {commands} gets {gets} \
             busy {:.0} median {median:.0} idle {:.0} doubles {:.0} reads {:.2} read_bytes {:.0} \
             received {:.2} sent {:.2} | {} | {}",
            tally.busy() as f64 / gets,
            tally.cells[0][8].1 as f64 / gets,
            tally.doubles as f64 / gets,
            tally.commands as f64 / gets,
            tally.command_bytes as f64 / gets,
            tally.received as f64 / gets,
            tally.sent as f64 / gets,
            cells.join("; "),
            passes.join("; "),
        );
    }
    if std::env::var_os("OUTSIDE_HIT_KERNELS").is_some() {
        sha_blocks();
        for len in [128, 256, 512, 4_096, 8_192, 16_384] {
            kernels(len);
        }
    }
}

/// Prints a call's ticks of one chain of SHA-256 compressions over one block and over four.
#[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
fn sha_blocks() {
    if !super::sha_one::detected() {
        return;
    }
    let blocks = [[0x5A_u8; 64]; 4];
    let mut state = super::SHA256_IV;
    let four = batch_ticks(201, |_| {
        // SAFETY: `detected` returned true above, so the CPU has every feature `compress` enables.
        unsafe { super::sha_one::compress(&mut state, &blocks) }
    });
    let one = batch_ticks(201, |_| {
        // SAFETY: `detected` returned true above, so the CPU has every feature `compress` enables.
        unsafe { super::sha_one::compress(&mut state, &blocks[..1]) }
    });
    println!("kernels sha one {one:.1} four {four:.1} state {}", state[0]);
}

#[cfg(not(all(target_arch = "aarch64", target_endian = "little", not(miri))))]
fn sha_blocks() {}
