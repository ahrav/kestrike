//! The client sends PUTs over an in-memory link. The chain delays datagrams by `delay` link turns except for the
//! kinds `form` selects for immediate delivery. The owner writes to a volume backed by the simulated disk.

use std::cell::RefCell;
use std::rc::Rc;

use crate::storage::device::stamps::{self, Point};
use crate::storage::owner_fixture::{
    Device, Shape, SimControl, SimDisk, TestPlatform, publish, storage_for_fills,
};
use crate::storage::seeded::SplitMix64;
use crate::storage::{BufferArena, CacheVersion, EngineBudget, Storage};

use super::client::{Client, ClientMemory, SessionState};
use super::fetch::{Outcome, Releases};
use super::frame::{Kind, Status};
use super::link::{Faults, LinkEnd, Net, network};
use super::outside_hit_path_tests::setting;
use super::outside_put_path_tests::Stamping;
use super::owner::{Bundle, Keys, Owner, OwnerConfig};
use super::owner_tests::{Mux, OWNER, PRINCIPALS, client_config, entries, key, payload, pool};
use super::requests::{RequestId, RequestTable};
use super::rules::{Chain, Effect, Manifest, Rule, Selector};
use super::upload::UploadOutcome;

/// Each object class specifies `(body_bytes, metadata_bytes)`.
const CLASSES: [(usize, usize); 4] = [(3_900, 48), (8_076, 0), (15_743, 48), (241_011, 48)];

const FRAGMENT: usize = super::geometry::FRAGMENT_LEN as usize;
const TTL_MS: u32 = 60_000;
const TURN_US: u64 = 10;
const WAIT_US: u64 = 30_000_000;
const STEPS: u64 = 400_000;

const TAPPED: Manifest = Manifest {
    rules: 32,
    taps: 8,
    captures: 1 << 16,
    records: 65_536,
};

type WireOwner<'s, 'm> = Owner<'s, 'm, 'm, TestPlatform, SimDisk, Stamping<Mux<'m>>>;

fn config(flight: u32, window: u32) -> OwnerConfig {
    let put = super::put::PutConfig {
        window,
        ..OWNER.put
    };
    if flight <= 1 {
        let caps = super::session::Caps {
            window,
            ..OWNER.caps
        };
        return OwnerConfig { put, caps, ..OWNER };
    }
    let slots = 2 * flight;
    OwnerConfig {
        caps: super::session::Caps { slots, window },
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
            ..put
        },
        ..OWNER
    }
}

fn stack(flight: u32) -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    let body = CLASSES.iter().map(|class| class.0).max().unwrap();
    let shape = Shape {
        units: 960,
        slots: 32,
    };
    let storage = storage_for_fills(body, (4, 4), 8, shape, flight.max(2));
    let receive = shape.slots as u32 + 1;
    let buffer = setting("OUTSIDE_WIRE_BUFFER", 16_384) as u32;
    let buffers = crate::storage::volume_fixture::arena_sized(16, buffer, receive);
    (storage, buffers)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Present,
    Rides,
    OneFlight,
}

fn chain(delay: u64, form: Form, tapped: bool) -> Chain {
    let prompt: &[Kind] = match form {
        Form::Present => &[],
        Form::Rides => &[Kind::PutPrepare, Kind::PutReady],
        Form::OneFlight => &[
            Kind::PutBegin,
            Kind::PutAuthority,
            Kind::PutPrepare,
            Kind::PutReady,
        ],
    };
    let mut rules = vec![Rule::new(Selector::Any, Effect::Delay(delay))];
    rules.extend((prompt.iter()).map(|kind| Rule::new(Selector::Kind(*kind), Effect::Prompt)));
    let taps = if tapped {
        vec![rules.len()]
    } else {
        Vec::new()
    };
    Chain::new(rules, &taps, &TAPPED).unwrap()
}

struct Scene<'s, 'm> {
    owner: WireOwner<'s, 'm>,
    control: SimControl,
    client: Client<'m, LinkEnd<'m>>,
    net: Rc<RefCell<Net<'m>>>,
    turn: u64,
    sends: Vec<(u64, usize)>,
}

