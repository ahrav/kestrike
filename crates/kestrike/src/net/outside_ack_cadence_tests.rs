//! A client sends GETs to an owner over an in-memory link.
//! `INSIDE` accumulates counter ticks per thread for `Timed::receive`, `Timed::reclaim`, and `Timed::send`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::storage::device::stamps::{self, Point};
use crate::storage::owner_fixture::{
    Device, Shape, SimControl, SimDisk, TestPlatform, publish, storage_for_hits,
};
use crate::storage::{BufferArena, EngineBudget, Storage};

use super::cadence::{self, Counts};
use super::client::{Client, ClientMemory, SessionState};
use super::datagram::{DatagramError, Datagrams, Outgoing, Received};
use super::fetch::{Outcome, Releases};
use super::frame::Kind;
use super::link::{Faults, LinkEnd, Net, network};
use super::outside_hit_path_tests::{CLASSES, READ_BUFFERS, Stamped, Tally, bit, kind_bit};
use super::owner::{Bundle, Keys, Owner, OwnerConfig};
use super::owner_tests::{Mux, OWNER, PRINCIPALS, client_config, entries, key, payload};
use super::packet::{PacketLease, PacketPool};
use super::requests::{RequestId, RequestTable};
use super::rules::{Capture, Chain, Effect, MANIFEST, Rule, Selector};

#[derive(Debug, Clone, Copy)]
pub(super) struct Setup {
    pub(super) read_ahead: u8,
    pub(super) window: u32,
    /// The disk completes up to `tick` commands per turn; a value of 1,000 or more ticks the disk once in
    /// `tick / 1_000` turns.
    pub(super) tick: u32,
    pub(super) strict: bool,
    pub(super) every: u32,
    /// The length of each read-response buffer in bytes.
    pub(super) buffer: u32,
    /// The retry time of the client's fetch ladder and of the owner's serve core, in microseconds.
    pub(super) retries: (u64, u64),
    pub(super) replies: u32,
}

thread_local! {
    static INSIDE: Cell<u64> = const { Cell::new(0) };
    static CARRIED: Cell<[u64; 3]> = const { Cell::new([0; 3]) };
}

fn note(from: u64, carried: [u64; 3]) {
    INSIDE.with(|cell| cell.set(cell.get() + stamps::counter() - from));
    CARRIED.with(|cell| {
        let mut all = cell.get();
        for (sum, more) in all.iter_mut().zip(carried) {
            *sum += more;
        }
        cell.set(all);
    });
}

pub(super) struct Timed<'a>(LinkEnd<'a>);

