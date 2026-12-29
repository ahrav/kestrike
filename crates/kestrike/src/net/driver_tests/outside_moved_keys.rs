//! A service changes its count of shards, so a key changes its place. The object that the key leaves behind stays at
//! the owner before, and an INVALIDATE reaches the owner that it is sent to and no other.
//!
//! Each case turns one [`Scene`] for each owner: a request driver of one slot beside an owner with a coverage and a
//! volume of its own, as one client process of the hosted client stands beside one shard. Two processes of the
//! service that reach one owner share that owner's scene, since an owner keeps one space of keys for all principals.
//! The service is this file's: its processes place a key by the count each of them holds, read through the cache,
//! commit a save at the origin and then purge versions 1 through the one before it, as `docs/agents/hosted-client.md`
//! states under "The order of a save". A GET is stale where it answers a version at or below one whose purge every
//! owner it was sent to had acknowledged ahead of the GET's submit.
//!
//! [`explore`] walks every state of a model of that service, and [`replay`] runs a walk of the model on the owners and
//! holds each answer of the owners to the model's.

use std::collections::{HashMap, VecDeque};

use crate::net::driver::{OperationId, Outcome, Request, Taken, Terminal};
use crate::net::frame::Status;
use crate::storage::CacheVersion;
use crate::storage::owner_fixture::{Shape, set_clock};
use crate::storage::seeded::SplitMix64;
use crate::storage::store_tests::PAGES;

use super::super::{
    ROUND_US, SIZES, Scene, Sizes, hold_writes, pending_writes, release_writes, scene_of, slot_zero,
};

const MINUTE_US: u64 = 60_000_000;
const HOUR_US: u64 = 60 * MINUTE_US;
/// The life of each object: two hours.
const LIFE_MS: u32 = 7_200_000;
const LIFE_US: u64 = 2 * HOUR_US;

/// One owner as the service reaches it.
trait Place {
    fn now_us(&self) -> u64;
    /// Moves the owner's clock and the link's to `at_us`, and never back.
    fn wait_until(&mut self, at_us: u64);
    fn send(&mut self, key: [u8; 32], request: Request, bytes: &[u8]) -> OperationId;
    fn end(&mut self, id: OperationId) -> Terminal;
    /// Runs rounds until the object's bytes of the PUT in flight stand held at the device.
    fn hold(&mut self);
    fn release(&mut self);
}

impl Place for Scene<'_, '_> {
    fn now_us(&self) -> u64 {
        self.now()
    }

    fn wait_until(&mut self, at_us: u64) {
        self.turn_at(at_us);
        set_clock(self.storage, &[Some(self.now() * 1_000)]);
        self.round();
    }

    fn send(&mut self, key: [u8; 32], request: Request, bytes: &[u8]) -> OperationId {
        self.submit(key, request, bytes, 20_000_000)
    }

    fn end(&mut self, id: OperationId) -> Terminal {
        for _ in 0..200_000 {
            if let Taken::Done(terminal) = self.take(id) {
                return terminal;
            }
            self.round();
        }
        panic!("the request ended")
    }

    fn hold(&mut self) {
        for _ in 0..1_000 {
            self.round();
            if !pending_writes(self).is_empty() {
                hold_writes(self);
                return;
            }
        }
        panic!("the PUT writes its bytes")
    }

    fn release(&mut self) {
        release_writes(self);
    }
}

/// Runs `body` over `count` owners, each on a volume and a store of its own.
fn over(count: usize, body: &mut dyn FnMut(&mut [&mut dyn Place])) {
    fn nest(left: usize, places: Vec<&mut dyn Place>, body: &mut dyn FnMut(&mut [&mut dyn Place])) {
        let mut places = places;
        if left == 0 {
            return body(&mut places);
        }
        let sizes = Sizes {
            shape: Some(Shape {
                units: 512,
                slots: 64,
            }),
            ..SIZES
        };
        scene_of(
            0x6B0 + left as u64,
            slot_zero,
            &[],
            sizes,
            0,
            |mut scene| {
                scene.open(1);
                let mut all: Vec<&mut dyn Place> = Vec::new();
                for place in &mut places {
                    all.push(&mut **place);
                }
                all.push(&mut scene);
                nest(left - 1, all, body);
            },
        );
    }
    let pages = PAGES.replace(64);
    nest(count, Vec::new(), body);
    PAGES.set(pages);
}

/// The changes of the count that a walk makes at most: away, back, and away again.
const CHANGES: u8 = 3;
/// The version that a walk on the owners saves at most.
const SAVES: u8 = 40;

/// What the service does for a change of its count. All off is a service that takes the new count and does nothing
/// else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rules {
    /// Each count places its keys under names of its own, a return to an earlier count too.
    space: bool,
    /// A process purges at both places from one step ahead of the change of its reads to one step behind it.
    both: bool,
    /// With `both`: no process changes its reads before every process purges at both places, and none leaves the
    /// place before while another still reads there.
    order: bool,
    /// With `both`: no process stops the purge at the place before until every object there has met its life.
    life: bool,
    /// A fill goes to the place where its get missed.
    home: bool,
    /// With `both`: no process stops the purge at the place before while a fill of that place is under way.
    drained: bool,
    /// Every process of the service stops, takes the new count and starts again, so none holds a fill across a change.
    /// With `life`: the next change waits until every object there has met its life.
    together: bool,
    /// The changes of the count that a walk makes at most.
    changes: u8,
}