struct Upload<'o> {
    id: RequestId,
    prepared: bool,
    next: u32,
    object: &'o [u8],
    metadata: u32,
    began: u64,
}

impl Scene<'_, '_> {
    fn captured(&self) -> usize {
        self.net.borrow().rules().captures().len()
    }

    fn step(&mut self, live: &mut [Upload<'_>]) {
        let now = self.turn * TURN_US;
        self.net.borrow_mut().advance(self.turn);
        let _ = self.client.poll(now);
        for upload in live.iter_mut() {
            self.feed(upload);
        }
        let from_client = self.captured();
        self.control.tick(64);
        stamps::turn(Point::TurnBegins);
        self.owner.poll(now);
        stamps::turn(Point::TurnEnds);
        let from_owner = self.captured();
        self.sends.resize(from_client, (self.turn, 0));
        self.sends.resize(from_owner, (self.turn, 1));
        self.turn += 1;
    }

    fn feed(&mut self, upload: &mut Upload<'_>) {
        let count = upload.object.len().div_ceil(FRAGMENT) as u32;
        let body = upload.object.len() as u32 - upload.metadata;
        if !upload.prepared {
            match (self.client).prepare(upload.id, upload.metadata, body, TTL_MS) {
                Ok(()) => upload.prepared = true,
                Err(_) => return,
            }
        }
        while upload.next < count {
            let start = upload.next as usize * FRAGMENT;
            let piece = &upload.object[start..upload.object.len().min(start + FRAGMENT)];
            if self.client.supply(upload.id, upload.next, piece).is_err() {
                break;
            }
            upload.next += 1;
        }
    }

    fn put<'o>(
        &mut self,
        key: [u8; 32],
        version: u64,
        object: &'o [u8],
        metadata: u32,
    ) -> Option<Upload<'o>> {
        let now = self.turn * TURN_US;
        let id = (self.client)
            .put(key, CacheVersion(version), now, WAIT_US)
            .ok()?;
        Some(Upload {
            id,
            prepared: false,
            next: 0,
            object,
            metadata,
            began: self.turn,
        })
    }

    fn held(&self) -> u32 {
        let census = self.owner.census();
        census.active + census.draining
    }

    fn rules(&mut self, chain: Chain) {
        self.net.borrow_mut().set_rules(chain);
        self.sends.clear();
    }

    /// One PUT alone: the turns from the `put` call to the client's `Published`, from the `put` call to the first
    /// turn the owner's table holds the request, and from there to the first turn the table is empty again.
    fn one(&mut self, key: [u8; 32], version: u64, object: &[u8], metadata: u32) -> [u64; 3] {
        let mut upload = [self.put(key, version, object, metadata).unwrap()];
        let (began, id) = (upload[0].began, upload[0].id);
        let (mut taken, mut freed, mut published) = (None, None, None);
        for _ in 0..STEPS {
            self.step(&mut upload);
            let at = self.turn - 1;
            let held = self.held();
            if held > 0 && taken.is_none() {
                taken = Some(at);
            }
            if held == 0 && taken.is_some() && freed.is_none() {
                freed = Some(at);
            }
            if published.is_none() && self.client.put_outcome(id).is_some() {
                published = Some(at);
            }
            if published.is_some() && freed.is_some() {
                break;
            }
        }
        let said = format!("version {version} {:?}", self.owner.put_report());
        assert_eq!(
            self.client.put_outcome(id),
            Some(UploadOutcome::Published),
            "{said}"
        );
        assert!(self.client.retire(id));
        let (taken, freed) = (taken.unwrap(), freed.unwrap());
        [published.unwrap() - began, taken - began, freed - taken]
    }
}