impl<'a> Datagrams<'a> for Timed<'a> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let from = stamps::counter();
        let result = self.0.receive(pool, into, meta);
        let count = result.as_ref().map_or(0, |count| *count);
        note(from, [count as u64, 0, 0]);
        result
    }

    fn rx_ring(&self) -> u32 {
        self.0.rx_ring()
    }

    fn reclaim(&mut self) {
        let from = stamps::counter();
        self.0.reclaim();
        note(from, [0; 3]);
    }

    fn egress_exceeded(&mut self) -> Option<u64> {
        self.0.egress_exceeded()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let from = stamps::counter();
        let result = self.0.send(batch);
        let count = result.as_ref().map_or(0, |count| *count);
        let taken = batch.iter().take(count);
        let acks = taken
            .filter(|datagram| kind_bit(datagram.header) == bit(Kind::Ack))
            .count();
        note(from, [0, count as u64, acks as u64]);
        result
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Flight {
    /// Turns from the GETs' issue to the turn that decided the last outcome.
    pub(super) turns: u64,
    /// Turns from the GETs' issue to the last turn that took a fragment.
    pub(super) took_by: u64,
    pub(super) bytes: usize,
    /// Counter ticks of client turns that carried a datagram or took a fragment, less `INSIDE`.
    pub(super) client_busy: u64,
    pub(super) client_idle: u64,
    pub(super) received: u64,
    pub(super) sent: u64,
    pub(super) acks: u64,
}

pub(super) type StampedOwner<'s, 'm> = Owner<'s, 'm, 'm, TestPlatform, SimDisk, Stamped<'m>>;

pub(super) struct Scene<'s, 'm> {
    pub(super) owner: StampedOwner<'s, 'm>,
    pub(super) control: SimControl,
    pub(super) client: Client<'m, Timed<'m>>,
    pub(super) net: Rc<RefCell<Net<'m>>>,
    pub(super) turn: u64,
    pub(super) tick: u32,
}

impl Scene<'_, '_> {
    pub(super) fn turn(&mut self, ids: &[RequestId], flight: &mut Flight) {
        let now = self.turn * 100;
        self.net.borrow_mut().advance(self.turn);
        let inside = INSIDE.with(Cell::get);
        let carried = CARRIED.with(Cell::get);
        let from = stamps::counter();
        let _ = self.client.poll(now);
        let mut took = 0;
        for id in ids {
            while let Some(fragment) = self.client.take(*id) {
                took += fragment.bytes().len();
            }
        }
        let span = stamps::counter() - from - (INSIDE.with(Cell::get) - inside);
        if took > 0 || CARRIED.with(Cell::get) != carried {
            flight.client_busy += span;
        } else {
            flight.client_idle += span;
        }
        flight.bytes += took;
        let (every, most) = match self.tick {
            slow if slow >= 1_000 => (u64::from(slow / 1_000), 64),
            most => (1, most),
        };
        if self.turn.is_multiple_of(every) {
            self.control.tick(most);
        }
        stamps::turn(Point::TurnBegins);
        self.owner.poll(now);
        stamps::turn(Point::TurnEnds);
        self.turn += 1;
        if took > 0 {
            flight.took_by = self.turn;
        }
    }

    pub(super) fn gets(&mut self, key: [u8; 32], count: usize) -> Flight {
        let now = self.turn * 100;
        let ids: Vec<RequestId> = (0..count)
            .map(|_| self.client.get(key, 64, 1 << 20, now, 30_000_000).unwrap())
            .collect();
        let mut flight = Flight::default();
        let before = CARRIED.with(Cell::get);
        let began = self.turn;
        let mut decided = None;
        for _ in 0..50_000 {
            self.turn(&ids, &mut flight);
            let ended = ids.iter().all(|id| self.client.outcome(*id).is_some());
            if ended && decided.is_none() {
                decided = Some(self.turn);
            }
            let census = self.owner.census();
            if ended && census.active + census.draining == 0 {
                break;
            }
        }
        flight.turns = decided.unwrap_or(self.turn) - began;
        flight.took_by = flight.took_by.saturating_sub(began);
        let after = CARRIED.with(Cell::get);
        flight.received = after[0] - before[0];
        flight.sent = after[1] - before[1];
        flight.acks = after[2] - before[2];
        for id in ids {
            let outcome = self.client.outcome(id);
            assert_eq!(outcome, Some(Outcome::Complete), "key {}", key[0]);
            assert!(self.client.retire(id));
        }
        flight
    }
}

fn stack(
    count: u32,
    read_ahead: u8,
    buffer: u32,
) -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    let body = CLASSES.iter().map(|class| class.0).max().unwrap();
    let ops = count.max(4);
    let shape = Shape {
        units: 512,
        slots: 8,
    };
    let rights = count.max(8) as usize;
    let storage = storage_for_hits(body, (ops, 4, read_ahead), rights, shape);
    let receive = shape.slots as u32 + 1;
    let buffers = crate::storage::volume_fixture::arena_sized(READ_BUFFERS, buffer, receive);
    (storage, buffers)
}

fn owner_config(slots: u32, window: u32, retry_us: u64, replies: u32) -> OwnerConfig {
    OwnerConfig {
        caps: super::session::Caps { slots, window },
        serve: super::serve::ServeConfig {
            slots,
            retry_us,
            replies,
            ..OWNER.serve
        },
        request_slots: slots,
        peer_requests: slots,
        ..OWNER
    }
}