/// One process: `at` is three times its count of finished changes, and one or two more between two of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
struct Process {
    at: u8,
    /// A fill under way: the version read at the origin and the change whose place its get missed at.
    fill: Option<(u8, u8)>,
}

impl Process {
    fn reads(self) -> u8 {
        (self.at + 1) / 3
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct State<const N: usize> {
    /// The origin's version of the key, and the highest version whose purge was acknowledged.
    version: u8,
    floor: u8,
    processes: [Process; N],
    /// What the owners hold under each name of the key: the object's version, or 0, and the fence.
    cells: [(u8, u8); CHANGES as usize + 1],
    /// A life has passed since a process last changed its reads.
    elapsed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Event {
    /// The process goes one step on with the change of its count.
    Step(u8),
    /// With `both`: it reads at the place before again, while it purges at both.
    Back(u8),
    /// With `both`: it ends the change on its first side, and purges at the place before alone.
    GiveUp(u8),
    /// It commits the next version and purges the versions before it.
    Save(u8),
    /// It reads through the cache: a miss is filled at once.
    Read(u8),
    /// Its get misses, and its read of the origin is under way.
    Begin(u8),
    /// That read's put.
    End(u8),
    /// The longest life of an object passes.
    Life,
}

/// What a walk's event answered: nothing, a version, or a put's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Answer {
    Quiet,
    Hit(u8),
    Filled,
    Refused,
}

impl<const N: usize> State<N> {
    fn start() -> Self {
        Self {
            version: 1,
            floor: 0,
            processes: [Process::default(); N],
            cells: [(0, 0); CHANGES as usize + 1],
            elapsed: false,
        }
    }

    /// The cell that holds the key under change `change`: the place alternates, and a name of its own keeps two
    /// changes of one place apart.
    fn cell(rules: Rules, change: u8) -> usize {
        usize::from(if rules.space { change } else { change % 2 })
    }

    fn purged(self, by: u8) -> Vec<u8> {
        let at = self.processes[usize::from(by)].at;
        match at % 3 {
            0 => vec![at / 3],
            _ => vec![at / 3, at / 3 + 1],
        }
    }

    fn put(&mut self, rules: Rules, change: u8, version: u8) -> Answer {
        let cell = &mut self.cells[Self::cell(rules, change)];
        if version <= cell.1 {
            return Answer::Refused;
        }
        cell.0 = version;
        Answer::Filled
    }

    /// Whether process `by` may go one step on.
    fn steps(&self, rules: Rules, by: u8) -> bool {
        let at = self.processes[usize::from(by)].at;
        if at == 3 * rules.changes {
            return false;
        }
        if rules.together {
            let idle = self.processes.iter().all(|process| process.fill.is_none());
            return by == 0 && idle && (at == 0 || !rules.life || self.elapsed);
        }
        if !rules.both {
            return true;
        }
        let behind = self.processes.iter().all(|other| other.at >= at);
        let left = at / 3;
        let under_way = |process: &Process| process.fill.is_some_and(|(_, home)| home == left);
        (!rules.order || behind)
            && (at % 3 != 2
                || ((!rules.life || self.elapsed)
                    && (!rules.drained || !self.processes.iter().any(under_way))))
    }

    /// The state behind `event` with its answer, or nothing where the event cannot happen or changes nothing.
    fn next(mut self, rules: Rules, event: Event) -> Option<(Self, Answer)> {
        let before = self;
        let mut answer = Answer::Quiet;
        match event {
            Event::Step(by) => {
                if !self.steps(rules, by) {
                    return None;
                }
                if rules.together {
                    self.processes
                        .iter_mut()
                        .for_each(|process| process.at += 3);
                    self.elapsed = false;
                    return Some((self, answer));
                }
                let process = &mut self.processes[usize::from(by)];
                let read = process.reads();
                process.at += if rules.both { 1 } else { 3 };
                if process.reads() != read {
                    self.elapsed = false;
                }
            }
            Event::Back(by) => {
                let at = self.processes[usize::from(by)].at;
                let ahead = self.processes.iter().any(|other| other.at > at);
                if at % 3 != 2 || (rules.order && ahead) {
                    return None;
                }
                self.processes[usize::from(by)].at -= 1;
                self.elapsed = false;
            }
            Event::GiveUp(by) => {
                let at = self.processes[usize::from(by)].at;
                let ahead = self.processes.iter().any(|other| other.at > at);
                let taken = at / 3 + 1;
                let mut fills = self.processes.iter().filter_map(|process| process.fill);
                // A name for each change is spent with its change, so a walk that would take it again is none.
                if at % 3 != 1
                    || rules.space
                    || (rules.order && ahead)
                    || (rules.life && !self.elapsed)
                    || (rules.drained && fills.any(|(_, home)| home == taken))
                {
                    return None;
                }
                self.processes[usize::from(by)].at -= 1;
            }
            Event::Save(by) => {
                if self.version > SAVES {
                    return None;
                }
                for change in self.purged(by) {
                    let cell = &mut self.cells[Self::cell(rules, change)];
                    cell.1 = cell.1.max(self.version);
                    if cell.0 <= self.version {
                        cell.0 = 0;
                    }
                }
                self.floor = self.version;
                self.version += 1;
            }
            Event::Read(by) => {
                let change = self.processes[usize::from(by)].reads();
                let held = self.cells[Self::cell(rules, change)].0;
                answer = match held {
                    0 => self.put(rules, change, self.version),
                    held => Answer::Hit(held),
                };
                return Some((self, answer));
            }
            Event::Begin(by) => {
                let process = self.processes[usize::from(by)];
                let change = process.reads();
                if process.fill.is_some() || self.cells[Self::cell(rules, change)].0 != 0 {
                    return None;
                }
                self.processes[usize::from(by)].fill = Some((self.version, change));
            }
            Event::End(by) => {
                let process = &mut self.processes[usize::from(by)];
                let (version, home) = process.fill.take()?;
                let change = if rules.home { home } else { process.reads() };
                answer = self.put(rules, change, version);
                // An object that a late fill leaves meets its life later than the ones before it.
                self.elapsed &= answer != Answer::Filled;
            }
            Event::Life => {
                for cell in &mut self.cells {
                    cell.0 = 0;
                }
                self.elapsed = true;
            }
        }
        (self != before).then_some((self, answer))
    }

    /// The state that stands for every state with the same future: the versions compare as they did, an object below
    /// the origin's version is one that is below it, a fence is the highest fill under way that it refuses, and a
    /// name that no process reads again holds nothing. So the walk bounds no count of saves.
    fn plain(mut self, rules: Rules) -> Self {
        let mut old: Vec<u8> = (self.processes.iter())
            .filter_map(|process| process.fill.map(|(version, _)| version))
            .filter(|&version| version < self.version)
            .collect();
        old.sort_unstable();
        old.dedup();
        let rank = |version: u8| old.iter().filter(|&&held| held <= version).count() as u8;
        let version = old.len() as u8 + 2;
        for process in &mut self.processes {
            if let Some((held, _)) = &mut process.fill {
                *held = if *held == self.version {
                    version
                } else {
                    rank(*held)
                };
            }
        }
        let first = self
            .processes
            .iter()
            .map(|process| process.at / 3)
            .min()
            .unwrap();
        for (at, cell) in self.cells.iter_mut().enumerate() {
            let read = (first..=rules.changes).any(|change| Self::cell(rules, change) == at);
            *cell = match (read, cell.0) {
                (false, _) => (0, 0),
                (true, 0) => (0, rank(cell.1)),
                (true, held) if held == self.version => (version, rank(cell.1)),
                (true, _) => (1, rank(cell.1)),
            };
        }
        (self.version, self.floor) = (version, version - 1);
        self.elapsed &= rules.life;
        self
    }

    fn events() -> Vec<Event> {
        let each = |by| {
            [
                Event::Step(by),
                Event::Back(by),
                Event::GiveUp(by),
                Event::Save(by),
                Event::Read(by),
                Event::Begin(by),
                Event::End(by),
            ]
        };
        (0..N as u8).flat_map(each).chain([Event::Life]).collect()
    }
}

/// What [`explore`] found: the states it reached, those with a stale read ahead of them, and one shortest walk to a
/// stale read.
#[derive(Debug)]
struct Explored {
    states: usize,
    stale: usize,
    shortest: Option<Vec<Event>>,
}

/// Every state that `N` processes under `rules` reach by any count of saves, nearest first.
fn explore<const N: usize>(rules: Rules) -> Explored {
    let start = State::<N>::start().plain(rules);
    let mut from: HashMap<State<N>, Option<(State<N>, Event)>> = HashMap::from([(start, None)]);
    let mut due = VecDeque::from([start]);
    let (mut stale, mut shortest) = (0, None);
    while let Some(state) = due.pop_front() {
        let mut met = false;
        for event in State::<N>::events() {
            let Some((next, answer)) = state.next(rules, event) else {
                continue;
            };
            if matches!(answer, Answer::Hit(version) if version <= state.floor) {
                met = true;
                shortest.get_or_insert_with(|| {
                    let mut walk = vec![event];
                    let mut at = state;
                    while let Some((before, event)) = from[&at] {
                        walk.push(event);
                        at = before;
                    }
                    walk.reverse();
                    walk
                });
            }
            let next = next.plain(rules);
            from.entry(next).or_insert_with(|| {
                due.push_back(next);
                Some((state, event))
            });
        }
        stale += usize::from(met);
    }
    Explored {
        states: from.len(),
        stale,
        shortest,
    }
}

/// The name of key `of` under change `change`, spread as a digest is.
fn named(rules: Rules, of: u64, change: u8) -> [u8; 32] {
    let change = if rules.space { u64::from(change) } else { 0 };
    let mut draws = SplitMix64::new(of << 8 | change);
    let mut key = [0; 32];
    for word in key.chunks_mut(8) {
        word.copy_from_slice(&draws.next_u64().to_le_bytes());
    }
    key
}

fn object(version: u8) -> Vec<u8> {
    vec![version; 600]
}

/// The request ends at `place` once both owners' clocks read the same time.
fn ask(
    places: &mut [&mut dyn Place],
    at: usize,
    key: [u8; 32],
    request: Request,
    bytes: &[u8],
) -> Terminal {
    let now = places.iter().map(|place| place.now_us()).max().unwrap();
    if places[at].now_us() < now {
        places[at].wait_until(now);
    }
    let id = places[at].send(key, request, bytes);
    places[at].end(id)
}

fn get(places: &mut [&mut dyn Place], at: usize, key: [u8; 32]) -> Option<u8> {
    let terminal = ask(places, at, key, Request::Get, &[]);
    match terminal.outcome {
        Outcome::Complete => {
            let version = terminal.bytes()[0];
            assert_eq!(terminal.bytes(), object(version), "a whole object");
            Some(version)
        }
        Outcome::Missing => None,
        other => panic!("the GET ended {other:?}"),
    }
}

fn put_of(version: u8) -> Request {
    Request::Put {
        version: CacheVersion(u64::from(version)),
        metadata_len: 0,
        body_len: 600,
        ttl_ms: LIFE_MS,
    }
}

fn put(places: &mut [&mut dyn Place], at: usize, key: [u8; 32], version: u8) -> Answer {
    put_end(&ask(places, at, key, put_of(version), &object(version)))
}

fn put_end(terminal: &Terminal) -> Answer {
    match (terminal.outcome, terminal.status) {
        (Outcome::Published, None) => Answer::Filled,
        (Outcome::Failed, Some(Status::Contended)) => Answer::Refused,
        other => panic!("the PUT ended {other:?}"),
    }
}

/// Invalidates versions 1 through `high` and requires the receipt.
fn purge(places: &mut [&mut dyn Place], at: usize, key: [u8; 32], high: u8) {
    let request = Request::Invalidate {
        low: 1,
        high: u64::from(high),
    };
    let ended = ask(places, at, key, request, &[]);
    assert_eq!(
        ended.outcome,
        Outcome::Acknowledged,
        "the purge of 1 through {high}"
    );
}

/// Runs `walk` of key `of` on the owners, a change `c` at place `c % 2`, and holds each answer to the model's. Returns
/// the reads that answered a version at or below one whose purge was acknowledged.
fn replay<const N: usize>(
    places: &mut [&mut dyn Place],
    rules: Rules,
    of: u64,
    walk: &[Event],
) -> usize {
    let mut state = State::<N>::start();
    let mut stale = 0;
    let at = |change: u8| (usize::from(change % 2), named(rules, of, change));
    for (step, &event) in walk.iter().enumerate() {
        let (next, expected) = state.next(rules, event).expect("a walk of the model");
        let answer = match event {
            Event::Step(_) | Event::Back(_) | Event::GiveUp(_) => Answer::Quiet,
            Event::Save(by) => {
                for change in state.purged(by) {
                    let (place, key) = at(change);
                    purge(places, place, key, state.version);
                }
                Answer::Quiet
            }
            Event::Read(by) => {
                let (place, key) = at(state.processes[usize::from(by)].reads());
                match get(places, place, key) {
                    Some(version) => Answer::Hit(version),
                    None => put(places, place, key, state.version),
                }
            }
            Event::Begin(by) => {
                let (place, key) = at(state.processes[usize::from(by)].reads());
                assert_eq!(get(places, place, key), None, "the fill begins at a miss");
                Answer::Quiet
            }
            Event::End(by) => {
                let process = state.processes[usize::from(by)];
                let (version, home) = process.fill.expect("a fill under way");
                let (place, key) = at(if rules.home { home } else { process.reads() });
                put(places, place, key, version)
            }
            Event::Life => {
                let to = places.iter().map(|place| place.now_us()).max().unwrap();
                for place in places.iter_mut() {
                    place.wait_until(to + LIFE_US + 2_000_000);
                }
                Answer::Quiet
            }
        };
        assert_eq!(
            answer, expected,
            "step {step} of {walk:?} under {rules:?} from {state:?}"
        );
        stale += usize::from(matches!(answer, Answer::Hit(version) if version <= state.floor));
        state = next;
    }
    // The key's objects go, so a later walk finds the volumes as this one did.
    for change in 0..=CHANGES {
        let (place, key) = at(change);
        purge(places, place, key, SAVES + 1);
    }
    stale
}

fn all_rules() -> Vec<Rules> {
    let mut all = Vec::new();
    for bits in 0..128_u8 {
        let bit = |n: u8| bits >> n & 1 == 1;
        let rules = Rules {
            space: bit(0),
            home: bit(1),
            both: bit(2),
            order: bit(3),
            life: bit(4),
            drained: bit(5),
            together: bit(6),
            changes: CHANGES,
        };
        // Three of them say something of a service that purges at both places alone, and one that stops for the
        // change has no process on either side of it.
        let alone = match (rules.together, rules.both) {
            (true, _) => !(rules.both || rules.home || rules.order || rules.drained),
            (false, true) => true,
            (false, false) => !(rules.order || rules.life || rules.drained),
        };
        if alone {
            all.push(rules);
        }
    }
    all
}

fn table<const N: usize>(rules: Vec<Rules>) {
    let rows: Vec<String> = std::thread::scope(|scope| {
        let each: Vec<_> = (rules.into_iter())
            .map(|rules| scope.spawn(move || row(rules, &explore::<N>(rules), N)))
            .collect();
        each.into_iter().map(|row| row.join().unwrap()).collect()
    });
    for row in rows {
        println!("{row}");
    }
}

fn row(rules: Rules, found: &Explored, n: usize) -> String {
    let one = |on: bool| if on { "x" } else { "-" };
    format!(
        "ROW n={n} space={} home={} both={} order={} life={} drained={} together={} states={} stale={} shortest={:?}",
        one(rules.space),
        one(rules.home),
        one(rules.both),
        one(rules.order),
        one(rules.life),
        one(rules.drained),
        one(rules.together),
        found.states,
        found.stale,
        found.shortest,
    )
}

#[test]
fn outside_rows_of_the_rules_of_two_processes() {
    table::<2>(all_rules());
}

#[test]
fn outside_rows_of_the_rules_of_three_processes() {
    let changes = std::env::var("MOVED_CHANGES").map_or(2, |changes| changes.parse().unwrap());
    // Where no rule orders the processes, the third can rest, so each stale walk of two is one of three.
    let ordered = all_rules()
        .into_iter()
        .filter(|rules| rules.order || rules.together);
    table::<3>(ordered.map(|rules| Rules { changes, ..rules }).collect());
}

/// One walk of `steps` events drawn by `draws` among the ones that can happen.
fn drawn<const N: usize>(rules: Rules, steps: usize, draws: &mut SplitMix64) -> Vec<Event> {
    let mut state = State::<N>::start();
    let mut walk = Vec::new();
    while walk.len() < steps {
        let can: Vec<_> = (State::<N>::events().into_iter())
            .filter_map(|event| state.next(rules, event).map(|(next, _)| (event, next)))
            .collect();
        let (event, next) = can[(draws.next_u64() % can.len() as u64) as usize];
        walk.push(event);
        state = next;
    }
    walk
}

/// A walk of sixty events in which every process goes away and comes back, with two saves or more: [`drawn`] walks
/// until one is.
fn whole<const N: usize>(rules: Rules, draws: &mut SplitMix64) -> Vec<Event> {
    for _ in 0..1_000_000 {
        let walk = drawn::<N>(rules, 60, draws);
        let end = (walk.iter()).fold(State::<N>::start(), |state, &event| {
            state.next(rules, event).expect("a drawn walk").0
        });
        if end.version > 2 && end.processes.iter().all(|process| process.at >= 6) {
            return walk;
        }
    }
    panic!("no walk of {rules:?} goes away and comes back")
}

/// Every walk of exactly `steps` events, each a chain of events that can happen.
fn every<const N: usize>(rules: Rules, steps: usize) -> Vec<Vec<Event>> {
    let mut walks = vec![(State::<N>::start(), Vec::new())];
    for _ in 0..steps {
        walks = (walks.iter())
            .flat_map(|(state, walk)| {
                State::<N>::events().into_iter().filter_map(|event| {
                    let (next, _) = state.next(rules, event)?;
                    let mut walk = walk.clone();
                    walk.push(event);
                    Some((next, walk))
                })
            })
            .collect();
    }
    walks.into_iter().map(|(_, walk)| walk).collect()
}

const NOTHING: Rules = Rules {
    space: false,
    home: false,
    both: false,
    order: false,
    life: false,
    drained: false,
    together: false,
    changes: CHANGES,
};

/// Walks of `rules` on a fresh pair of owners for each hundred of them. Returns the walks with a stale read.
fn replayed<const N: usize>(rules: Rules, walks: &[Vec<Event>], from: u64) -> usize {
    let mut stale = 0;
    for (at, hundred) in walks.chunks(100).enumerate() {
        over(2, &mut |places| {
            for (of, walk) in hundred.iter().enumerate() {
                let of = from + (at * 100 + of) as u64;
                stale += usize::from(replay::<N>(places, rules, of, walk) > 0);
            }
        });
    }
    stale
}

/// Every walk of the model of up to four events gives the owners' own answers, for a service that does nothing for
/// the change.
#[test]
fn outside_the_owners_answer_each_walk_of_four_events_as_the_model_does() {
    let walks = every::<2>(NOTHING, 4);
    let stale = replayed::<2>(NOTHING, &walks, 0);
    println!("WALKS steps=4 walks={} stale={stale}", walks.len());
    assert!(stale > 0, "the shortest stale walk has four events");
}

#[test]
fn outside_rows_of_the_rules_on_the_owners() {
    let count = std::env::var("MOVED_WALKS").map_or(20, |count| count.parse().unwrap());
    let steps = std::env::var("MOVED_STEPS").map_or(16, |steps| steps.parse().unwrap());
    for (at, rules) in all_rules().into_iter().enumerate() {
        let found = explore::<2>(rules);
        let shortest: Vec<_> = found.shortest.clone().into_iter().collect();
        let met = replayed::<2>(rules, &shortest, 1 << 40);
        assert_eq!(
            met,
            shortest.len(),
            "the shortest stale walk of {rules:?} on the owners"
        );
        let mut draws = SplitMix64::new(at as u64);
        let walks: Vec<_> = (0..count)
            .map(|_| drawn::<2>(rules, steps, &mut draws))
            .collect();
        let stale = replayed::<2>(rules, &walks, 0);
        let wholes: Vec<_> = (0..count).map(|_| whole::<2>(rules, &mut draws)).collect();
        let whole_stale = replayed::<2>(rules, &wholes, 1 << 41);
        assert!(
            stale + whole_stale == 0 || found.stale > 0,
            "a stale read that the model misses"
        );
        println!(
            "{} walks={count} of={steps} seed={at} stale_walks={stale} whole_stale={whole_stale}",
            row(rules, &found, 2)
        );
    }
}

/// What a history's last GET answered beside what the service had acknowledged ahead of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    /// The version the GET returned, none for a miss.
    returned: Option<u8>,
    /// The highest version that an acknowledged purge named.
    purged: u8,
}

impl Seen {
    fn stale(self) -> bool {
        self.returned.is_some_and(|version| version <= self.purged)
    }
}

/// The places of a moved key.
const OLD: usize = 0;
const NEW: usize = 1;

/// The key's version 1 stands at the old place. The count changes, the key is saved, which purges version 1 at each
/// place of `purged`, and is read through its new place. The count goes back `behind_us` later and the key is read.
fn there_and_back(behind_us: u64, purged: &[usize]) -> Seen {
    let mut seen = None;
    over(2, &mut |places| {
        let key = named(NOTHING, 1, 0);
        assert_eq!(put(places, OLD, key, 1), Answer::Filled);
        assert_eq!(get(places, OLD, key), Some(1));
        for &place in purged {
            purge(places, place, key, 1);
        }
        assert_eq!(get(places, NEW, key), None);
        assert_eq!(put(places, NEW, key, 2), Answer::Filled);
        assert_eq!(get(places, NEW, key), Some(2));
        let to = places[NEW].now_us() + behind_us;
        for place in places.iter_mut() {
            place.wait_until(to);
        }
        let returned = get(places, OLD, key);
        seen = Some(Seen {
            returned,
            purged: 1,
        });
    });
    seen.unwrap()
}

/// Two processes hold two counts. Each has read the key through its own place. One of them saves and purges at the
/// place it knows, and the other reads.
fn two_counts(saver: usize) -> Seen {
    let reader = 1 - saver;
    let mut seen = None;
    over(2, &mut |places| {
        let key = named(NOTHING, 2, 0);
        for place in [OLD, NEW] {
            assert_eq!(get(places, place, key), None);
            assert_eq!(put(places, place, key, 1), Answer::Filled);
        }
        purge(places, saver, key, 1);
        assert_eq!(
            get(places, saver, key),
            None,
            "the saver's own place holds the promise"
        );
        seen = Some(Seen {
            returned: get(places, reader, key),
            purged: 1,
        });
    });
    seen.unwrap()
}

/// A get misses at the old place and the service reads version 1 at the origin. A save commits version 2 and its
/// purge of version 1 is acknowledged at the old place. Then the count changes, and the put of version 1 goes to
/// `put_at`, where the key is read.
fn a_put_behind_the_change(put_at: usize) -> (Answer, Seen) {
    let mut seen = None;
    over(2, &mut |places| {
        let key = named(NOTHING, 3, 0);
        assert_eq!(get(places, OLD, key), None);
        purge(places, OLD, key, 1);
        let ended = put(places, put_at, key, 1);
        seen = Some((
            ended,
            Seen {
                returned: get(places, put_at, key),
                purged: 1,
            },
        ));
    });
    seen.unwrap()
}

/// A put of version 1 is under way at the old place, its bytes at the device, as the count changes. The key is saved
/// and version 1 purged at each place of `purged`, the put lands, the count goes back and the key is read.
fn a_put_ahead_of_the_change(purged: &[usize]) -> (Answer, Seen) {
    let mut seen = None;
    over(2, &mut |places| {
        let key = named(NOTHING, 4, 0);
        let sent = places[OLD].send(key, put_of(1), &object(1));
        places[OLD].hold();
        for &place in purged {
            if place == OLD {
                // The purge at the owner that holds the put leaves with the put still under way.
                let request = Request::Invalidate { low: 1, high: 1 };
                let id = places[OLD].send(key, request, &[]);
                assert_eq!(places[OLD].end(id).outcome, Outcome::Acknowledged);
            } else {
                purge(places, place, key, 1);
            }
        }
        places[OLD].release();
        let ended = put_end(&places[OLD].end(sent));
        seen = Some((
            ended,
            Seen {
                returned: get(places, OLD, key),
                purged: 1,
            },
        ));
    });
    seen.unwrap()
}

/// The object is deleted at the origin under the new count, with a purge through its last version at the new place.
/// The count goes back and the key is read.
fn a_deleted_object() -> Seen {
    let mut seen = None;
    over(2, &mut |places| {
        let key = named(NOTHING, 5, 0);
        for version in 1..=3 {
            assert_eq!(put(places, OLD, key, version), Answer::Filled);
            if version < 3 {
                purge(places, OLD, key, version);
            }
        }
        purge(places, NEW, key, 3);
        assert_eq!(
            get(places, NEW, key),
            None,
            "the object is gone at its new place"
        );
        seen = Some(Seen {
            returned: get(places, OLD, key),
            purged: 3,
        });
    });
    seen.unwrap()
}

#[test]
fn outside_rows_of_the_histories() {
    let say = |name: &str, seen: Seen| println!("HISTORY {name}: {seen:?} stale={}", seen.stale());
    for (name, behind_us) in [
        ("back after a minute", MINUTE_US),
        ("back after an hour", HOUR_US),
        (
            "back a second ahead of the life's end",
            LIFE_US - 1_000_000 - MINUTE_US / 60,
        ),
        ("back behind the life", LIFE_US + 1_000_000),
    ] {
        say(name, there_and_back(behind_us, &[NEW]));
        say(
            &format!("{name}, purged at both"),
            there_and_back(behind_us, &[OLD, NEW]),
        );
    }
    say(
        "no change, purged at the one place",
        there_and_back(MINUTE_US, &[OLD]),
    );
    say("two counts, the saver on the old one", two_counts(OLD));
    say("two counts, the saver on the new one", two_counts(NEW));
    for (name, place) in [("the new place", NEW), ("the place of its miss", OLD)] {
        let (ended, seen) = a_put_behind_the_change(place);
        say(
            &format!("a put behind the change at {name}, {ended:?}"),
            seen,
        );
    }
    for (name, places) in [("the new place", &[NEW][..]), ("both", &[OLD, NEW])] {
        let (ended, seen) = a_put_ahead_of_the_change(places);
        say(
            &format!("a put ahead of the change, purged at {name}, {ended:?}"),
            seen,
        );
    }
    say("a deleted object", a_deleted_object());
}

#[test]
fn outside_a_get_behind_a_change_of_the_count_and_back_answers_no_purged_version() {
    let seen = there_and_back(HOUR_US, &[NEW]);
    assert!(
        !seen.stale(),
        "a GET answered a version whose purge was acknowledged: {seen:?}"
    );
}

#[test]
fn outside_a_put_that_its_first_owner_would_refuse_leaves_no_purged_version_at_the_next() {
    let (_, seen) = a_put_behind_the_change(NEW);
    assert!(
        !seen.stale(),
        "a GET answered a version whose purge was acknowledged: {seen:?}"
    );
}

#[test]
fn outside_two_processes_with_two_counts_read_no_purged_version() {
    for saver in [OLD, NEW] {
        let seen = two_counts(saver);
        assert!(
            !seen.stale(),
            "a GET answered a version whose purge was acknowledged: {seen:?}"
        );
    }
}

/// Under a key for each value the reader asks for the version that the origin names, no purge leaves, and each walk
/// reads that version or misses.
#[test]
fn outside_a_key_for_each_value_reads_no_other_version_across_a_change() {
    let mut walks = every::<2>(NOTHING, 4);
    let mut draws = SplitMix64::new(77);
    walks.extend((0..200).map(|_| drawn::<2>(NOTHING, 16, &mut draws)));
    let (mut hits, mut misses) = (0, 0);
    for (at, hundred) in walks.chunks(100).enumerate() {
        over(2, &mut |places| {
            for (of, walk) in hundred.iter().enumerate() {
                let name = |version: u8| {
                    named(
                        NOTHING,
                        1 << 32 | ((at * 100 + of) as u64) << 8 | u64::from(version),
                        0,
                    )
                };
                let mut state = State::<2>::start();
                for &event in walk {
                    let place = |change: u8| usize::from(change % 2);
                    match event {
                        Event::Read(by) => {
                            let place = place(state.processes[usize::from(by)].reads());
                            let version = state.version;
                            match get(places, place, name(version)) {
                                Some(read) => {
                                    assert_eq!(read, version, "the version that the origin names");
                                    hits += 1;
                                }
                                None => {
                                    put(places, place, name(version), version);
                                    misses += 1;
                                }
                            }
                        }
                        Event::End(by) => {
                            let process = state.processes[usize::from(by)];
                            let (version, _) = process.fill.expect("a fill under way");
                            put(places, place(process.reads()), name(version), version);
                        }
                        Event::Life => {
                            let to = places.iter().map(|place| place.now_us()).max().unwrap();
                            for place in places.iter_mut() {
                                place.wait_until(to + LIFE_US + 2_000_000);
                            }
                        }
                        Event::Step(_)
                        | Event::Back(_)
                        | Event::GiveUp(_)
                        | Event::Save(_)
                        | Event::Begin(_) => {}
                    }
                    state = state.next(NOTHING, event).expect("a walk of the model").0;
                }
            }
        });
    }
    println!("VALUES walks={} hits={hits} misses={misses}", walks.len());
    assert!(hits > 0, "the walks read objects that the cache holds");
}

/// A get misses at the old place, and the service reads version 1 at the origin. A save commits version 2, and its
/// purge of version 1 is acknowledged at the old place, whose owner then refuses the put of version 1 with status 3.
/// The service sends the same bytes under the same version again behind a pause, in which the count changes.
fn a_retry_behind_the_change() -> (Answer, Answer, Seen) {
    let mut seen = None;
    over(2, &mut |places| {
        let key = named(NOTHING, 6, 0);
        assert_eq!(get(places, OLD, key), None);
        purge(places, OLD, key, 1);
        let first = put(places, OLD, key, 1);
        let again = put(places, NEW, key, 1);
        seen = Some((
            first,
            again,
            Seen {
                returned: get(places, NEW, key),
                purged: 1,
            },
        ));
    });
    seen.unwrap()
}

#[test]
fn outside_a_retry_of_a_refused_put_behind_a_change_of_the_count_leaves_no_purged_version() {
    let (first, again, seen) = a_retry_behind_the_change();
    println!("RETRY first={first:?} again={again:?} {seen:?}");
    assert_eq!(
        first,
        Answer::Refused,
        "the first owner's fence refuses the version"
    );
    assert!(
        !seen.stale(),
        "a GET answered a version whose purge was acknowledged: {seen:?}"
    );
}

/// Where a count places a key's number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placing {
    /// The number modulo the count.
    Modulo,
    /// The jump hash, under which a larger count takes keys to the new places alone.
    Least,
}