fn with_scene(flight: u32, run: impl FnOnce(&mut Scene<'_, '_>)) {
    let (storage, buffers) = stack(flight);
    let window = setting("OUTSIDE_WIRE_WINDOW", 4) as u32;
    let receive = match window {
        4 => pool(),
        _ => super::packet::test_pool(24 + 2 * flight.max(2) * window, 8).unwrap(),
    };
    let client_pool = match window {
        4 => pool(),
        _ => super::packet::test_pool(32 + 4 * window, 8).unwrap(),
    };
    let slots = (2 * flight).max(4);
    let sources = 32 * flight;
    let releases = Releases::new(slots, &mut EngineBudget::new(1 << 20)).unwrap();
    let sourcing = crate::storage::owner_fixture::arena(sources);
    let (client_end, owner_end, net) = network(256, 8384, 11, [Faults::default(); 2]);
    let buffer = setting("OUTSIDE_WIRE_BUFFER", 16_384) as u32;
    let (volume, control) = crate::storage::volume_fixture::attach_with(&storage, &buffers, buffer);
    let mut device = Device { volume, control };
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
        live: true,
    };
    let mut budget = EngineBudget::new(1 << 26);
    let owner = Owner::start(
        config(flight, window),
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
    client_config.caps.window = window;
    client_config.fetch.window = window;
    client_config.fetch.boxes = (4 * window).max(16);
    let memory = ClientMemory {
        receive: &client_pool,
        releases: &releases,
        requests: RequestTable::new(slots, 1, slots),
        sources: super::memory::sources(&sourcing, sources, &mut EngineBudget::new(1 << 20))
            .unwrap(),
        routes: super::client_tests::routes(),
    };
    let key_entry = [entries()[0]];
    let mut budget = EngineBudget::new(1 << 24);
    let client = Client::initialize(
        client_config,
        memory,
        client_end,
        &key_entry,
        1,
        &mut budget,
    )
    .map_err(|refused| refused.error)
    .unwrap();
    let mut scene = Scene {
        owner,
        control,
        client,
        net,
        turn: 0,
        sends: Vec::new(),
    };
    scene.client.session(0);
    while scene.client.state() != SessionState::Active && scene.turn < 50_000 {
        scene.step(&mut []);
    }
    assert_eq!(scene.client.state(), SessionState::Active);
    run(&mut scene);
}

fn objects() -> Vec<Vec<u8>> {
    (CLASSES.iter().enumerate())
        .map(|(at, (body, metadata))| payload(body + metadata, 11 + at as u64))
        .collect()
}

const FORMS: [Form; 3] = [Form::Present, Form::Rides, Form::OneFlight];
const DELAYS: [u64; 8] = [0, 1, 2, 4, 8, 16, 32, 64];

#[test]
fn outside_probe_prints_a_put_s_turns_by_delay() {
    if std::env::var_os("OUTSIDE_WIRE").is_none() {
        return;
    }
    let objects = objects();
    let window = setting("OUTSIDE_WIRE_WINDOW", 4);
    with_scene(1, |scene| {
        let mut version = 0;
        for form in FORMS {
            for delay in DELAYS {
                scene.rules(chain(delay, form, false));
                for (class, object) in objects.iter().enumerate() {
                    let mut rows = Vec::new();
                    for _ in 0..3 {
                        version += 1;
                        let key = key(class as u8 + 1);
                        rows.push(scene.one(key, version, object, CLASSES[class].1 as u32));
                    }
                    assert!(rows[1] == rows[2], "{form:?} {delay} {class} {rows:?}");
                    let [published, taken, held] = rows[2];
                    println!(
                        "wire-turns form {form:?} delay {delay} class {class} window {window} bytes {} published {published} \
                         taken {taken} held {held} first {:?}",
                        object.len(),
                        rows[0]
                    );
                }
            }
        }
    });
}