/// Runs `run` on a scene of `count` request slots under `setup`, with each class's object published.
pub(super) fn with_scene(
    setup: Setup,
    count: usize,
    run: impl FnOnce(&mut Scene<'_, '_>, &[Vec<u8>]),
) {
    cadence::set(setup.strict, setup.every);
    let slots = count.max(4) as u32;
    let (storage, buffers) = stack(count as u32, setup.read_ahead, setup.buffer);
    let boxes = slots * setup.window;
    let receive = super::packet::test_pool(32, 8).unwrap();
    let client_pool = super::packet::test_pool(boxes + 16, 8).unwrap();
    let releases = Releases::new(slots, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(256, 8384, 11, [Faults::default(); 2]);
    let (volume, control) =
        crate::storage::volume_fixture::attach_with(&storage, &buffers, setup.buffer);
    let mut device = Device { volume, control };
    let objects: Vec<Vec<u8>> = (CLASSES.iter().enumerate())
        .map(|(at, (body, metadata))| payload(body + metadata, 11 + at as u64))
        .collect();
    for (at, object) in objects.iter().enumerate() {
        let metadata = CLASSES[at].1;
        publish(&storage, &mut device, &key(at as u8 + 1), metadata, object);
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
        owner_config(slots, setup.window, setup.retries.1, setup.replies),
        bundle,
        keys,
        Stamped(Mux::new(vec![owner_end])),
        &receive,
        &mut EngineBudget::new(1 << 26),
    )
    .map_err(|refused| refused.error)
    .unwrap();
    let mut config = client_config(0);
    config.caps = super::session::Caps {
        slots,
        window: setup.window,
    };
    config.fetch.window = setup.window;
    config.fetch.retry_us = setup.retries.0;
    config.fetch.boxes = boxes.max(16);
    let memory = ClientMemory {
        receive: &client_pool,
        releases: &releases,
        requests: RequestTable::new(slots, 1, slots),
        sources: Box::default(),
        routes: super::client_tests::routes(),
    };
    let key_entry = [entries()[0]];
    let budget = &mut EngineBudget::new(1 << 24);
    let client = Client::initialize(config, memory, Timed(client_end), &key_entry, 1, budget);
    let mut scene = Scene {
        owner,
        control,
        client: client.unwrap(),
        net,
        turn: 0,
        tick: setup.tick,
    };
    scene.client.session(0);
    let mut idle = Flight::default();
    while scene.client.state() != SessionState::Active && scene.turn < 5_000 {
        scene.turn(&[], &mut idle);
    }
    assert_eq!(scene.client.state(), SessionState::Active);
    run(&mut scene, &objects);
    cadence::set(false, 1);
}

/// A flight's frames by the link's captures: `resent` counts DATA frames of a fragment index seen before.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Frames {
    data: u32,
    resent: u32,
    acks: u32,
    dropped: u32,
}