impl Placing {
    fn place(self, number: u64, count: usize) -> usize {
        if self == Self::Modulo {
            return (number % count as u64) as usize;
        }
        let (mut key, mut place, mut next) = (SplitMix64::new(number).next_u64(), 0, 0_f64);
        while next < count as f64 {
            place = next as usize;
            key = key.wrapping_mul(2_862_933_555_777_941_757).wrapping_add(1);
            next = (place as f64 + 1.0) * (f64::from(1_u32 << 31) / ((key >> 33) as f64 + 1.0));
            next = next.floor();
        }
        place
    }
}

/// The counts of a service, one behind another, and the answers of `keys` keys to one GET each behind each change:
/// hits of the origin's version, hits of a purged one, and misses. Each miss is filled. With `saved`, each key is
/// saved once under every count. With `renamed`, a key's name holds the last change that moved it.
fn sweep(
    placing: Placing,
    counts: &[usize],
    keys: u64,
    saved: bool,
    renamed: bool,
) -> Vec<[u32; 3]> {
    let owners = *counts.iter().max().unwrap();
    let mut rows = Vec::new();
    over(owners, &mut |places| {
        let at = |number: u64, change: usize| {
            let place = |change: usize| placing.place(number, counts[change]);
            let moved = (1..=change).rev().find(|&at| place(at) != place(at - 1));
            let rules = Rules {
                space: renamed,
                ..NOTHING
            };
            (
                place(change),
                named(rules, number, moved.unwrap_or(0) as u8),
            )
        };
        let mut versions = vec![1_u8; keys as usize];
        for change in 0..counts.len() {
            let mut row = [0; 3];
            for number in 0..keys {
                let version = &mut versions[number as usize];
                let (place, key) = at(number, change);
                match get(places, place, key) {
                    Some(read) => row[usize::from(read < *version)] += 1,
                    None => {
                        row[2] += 1;
                        assert_eq!(put(places, place, key, *version), Answer::Filled);
                    }
                }
                if saved {
                    purge(places, place, key, *version);
                    *version += 1;
                    assert_eq!(put(places, place, key, *version), Answer::Filled);
                }
            }
            rows.push(row);
        }
    });
    rows
}

#[test]
fn outside_rows_of_six_owners() {
    for placing in [Placing::Modulo, Placing::Least] {
        for counts in [&[4, 6, 4][..], &[6, 4, 6], &[4, 5, 4], &[3, 6, 3]] {
            for (saved, renamed) in [(false, false), (true, false), (true, true)] {
                let rows = sweep(placing, counts, 60, saved, renamed);
                println!(
                    "OWNERS {placing:?} {counts:?} saved={saved} renamed={renamed} [fresh, stale, missing]={rows:?}"
                );
            }
        }
    }
}

/// A service that names each moved key anew reads no purged version behind the change and the way back, under
/// either placing.
#[test]
fn outside_a_moved_key_under_a_name_of_its_own_is_read_at_no_purged_version() {
    for placing in [Placing::Modulo, Placing::Least] {
        for row in sweep(placing, &[4, 6, 4], 60, true, true) {
            assert_eq!(
                row[1], 0,
                "a GET answered a version whose purge was acknowledged"
            );
        }
    }
}