#[test]
fn outside_probe_traces_a_put_s_datagrams() {
    if std::env::var_os("OUTSIDE_WIRE").is_none() {
        return;
    }
    let delay = setting("OUTSIDE_WIRE_DELAY", 8) as u64;
    let objects = objects();
    with_scene(1, |scene| {
        let mut version = 0;
        for form in FORMS {
            for (class, object) in objects.iter().enumerate() {
                scene.rules(chain(delay, form, false));
                version += 1;
                scene.one(
                    key(class as u8 + 1),
                    version,
                    object,
                    CLASSES[class].1 as u32,
                );
                scene.rules(chain(delay, form, true));
                version += 1;
                let began = scene.turn;
                let turns = scene.one(
                    key(class as u8 + 1),
                    version,
                    object,
                    CLASSES[class].1 as u32,
                );
                println!("wire-trace form {form:?} class {class} delay {delay} turns {turns:?}");
                let net = scene.net.borrow();
                let captures = net.rules().captures();
                assert_eq!(captures.len(), scene.sends.len());
                for (capture, (turn, sender)) in captures.iter().zip(&scene.sends) {
                    let side = ["client", "owner"][*sender];
                    println!(
                        "wire-datagram form {form:?} class {class} at {} from {side} kind {:?} index {:?} grant {:?} \
                         held {:?}",
                        turn - began,
                        capture.kind,
                        capture.index,
                        capture.grant,
                        capture.decision.delay
                    );
                }
            }
        }
    });
}

#[derive(Debug, Default, Clone, Copy)]
struct Offered {
    offered: u64,
    local: u64,
    published: u64,
    pressure: u64,
    other: u64,
    turns: u64,
    occupied: u64,
    most: u32,
    last_other: Option<UploadOutcome>,
}

impl Scene<'_, '_> {
    /// Offers `puts` PUTs drawn in turn from `mix`, each turn holding an arrival with the chance `rate` a second gives
    /// one turn, and runs until every one of them ended.
    fn offer(&mut self, rate: u64, puts: u64, mix: &[(&[u8], u32)], seed: u64) -> Offered {
        let mut rng = SplitMix64::new(seed);
        let chance = rate as f64 * TURN_US as f64 / 1e6;
        let threshold = (chance * u64::MAX as f64) as u64;
        let mut live: Vec<Upload<'_>> = Vec::new();
        let mut tally = Offered::default();
        let first = self.turn;
        while tally.offered < puts || !live.is_empty() {
            assert!(self.turn - first < 400 * STEPS, "{tally:?}");
            if tally.offered < puts && rng.next_u64() < threshold {
                tally.offered += 1;
                let key = key(1 + (tally.offered % 24) as u8);
                let version = 1_000_000 + first + tally.offered;
                let (object, metadata) = mix[(tally.offered % mix.len() as u64) as usize];
                match self.put(key, version, object, metadata) {
                    Some(upload) => live.push(upload),
                    None => tally.local += 1,
                }
            }
            self.step(&mut live);
            let held = self.held();
            tally.occupied += u64::from(held);
            tally.most = tally.most.max(held);
            let client = &mut self.client;
            live.retain(|upload| {
                let Some(outcome) = client.put_outcome(upload.id) else {
                    return true;
                };
                match outcome {
                    UploadOutcome::Published => tally.published += 1,
                    UploadOutcome::Failed(Status::RequestPressure) => tally.pressure += 1,
                    other => {
                        tally.other += 1;
                        tally.last_other = Some(other);
                    }
                }
                assert!(client.retire(upload.id));
                false
            });
        }
        tally.turns = self.turn - first;
        tally
    }
}