fn frames(captures: &[Capture]) -> Frames {
    let mut seen = [false; 64];
    let mut frames = Frames::default();
    for capture in captures {
        frames.dropped += u32::from(capture.decision.drop.is_some());
        match capture.kind {
            Some(Kind::Data) => {
                frames.data += 1;
                let index = capture.index.unwrap_or(0) as usize % seen.len();
                frames.resent += u32::from(seen[index]);
                seen[index] = true;
            }
            Some(Kind::Ack) => frames.acks += 1,
            _ => {}
        }
    }
    frames
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loss {
    None,
    /// The first DATA frame of this fragment index.
    Data(u32),
    /// Among the ACKs of this base, the one at this place.
    Ack(u32, u32),
}

fn rules(loss: Loss) -> Vec<Rule> {
    let pick = |kind, index, skip| {
        let fragments = Selector::Fragments {
            first: index,
            last: index,
        };
        let selector = Selector::All(vec![Selector::Kind(kind), fragments]);
        vec![Rule::new(selector, Effect::Drop).window(skip, 1)]
    };
    match loss {
        Loss::None => Vec::new(),
        Loss::Data(index) => pick(Kind::Data, index, 0),
        Loss::Ack(base, place) => pick(Kind::Ack, base, place),
    }
}

#[derive(Debug, Clone, Copy)]
struct Counted {
    flight: Flight,
    frames: Frames,
    counts: Counts,
    commands: u64,
    /// Ticks of the owner's clock in turns that carried something.
    owner_busy: u64,
    /// The client's ACK retries and gap ACKs, then the owner's retries, hole resends and stale ACKs.
    timers: [u64; 5],
}

/// One flight of `count` GETs of `class` under `loss`, with the link's captures and both ends' reports read.
fn counted(scene: &mut Scene<'_, '_>, class: usize, count: usize, loss: Loss) -> Counted {
    let rules = rules(loss);
    let tap = rules.len();
    let chain = Chain::new(rules, &[tap], &MANIFEST).unwrap();
    scene.net.borrow_mut().set_rules(chain);
    let fetch = scene.client.fetch_report();
    let serve = scene.owner.serve_report();
    let _ = cadence::take();
    stamps::arm(1 << 16);
    let flight = scene.gets(key(class as u8 + 1), count);
    let trace = stamps::disarm();
    assert!(trace.len() < 1 << 16, "the trace kept every stamp");
    let counts = cadence::take();
    let frames = frames(scene.net.borrow().rules().captures());
    scene.net.borrow_mut().set_rules(Chain::default());
    let mut tally = Tally::default();
    tally.add(&trace);
    let fetch_after = scene.client.fetch_report();
    let serve_after = scene.owner.serve_report();
    Counted {
        flight,
        frames,
        counts,
        commands: tally.commands,
        owner_busy: tally.busy(),
        timers: [
            fetch_after.ack_retries - fetch.ack_retries,
            fetch_after.gap_acks - fetch.gap_acks,
            serve_after.retries - serve.retries,
            serve_after.hole_resends - serve.hole_resends,
            serve_after.stale_acks - serve.stale_acks,
        ],
    }
}

pub(super) const MAIN: Setup = Setup {
    read_ahead: 0,
    window: 4,
    tick: 64,
    strict: false,
    every: 1,
    buffer: 16_384,
    retries: (3_000, 2_000),
    replies: 8,
};

/// The setups `text` names, each as `name:read_ahead:window:tick:strict:every`, separated by commas.
fn setups(text: &str) -> Vec<(String, Setup)> {
    let parsed = text.split(',').map(|entry| {
        let fields: Vec<&str> = entry.split(':').collect();
        let number = |at: usize| fields[at].parse::<u32>().unwrap();
        let setup = Setup {
            read_ahead: number(1) as u8,
            window: number(2),
            tick: number(3),
            strict: number(4) != 0,
            every: number(5),
            buffer: fields.get(6).map_or(16_384, |text| text.parse().unwrap()),
            retries: (
                fields.get(7).map_or(3_000, |text| text.parse().unwrap()),
                fields.get(8).map_or(2_000, |text| text.parse().unwrap()),
            ),
            replies: 8,
        };
        (fields[0].to_owned(), setup)
    });
    parsed.collect()
}

fn row(name: &str, setup: Setup, class: usize, count: usize, loss: Loss, counted: &Counted) {
    let Counted {
        flight,
        frames,
        counts,
        commands,
        owner_busy,
        timers,
    } = counted;
    println!(
        "row {name} ahead {} window {} tick {} class {class} gets {count} loss {loss:?} | turns {} took_by {} \
         bytes {} | data {} resent {} acks {} dropped {} | receipt {} grant_only {} gap {} repeat {} | moved {} \
         raised {} unchanged {} held {} commands {commands} | ack_retries {} gap_acks {} retries {} \
         hole_resends {} stale {} | owner {owner_busy} client {}",
        setup.read_ahead,
        setup.window,
        setup.tick,
        flight.turns,
        flight.took_by,
        flight.bytes,
        frames.data,
        frames.resent,
        frames.acks,
        frames.dropped,
        counts.receipt,
        counts.grant_only,
        counts.gap,
        counts.repeat,
        counts.moved,
        counts.raised,
        counts.unchanged,
        counts.held,
        timers[0],
        timers[1],
        timers[2],
        timers[3],
        timers[4],
        flight.client_busy,
    );
}

const LOSSES: [Loss; 7] = [
    Loss::None,
    Loss::Data(11),
    Loss::Data(12),
    Loss::Data(29),
    Loss::Ack(13, 0),
    Loss::Ack(13, 1),
    Loss::Ack(30, 0),
];

/// The losses `text` names, separated by commas: `d11` is the first DATA of fragment 11 and `a13.1` the ACK at
/// place 1 among the ACKs of base 13.
fn losses(text: &str) -> Vec<Loss> {
    let parsed = text.split(',').map(|entry| {
        let (kind, rest) = entry.split_at(1);
        let mut numbers = rest.split('.').map(|number| number.parse::<u32>().unwrap());
        let first = numbers.next().unwrap();
        match kind {
            "d" => Loss::Data(first),
            _ => Loss::Ack(first, numbers.next().unwrap_or(0)),
        }
    });
    std::iter::once(Loss::None).chain(parsed).collect()
}

/// Runs where `OUTSIDE_ACK_COUNTS` names setups: prints a row for a flight of 1 and of 4 GETs of three classes,
/// then a row for one GET of the largest class under each loss.
#[test]
fn outside_probe_prints_the_acks_of_a_hit() {
    let Ok(text) = std::env::var("OUTSIDE_ACK_COUNTS") else {
        return;
    };
    for (name, setup) in setups(&text) {
        for count in [1, 4] {
            with_scene(setup, count, |scene, objects| {
                for class in [2, 1, 3] {
                    let _ = scene.gets(key(class as u8 + 1), count);
                    let counted = counted(scene, class, count, Loss::None);
                    assert_eq!(counted.flight.bytes, count * objects[class].len());
                    row(&name, setup, class, count, Loss::None, &counted);
                }
            });
        }
        with_scene(setup, 1, |scene, objects| {
            let _ = scene.gets(key(3), 1);
            let named = std::env::var("OUTSIDE_ACK_LOSSES");
            let chosen = named.map_or(LOSSES.to_vec(), |text| losses(&text));
            for loss in chosen {
                let counted = counted(scene, 2, 1, loss);
                assert_eq!(counted.flight.bytes, objects[2].len(), "{loss:?}");
                row(&name, setup, 2, 1, loss, &counted);
            }
        });
    }
}

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn median(values: &mut [u64]) -> u64 {
    values.sort_unstable();
    values[values.len() / 2]
}

/// Runs where `OUTSIDE_ACK_CLOCKS` names one setup: `OUTSIDE_ACK_ROUNDS` flights of `OUTSIDE_ACK_FLIGHT` GETs of
/// each class in turn, the first tenth left out, and prints each class's ticks a GET at both ends.
#[test]
fn outside_probe_prints_both_clocks_of_a_hit() {
    let Ok(text) = std::env::var("OUTSIDE_ACK_CLOCKS") else {
        return;
    };
    let rounds = setting("OUTSIDE_ACK_ROUNDS", 2_000);
    let count = setting("OUTSIDE_ACK_FLIGHT", 1);
    let skip = rounds / 10;
    let (name, setup) = setups(&text).remove(0);
    with_scene(setup, count, |scene, objects| {
        let kept = rounds - skip;
        let mut owner = vec![Vec::with_capacity(kept); CLASSES.len()];
        let mut client = vec![Vec::with_capacity(kept); CLASSES.len()];
        let mut sums = vec![[0u64; 7]; CLASSES.len()];
        for round in 0..rounds {
            for (class, object) in objects.iter().enumerate() {
                stamps::arm(1 << 16);
                let flight = scene.gets(key(class as u8 + 1), count);
                let trace = stamps::disarm();
                assert_eq!(flight.bytes, count * object.len(), "class {class}");
                assert!(trace.len() < 1 << 16, "the trace kept every stamp");
                if round < skip {
                    continue;
                }
                let mut tally = Tally::default();
                tally.add(&trace);
                owner[class].push(tally.busy());
                client[class].push(flight.client_busy);
                let more = [
                    tally.busy(),
                    flight.client_busy,
                    flight.client_idle,
                    flight.turns,
                    flight.acks,
                    flight.received,
                    tally.commands,
                ];
                for (sum, more) in sums[class].iter_mut().zip(more) {
                    *sum += more;
                }
            }
        }
        for class in 0..CLASSES.len() {
            let (body, metadata) = CLASSES[class];
            let gets = (kept * count) as f64;
            let flights = kept as f64;
            let each = |at: usize| sums[class][at] as f64 / gets;
            println!(
                "clocks {name} ahead {} window {} tick {} strict {} every {} class {class} body {body} \
                 metadata {metadata} flight {count} gets {gets} owner {:.0} owner_median {:.0} client {:.0} \
                 client_median {:.0} client_idle {:.0} turns {:.2} acks {:.2} received {:.2} commands {:.2}",
                setup.read_ahead,
                setup.window,
                setup.tick,
                setup.strict,
                setup.every,
                each(0),
                median(&mut owner[class]) as f64 / count as f64,
                each(1),
                median(&mut client[class]) as f64 / count as f64,
                each(2),
                sums[class][3] as f64 / flights,
                each(4),
                each(5),
                each(6),
            );
        }
    });
}

/// One GET of the largest class under `setup` and `loss`, after one GET that warms the scene.
fn largest(setup: Setup, loss: Loss) -> Counted {
    let mut result = None;
    with_scene(setup, 1, |scene, objects| {
        let _ = scene.gets(key(3), 1);
        let counted = counted(scene, 2, 1, loss);
        assert_eq!(counted.flight.bytes, objects[2].len(), "{loss:?}");
        result = Some(counted);
    });
    result.unwrap()
}

/// Under the tree's rules a GET of 30 fragments read two fragments a command draws 28 ACKs; under the strict
/// credit rule it draws 16. A lost receipt ACK costs the first one turn and the second a retry of the owner.
#[test]
fn a_long_hit_draws_an_ack_for_each_burst_and_one_for_each_grant() {
    let strict = Setup {
        strict: true,
        ..MAIN
    };
    let (main, sparse) = (largest(MAIN, Loss::None), largest(strict, Loss::None));
    let said = format!("{main:?} {sparse:?}");
    assert_eq!((main.frames.data, main.frames.acks), (30, 28), "{said}");
    assert_eq!((sparse.frames.data, sparse.frames.acks), (30, 16), "{said}");
    assert_eq!((main.commands, sparse.commands), (15, 15), "{said}");
    assert_eq!(sparse.flight.turns, main.flight.turns + 1, "{said}");
    if cfg!(debug_assertions) {
        let kinds = |counted: &Counted| (counted.counts.receipt, counted.counts.grant_only);
        assert_eq!(
            (kinds(&main), kinds(&sparse)),
            ((15, 13), (16, 0)),
            "{said}"
        );
        assert_eq!((main.counts.held, sparse.counts.held), (2, 2), "{said}");
    }
    let lost = Loss::Ack(13, 0);
    let (covered, bare) = (largest(MAIN, lost), largest(strict, lost));
    let said = format!("{covered:?} {bare:?}");
    assert_eq!(
        (covered.frames.dropped, bare.frames.dropped),
        (1, 1),
        "{said}"
    );
    assert_eq!(covered.flight.turns, main.flight.turns + 1, "{said}");
    assert_eq!((covered.timers[2], covered.frames.resent), (0, 0), "{said}");
    assert_eq!(bare.timers[2], 1, "{said}");
    assert!(bare.flight.turns >= sparse.flight.turns + 19, "{said}");
}

/// At a window of five fragments the tree's rules draw one ACK for each burst, and a lost receipt ACK waits for
/// the owner's retry. With one command ahead the ACK of the next burst covers the lost one a turn later.
#[test]
fn a_wider_window_draws_no_ack_for_the_grant_alone() {
    let wide = Setup { window: 5, ..MAIN };
    let ahead = Setup {
        read_ahead: 1,
        window: 8,
        ..MAIN
    };
    let (plain, piped) = (largest(wide, Loss::None), largest(ahead, Loss::None));
    let said = format!("{plain:?} {piped:?}");
    assert_eq!((plain.frames.acks, piped.frames.acks), (15, 15), "{said}");
    assert_eq!((plain.flight.turns, piped.flight.turns), (32, 18), "{said}");
    if cfg!(debug_assertions) {
        let alone = (plain.counts.grant_only, piped.counts.grant_only);
        assert_eq!(alone, (0, 0), "{said}");
        assert_eq!((plain.counts.held, piped.counts.held), (2, 2), "{said}");
    }
    let lost = Loss::Ack(13, 0);
    let (bare, covered) = (largest(wide, lost), largest(ahead, lost));
    let said = format!("{bare:?} {covered:?}");
    assert_eq!(
        (bare.frames.dropped, covered.frames.dropped),
        (1, 1),
        "{said}"
    );
    assert_eq!((bare.timers[2], covered.timers[2]), (1, 0), "{said}");
    assert!(bare.flight.turns >= plain.flight.turns + 19, "{said}");
    assert_eq!(covered.flight.turns, piped.flight.turns + 1, "{said}");
    assert_eq!(covered.frames.resent, 0, "{said}");
}

/// One GET of `class` whose disk stops for `turns` turns once the client took `after` bytes: its outcome and the
/// turns from the stop to the outcome.
fn stalled(
    scene: &mut Scene<'_, '_>,
    class: usize,
    after: usize,
    turns: u64,
) -> (Option<Outcome>, u64) {
    let now = scene.turn * 100;
    let name = key(class as u8 + 1);
    let id = scene
        .client
        .get(name, 64, 1 << 20, now, 30_000_000)
        .unwrap();
    let mut flight = Flight::default();
    let tick = scene.tick;
    let (mut stopped, mut decided) = (None, None);
    for _ in 0..50_000 {
        if stopped.is_none() && flight.bytes >= after {
            scene.tick = u32::MAX;
            stopped = Some(scene.turn);
        }
        let resumed = stopped.is_some_and(|at| scene.turn >= at + turns);
        if resumed {
            scene.tick = tick;
        }
        scene.turn(&[id], &mut flight);
        if decided.is_none() && scene.client.outcome(id).is_some() {
            decided = Some(scene.turn);
        }
        let census = scene.owner.census();
        if decided.is_some() && resumed && census.active + census.draining == 0 {
            break;
        }
    }
    scene.tick = tick;
    let outcome = scene.client.outcome(id);
    assert!(scene.client.retire(id), "{outcome:?}");
    (outcome, decided.unwrap_or(0) - stopped.unwrap_or(0))
}

/// The client's ladder of 3,000 µs and 30 resends lasts 693 ms, 6,930 turns of the scene. A GET whose read stays
/// out for 600 ms completes. One whose first command stays out for 750 ms ends `Failed(OwnerUnavailable)` at the
/// client, and one whose read stops that long behind its first fragments ends `Incomplete(OwnerUnavailable)`.
#[test]
fn a_read_slower_than_the_ladder_ends_its_get_at_the_client() {
    let unavailable = super::frame::Status::OwnerUnavailable;
    with_scene(MAIN, 1, |scene, objects| {
        let _ = scene.gets(key(3), 1);
        let (waited, _) = stalled(scene, 2, 0, 6_000);
        assert_eq!(waited, Some(Outcome::Complete));
        let (first, turns) = stalled(scene, 2, 0, 7_500);
        println!("ladder first {first:?} after {turns} turns");
        assert_eq!(first, Some(Outcome::Failed(unavailable)));
        assert!((6_900..=7_000).contains(&turns), "{turns}");
        let (later, turns) = stalled(scene, 2, 100_000, 7_500);
        println!("ladder later {later:?} after {turns} turns");
        assert_eq!(later, Some(Outcome::Incomplete(unavailable)));
        assert!((6_900..=7_000).contains(&turns), "{turns}");
        let flight = scene.gets(key(3), 1);
        assert_eq!(flight.bytes, objects[2].len());
    });
}
