use std::cell::{Cell as Counter, RefCell};
use std::rc::Rc;

use super::super::super::actuate::stored;
use super::super::super::directory::shard_entry;
use super::super::super::observe::{entry, in_use, reconciler, volume};
use super::*;
use crate::failover::admission::AdmissionError;
use crate::failover::fresh::tests::{Card, Log};
use crate::failover::fresh::{Fresh, LocalRecords, Refusals, Refused};
use crate::failover::identity::Key as ReservationKey;
use crate::failover::loss::Health;
use crate::failover::poll::Holder;
use crate::failover::reconcile::Reconciler;
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::{CoveragePage, Namespace};
use crate::failover::report::status::{health_at, need_at};
use crate::failover::report::{
    Ended, Members, RecoveryKind, RecoveryNext, RecoveryOutcome, RecoveryRefusal, RecoveryStatus,
};
use crate::failover::sim::{Plane, layout};
use crate::failover::standbys::Need;
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::{ShardPlan, Unit};
use crate::failover::zone_loop::status::Blocker;
use crate::host::recover::{Role, role};
use crate::storage::gate_fixture::limits;
use crate::storage::store::sim::{AsProvisioner, MemLog, Shared};
use crate::storage::store::{Client, Item, Outcome as Written, Refusal, Store, Unavailable, Write};
use crate::storage::store_tests::record;

#[derive(Default)]
struct Shelf {
    record: Option<LocalRecord>,
    retained: bool,
}

impl LocalRecords for Shelf {
    fn persist(
        &mut self,
        holder: &Holder,
        attempt: u32,
        key: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError> {
        if self.retained {
            return Err(AdmissionError::Retained);
        }
        if attempt > 0 {
            return Err(AdmissionError::AttemptConsumed);
        }
        let binding = Binding {
            instance: holder.instance.as_str().to_owned(),
            volume: holder.volume.as_str().to_owned(),
            attachment: format!("{}-attach", holder.instance.as_str()),
        };
        let tag = holder.host.get() as u8;
        let fresh = || LocalRecord::fresh(binding, key, || Some([tag; 16])).unwrap();
        let record = self.record.get_or_insert_with(fresh);
        match record.pair().key == key {
            true => Ok(record.clone()),
            false => Err(AdmissionError::Key),
        }
    }

    fn retain_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.retained = true;
        Ok(())
    }

    fn release_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.retained = false;
        Ok(())
    }
}

struct Mortal {
    inner: Shared,
    left: Rc<Counter<Option<usize>>>,
    trace: Rc<RefCell<Vec<String>>>,
    device: Log,
    seen: usize,
}

impl Mortal {
    fn note(&mut self, line: String) {
        let device = self.device.borrow();
        let mut trace = self.trace.borrow_mut();
        trace.extend(
            device[self.seen..]
                .iter()
                .map(|name| format!("device {name}")),
        );
        self.seen = device.len();
        trace.push(line);
    }
}