#[test]
fn outside_probe_offers_puts_at_a_rate() {
    if std::env::var_os("OUTSIDE_WIRE").is_none() {
        return;
    }
    let rate = setting("OUTSIDE_WIRE_RATE", 1_500) as u64;
    let puts = setting("OUTSIDE_WIRE_PUTS", 4_000) as u64;
    let class = setting("OUTSIDE_WIRE_CLASS", 0);
    let flight = setting("OUTSIDE_WIRE_FLIGHT", 1) as u32;
    let seed = setting("OUTSIDE_WIRE_SEED", 7) as u64;
    let objects = objects();
    let all: Vec<(&[u8], u32)> = (objects.iter().zip(CLASSES))
        .map(|(object, class)| (object.as_slice(), class.1 as u32))
        .collect();
    let mix = if class < all.len() {
        &all[class..=class]
    } else {
        &all[..]
    };
    let window = setting("OUTSIDE_WIRE_WINDOW", 4);
    with_scene(flight, |scene| {
        for form in FORMS {
            for delay in [0, 2, 5, 10, 25] {
                scene.rules(chain(delay, form, false));
                let before = scene.owner.put_report();
                let tally = scene.offer(rate, puts, mix, seed);
                let after = scene.owner.put_report();
                println!(
                    "wire-rate form {form:?} delay {delay} flight {flight} class {class} rate {rate} seed {seed} window {window} \
                     offered {} local {} published {} pressure {} other {} begun {} refused_global {} \
                     refused_peer {} in_progress {} owner_published {} turns {} occupied {} most {} last_other {:?}",
                    tally.offered,
                    tally.local,
                    tally.published,
                    tally.pressure,
                    tally.other,
                    after.begun - before.begun,
                    after.refused_global_cap - before.refused_global_cap,
                    after.refused_peer_share - before.refused_peer_share,
                    after.refused_in_progress - before.refused_in_progress,
                    after.published - before.published,
                    tally.turns,
                    tally.occupied,
                    tally.most,
                    tally.last_other
                );
                for _ in 0..64 {
                    scene.step(&mut []);
                }
            }
        }
    });
}

impl Scene<'_, '_> {
    fn get(&mut self, key: [u8; 32], len: usize) -> [u64; 2] {
        let (now, began) = (self.turn * TURN_US, self.turn);
        let id = self.client.get(key, 64, 1 << 20, now, WAIT_US).unwrap();
        let (mut bytes, mut whole, mut ended) = (0, None, None);
        for _ in 0..STEPS {
            self.step(&mut []);
            while let Some(fragment) = self.client.take(id) {
                bytes += fragment.bytes().len();
            }
            if whole.is_none() && bytes == len {
                whole = Some(self.turn - 1);
            }
            if ended.is_none() && self.client.outcome(id).is_some() {
                ended = Some(self.turn - 1);
            }
            if ended.is_some() && self.held() == 0 {
                break;
            }
        }
        assert_eq!(self.client.outcome(id), Some(Outcome::Complete));
        assert!(self.client.retire(id));
        [ended.unwrap() - began, whole.unwrap() - began]
    }
}

#[test]
fn outside_probe_prints_a_get_s_turns_by_delay() {
    if std::env::var_os("OUTSIDE_WIRE").is_none() {
        return;
    }
    let objects = objects();
    let window = setting("OUTSIDE_WIRE_WINDOW", 4);
    let traced = setting("OUTSIDE_WIRE_DELAY", 8) as u64;
    with_scene(1, |scene| {
        for (class, object) in objects.iter().enumerate() {
            scene.one(key(class as u8 + 1), 1, object, CLASSES[class].1 as u32);
        }
        for delay in DELAYS {
            for (class, object) in objects.iter().enumerate() {
                scene.rules(chain(delay, Form::Present, false));
                let first = scene.get(key(class as u8 + 1), object.len());
                scene.rules(chain(delay, Form::Present, delay == traced));
                let began = scene.turn;
                let [turns, whole] = scene.get(key(class as u8 + 1), object.len());
                assert_eq!([turns, whole], first);
                println!(
                    "wire-get delay {delay} class {class} window {window} buffer {} bytes {} turns {turns} whole {whole}",
                    setting("OUTSIDE_WIRE_BUFFER", 16_384),
                    object.len()
                );
                let net = scene.net.borrow();
                let captures = net.rules().captures();
                assert_eq!(captures.len(), scene.sends.len());
                for (capture, (turn, sender)) in captures.iter().zip(&scene.sends) {
                    let side = ["client", "owner"][*sender];
                    println!(
                        "wire-get-datagram class {class} window {window} at {} from {side} kind {:?} index {:?} \
                         grant {:?}",
                        turn - began,
                        capture.kind,
                        capture.index,
                        capture.grant
                    );
                }
            }
        }
    });
}

#[path = "outside_plan_values_tests.rs"]
mod plan_values;