impl Store for Mortal {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if self.left.get() == Some(0) {
            return Err(Unavailable);
        }
        self.note(format!("read {key:?}"));
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Written {
        match self.left.get() {
            Some(0) => return Written::NotCommitted(Refusal::Unsent),
            Some(left) => self.left.set(Some(left - 1)),
            None => {}
        }
        self.note(format!("write {key:?}"));
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Listing {
    True,
    Foreign,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Ends { writes: usize },
    Lives,
    Fails { command: &'static str },
    Lists(Listing),
    Holds,
    Down,
    Runs { ends: Option<usize> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Process {
    #[default]
    Unstarted,
    Ended,
    Parked,
    Serving,
    Deposed,
}

#[derive(Debug)]
struct Tried {
    role: String,
    refused: Option<Refused>,
    activated: bool,
    trace: Vec<String>,
}

impl Tried {
    fn label(&self) -> String {
        let result = match (&self.refused, self.activated) {
            (Some(refused), _) => format!(
                "refused {:?}, flip at E {:?}",
                refused.check,
                refused.flip.map(|flip| flip.attempts)
            ),
            (None, true) => "activated".to_owned(),
            (None, false) => "no sequence".to_owned(),
        };
        format!("role {}: {result}", self.role)
    }
}

fn fence_of(cell: &Cell, number: u32) -> (u64, u64) {
    let page: CoveragePage = stored(cell.store(), Key::Page(shard(number), 0));
    (page.fence >> 32, page.fence & 0xffff_ffff)
}

fn acquire(
    cell: &Cell,
    number: u32,
    ends_after: Option<usize>,
    (fail, listing): (Option<&'static str>, Listing),
    shelf: &mut Shelf,
) -> Tried {
    let record = cell.shard(number);
    let holder = Holder {
        volume: record.active,
        host: record.owner,
        instance: instance(record.owner.get()),
    };
    let trace = Rc::new(RefCell::new(Vec::new()));
    let device = Log::default();
    let store = Mortal {
        inner: cell.store().clone(),
        left: Rc::new(Counter::new(ends_after)),
        trace: trace.clone(),
        device: device.clone(),
        seen: 0,
    };
    let mut client = Client::open(store, MemLog::default()).unwrap();
    let read = role(&mut client, shard(number), &holder);
    let mut tried = Tried {
        role: format!("{read:?}"),
        refused: None,
        activated: false,
        trace: Vec::new(),
    };
    if read == Ok(Role::Fresh) {
        let fresh = Fresh {
            shard: shard(number),
            holder,
            bounds: *cell.bounds.bounds(),
            limits: limits(),
            intervals: 4,
        };
        let mut listed = cell.listed(number);
        match listing {
            Listing::True => {}
            Listing::Foreign => listed.push("i-0f0f0f0f0f0f0f0f0".to_owned()),
            Listing::Missing => listed.clear(),
        }
        let mut plane = Plane {
            listed: BTreeMap::from([(holder.volume, listed)]),
            down: 0,
        };
        let mut card = Card::new(&device);
        card.own = None;
        card.fail = fail;
        let mut refusals = Refusals::default();
        match fresh.run(&mut client, &mut plane, shelf, &mut card, &mut refusals) {
            Ok(_) => tried.activated = true,
            Err(refused) => tried.refused = Some(refused),
        }
    }
    let mut lines = trace.borrow().clone();
    let rest = device.borrow();
    let seen = lines
        .iter()
        .filter(|line| line.starts_with("device"))
        .count();
    lines.extend(rest[seen..].iter().map(|name| format!("device {name}")));
    tried.trace = lines;
    tried
}

const UNSTARTED: &str = "candidate, shards at E = 0 under a lost owner";
const UNSTARTED_SERVED: &str = "candidate, of them on a volume that names its shard";

#[derive(Debug, Clone, Copy)]
struct Case {
    size: (u64, u32),
    owner: Owner,
    ticks: usize,
    loses_volume: bool,
    retires_after: Option<usize>,
    returns_after: Option<usize>,
    reopens: bool,
    asks: bool,
    syncs: bool,
    restarts_at: Option<usize>,
    forgets: bool,
    loses: [Option<usize>; 2],
    ends_again: Option<usize>,
    heir_ends: Option<usize>,
    heir_again: Option<usize>,
    heir_waits: usize,
    owner_drops: bool,
    nominates: Option<usize>,
    learns: Option<usize>,
    heir_dies: bool,
    returns: Option<usize>,
}

fn case(owner: Owner) -> Case {
    Case {
        size: SMALL,
        owner,
        ticks: RUN_TICKS,
        loses_volume: false,
        retires_after: None,
        returns_after: None,
        reopens: false,
        asks: false,
        syncs: false,
        restarts_at: None,
        forgets: false,
        loses: [None; 2],
        ends_again: None,
        heir_ends: None,
        heir_again: None,
        heir_waits: 0,
        owner_drops: false,
        nominates: None,
        learns: Some(0),
        heir_dies: false,
        returns: None,
    }
}

struct Start {
    road: Road,
    case: Case,
    shelves: BTreeMap<(u64, VolumeId), Shelf>,
    host: Option<u64>,
    volume: Option<VolumeId>,
    current: Option<VolumeId>,
    parked: bool,
    attempts: BTreeMap<String, usize>,
    first: Vec<String>,
    entries: BTreeMap<String, usize>,
    refused_run: usize,
    fresh_refused: usize,
    parked_fresh: usize,
    signals: BTreeMap<String, usize>,
    classes: BTreeMap<String, usize>,
    steps: BTreeMap<String, usize>,
    after: usize,
    units: usize,
    slots: BTreeMap<u64, usize>,
    flips: Vec<(usize, u64)>,
    owned_since: Option<usize>,
    covered_since: Option<usize>,
    state: Vec<String>,
    verdict: String,
    disks: BTreeMap<VolumeId, first_second::Disk>,
    process: Process,
    dark: bool,
    starts: Vec<String>,
    stops: Vec<String>,
    late: usize,
    taken: Vec<String>,
    heir: Option<u64>,
    heir_process: Process,
    heir_tick: usize,
    heir_starts: Vec<String>,
    heir_stops: Vec<String>,
    takeovers: usize,
    served_since: Option<usize>,
    tables: Vec<String>,
    mark: BTreeMap<String, usize>,
    away: Vec<(u64, usize)>,
    stale: bool,
    learned: Option<(usize, &'static str)>,
    write_tick: usize,
    old_attempts: u32,
    ticks: Vec<String>,
    stale_ticks: usize,
}

impl Start {
    fn plain(case: Case) -> Script {
        Script {
            second_after: usize::MAX / 4,
            ticks: case.ticks,
            ..script(case.size, Stage::Flipped, Fault::None)
        }
    }

    fn over(road: Road, case: Case) -> Self {
        Self {
            road,
            case,
            shelves: BTreeMap::new(),
            host: None,
            volume: None,
            current: None,
            parked: false,
            attempts: BTreeMap::new(),
            first: Vec::new(),
            entries: BTreeMap::new(),
            refused_run: 0,
            fresh_refused: 0,
            parked_fresh: 0,
            signals: BTreeMap::new(),
            classes: BTreeMap::new(),
            steps: BTreeMap::new(),
            after: 0,
            units: 0,
            slots: BTreeMap::new(),
            flips: Vec::new(),
            owned_since: None,
            covered_since: None,
            state: Vec::new(),
            verdict: String::new(),
            disks: BTreeMap::new(),
            process: Process::Unstarted,
            dark: false,
            starts: Vec::new(),
            stops: Vec::new(),
            late: 0,
            taken: Vec::new(),
            heir: None,
            heir_process: Process::Unstarted,
            heir_tick: 0,
            heir_starts: Vec::new(),
            heir_stops: Vec::new(),
            takeovers: 0,
            served_since: None,
            tables: Vec::new(),
            mark: BTreeMap::new(),
            away: Vec::new(),
            stale: false,
            learned: None,
            write_tick: 0,
            old_attempts: 0,
            ticks: Vec::new(),
            stale_ticks: 0,
        }
    }

    fn rounds(mut self) -> Self {
        for _ in 0..self.case.ticks {
            self.round();
        }
        cures::UNOWNED.take();
        let world = &self.road.lab.cell.fixture.world;
        let breaks = &self.road.lab.cell.breaks;
        assert!(breaks.is_empty(), "{breaks:?}");
        assert!(world.breaks.is_empty(), "{:?}", world.breaks);
        self
    }

    fn run(case: Case) -> Self {
        let mut road = Road::settled(Self::plain(case));
        road.lab.parts = true;
        road.lab.syncs = case.syncs;
        road.lab.cell.drops = !case.owner_drops;
        Self::over(road, case).rounds()
    }

    fn created(case: Case, (number, named): (u32, u64)) -> Self {
        let (hosts, shards) = case.size;
        let roomy = config_of(number as usize);
        let mut lab = Lab::with_config(hosts, shards, hosts, roomy).with_agents();
        while lab.figures.bare.last() != Some(&0) {
            lab.round();
            assert!(lab.figures.bare.len() < 900, "the bring-up settles");
        }
        let config = lab.config();
        lab = lab.run((config.attach_window_us / config.tick_us) as usize + 1);
        lab.restart_counts();
        lab.parts = true;
        lab.syncs = case.syncs;
        lab.cell.drops = !case.owner_drops;
        let store = lab.cell.store().clone();
        let created = ShardRecord {
            shard: shard(number),
            active: volume(number),
            owner: host(named),
            spare: None,
            ..record()
        };
        let open = Client::open(AsProvisioner(store.clone()), MemLog::default());
        let made = Reconciler::new(open.unwrap()).create_shard(created);
        made.unwrap();
        let mut steps = reconciler(&store);
        steps.provision(volume(number), layout()).unwrap();
        let attached = steps.record_attach(volume(number), host(named), ERA);
        attached.unwrap();
        let world = &mut lab.cell.fixture.world;
        world.volume(volume(number), in_use());
        world.attach(volume(number), instance(named));
        lab.cell.fixture.shards = number;
        let mut listing = lab.cell.fixture.listing.clone().unwrap();
        listing.version += 1;
        listing.shards.push(shard_entry(number));
        lab.cell.fixture.listing = Some(listing);
        let first = Shown {
            lost_at: Some(0),
            ..Shown::default()
        };
        let road = Road {
            lab,
            script: Script {
                first: number,
                ..Self::plain(case)
            },
            tick: 0,
            origin: BTreeMap::new(),
            shown: BTreeMap::from([(number, first)]),
            staged_at: Some(0),
            ended: None,
            attacher: None,
            made: None,
            able: None,
            unlanded: false,
            released: Vec::new(),
            moves: Vec::new(),
        };
        let mut start = Self::over(road, case);
        start.flipped();
        start.rounds()
    }
}

impl Start {
    fn round(&mut self) {
        if !self.runs() {
            self.road.succeed();
        }
        let (survey, outcomes) = self.road.lab.round();
        if self.case.owner_drops {
            self.owner_drops();
        }
        self.road.tick += 1;
        let first = self.road.script.first;
        let staged = self.road.staged_at.is_some();
        for row in &survey.status().shards {
            if row.shard.get() != first {
                continue;
            }
            let shown = self.road.shown.entry(first).or_default();
            let label = format!("{:?}, {:?}", row.state, row.blocker);
            *shown.rows.entry(label).or_default() += 1;
            shown.overdue += usize::from(row.overdue && staged);
        }
        let plans = survey.plan().shards.iter();
        let held = |row: &ShardPlan| row.shard.get() == first && row.unit == Unit::Held;
        self.units += usize::from(staged && plans.clone().any(held));
        for outcome in outcomes.iter().filter(|_| staged) {
            if outcome.step.shard().get() != first {
                continue;
            }
            let step = format!("{:?}", outcome.step);
            let kind = step.split([' ', '{']).next().unwrap_or_default();
            let label = format!("{kind} -> {:?}", outcome.verdict);
            *self.steps.entry(label).or_default() += 1;
        }
        self.road.observe();
        match self.road.staged_at {
            Some(at) if at == self.road.tick => self.flipped(),
            Some(_) => self.later(),
            None => return,
        }
        let views = survey.observation().zone.as_ref().ok();
        let views = views.into_iter().flat_map(|zone| zone.hosts.iter());
        let lost = views
            .clone()
            .filter(|view| view.verdict == HostEvidence::Lost);
        let lost: Vec<Host> = lost.map(|view| view.entry.host).collect();
        let cell = &self.road.lab.cell;
        let unstarted = |number: &u32| {
            let record = cell.shard(*number);
            record.attempts == 0 && lost.contains(&record.owner)
        };
        let unstarted: Vec<u32> = (1..=cell.fixture.shards).filter(unstarted).collect();
        let served = |number: &&u32| cell.volume(**number).shard.is_some();
        let counts = [
            (UNSTARTED, !unstarted.is_empty()),
            (
                UNSTARTED_SERVED,
                unstarted.iter().any(|number| served(&number)),
            ),
        ];
        for (name, positive) in counts {
            *self.signals.entry(name.to_owned()).or_default() += usize::from(positive);
        }
        let mut views = views;
        if let Some(view) = views.find(|view| Some(view.entry.host.get()) == self.host) {
            self.verdict = format!("{:?}", view.verdict);
        }
        self.reopen(&survey);
        self.measure();
    }

    fn reopen(&mut self, survey: &Survey) {
        if !self.case.reopens && !self.case.asks {
            return;
        }
        let first = self.road.script.first;
        let cell = &self.road.lab.cell;
        let record = cell.shard(first);
        let (fenced, _) = fence_of(cell, first);
        let unfenced = record.attempts == 0 || fenced != record.generation.get();
        let zone = survey.observation().zone.as_ref().ok();
        let mut views = zone.into_iter().flat_map(|zone| zone.hosts.iter());
        let lost =
            views.any(|view| view.entry.host == record.owner && view.verdict == HostEvidence::Lost);
        let lost = self.case.reopens && lost;
        let asks = self.case.asks && self.parked;
        cures::UNOWNED.with_borrow_mut(|shards| match unfenced && (lost || asks) {
            true => shards.insert(shard(first)),
            false => shards.remove(&shard(first)),
        });
    }

    fn acquire(&mut self, ends_after: Option<usize>) -> Tried {
        let first = self.road.script.first;
        let cell = &self.road.lab.cell;
        let record = cell.shard(first);
        let named = self.host == Some(record.owner.get());
        let made = self.volume == Some(record.active);
        let knobs = match self.case.owner {
            Owner::Fails { command } if named => (Some(command), Listing::True),
            Owner::Lists(listing) if named && made => (None, listing),
            _ => (None, Listing::True),
        };
        let key = (record.owner.get(), record.active);
        let shelf = self.shelves.entry(key).or_default();
        let tried = acquire(cell, first, ends_after, knobs, shelf);
        *self.attempts.entry(tried.label()).or_default() += 1;
        if self.first.is_empty() {
            self.first = tried.trace.clone();
        }
        tried
    }

    fn flipped(&mut self) {
        let first = self.road.script.first;
        let record = self.road.lab.cell.shard(first);
        let host = record.owner.get();
        self.host = Some(host);
        self.volume = Some(record.active);
        self.current = self.volume;
        self.state.push(self.records("at the flip"));
        match self.case.owner {
            Owner::Ends { writes } => {
                if writes > 0 {
                    self.acquire(Some(writes));
                }
                match self.case.returns_after {
                    Some(_) => self.road.stop(host),
                    None => self.road.end(host),
                }
                if self.case.loses_volume {
                    let world = &mut self.road.lab.cell.fixture.world;
                    world.volume(record.active, error());
                }
            }
            Owner::Down => self.road.lab.mute = Some((host, first)),
            Owner::Runs { ends } => self.begin(ends),
            _ => self.attempt(),
        }
        self.state
            .push(self.records("behind the first acquisition"));
    }
}

impl Start {
    fn records(&self, at: &str) -> String {
        let first = self.road.script.first;
        let cell = &self.road.lab.cell;
        let (record, volume) = (cell.shard(first), cell.volume(first));
        let held = receipt(cell, first);
        format!(
            "{at}: g {} E {} owner {} standby {:?}; owner's pair enrolled {}; page 0 fence {:?}; volume record {:?}, names shard {:?}; receipt {:?}; listed {:?}",
            record.generation.get(),
            record.attempts,
            record.owner.get(),
            record.standby.map(Host::get),
            volume.enrolled(record.owner).is_some(),
            fence_of(cell, first),
            volume.state,
            volume.shard.map(|named| named.get()),
            held.map(|held| (held.request.generation.get(), held.attempt, held.held)),
            cell.listed(first),
        )
    }

    fn later(&mut self) {
        let first = self.road.script.first;
        let since = self.road.tick - self.road.staged_at.unwrap_or(0);
        let named = self.host.unwrap_or(0);
        if self.case.retires_after == Some(since) {
            let cell = &mut self.road.lab.cell;
            let mut listing = cell.fixture.listing.clone().unwrap();
            listing.version += 1;
            let at = listing.hosts.iter().position(|row| row.host.get() == named);
            listing.hosts[at.unwrap()].state = DirectoryState::Retired;
            cell.fixture.listing = Some(listing);
        }
        if self.case.returns_after == Some(since) {
            self.road.start(named);
        }
        if self.runs() {
            self.supervise(since);
            return;
        }
        let record = self.road.lab.cell.shard(first);
        if self.current != Some(record.active) {
            self.current = Some(record.active);
            self.parked = false;
            self.road.lab.deposed = None;
        }
        let alive = !self.road.lab.dead.contains(&record.owner.get());
        let runs = self.case.owner != Owner::Down || self.host != Some(record.owner.get());
        if alive && runs && record.attempts == 0 && !self.parked {
            self.attempt();
        }
    }

    fn attempt(&mut self) {
        let first = self.road.script.first;
        let tried = self.acquire(None);
        let cell = &self.road.lab.cell;
        let record = cell.shard(first);
        let (host, now_us) = (record.owner.get(), cell.now_us);
        if tried.activated {
            if self.case.owner == Owner::Holds {
                let generation = record.generation.get();
                let mut held = entry("vol-0a", first, generation, record.attempts);
                held.volume = record.active;
                held.phase = Some(Phase::Held);
                self.road.lab.wrong = host;
                self.road.lab.deposed = Some(held);
            }
            return;
        }
        let Some(refused) = &tried.refused else {
            return;
        };
        let mut status = RecoveryStatus::NO_ATTEMPT;
        status.start(RecoveryKind::Fresh, now_us);
        status.refuse(RecoveryRefusal::from(refused));
        let retires = refused.retirement(record.active).is_some();
        self.parked = retires;
        let (phase, ended) = match retires {
            true => (Phase::Parked, Ended::Retire),
            false => (Phase::Starting, Ended::Rerun),
        };
        let stated = VolumeEntry {
            role: Some(RecordedRole::Owner),
            recovery: status.recovery(now_us),
            phase: Some(phase),
            ended: Some(ended),
            ..VolumeEntry::unobserved(record.active, shard(first))
        };
        self.road.lab.wrong = host;
        self.road.lab.deposed = Some(stated);
    }
}

impl Start {
    fn measure(&mut self) {
        self.after += 1;
        let watched = shard(self.road.script.first);
        let store = self.road.lab.cell.store();
        if let Some(slot) = census_of(store).and_then(|census| census.slot(watched)) {
            *self.slots.entry(slot.host.get()).or_default() += 1;
        }
        let generation = self.road.lab.cell.shard(watched.get()).generation.get();
        if self.flips.last().map(|flip| flip.1) != Some(generation) {
            self.flips.push((self.road.tick, generation));
        }
        let first = self.road.script.first;
        let tick = self.road.tick;
        let lab = &self.road.lab;
        let record = lab.cell.shard(first);
        let (fenced, _) = fence_of(&lab.cell, first);
        let live = !lab.dead.contains(&record.owner.get());
        let stated = lab.deposed.filter(|stated| stated.shard.get() == first);
        let owned = live
            && record.attempts > 0
            && fenced == record.generation.get()
            && stated.is_none()
            && !self.dark;
        if owned {
            self.owned_since.get_or_insert(tick);
        } else {
            self.owned_since = None;
        }
        if owned && self.sealed() {
            self.served_since.get_or_insert(tick);
        } else {
            self.served_since = None;
        }
        self.tick_line();
        let lab = &self.road.lab;
        if lab.covered(first) {
            self.covered_since.get_or_insert(tick);
        } else {
            self.covered_since = None;
        }
        let class = lab.classes.iter().find(|(number, _)| *number == first);
        let class = class.map_or("no row".to_owned(), |(_, class)| format!("{class:?}"));
        *self.classes.entry(class).or_default() += 1;
        let mut signals = Vec::new();
        if let Some(part) = &lab.part {
            let silent = matches!(part.hosts.silent, Members::Known { used, .. } if used > 0);
            signals.extend([
                ("zones.needs.fresh", part.needs[need_at(Need::Fresh)] > 0),
                (
                    "zones.needs.standby",
                    part.needs[need_at(Need::Standby)] > 0,
                ),
                ("zones.standby.enrolling", part.standby[1] > 0),
                ("zones.standby.within", part.standby[2] > 0),
                ("zones.standby.past", part.standby[3] > 0),
                ("zones.standby.unknown", part.standby[4] > 0),
                ("zones.owners_ended", part.owners_ended > 0),
                ("zones.enrolling_past", part.enrolling_past > 0),
                ("zones.hosts.silent", silent),
                (
                    "zones.volumes.lost",
                    part.volumes[health_at(Some(Health::Lost))] > 0,
                ),
                ("zones.stale_serving", part.stale_serving > 0),
                ("zones.classes.blocked", part.classes[3] > 0),
                ("zones.classes.silent", part.classes[4] > 0),
                ("zones.classes.cold", part.classes[5] > 0),
                ("zones.classes.fresh", part.classes[6] > 0),
                ("zones.flags.warm-up", part.flags.warm_up),
                ("zones.flags.store", part.flags.store),
                ("zones.flags.zone-host", part.flags.zone_host),
                ("zones.flags.operator", part.flags.operator),
            ]);
            for (blocker, count) in Blocker::ALL.iter().zip(part.blockers) {
                if count > 0 {
                    *self
                        .signals
                        .entry(format!("zones.blockers {blocker:?}"))
                        .or_default() += 1;
                }
            }
        }
        for (name, positive) in signals {
            *self.signals.entry(name.to_owned()).or_default() += usize::from(positive);
        }
        let Some(stated) = stated else {
            return;
        };
        let part = stated.recovery;
        let label = format!(
            "phase {:?}, ended {:?}, tenure {:?}, flip {}, recovery kind {:?} outcome {:?} check {:?} next {:?}",
            stated.phase,
            stated.ended,
            stated.tenure.is_some(),
            stated.flip,
            part.kind,
            part.outcome,
            part.check,
            part.next
        );
        *self.entries.entry(label).or_default() += 1;
        let fresh = part.kind == Some(RecoveryKind::Fresh);
        let refused = fresh
            && part.outcome == Some(RecoveryOutcome::Refused)
            && part.next == Some(RecoveryNext::Stop);
        self.refused_run = if refused { self.refused_run + 1 } else { 0 };
        self.fresh_refused += usize::from(self.refused_run >= 3);
        let parked = fresh
            && stated.role == Some(RecordedRole::Owner)
            && part.next == Some(RecoveryNext::Flip)
            && !stated.flip
            && stated.ended == Some(Ended::Retire);
        self.parked_fresh += usize::from(parked);
    }
}

impl Start {
    fn behind(&self, at: Option<usize>) -> String {
        let lost = self.road.shown[&self.road.script.first]
            .lost_at
            .unwrap_or(0);
        at.map_or("never".to_owned(), |at| format!("tick {}", at - lost))
    }

    fn rows(&self, part: &str) -> usize {
        let shown = &self.road.shown[&self.road.script.first];
        let counts = shown.rows.iter().filter(|(label, _)| label.contains(part));
        counts.map(|(_, count)| count).sum()
    }

    fn steps(&self, part: &str) -> usize {
        let counts = self.steps.iter().filter(|(label, _)| label.contains(part));
        counts.map(|(_, count)| count).sum()
    }

    fn signal(&self, name: &str) -> usize {
        self.signals.get(name).copied().unwrap_or(0)
    }

    fn class(&self, name: &str) -> usize {
        self.classes.get(name).copied().unwrap_or(0)
    }

    fn show(&self, name: &str) {
        let first = self.road.script.first;
        let shown = &self.road.shown[&first];
        let record = self.road.lab.cell.shard(first);
        println!("== {name}: {:?}", self.case);
        println!(
            "   flip at {}; the flipped record's host {:?}; hosts that could take the shard {:?}; ticks behind the flip {}",
            self.behind(self.road.staged_at),
            self.host,
            self.road.able,
            self.after
        );
        for line in &self.state {
            println!("   {line}");
        }
        println!("   {}", self.records("at the end"));
        println!(
            "   a live owner that serves a tenure on a fenced generation: since {}; a live enrolled standby: since {}; overdue ticks {}",
            self.behind(self.owned_since),
            self.behind(self.covered_since),
            shown.overdue
        );
        println!(
            "   generations (tick, g) {:?}; takeovers (tick, shard, from, to) {:?}; final owner {}; volumes made {}",
            self.flips,
            self.road.moves,
            record.owner.get(),
            self.road.lab.cell.fixture.world.provider.created.len()
        );
        println!(
            "   the shard's slot holds an in-flight unit on {} ticks; ticks its census slot names each host {:?}",
            self.units, self.slots
        );
        let events = &self.road.lab.cell.zone.telemetry.events;
        println!(
            "   step errors {:?}; decisions {:?}",
            events.errors, events.decisions
        );
        for (label, count) in &self.attempts {
            println!("   attempt {count:>4} x {label}");
        }
        if !self.first.is_empty() {
            let brief = |line: &String| {
                let words: Vec<&str> = line.split(['(', ' ']).take(2).collect();
                words.join(" ")
            };
            let lines: Vec<String> = self.first.iter().map(brief).collect();
            println!("   first attempt: {}", lines.join(", "));
        }
        for (label, count) in &shown.rows {
            println!("   row {count:>4} x {label}");
        }
        self.show_starts();
        for (label, count) in &self.classes {
            println!("   class {count:>4} x {label}");
        }
        for (label, count) in &self.steps {
            println!("   step {count:>4} x {label}");
        }
        let positive = self.signals.iter().filter(|(_, count)| **count > 0);
        let signals: Vec<String> = positive
            .map(|(name, count)| format!("{name} {count}"))
            .collect();
        println!("   status signals, ticks positive: {}", signals.join("; "));
        for (label, count) in &self.entries {
            println!("   owner's entry {count:>4} x {label}");
        }
        println!(
            "   report rows: fresh-refused has its three reports on {} ticks; retirement-parked-fresh has its input on {} ticks",
            self.fresh_refused, self.parked_fresh
        );
        let named = self.host.unwrap_or(0);
        println!(
            "   reports of host {named} with a missing producer: {}; verdict of host {named} on the last tick: {}",
            self.road.lab.missing.get(&named).copied().unwrap_or(0),
            self.verdict
        );
    }
}

#[test]
fn the_cold_start_behind_a_flip_in_one_table() {
    let ends = |writes| case(Owner::Ends { writes });
    let reopens = |plain: Case| Case {
        reopens: true,
        ..plain
    };
    let retired = |plain: Case| Case {
        retires_after: Some(60),
        ..plain
    };
    let large = |plain: Case| Case {
        size: LARGE,
        ..plain
    };
    let lost = |plain: Case| Case {
        loses_volume: true,
        ..plain
    };
    let back = |plain: Case| Case {
        returns_after: Some(120),
        ..plain
    };
    let asks = |plain: Case| Case {
        asks: true,
        ..plain
    };
    let synced = |plain: Case| Case {
        syncs: true,
        ..plain
    };
    let register = Owner::Fails {
        command: "register",
    };
    let rows = [
        ("twin, the host lives", case(Owner::Lives)),
        ("the host ends behind the flip", ends(0)),
        ("the host ends behind its enrollment", ends(1)),
        ("the host ends behind its bump", ends(2)),
        ("the host ends behind its confirm", ends(3)),
        ("the host ends behind the fence of page 0", ends(4)),
        (
            "control, the host ends behind the whole acquisition",
            ends(5),
        ),
        (
            "30 hosts and 72 shards, the host ends behind the flip",
            large(ends(0)),
        ),
        (
            "30 hosts and 72 shards, the host ends behind its bump",
            large(ends(2)),
        ),
        (
            "the host ends behind the flip, retired 60 ticks later",
            retired(ends(0)),
        ),
        (
            "the host ends behind its bump, retired 60 ticks later",
            retired(ends(2)),
        ),
        (
            "the host stops behind the flip and returns at 120 ticks",
            back(ends(0)),
        ),
        (
            "control, ends behind the flip and the new volume reads lost",
            lost(ends(0)),
        ),
        (
            "control, ends behind its bump and the new volume reads lost",
            lost(ends(2)),
        ),
        ("prototype, twin", reopens(case(Owner::Lives))),
        ("prototype, the host ends behind the flip", reopens(ends(0))),
        (
            "prototype, the host ends behind its enrollment",
            reopens(ends(1)),
        ),
        ("prototype, the host ends behind its bump", reopens(ends(2))),
        (
            "prototype, the host ends behind its confirm",
            reopens(ends(3)),
        ),
        (
            "prototype, the host ends behind the fence of page 0",
            reopens(ends(4)),
        ),
        (
            "prototype, 30 hosts and 72 shards, ends behind the flip",
            reopens(large(ends(0))),
        ),
        (
            "prototype, the host stops behind the flip and returns at 120",
            reopens(back(ends(0))),
        ),
        (
            "the host lives, the listing omits its attachment",
            case(Owner::Lists(Listing::Missing)),
        ),
        (
            "the host lives, the listing shows a second attachment",
            case(Owner::Lists(Listing::Foreign)),
        ),
        (
            "the host lives, the device fails the register",
            case(register),
        ),
        ("the host lives, its bring-up holds", case(Owner::Holds)),
        (
            "prototype, a living host's request, second attachment",
            asks(case(Owner::Lists(Listing::Foreign))),
        ),
        (
            "prototype, a living host's request, register fails",
            asks(case(register)),
        ),
        ("with the agents' sync, twin", synced(case(Owner::Lives))),
        (
            "with the agents' sync, the host ends behind the flip",
            synced(ends(0)),
        ),
        (
            "the host lives, its process for the shard is down",
            synced(case(Owner::Down)),
        ),
        (
            "prototype, the host lives, its process is down",
            synced(reopens(case(Owner::Down))),
        ),
        (
            "with the agents' sync, the listing omits its attachment",
            synced(case(Owner::Lists(Listing::Missing))),
        ),
        (
            "with the agents' sync, the listing shows a second attachment",
            synced(case(Owner::Lists(Listing::Foreign))),
        ),
    ];
    let mut lines = Vec::new();
    let fresh = [
        ("a new shard, twin, the host lives", case(Owner::Lives)),
        (
            "a new shard, the host ends ahead of its acquisition",
            ends(0),
        ),
        ("a new shard, the host ends behind its bump", ends(2)),
        (
            "prototype, a new shard, the host ends ahead of its acquisition",
            reopens(ends(0)),
        ),
        (
            "a new shard, its host lives and has not started it",
            synced(case(Owner::Down)),
        ),
    ];
    let mut runs: Vec<(&str, Start)> = Vec::new();
    for (name, plain) in rows {
        runs.push((name, Start::run(plain)));
    }
    for (name, plain) in fresh {
        runs.push((name, Start::created(plain, (4, 5))));
    }
    for (name, start) in runs {
        start.show(name);
        lines.push(format!(
            "{name:<62} owner {:>9} standby {:>9} overdue {:>3} | Initial {:>3} Enrolling {:>3} | waits {:>3} unit {:>3} | fresh {:>3} silent {:>3} blocked {:>3} | need-fresh {:>3} enrolling-past {:>3} host-silent {:>3} owners-ended {:>3} unstarted-lost {:>3} of-them-served {:>3} | made {} generations {} attempts {}",
            start.behind(start.owned_since),
            start.behind(start.covered_since),
            start.road.shown[&start.road.script.first].overdue,
            start.rows("Initial"),
            start.rows("Enrolling"),
            start.steps("Wait(OwnerNotReady)"),
            start.units,
            start.class("Fresh"),
            start.class("Silent"),
            start.class("Blocked"),
            start.signal("zones.needs.fresh"),
            start.signal("zones.enrolling_past"),
            start.signal("zones.hosts.silent"),
            start.signal("zones.owners_ended"),
            start.signal(UNSTARTED),
            start.signal(UNSTARTED_SERVED),
            start.made(),
            start.flips.len(),
            start.tried(""),
        ));
    }
    for line in lines {
        println!("{line}");
    }
}

impl Start {
    fn tried(&self, part: &str) -> usize {
        let counts = self
            .attempts
            .iter()
            .filter(|(label, _)| label.contains(part));
        counts.map(|(_, count)| count).sum()
    }

    fn owned(&self) -> String {
        self.behind(self.owned_since)
    }

    fn covered(&self) -> String {
        self.behind(self.covered_since)
    }

    fn overdue(&self) -> usize {
        self.road.shown[&self.road.script.first].overdue
    }

    fn record(&self) -> ShardRecord {
        self.road.lab.cell.shard(self.road.script.first)
    }

    fn made(&self) -> usize {
        self.road.lab.cell.fixture.world.provider.created.len()
    }
}

const FLIP: usize = 68;
const BEHIND: usize = RUN_TICKS - FLIP;

fn ends(writes: usize) -> Case {
    case(Owner::Ends { writes })
}

#[test]
fn a_host_that_ends_ahead_of_its_bump_leaves_a_shard_that_served_with_no_owner_and_no_row_of_its_own()
 {
    for plain in [ends(0), ends(1)] {
        for size in [SMALL, LARGE] {
            let ended = Start::run(Case { size, ..plain });
            ended.show("the host ends ahead of its bump");
            let record = ended.record();
            assert_eq!((record.attempts, record.standby), (0, None));
            assert_eq!(
                (ended.owned(), ended.covered()),
                ("never".into(), "never".into())
            );
            assert_eq!(ended.rows("Initial, None"), BEHIND);
            assert_eq!(ended.class("Fresh"), BEHIND);
            assert_eq!((ended.overdue(), ended.steps(""), ended.units), (0, 0, 0));
            assert_eq!(ended.signal("zones.owners_ended"), 0);
            assert_eq!(ended.signal("zones.standby.past"), 0);
            assert_eq!(ended.signal("zones.enrolling_past"), 0);
            assert_eq!(ended.signal("zones.classes.blocked"), 0);
            assert_eq!(ended.signal("zones.hosts.silent"), BEHIND - 3);
            assert!(ended.road.able.unwrap() >= 5);
            assert_eq!(ended.made(), 1);
            assert_eq!(ended.signal(UNSTARTED), BEHIND - 6);
            assert_eq!(ended.signal(UNSTARTED_SERVED), BEHIND - 6);
        }
    }
    let small = Start::run(ends(0));
    assert_eq!(small.signal("zones.needs.fresh"), 0);
    assert_eq!(small.signal("zones.classes.silent"), 0);

    let retired = Start::run(Case {
        retires_after: Some(60),
        ..ends(0)
    });
    retired.show("the host ends behind the flip and the directory retires it 60 ticks later");
    assert_eq!(retired.owned(), "never");
    assert_eq!(retired.rows("Initial, None"), BEHIND);
    assert_eq!(retired.signal("zones.hosts.silent"), 57);
    assert_eq!(retired.signal("zones.needs.fresh"), 0);
    assert_eq!(retired.signal("zones.owners_ended"), 0);
    assert_eq!(retired.signal(UNSTARTED), BEHIND - 6);
}

#[test]
fn a_host_that_ends_between_its_bump_and_the_fence_of_page_0_leaves_a_fresh_need_no_host_can_take()
{
    for plain in [ends(2), ends(3)] {
        for size in [SMALL, LARGE] {
            let ended = Start::run(Case { size, ..plain });
            ended.show("the host ends between its bump and the fence of page 0");
            let record = ended.record();
            let first = ended.road.script.first;
            let (fenced, _) = fence_of(&ended.road.lab.cell, first);
            assert_eq!((record.attempts, record.standby), (1, None));
            assert_eq!(fenced + 1, record.generation.get());
            assert_eq!(
                (ended.owned(), ended.covered()),
                ("never".into(), "never".into())
            );
            assert_eq!(
                ended.steps("RecordAttach -> Wait(OwnerNotReady)"),
                BEHIND - 7
            );
            assert_eq!(ended.steps("Advance"), 1);
            assert_eq!(ended.units, BEHIND - 7);
            assert_eq!(
                ended.rows("Enrolling { need: Fresh, phase: Reserved"),
                BEHIND - 7
            );
            assert_eq!(ended.overdue(), BEHIND - 61);
            assert_eq!(ended.signal("zones.enrolling_past"), BEHIND - 97);
            assert_eq!(ended.signal("zones.owners_ended"), 0);
            assert_eq!(ended.made(), 1);
        }
    }
    let small = Start::run(ends(2));
    assert_eq!(small.signal("zones.needs.fresh"), BEHIND - 6);
    assert_eq!(small.signal("zones.standby.past"), 0);
}

#[test]
fn a_fresh_host_takes_the_shard_once_page_0_holds_the_generation_s_fence_and_a_stopped_host_returns()
 {
    let twin = Start::run(case(Owner::Lives));
    twin.show("twin, the host lives");
    assert_eq!(
        (twin.owned(), twin.covered()),
        ("tick 68".into(), "tick 72".into())
    );
    assert_eq!((twin.tried("activated"), twin.overdue()), (1, 0));
    assert_eq!(twin.signal(UNSTARTED), 0);
    for writes in [4, 5] {
        let ended = Start::run(ends(writes));
        ended.show("control, the host ends behind the fence of page 0");
        assert_eq!(
            (ended.owned(), ended.covered()),
            ("tick 79".into(), "tick 82".into())
        );
        assert_eq!(ended.road.moves.len(), 1);
        assert_eq!((ended.record().attempts, ended.overdue()), (2, 0));
    }
    let back = Start::run(Case {
        returns_after: Some(120),
        ..ends(0)
    });
    back.show("the host stops behind the flip and returns 120 ticks later");
    assert_eq!(
        (back.owned(), back.covered()),
        ("tick 188".into(), "tick 192".into())
    );
    assert_eq!((back.rows("Initial, None"), back.made()), (120, 1));
}

#[test]
fn a_living_host_whose_first_acquisition_refuses_keeps_the_shard_and_only_its_report_says_so() {
    let unlisted = Start::run(case(Owner::Lists(Listing::Missing)));
    unlisted.show("the host lives, the listing omits its attachment");
    assert_eq!(
        unlisted.tried("refused Unobserved, flip at E None"),
        BEHIND + 1
    );
    assert_eq!(unlisted.rows("Initial, None"), BEHIND);
    assert_eq!(
        (unlisted.fresh_refused, unlisted.parked_fresh),
        (BEHIND - 1, 0)
    );
    assert_eq!((unlisted.owned(), unlisted.overdue()), ("never".into(), 0));

    let foreign = Start::run(case(Owner::Lists(Listing::Foreign)));
    foreign.show("the host lives, the listing shows a second attachment");
    assert_eq!(foreign.tried("Foreign"), 1);
    assert_eq!(foreign.tried("flip at E Some(0)"), 1);
    assert_eq!(foreign.rows("Initial, None"), BEHIND);
    assert_eq!(
        (foreign.fresh_refused, foreign.parked_fresh),
        (0, BEHIND + 1)
    );
    assert_eq!((foreign.owned(), foreign.overdue()), ("never".into(), 0));

    let register = Owner::Fails {
        command: "register",
    };
    let failed = Start::run(case(register));
    failed.show("the host lives, the device fails the register");
    assert_eq!(
        failed.tried("refused Register(Failed(None)), flip at E Some(1)"),
        1
    );
    assert_eq!(failed.record().attempts, 1);
    assert_eq!(
        failed.steps("RecordAttach -> Wait(OwnerNotReady)"),
        BEHIND - 1
    );
    assert_eq!((failed.units, failed.class("Silent")), (BEHIND - 1, BEHIND));
    assert_eq!(failed.signal("zones.enrolling_past"), BEHIND - 91);
    assert_eq!((failed.fresh_refused, failed.parked_fresh), (0, BEHIND + 1));
    assert_eq!(
        (failed.owned(), failed.overdue()),
        ("never".into(), BEHIND - 61)
    );

    let held = Start::run(case(Owner::Holds));
    held.show("the host lives, its bring-up holds");
    assert_eq!(held.covered(), "tick 72");
    assert_eq!(held.class("Blocked"), BEHIND);
    assert_eq!(held.rows("Protected, Some(DeviceFailureHold)"), BEHIND - 4);
}

#[test]
fn the_loss_road_and_a_prototype_rule_give_an_unfenced_generation_under_a_lost_owner_a_new_volume()
{
    for writes in [0, 2] {
        let lost = Start::run(Case {
            loses_volume: true,
            ..ends(writes)
        });
        lost.show("control, the host ends and the new volume reads lost");
        assert_eq!(
            (lost.owned(), lost.covered()),
            ("tick 136".into(), "tick 140".into())
        );
        assert_eq!((lost.made(), lost.flips.len()), (2, 2));
    }
    for writes in 0..4 {
        let cured = Start::run(Case {
            reopens: true,
            ..ends(writes)
        });
        cured.show("prototype, the host ends ahead of the fence of page 0");
        assert_eq!(
            (cured.owned(), cured.covered()),
            ("tick 143".into(), "tick 147".into())
        );
        assert_eq!((cured.made(), cured.flips.len()), (2, 2));
        assert_eq!(cured.tried("activated"), 1);
    }
    let same = Start::run(Case {
        reopens: true,
        ..case(Owner::Lives)
    });
    assert_eq!((same.owned(), same.made()), ("tick 68".into(), 1));
    let fenced = Start::run(Case {
        reopens: true,
        ..ends(4)
    });
    assert_eq!((fenced.owned(), fenced.made()), ("tick 79".into(), 1));
    let back = Start::run(Case {
        reopens: true,
        returns_after: Some(120),
        ..ends(0)
    });
    back.show("prototype, the host stops behind the flip and returns 120 ticks later");
    assert_eq!((back.owned(), back.made()), ("tick 167".into(), 2));
}

#[test]
fn a_new_shard_whose_host_ends_reads_as_the_shard_that_served_and_two_records_tell_them_apart() {
    let twin = Start::created(case(Owner::Lives), (4, 5));
    twin.show("a new shard, twin, the host lives");
    assert_eq!(
        (twin.owned(), twin.covered()),
        ("tick 1".into(), "tick 4".into())
    );

    let created = Start::created(ends(0), (4, 5));
    created.show("a new shard, the host ends ahead of its first acquisition");
    assert_eq!(created.rows("Initial, None"), RUN_TICKS);
    assert_eq!(created.class("Fresh"), RUN_TICKS);
    assert_eq!((created.owned(), created.overdue()), ("never".into(), 0));
    assert_eq!(created.signal("zones.needs.fresh"), 0);
    assert_eq!(created.signal("zones.owners_ended"), 0);
    assert_eq!(created.signal(UNSTARTED), RUN_TICKS - 6);
    assert_eq!(created.signal(UNSTARTED_SERVED), 0);

    let bumped = Start::created(ends(2), (4, 5));
    bumped.show("a new shard, the host ends behind its bump");
    assert_eq!(bumped.owned(), "never");
    assert_eq!(
        bumped.steps("RecordAttach -> Wait(OwnerNotReady)"),
        RUN_TICKS - 7
    );

    let served = Start::run(ends(0));
    let (new, old) = (&created.road.lab.cell, &served.road.lab.cell);
    assert_eq!(new.volume(4).shard, None);
    assert_eq!(old.volume(1).shard, Some(shard(1)));
    assert!(receipt(new, 4).is_none());
    let held = receipt(old, 1).expect("the flip leaves its receipt");
    assert_eq!(held.request.generation, served.record().generation);
    assert_eq!(held.phase.volume(), Some(served.record().active));

    let cured = Start::created(
        Case {
            reopens: true,
            ..ends(0)
        },
        (4, 5),
    );
    cured.show("prototype, a new shard, the host ends ahead of its first acquisition");
    assert_eq!(
        (cured.owned(), cured.covered()),
        ("tick 75".into(), "tick 79".into())
    );
    assert_eq!(cured.made(), 1);
}

#[test]
fn a_living_host_whose_process_is_down_keeps_the_shard_initial_and_its_report_counts_a_missing_producer()
 {
    let synced = |plain: Case| Case {
        syncs: true,
        ..plain
    };
    let down = Start::run(synced(case(Owner::Down)));
    down.show("the host lives, its process for the shard is down");
    let named = down.host.unwrap();
    assert_eq!(down.rows("Initial, None"), BEHIND);
    assert_eq!((down.owned(), down.overdue()), ("never".into(), 0));
    assert_eq!(down.verdict, "Live");
    assert_eq!(down.road.lab.missing.get(&named).copied(), Some(BEHIND));
    assert_eq!(down.signal(UNSTARTED), 0);
    assert_eq!(down.signal("zones.hosts.silent"), 0);

    let cured = Start::run(synced(Case {
        reopens: true,
        ..case(Owner::Down)
    }));
    assert_eq!((cured.owned(), cured.made()), ("never".into(), 1));

    let twin = Start::run(synced(case(Owner::Lives)));
    assert_eq!(
        (twin.owned(), twin.covered()),
        ("tick 68".into(), "tick 72".into())
    );
    assert_eq!(twin.road.lab.missing.get(&named), None);

    let unlisted = Start::run(synced(case(Owner::Lists(Listing::Missing))));
    assert_eq!(unlisted.road.lab.missing.get(&named).copied(), Some(BEHIND));
    let parked = Start::run(synced(case(Owner::Lists(Listing::Foreign))));
    assert_eq!(parked.road.lab.missing.get(&named), None);

    let fresh = Start::created(synced(case(Owner::Down)), (4, 5));
    fresh.show("a new shard, its host lives and has not started it");
    assert_eq!(fresh.road.lab.missing.get(&5).copied(), Some(RUN_TICKS));
    assert_eq!(fresh.signal(UNSTARTED), 0);
    assert_eq!(fresh.rows("Initial, None"), RUN_TICKS);
}

mod first_second;
