use super::super::cover_tests::refused;
use super::*;
use crate::failover::fresh::tests::registrant;
use crate::failover::report::Ended;
use crate::failover::takeover::tests::b_pair;
use crate::host::recover::Recovery;
use crate::host::recover_tests::restarted_as;
use crate::host::serve::tests::host_over;
use crate::storage::CacheVersion;
use crate::storage::gate_fixture::{Ticking, arena_with};
use crate::storage::page_coverage::Interval;

thread_local! {
    static KEYSPAN: Cell<u8> = const { Cell::new(*KEYS.end()) };
}

fn bare() -> bool {
    KEYSPAN.with(Cell::get) != *KEYS.end()
}

fn covered() -> u8 {
    KEYSPAN.with(Cell::get) + 1
}

fn apart(unit: u64, units: u64) -> u64 {
    if units == 1 {
        other(unit)
    } else if unit >= units && class_of(unit - units) == class_of(unit) {
        unit - units
    } else {
        unit + units
    }
}

fn interval() -> Interval {
    Interval::new(CacheVersion(3), CacheVersion(5)).unwrap()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    Fail,
    Reset,
    Short,
    Flip,
    Stale,
    LandWhole,
    LandTorn,
    HealZero,
    HealOther,
    LandBehind,
    ShortOf(u32),
    Partial(u32),
    LandHead,
    LandTail,
    Blink(u64),
    BlinkOther(u64),
    Each(Bad),
    Second(Bad),
    First(Bad),
    Pair(Bad, Bad),
    Set(Bad),
    Two(Bad, Bad),
    Unlike,
    Inside,
}

const CAUSES: [Cause; 9] = [
    Cause::Fail,
    Cause::Reset,
    Cause::Short,
    Cause::Flip,
    Cause::Stale,
    Cause::LandWhole,
    Cause::LandTorn,
    Cause::HealZero,
    Cause::HealOther,
];

impl Cause {
    fn lands(self) -> bool {
        matches!(
            self,
            Self::LandWhole | Self::LandTorn | Self::LandBehind | Self::LandHead | Self::LandTail
        )
    }

    fn changes(self) -> bool {
        self.lands() || matches!(self, Self::HealZero | Self::HealOther)
    }

    fn numbered(self) -> bool {
        !matches!(
            self,
            Self::LandBehind | Self::Each(_) | Self::Second(_) | Self::First(_) | Self::Pair(..)
        )
    }

    fn lies_alike(self) -> bool {
        matches!(self, Self::Each(Bad::Lying | Bad::Other(_)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plant {
    cause: Cause,
    at: u64,
}

type Later = Rc<Vec<(u64, Vec<u8>)>>;

struct Watch {
    plant: Option<Plant>,
    media: Media,
    later: Later,
    count: u64,
    spans: Vec<(u64, u64)>,
    wrote: Vec<(u64, u64)>,
    applied: u64,
    payload_fault: bool,
    missed: u64,
    changes: Vec<(u64, Vec<u8>)>,
    landed: bool,
    overflow: bool,
    rounds: u64,
    due: Option<u64>,
    covered: u64,
    undo: Vec<(u64, Vec<u8>)>,
    owed: bool,
    lied: Vec<(u64, Option<u64>)>,
}

fn beside(unit: u64, units: u64) -> u64 {
    if unit >= units {
        unit - units
    } else {
        unit + units
    }
}

fn in_set(cause: Cause) -> bool {
    matches!(
        cause,
        Cause::Set(_) | Cause::Two(..) | Cause::Unlike | Cause::Inside
    )
}

impl Watch {
    fn change(&mut self, unit: u64, image: impl FnOnce(&mut [u8])) {
        let at = usize::try_from(unit * UNIT).unwrap();
        let mut bytes = self.media.borrow_mut();
        image(&mut bytes[at..at + IO_UNIT]);
        let now = bytes[at..at + IO_UNIT].to_vec();
        drop(bytes);
        self.changes.push((unit, now));
    }

    fn land(&mut self, torn: bool) {
        if std::mem::replace(&mut self.landed, true) {
            return;
        }
        let len = if torn { 512 } else { IO_UNIT };
        for (unit, image) in Rc::clone(&self.later).iter() {
            self.change(*unit, |bytes| {
                bytes[..len].copy_from_slice(&image[..len]);
                if torn {
                    bytes[512..1024].fill(0xa5);
                }
            });
        }
    }

    fn land_part(&mut self, head: bool) {
        if self.landed {
            return;
        }
        for (unit, image) in Rc::clone(&self.later).iter() {
            self.change(*unit, |bytes| match head {
                true => bytes[..512].copy_from_slice(&image[..512]),
                false => bytes[512..].copy_from_slice(&image[512..]),
            });
        }
        self.owed = true;
    }

    fn blink(&mut self, unit: u64, image: impl FnOnce(&mut [u8])) {
        let at = usize::try_from(unit * UNIT).unwrap();
        let mut bytes = self.media.borrow_mut();
        self.undo.push((unit, bytes[at..at + IO_UNIT].to_vec()));
        image(&mut bytes[at..at + IO_UNIT]);
    }

    fn settle(&mut self) {
        for (unit, was) in std::mem::take(&mut self.undo) {
            let at = usize::try_from(unit * UNIT).unwrap();
            self.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&was);
        }
        if std::mem::take(&mut self.owed) {
            self.land(false);
        }
    }

    fn behind(&mut self) {
        self.settle();
        match self.plant.map(|plant| plant.cause) {
            Some(Cause::LandWhole | Cause::LandBehind | Cause::LandHead | Cause::LandTail) => {
                self.land(false)
            }
            Some(Cause::LandTorn) => self.land(true),
            _ => {}
        }
    }

    fn observe(&mut self, control: &SimControl) {
        let capture = control.capture();
        self.overflow |= capture.overflow;
        self.rounds += 1;
        self.settle();
        if self.due.is_some_and(|due| due <= self.rounds) {
            self.land(false);
        }
        for event in &capture.events {
            let Captured::Submitted {
                token,
                operation,
                device,
                ..
            } = *event
            else {
                continue;
            };
            let unit = device.start() / UNIT;
            let units = (device.end() - device.start()).div_ceil(UNIT);
            if operation == Operation::Write {
                let behind = Some(Cause::LandBehind) == self.plant.map(|plant| plant.cause);
                if behind
                    && self
                        .plant
                        .is_some_and(|plant| plant.at == self.wrote.len() as u64)
                {
                    self.due = Some(self.rounds + 1);
                }
                self.wrote.push((unit, units));
                continue;
            }
            let number = self.count;
            self.count += 1;
            self.spans.push((unit, units));
            let Some(plant) = self.plant else {
                continue;
            };
            let set = in_set(plant.cause);
            if set && class_of(unit) == Class::Payload {
                continue;
            }
            if plant.cause == Cause::Inside && number < 64 && plant.at >> number & 1 == 1 {
                let last = unit + units - 1;
                self.blink(last, |bytes| {
                    bytes.iter_mut().for_each(|byte| *byte ^= 0x5a)
                });
                self.lied.push((last, None));
                self.applied += 1;
            }
            let here = number == plant.at && plant.cause.numbered();
            let nth = (unit..unit + units)
                .contains(&plant.at)
                .then_some(self.covered);
            self.covered += u64::from(nth.is_some() && !plant.cause.numbered());
            let bad = match plant.cause {
                Cause::Fail if here => Some(Bad::Failed),
                Cause::Reset if (plant.at..plant.at + 3).contains(&number) => Some(Bad::Failed),
                Cause::Short if here => Some(Bad::Short),
                Cause::Flip if here => Some(Bad::Lying),
                Cause::Stale if here => Some(Bad::Other(0)),
                Cause::Each(bad) if nth.is_some() => Some(bad),
                Cause::Second(bad) if nth.is_some_and(|nth| nth >= 1) => Some(bad),
                Cause::First(bad) if nth == Some(0) => Some(bad),
                Cause::Pair(bad, _) if nth == Some(0) => Some(bad),
                Cause::Pair(_, bad) if nth.is_some() => Some(bad),
                Cause::Set(bad) if number < 64 && plant.at >> number & 1 == 1 => Some(bad),
                Cause::Two(bad, _) if number == plant.at & 0xff => Some(bad),
                Cause::Two(_, bad) if number == plant.at >> 8 => Some(bad),
                Cause::Unlike if number < 64 && plant.at >> number & 1 == 1 => {
                    let told = self.lied.iter().any(|(earlier, _)| *earlier == unit);
                    Some(if told { Bad::Other(0) } else { Bad::Lying })
                }
                _ => None,
            };
            let fault = match (plant.cause, bad) {
                (Cause::ShortOf(moved), _) if here => Some(Fault::Short { units: moved }),
                (Cause::Partial(sectors), _) if here => Some(Fault::PartialReadFailure { sectors }),
                (_, Some(Bad::Other(_))) if set => Some(Bad::Other(beside(unit, units)).fault()),
                (_, Some(Bad::Other(_))) => Some(Bad::Other(apart(unit, units)).fault()),
                (_, Some(bad)) => Some(bad.fault()),
                _ => None,
            };
            if let Some(fault) = fault {
                match control.try_fault(token, fault) {
                    Ok(()) => {
                        self.applied += 1;
                        self.payload_fault |= class_of(unit) == Class::Payload;
                        for place in (0..units).filter(|_| set) {
                            match bad {
                                Some(Bad::Lying) => self.lied.push((unit + place, None)),
                                Some(Bad::Other(_)) => {
                                    let source = beside(unit, units) + place;
                                    self.lied.push((unit + place, Some(source)));
                                }
                                _ => {}
                            }
                        }
                    }
                    Err(_) => self.missed += 1,
                }
            }
            if here {
                match plant.cause {
                    Cause::LandWhole => self.land(false),
                    Cause::LandTorn => self.land(true),
                    Cause::LandHead => self.land_part(true),
                    Cause::LandTail => self.land_part(false),
                    Cause::Blink(place) => {
                        self.blink(unit + place.min(units - 1), |bytes| {
                            bytes.iter_mut().for_each(|byte| *byte ^= 0x5a)
                        });
                    }
                    Cause::BlinkOther(place) => {
                        let unit = unit + place.min(units - 1);
                        let from = usize::try_from(other(unit) * UNIT).unwrap();
                        let image = self.media.borrow()[from..from + IO_UNIT].to_vec();
                        self.blink(unit, |bytes| bytes.copy_from_slice(&image));
                    }
                    Cause::HealZero => self.change(unit, |bytes| bytes.fill(0)),
                    Cause::HealOther => {
                        self.change(unit, |bytes| {
                            bytes.iter_mut().for_each(|byte| *byte ^= 0x5a)
                        });
                    }
                    _ => {}
                }
            }
        }
        control.clear_capture();
    }
}

fn watched<R>(watch: &Rc<RefCell<Watch>>, run: impl FnOnce() -> R) -> R {
    let seen = Rc::clone(watch);
    ROUND_START.with(|observer| {
        *observer.borrow_mut() = Some(Box::new(move |_, control| {
            seen.borrow_mut().observe(control);
        }));
    });
    let _untap = Untap;
    run()
}

#[derive(Debug, Default, Clone, Copy)]
struct Extra {
    cover: Option<(u8, bool)>,
    more: u64,
    last: Option<One>,
    aim: Option<u8>,
}

#[derive(Debug, Default, Clone, Copy)]
struct Probe {
    refuses: Option<bool>,
    acked: bool,
}

struct Began {
    opened: Opened,
    probe: Probe,
    before: ShardRecord,
    after: ShardRecord,
    spans: Vec<(u64, u64)>,
    wrote: Vec<(u64, u64)>,
    applied: u64,
    payload_fault: bool,
    changes: Vec<(u64, Vec<u8>)>,
    kept: bool,
    rounds: u64,
    lied: Vec<(u64, Option<u64>)>,
}

impl Began {
    fn class(&self) -> String {
        match &self.opened {
            Opened::Live(ran) => format!("Live {:?}", ran.exit),
            Opened::Short(end) => {
                let exit = format!("{:?}", end.exit);
                let kind = exit.split([' ', '{', '(']).next().unwrap_or("").to_owned();
                format!("{kind} {:?} {} {}", end.outcome, end.verdict, end.fell)
            }
        }
    }

    fn fell(&self) -> Option<&str> {
        match &self.opened {
            Opened::Live(_) => None,
            Opened::Short(end) => Some(end.fell.as_str()),
        }
    }
}

fn serving<'w>(
    mut stage: Stage<'w>,
    link: &'w Link,
    identity: Identity,
    (held, choices): (&mut Held, &mut Choices),
    plan: Plan,
    (extra, watch, probe): (Extra, &Rc<RefCell<Watch>>, &Cell<Probe>),
) -> Ran {
    let mut duties = duties_of(&stage, plan, identity, link);
    let storage = stage.storage;
    let keys: Vec<u8> = (1..=plan.keys).chain([covered()]).collect();
    let (mut served, mut odd) = (Served::new(), Vec::new());
    let mut pending: Asked = None;
    let (checks_done, ended) = (Cell::new(false), Cell::new(false));
    let mut mutations = Mutations::new(held);
    mutations.target = extra.aim.map(|n| (n, body(n, 900)));
    let (mut entries, mut warm, mut log_end) = (Vec::new(), None, None);
    let (mut turn, mut serial) = (0_u64, 0_u64);
    let mut closing = extra.aim.map(|_| 0_u64);
    let mut covering: Filling<'w> = None;
    let covered_key = extra.cover.map_or(covered(), |cover| cover.0);
    let payload = body(covered_key, 1);
    let first = match extra.cover {
        Some((_, true)) => 0,
        Some((_, false)) => 2,
        None if extra.more > 0 || extra.last.is_some() => 4,
        None => 6,
    };
    let (mut step, mut mark, mut waited, mut owed_more) = (first, 0, 0_u64, extra.more);
    let mut probed = false;
    let (ending, _) = stage.serve_until(
        |rounds, _, stop| {
            let active = rounds.client.borrow().state() == SessionState::Active;
            if !checks_done.get() {
                if active && pending.is_none() && served.len() + odd.len() < keys.len() {
                    let n = keys[served.len() + odd.len()];
                    pending = Some((n, rounds.get(n), Vec::new()));
                }
                if let Some((n, id, bytes)) = pending.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    match got(outcome, bytes) {
                        Ok(bytes) => _ = served.insert(*n, bytes),
                        Err(other) => odd.push(format!("object {n}: the GET ended {other}")),
                    }
                    pending = None;
                    checks_done.set(served.len() + odd.len() == keys.len());
                }
            }
            if ended.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            tick_fills(storage, now);
            if let Some(status) = link.status.take() {
                entries.extend(status.entry);
            }
            warm.get_or_insert_with(|| owner.recovery_report());
            let log = storage.with_suffix(|log| (log.head(), log.durable(), log.idle()));
            log_end = log.as_ref().ok().map(|log| (log.0, log.1));
            let idle = log.map(|log| log.2).unwrap_or(false);
            if !checks_done.get() || ended.get() || exit.is_some() {
                return exit;
            }
            if !std::mem::replace(&mut probed, true) {
                watch.borrow_mut().behind();
                let refuses = Some(refused(owner, &object_key(covered())));
                probe.set(Probe {
                    refuses,
                    ..probe.get()
                });
            }
            turn += 1;
            let count = mutations.fills + mutations.removals;
            let pending = plan.one.is_some() && closing.is_none() && mutations.target.is_some();
            let mixed = turn <= plan.mutating_turns || pending;
            if !mixed {
                closing.get_or_insert(count);
            }
            let owed = plan.one.filter(|_| closing == Some(count));
            let over = turn > plan.mutating_turns + 400;
            if (mixed || owed.is_some()) && !over {
                serial += 1;
                let ledger = (&mut *held, &mut *choices);
                let plan = Plan {
                    one: owed.filter(|_| !mixed),
                    ..plan
                };
                mutations.step(owner, storage, ledger, serial, plan);
                return exit;
            }
            if step == 6 {
                ended.set(idle || over);
                return exit;
            }
            waited += 1;
            let patience = 8_000 + 100 * u64::from(KEYSPAN.with(Cell::get));
            assert!(
                waited < patience,
                "the covering tenure stays at step {step}: published {} mark {mark} idle {idle} log {log_end:?}",
                published(&duties)
            );
            match step {
                0 => match fill(owner, storage, &mut covering, (covered_key, &payload)) {
                    None if covering.is_none() => panic!("the covered fill was refused"),
                    None => {}
                    Some(Ok(())) => {
                        held.insert(covered_key, payload.clone());
                        mutations.ever.insert((covered_key, payload.clone()));
                        (mark, step) = (published(&duties), 1);
                    }
                    Some(Err(refusal)) => panic!("the covered fill ended {refusal:?}"),
                },
                1 if published(&duties) > mark && idle => step = 2,
                2 => {
                    let mut budget = WorkBudget::new(1 << 20);
                    owner
                        .invalidate_interval(&object_key(covered_key), interval(), 4, &mut budget)
                        .expect("a held INVALIDATE");
                    held.remove(&covered_key);
                    step = 3;
                }
                3 if (duties.acknowledged().iter())
                    .any(|entry| entry.0 == object_key(covered_key)) =>
                {
                    probe.set(Probe {
                        acked: true,
                        ..probe.get()
                    });
                    step = 4;
                }
                4 if idle => step = 5,
                5 if owed_more > 0 || mutations.target.is_some() => {
                    serial += 1;
                    let ledger = (&mut *held, &mut *choices);
                    let plan = Plan {
                        one: extra.last.filter(|_| owed_more <= 1),
                        ..plan
                    };
                    mutations.step(owner, storage, ledger, serial, plan);
                    let made = mutations.fills + mutations.removals - count;
                    owed_more = owed_more.saturating_sub(made);
                }
                5 => step = 6,
                _ => {}
            }
            exit
        },
    );
    Ran {
        exit: ending.exit,
        served,
        odd,
        fills: mutations.fills,
        removals: mutations.removals,
        refusals: mutations.refusals,
        ever: mutations.ever,
        publications: published(&duties),
        entries,
        warm,
        log: log_end,
        last: mutations.last,
    }
}

fn fork_of(world: &World) -> World {
    let registry = own_holds();
    {
        let from = world.registry.borrow();
        let mut to = registry.borrow_mut();
        to.entries = from.entries.clone();
        to.rtype = from.rtype;
    }
    World {
        volume: (copied_store(&world.volume.0), copied_media(&world.volume.1)),
        registry,
        held: world.held.clone(),
        choices: Choices::of(77),
    }
}

struct Scene {
    world: World,
    later: Later,
}

impl Scene {
    fn start(
        &mut self,
        identity: Identity,
        plan: Plan,
        plant: Option<Plant>,
        extra: Extra,
    ) -> Began {
        let watch = Rc::new(RefCell::new(Watch {
            plant,
            media: self.world.volume.1.clone(),
            later: Rc::clone(&self.later),
            count: 0,
            spans: Vec::new(),
            wrote: Vec::new(),
            applied: 0,
            payload_fault: false,
            missed: 0,
            changes: Vec::new(),
            landed: false,
            overflow: false,
            rounds: 0,
            due: None,
            covered: 0,
            undo: Vec::new(),
            owed: false,
            lied: Vec::new(),
        }));
        let plan = Plan {
            keys: KEYSPAN.with(Cell::get),
            ..plan
        };
        let before = shard_record(&self.world.volume.0);
        let image = self.world.volume.1.borrow().clone();
        let link: &'static Link = Box::leak(Box::default());
        let volume = (self.world.volume.0.clone(), self.world.volume.1.clone());
        let (registry, store) = (self.world.registry.clone(), self.world.volume.0.clone());
        let ledger = (&mut self.world.held, &mut self.world.choices);
        let probe = Cell::new(Probe::default());
        let extra = (extra, &watch, &probe);
        let opened = watched(&watch, || {
            inline(|| {
                staged_unsettled_as(identity, (volume, registry), link, |staged| match staged {
                    Ok(stage) => {
                        let ran = serving(stage, link, identity, ledger, plan, extra);
                        Opened::Live(Box::new(ran))
                    }
                    Err(shorted) => Opened::Short(Box::new(short(shorted, link, &store))),
                })
            })
        });
        let mut watch = watch.borrow_mut();
        watch.behind();
        assert!(!watch.overflow, "the capture held every command");
        assert_eq!(watch.missed, 0, "the device took each planted fault");
        let changed: Vec<u64> = watch.changes.iter().map(|(unit, _)| *unit).collect();
        let now = self.world.volume.1.borrow();
        let kept = (image.chunks(IO_UNIT).zip(now.chunks(IO_UNIT)).enumerate())
            .all(|(unit, (was, is))| was == is || changed.contains(&(unit as u64)));
        drop(now);
        Began {
            opened,
            probe: probe.get(),
            before,
            after: shard_record(&self.world.volume.0),
            spans: watch.spans.clone(),
            wrote: watch.wrote.clone(),
            applied: watch.applied,
            payload_fault: watch.payload_fault,
            changes: watch.changes.clone(),
            kept,
            rounds: watch.rounds,
            lied: watch.lied.clone(),
        }
    }

    fn refused(&mut self, identity: Identity) -> (String, bool) {
        let foreign = registrant(b_pair(), 3, false);
        self.world.registry.borrow_mut().entries.push(foreign);
        let before = shard_record(&self.world.volume.0);
        let image = self.world.volume.1.borrow().clone();
        let (disk, control) = host_over(&self.world.registry, &self.world.volume.1, identity.pair);
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let store = self.world.volume.0.clone();
        let class = inline(|| {
            let serving = Box::new(Ticking::default());
            match restarted_as(identity, &store, (disk, &arena, &clock), serving) {
                Recovery::Ended(ended) => {
                    let exit = format!("{:?}", ended.exit);
                    exit.split(['(', ' ', '{']).next().unwrap_or("").to_owned()
                }
                Recovery::Tenure(_) => "Tenure".to_owned(),
                Recovery::Waits => "Waits".to_owned(),
            }
        });
        let _ = self.world.registry.borrow_mut().entries.pop();
        let after = shard_record(&self.world.volume.0);
        let commands = (control.capture().events.iter())
            .filter(|event| matches!(event, Captured::Submitted { .. }))
            .count();
        let quiet = commands == 0 && image == *self.world.volume.1.borrow() && after == before;
        (class, quiet)
    }
}

const COVER: Plan = Plan::of(3_000, 6);

const TAIL: u64 = 2;

const SERVE: Plan = Plan::of(3_000, 6);

struct Ground {
    world: World,
    ever: Ever,
    later: Later,
    later_key: u8,
    later_value: Option<Vec<u8>>,
    reads: u64,
    spans: Vec<(u64, u64)>,
}

fn covered_tenure(first: (&World, &Ever), (more, last): (u64, Option<One>)) -> (World, Ever) {
    let mut scene = Scene {
        world: fork_of(first.0),
        later: Rc::default(),
    };
    let extra = Extra {
        cover: (!bare()).then(|| (covered(), true)),
        more,
        last,
        aim: None,
    };
    let tenure = scene.start(first_host(), COVER, None, extra);
    let Opened::Live(ran) = &tenure.opened else {
        panic!("the covering tenure ended {}", tenure.class());
    };
    assert_eq!(ran.exit, Exit::Stopped);
    assert!(
        bare() || tenure.probe.acked,
        "the INVALIDATE is acknowledged"
    );
    assert!(ran.odd.is_empty(), "{:?}", ran.odd);
    let (head, durable) = ran.log.expect("the covering tenure's log");
    assert_eq!(
        head, durable,
        "the covering tenure stopped with its log idle"
    );
    let mut ever = first.1.clone();
    ever.extend(ran.ever.iter().cloned());
    (scene.world, ever)
}

const GROW: Plan = Plan {
    keys: 48,
    fill_to: 46,
    ..Plan::of(3_000, 150)
};

fn grown(seed: u64) -> (World, Ever) {
    let mut world = World::seeded(seed);
    let mut ever = Ever::new();
    for _ in 0..8 {
        let built = world.incarnate(first_host(), GROW, None);
        let ran = built.ran();
        assert_eq!(ran.exit, Exit::Stopped);
        ever.extend(ran.ever.iter().cloned());
        let (head, durable) = ran.log.expect("the building tenure's log");
        let roomy = (built.after.checkpoint).is_some_and(|named| named.units >= 3);
        if roomy && head == durable {
            return (world, ever);
        }
    }
    panic!("no building tenure of seed {seed} left a slot of two data units");
}

fn ground(seed: u64, kind: One) -> Option<Ground> {
    ground_behind(seed, kind, TAIL)
}

fn ground_behind(seed: u64, kind: One, tail: u64) -> Option<Ground> {
    let first = match (
        SEALED.with(Cell::get),
        KEYSPAN.with(Cell::get) == *KEYS.end(),
    ) {
        (true, _) => sealed_first(seed),
        (false, true) => {
            let first = base(seed);
            (first.world, first.ever)
        }
        (false, false) => grown(seed),
    };
    let first = (&first.0, &first.1);
    let (world, mut ever) = covered_tenure(first, (tail, None));
    let (again, _) = covered_tenure(first, (tail, None));
    assert!(
        *world.volume.1.borrow() == *again.volume.1.borrow(),
        "seed {seed}: the covering tenure writes the same bytes at each run"
    );
    let (longer, more) = covered_tenure(first, (tail + 1, Some(kind)));
    ever.extend(more);
    let later_key = (1..=covered()).find(|n| world.held.get(n) != longer.held.get(n));
    let later_key = later_key?;
    let later: Vec<(u64, Vec<u8>)> = {
        let (short, long) = (world.volume.1.borrow(), longer.volume.1.borrow());
        (short.chunks(IO_UNIT).zip(long.chunks(IO_UNIT)).enumerate())
            .filter(|(_, (was, is))| was != is)
            .map(|(unit, (_, is))| (unit as u64, is.to_vec()))
            .collect()
    };
    assert!(
        later
            .iter()
            .any(|(unit, _)| class_of(*unit) == Class::Journal),
        "seed {seed}: the longer tenure wrote a later journal block"
    );
    let later: Later = Rc::new(later);
    let mut control = Scene {
        world: fork_of(&world),
        later: Rc::clone(&later),
    };
    let clean = control.start(first_host(), VERIFY, None, Extra::default());
    let Opened::Live(ran) = &clean.opened else {
        panic!("seed {seed}: the control ended {}", clean.class());
    };
    assert_eq!(
        tally(ran, &world.held, &ever),
        whole(&world.held),
        "seed {seed}"
    );
    assert_eq!(ran.served.get(&covered()), Some(&None), "seed {seed}");
    assert_eq!(clean.probe.refuses, Some(!bare()), "seed {seed}");
    let load = |span: &&(u64, u64)| class_of(span.0) != Class::Payload;
    let reads = clean.spans.iter().take_while(load).count() as u64;
    assert!(
        clean
            .spans
            .iter()
            .skip(reads as usize)
            .all(|span| !load(&span)),
        "seed {seed}: the load's reads stand ahead of every payload read"
    );
    Some(Ground {
        world,
        ever,
        later,
        later_key,
        later_value: longer.held.get(&later_key).cloned(),
        reads,
        spans: clean.spans.clone(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Start(Option<Plant>),
    One(Option<Plant>, One),
    Aim(Option<Plant>, Act),
    Refused,
    TakeOver,
}

impl Step {
    fn plant(&self) -> Option<Plant> {
        match self {
            Self::Start(plant) | Self::One(plant, _) | Self::Aim(plant, _) => *plant,
            Self::Refused | Self::TakeOver => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Put,
    Remove,
    Cover,
}

#[derive(Debug, Clone)]
struct Stayed {
    plant: Plant,
    group: &'static str,
    hosts: usize,
    attempts: (u64, u64),
    rounds: Vec<u64>,
    classes: Vec<String>,
    entries: Vec<String>,
}

thread_local! {
    static STAYED: RefCell<Vec<Stayed>> = const { RefCell::new(Vec::new()) };
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Counts {
    series: u64,
    starts: u64,
    live: u64,
    held: u64,
    dropped: u64,
    refused: u64,
    references: u64,
    less: u64,
    regress: u64,
    drop_wrote: u64,
    replayed: u64,
    rootless: u64,
    failed_gets: u64,
    alike: u64,
}

impl Counts {
    fn add(&mut self, other: &Counts) {
        self.series += other.series;
        self.starts += other.starts;
        self.live += other.live;
        self.held += other.held;
        self.dropped += other.dropped;
        self.refused += other.refused;
        self.references += other.references;
        self.less += other.less;
        self.regress += other.regress;
        self.drop_wrote += other.drop_wrote;
        self.replayed += other.replayed;
        self.rootless += other.rootless;
        self.failed_gets += other.failed_gets;
        self.alike += other.alike;
    }
}

fn runbook(name: &str) -> String {
    let path = format!(
        "{}/../../docs/runbooks/failover/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

thread_local! {
    static BOOKS: (String, String) = (runbook("RB-route-recovery.md"), runbook("RB-blocker.md"));
}

fn leads(end: &ShortEnd) -> Result<(), String> {
    let entry = end.entries.last().ok_or("the held start sealed no entry")?;
    if entry.ended != Some(Ended::Held) {
        return Err(format!("the entry reads ended {:?}", entry.ended));
    }
    let metadata = format!("{:?}", entry.metadata);
    if !metadata.contains("Unloadable") {
        return Err(format!("the entry reads metadata {metadata}"));
    }
    let refusal = format!("{:?}", entry.load_refusal);
    let label = match refusal.as_str() {
        "Some(Unreadable)" => "unreadable",
        "Some(StaleWrite)" => "stale-write",
        other => return Err(format!("the entry reads load refusal {other}")),
    };
    let fired = firing(&end.entries);
    if !fired.contains(&("load-refused", 1)) {
        return Err(format!("the row load-refused does not fire: {fired:?}"));
    }
    BOOKS.with(|(recovery, blocker)| {
        let row = "| `load-refused` | ticket |";
        let hold = format!("`entries.metadata` `unloadable` and `entries.load_refusal` `{label}`");
        let step = "### Step K1: Read the hold and escalate";
        if !recovery.contains(row) {
            return Err("RB-route-recovery holds no row load-refused".to_owned());
        }
        if label == "unreadable" && !(blocker.contains(&hold) && blocker.contains(step)) {
            return Err(format!("RB-blocker holds no row for {label} or no step K1"));
        }
        if label == "stale-write" && !recovery.contains("`stale-write`") {
            return Err("RB-route-recovery names no stale-write".to_owned());
        }
        Ok(())
    })
}

fn reference(
    world: World,
    later: &Later,
    identity: Identity,
    ever: &Ever,
) -> (Option<Served>, String, Tally) {
    let ledger = world.held.clone();
    let mut scene = Scene {
        world,
        later: Rc::clone(later),
    };
    let began = scene.start(identity, VERIFY, None, Extra::default());
    match &began.opened {
        Opened::Live(ran) => (
            Some(ran.served.clone()),
            began.class(),
            tally(ran, &ledger, ever),
        ),
        Opened::Short(_) => (None, began.class(), Tally::default()),
    }
}

fn tell(
    ground: &Ground,
    steps: &[Step],
    (stays, deep, strict): (bool, bool, bool),
    counts: &mut Counts,
) -> Vec<String> {
    let mut breaks = Vec::new();
    let mut scene = Scene {
        world: fork_of(&ground.world),
        later: Rc::clone(&ground.later),
    };
    let mut ever = ground.ever.clone();
    let mut allowed: BTreeSet<u8> = BTreeSet::new();
    let mut covered = vec![covered()];
    let mut taken = false;
    let mut damaged = false;
    let mut identity = first_host();
    let changing = |step: &Step| {
        (step.plant()).is_some_and(|plant| plant.cause.changes() || plant.cause.lies_alike())
    };
    let mut transient = !steps.iter().any(changing);
    let last = steps.iter().rposition(|step| step.plant().is_some());
    let (mut clean, mut served_behind) = (0, false);
    let mut classes: Vec<String> = Vec::new();
    let (mut rounds, mut sealed) = (Vec::new(), Vec::new());
    let mut trace: Vec<String> = Vec::new();
    let attempts = u64::from(shard_record(&scene.world.volume.0).attempts);
    counts.series += 1;
    for (at, step) in steps.iter().enumerate() {
        let mut extra = Extra::default();
        let (plant, plan) = match step {
            Step::TakeOver => {
                scene.world.take_over();
                identity = Identity::standby();
                continue;
            }
            Step::Refused => {
                let (class, quiet) = scene.refused(identity);
                counts.starts += 1;
                counts.refused += 1;
                trace.push(format!("refused {class} quiet {quiet}"));
                if class != "Retire" || !quiet {
                    breaks.push(format!(
                        "start {at}: P3: the refused start ended {class} and left the record, the medium and the device's commands alone: {quiet}"
                    ));
                }
                continue;
            }
            Step::Start(plant) => (*plant, SERVE),
            Step::Aim(plant, act) => {
                let has = scene.world.held.contains_key(&ground.later_key);
                let one = match (act, has) {
                    (Act::Put, true) => Some(One::Replace),
                    (Act::Put, false) => Some(One::Fill),
                    (Act::Remove, true) => Some(One::Remove),
                    (Act::Remove, false) | (Act::Cover, _) => None,
                };
                extra.aim = one.map(|_| ground.later_key);
                if *act == Act::Cover {
                    extra.cover = Some((ground.later_key, false));
                }
                (*plant, Plan { one, ..VERIFY })
            }
            Step::One(plant, one) => (
                *plant,
                Plan {
                    one: Some(*one),
                    ..VERIFY
                },
            ),
        };
        let set = plant.is_some_and(|plant| in_set(plant.cause));
        let pre = plant
            .filter(|plant| ((plant.cause.changes() || plant.cause.lies_alike()) && !strict) || set)
            .map(|_| fork_of(&scene.world));
        let lying = plant.filter(|plant| plant.cause.lies_alike() && pre.is_some());
        let ledger = scene.world.held.clone();
        let began = scene.start(identity, plan, plant, extra);
        let mut lie: Vec<(u64, Vec<u8>)> = Vec::new();
        if let (Some(plant), Some(pre)) = (lying, &pre) {
            let bytes = pre.volume.1.borrow();
            let image = |unit: u64| {
                let from = usize::try_from(unit * UNIT).unwrap();
                bytes[from..from + IO_UNIT].to_vec()
            };
            let hit = |span: &&(u64, u64)| (span.0..span.0 + span.1).contains(&plant.at);
            for &(first, units) in began.spans.iter().filter(hit) {
                for unit in (first..first + units).filter(|unit| class_of(*unit) != Class::Payload)
                {
                    let shown = match plant.cause {
                        Cause::Each(Bad::Other(_)) => image(apart(first, units) + unit - first),
                        _ => image(unit).iter().map(|byte| byte ^ 0x5a).collect(),
                    };
                    if !lie.iter().any(|(told, _)| *told == unit) {
                        lie.push((unit, shown));
                    }
                }
            }
        }
        if let (true, Some(pre)) = (set, &pre) {
            let bytes = pre.volume.1.borrow();
            let image = |unit: u64| {
                let from = usize::try_from(unit * UNIT).unwrap();
                bytes[from..from + IO_UNIT].to_vec()
            };
            for (nth, told) in began.lied.iter().enumerate() {
                let (unit, source) = *told;
                let twice = began.lied[..nth].contains(told);
                if twice && !lie.iter().any(|(earlier, _)| *earlier == unit) {
                    let shown = match source {
                        Some(source) => image(source),
                        None => image(unit).iter().map(|byte| byte ^ 0x5a).collect(),
                    };
                    lie.push((unit, shown));
                }
            }
        }
        let alike = set && !lie.is_empty();
        counts.alike += u64::from(alike);
        transient &= !alike;
        let pre = pre.filter(|_| !set || alike);
        counts.starts += 1;
        classes.push(began.class());
        let root =
            |span: &(u64, u64)| (span.0..span.0 + span.1).any(|unit| class_of(unit) == Class::Root);
        if began.before.checkpoint.is_some() && began.wrote.iter().any(root) {
            breaks.push(format!(
                "start {at}: P6: a start under a record that names a checkpoint wrote a root slot: {:?}",
                began.wrote
            ));
        }
        rounds.push(began.rounds);
        if let Opened::Live(ran) = &began.opened {
            let served = tally(ran, &ledger, &ever);
            let wrote = &began.wrote;
            let suffixes = began.after.ancestry;
            trace.push(format!(
                "{} {served:?} wrote {wrote:?} suffixes {:?}",
                began.class(),
                suffixes.as_slice()
            ));
        } else {
            trace.push(began.class());
        }
        if let Opened::Short(end) = &began.opened {
            sealed.push(format!("{:#?}", end.entries.last()));
        }
        let heals =
            plant.is_some_and(|plant| matches!(plant.cause, Cause::HealZero | Cause::HealOther));
        damaged |=
            heals && (began.changes.iter()).any(|(unit, _)| class_of(*unit) == Class::Payload);
        let mut refs = Vec::new();
        if let Some(pre) = pre {
            let post = fork_of(&pre);
            for (unit, image) in began.changes.iter().chain(&lie) {
                let from = usize::try_from(unit * UNIT).unwrap();
                post.volume.1.borrow_mut()[from..from + IO_UNIT].copy_from_slice(image);
            }
            for world in [pre, post] {
                let seen = reference(world, &ground.later, identity, &ever);
                counts.references += 1;
                allowed.extend(seen.2.back.iter().chain(&seen.2.stale).copied());
                refs.push(seen);
            }
        }
        match &began.opened {
            Opened::Live(ran) => {
                counts.live += 1;
                let served = tally(ran, &ledger, &ever);
                let failed_get = (began.payload_fault || damaged) && served.odd > 0;
                counts.failed_gets += u64::from(failed_get);
                if (served.odd > 0 && !failed_get) || !served.wrong.is_empty() {
                    breaks.push(format!("start {at}: P1: {served:?} {:?}", ran.odd));
                }
                let uncovered = covered.iter().find(|n| match ran.served.get(n) {
                    Some(None) => false,
                    Some(Some(_)) => true,
                    None => !failed_get,
                });
                if uncovered.is_some() || began.probe.refuses != Some(!bare()) {
                    breaks.push(format!(
                        "start {at}: P2: the start serves the covered object {uncovered:?}, and the first one's version is refused {:?}",
                        began.probe.refuses
                    ));
                }
                if extra.cover.is_some() && !began.probe.acked {
                    breaks.push(format!(
                        "start {at}: the tenure's INVALIDATE was not acknowledged"
                    ));
                }
                let unanswered = (ledger.keys().filter(|n| !ran.served.contains_key(n))).count();
                let all = Tally {
                    hits: (ledger.len() - unanswered) as u64,
                    odd: served.odd,
                    ..Tally::default()
                };
                if transient && served != all {
                    breaks.push(format!(
                        "start {at}: P1: behind faults that change no byte the start serves {served:?}"
                    ));
                }
                let regress: Vec<u8> = (served.back.iter().chain(&served.stale).copied()).collect();
                let landed = ran.served.get(&ground.later_key) == Some(&ground.later_value);
                let benign = |n: &u8| match strict {
                    true => *n == ground.later_key && landed && !taken,
                    false => allowed.contains(n),
                };
                let replayed = strict && taken && landed && regress == [ground.later_key];
                counts.replayed += u64::from(replayed);
                if !transient && !replayed && !regress.iter().all(benign) {
                    breaks.push(format!(
                        "start {at}: P1: {served:?} where the clean loads allow {allowed:?}"
                    ));
                }
                counts.regress += u64::from(!regress.is_empty());
                counts.less += u64::from(!served.lost.is_empty());
                let clean_serves = |n: &u8, got: &Option<Vec<u8>>| {
                    refs.iter().any(|seen| {
                        seen.0
                            .as_ref()
                            .is_some_and(|served| served.get(n) == Some(got))
                    })
                };
                if let Some((n, _)) = (ran.served.iter())
                    .find(|(n, got)| !refs.is_empty() && got.is_some() && !clean_serves(n, got))
                {
                    breaks.push(format!(
                        "start {at}: P1: the start serves object {n}, which no clean load of the medium serves: {:?}",
                        refs.iter().map(|seen| seen.1.as_str()).collect::<Vec<_>>()
                    ));
                }
                ever.extend(ran.ever.iter().cloned());
            }
            Opened::Short(end) if end.fell == "Held(Cause)" || end.fell == "Kept" => {
                let rootless = end.fell == "Kept";
                counts.held += u64::from(!rootless);
                counts.rootless += u64::from(rootless);
                let expected = ShardRecord {
                    attempts: began.after.attempts,
                    binding: began.after.binding,
                    pages: began.after.pages,
                    ..began.before
                };
                let bumped = began.after.attempts == began.before.attempts + 1;
                let record = began.after == expected && (bumped || rootless);
                if !record || !began.wrote.is_empty() || !began.kept {
                    breaks.push(format!(
                        "start {at}: P3: the held start left record {:?} from {:?}, writes {:?}, medium kept {}",
                        began.after, began.before, began.wrote, began.kept
                    ));
                }
                let named = (deep && !rootless).then_some(end);
                if let Some(why) = named.and_then(|end| leads(end).err()) {
                    breaks.push(format!("start {at}: P5: {why}"));
                }
            }
            Opened::Short(end) if end.fell == "Dropped" => {
                counts.dropped += 1;
                counts.drop_wrote += u64::from(!began.wrote.is_empty() || !began.kept);
                let clean_drops = refs.iter().any(|seen| seen.1.ends_with("Dropped"));
                if transient || (!refs.is_empty() && !clean_drops) {
                    breaks.push(format!(
                        "start {at}: P1: the start drops a checkpoint that a clean load keeps: {:?}",
                        refs.iter().map(|seen| seen.1.as_str()).collect::<Vec<_>>()
                    ));
                }
            }
            Opened::Short(_) => breaks.push(format!("start {at}: ended {}", began.class())),
        }
        let touched = scene.world.held.get(&ground.later_key) != ledger.get(&ground.later_key);
        taken |= touched || (extra.cover.is_some() && began.probe.acked);
        if extra.cover.is_some() && began.probe.acked {
            covered.push(ground.later_key);
        }
        if !stays && last.is_some_and(|last| at > last) && !served_behind {
            clean += 1;
            served_behind = matches!(began.opened, Opened::Live(_));
            if clean == 2 && !served_behind {
                breaks.push(format!(
                    "start {at}: P4: no start serves within two behind the last plant: {classes:?}"
                ));
            }
        }
    }
    let moved = |pair: &[String]| pair[0].ends_with("Held(Cause)") && pair[0] != pair[1];
    if stays && classes.windows(2).any(moved) {
        breaks.push(format!(
            "P5: a start behind a held one ends in another class: {classes:?}"
        ));
    }
    if std::env::var_os("READTIME_TRACE").is_some() {
        let len = crate::storage::volume_fixture::MAINTENANCE_LEN.with(Cell::get) / IO_UNIT as u32;
        let keys = KEYSPAN.with(Cell::get);
        println!(
            "READTIME-TRACE reads={} keys={keys} {steps:?} => {trace:?}",
            len.max(1)
        );
    }
    if let Some(plant) = steps.first().and_then(Step::plant).filter(|_| stays) {
        let stayed = Stayed {
            plant,
            group: match plant.cause {
                Cause::Each(_) => "each read of the unit",
                Cause::Second(_) => "each second issue alone",
                Cause::First(_) => "the first read alone",
                _ => "by number",
            },
            hosts: 1 + usize::from(steps.contains(&Step::TakeOver)),
            attempts: (
                attempts,
                u64::from(shard_record(&scene.world.volume.0).attempts),
            ),
            rounds,
            classes,
            entries: sealed,
        };
        STAYED.with(|all| all.borrow_mut().push(stayed));
    }
    breaks
}

fn plants(ground: &Ground, causes: &[Cause]) -> Vec<Plant> {
    let numbers = |cause: Cause| 0..ground.reads + u64::from(cause.lands());
    (causes.iter())
        .flat_map(|cause| numbers(*cause).map(|at| Plant { cause: *cause, at }))
        .collect()
}

fn lasting(ground: &Ground) -> Vec<Plant> {
    let units: BTreeSet<u64> = (ground.spans.iter().take(ground.reads as usize))
        .map(|span| span.0)
        .collect();
    let mut all = Vec::new();
    for unit in units {
        for bad in [Bad::Failed, Bad::Short, Bad::Lying, Bad::Other(other(unit))] {
            for cause in [Cause::Each(bad), Cause::Second(bad), Cause::First(bad)] {
                all.push(Plant { cause, at: unit });
            }
        }
    }
    all
}

const SEEDS_HELD: [u64; 2] = [1, 2];

const KINDS: [One; 3] = [One::Fill, One::Replace, One::Remove];

fn swept(
    family: &str,
    flags: (bool, bool, bool),
    series: impl Fn(&Ground) -> Vec<Vec<Step>>,
) -> (Counts, Vec<String>) {
    swept_behind(family, flags, TAIL, series)
}

fn swept_behind(
    family: &str,
    flags: (bool, bool, bool),
    tail: u64,
    series: impl Fn(&Ground) -> Vec<Vec<Step>>,
) -> (Counts, Vec<String>) {
    let (mut total, mut broken) = (Counts::default(), Vec::new());
    for (seed, kind) in SEEDS_HELD
        .into_iter()
        .flat_map(|seed| KINDS.map(|kind| (seed, kind)))
    {
        let Some(ground) = ground_behind(seed, kind, tail) else {
            println!(
                "READTIME-SKIP {family} {kind:?} seed={seed}: the longer tenure leaves the ledger as it stood"
            );
            continue;
        };
        let family = &format!("{family} {kind:?}");
        let mut counts = Counts::default();
        let mut breaks = 0;
        for steps in series(&ground) {
            for what in tell(&ground, &steps, flags, &mut counts) {
                breaks += 1;
                broken.push(format!("{family} seed {seed} {steps:?} :: {what}"));
            }
        }
        println!(
            "READTIME {family} seed={seed} reads={} breaks={breaks} {counts:?}",
            ground.reads
        );
        total.add(&counts);
    }
    let mut properties: BTreeMap<&str, u64> = BTreeMap::new();
    for what in &broken {
        let named = ["P1", "P2", "P3", "P4", "P5", "P6"]
            .into_iter()
            .find(|name| {
                what.contains(&format!(": {name}: ")) || what.contains(&format!(":: {name}: "))
            });
        *properties.entry(named.unwrap_or("other")).or_default() += 1;
    }
    println!("READTIME-PROPERTIES {family} {properties:?}");
    broken.sort_by_key(String::len);
    for what in broken.iter().take(12) {
        println!("READTIME-BREAK {what}");
    }
    (total, broken)
}

fn planted(plant: Plant) -> Step {
    Step::Start(Some(plant))
}

const CLEAN: Step = Step::Start(None);

#[test]
fn the_ground_states_its_reads_and_the_earlier_session_s_later_writes() {
    for (seed, kind) in SEEDS_HELD
        .into_iter()
        .flat_map(|seed| KINDS.map(|kind| (seed, kind)))
    {
        let Some(ground) = ground(seed, kind) else {
            continue;
        };
        let reads: Vec<(u64, u64, Class)> = (ground.spans.iter())
            .take(ground.reads as usize)
            .map(|(unit, units)| (*unit, *units, class_of(*unit)))
            .collect();
        let later: Vec<(u64, Class)> = (ground.later.iter())
            .map(|(unit, _)| (*unit, class_of(*unit)))
            .collect();
        let record = shard_record(&ground.world.volume.0);
        println!(
            "READTIME-GROUND seed={seed} later={kind:?} reads={} {reads:?} later={later:?} later_key={} ledger={:?} suffixes={:?} checkpoint={:?}",
            ground.reads,
            ground.later_key,
            ground.world.held.keys().collect::<Vec<_>>(),
            record.ancestry.as_slice(),
            record.checkpoint
        );
        assert!(ground.reads >= 6, "seed {seed}");
    }
}

#[test]
fn one_planted_start_and_three_clean_ones_keep_the_five() {
    let (counts, broken) = swept("F1", (false, true, false), |ground| {
        (plants(ground, &CAUSES).into_iter())
            .map(|plant| vec![planted(plant), CLEAN, CLEAN, CLEAN])
            .collect()
    });
    assert!(counts.live > 0 && counts.held > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

#[test]
fn a_takeover_behind_one_planted_start_keeps_the_five() {
    let (counts, broken) = swept("F5", (false, true, false), |ground| {
        (plants(ground, &CAUSES).into_iter())
            .map(|plant| vec![planted(plant), Step::TakeOver, CLEAN, CLEAN, CLEAN])
            .collect()
    });
    assert!(counts.live > 0 && counts.held > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

#[test]
fn a_refused_start_beside_a_planted_one_keeps_the_five() {
    let (counts, broken) = swept("F4", (false, true, false), |ground| {
        (plants(ground, &CAUSES).into_iter())
            .flat_map(|plant| {
                [
                    vec![planted(plant), Step::Refused, CLEAN, CLEAN],
                    vec![Step::Refused, planted(plant), CLEAN, CLEAN],
                    vec![planted(plant), Step::Refused, Step::TakeOver, CLEAN, CLEAN],
                ]
            })
            .collect()
    });
    assert!(counts.refused > 0 && counts.live > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

#[test]
fn an_invalidate_in_the_last_written_block_keeps_its_object_unserved_behind_each_plant() {
    let (counts, broken) = swept_behind("F7", (false, true, false), 0, |ground| {
        let once = (plants(ground, &CAUSES).into_iter())
            .map(|plant| vec![planted(plant), CLEAN, CLEAN, CLEAN]);
        let stays = (lasting(ground).into_iter()).map(|plant| vec![planted(plant); 3]);
        once.chain(stays).collect()
    });
    assert!(counts.live > 0 && counts.held > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}
#[test]
fn a_plant_that_stays_ends_each_of_four_starts_in_one_class_on_both_hosts() {
    let (counts, broken) = swept("F3", (true, true, false), |ground| {
        (lasting(ground).into_iter())
            .flat_map(|plant| {
                let start = planted(plant);
                [
                    vec![start; 4],
                    vec![start, start, Step::TakeOver, start, start],
                ]
            })
            .collect()
    });
    let stayed = STAYED.with(|all| std::mem::take(&mut *all.borrow_mut()));
    for second in [
        "each read of the unit",
        "each second issue alone",
        "the first read alone",
    ] {
        let group: Vec<&Stayed> = stayed.iter().filter(|one| one.group == second).collect();
        let mut classes: BTreeMap<String, u64> = BTreeMap::new();
        let mut fields: BTreeMap<String, u64> = BTreeMap::new();
        let mut attempts: BTreeMap<u64, u64> = BTreeMap::new();
        let mut rounds: BTreeSet<u64> = BTreeSet::new();
        for one in &group {
            *classes.entry(one.classes.join(" | ")).or_default() += 1;
            *attempts.entry(one.attempts.1 - one.attempts.0).or_default() += 1;
            let held = |at: &usize| one.classes[*at].ends_with("Held(Cause)");
            rounds.extend((0..one.rounds.len()).filter(held).map(|at| one.rounds[at]));
            if let (Some(first), Some(fourth)) = (one.entries.first(), one.entries.get(3)) {
                let (was, is): (Vec<&str>, Vec<&str>) =
                    (first.lines().collect(), fourth.lines().collect());
                for at in (0..was.len().min(is.len())).filter(|at| was[*at] != is[*at]) {
                    let field = (0..at).rev().map(|above| was[above].trim());
                    let field = field.take(2).collect::<Vec<_>>().join(" < ");
                    let moved = format!("{field} : {} -> {}", was[at].trim(), is[at].trim());
                    *fields.entry(moved).or_default() += 1;
                }
            }
        }
        println!(
            "READTIME-STAYS group=<{second}> series={} attempts={attempts:?} rounds={:?}..{:?}",
            group.len(),
            rounds.first(),
            rounds.last()
        );
        for (class, count) in &classes {
            println!("READTIME-STAYS group=<{second}> classes x{count}: {class}");
        }
        for (field, count) in &fields {
            println!("READTIME-STAYS group=<{second}> fourth-against-first x{count}: {field}");
        }
    }
    assert!(counts.held > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

#[test]
fn a_stale_block_that_lands_behind_a_write_of_the_next_tenure_costs_no_acknowledged_mutation() {
    let (counts, broken) = swept("F6", (false, false, true), |ground| {
        let mut all = Vec::new();
        for one in [One::Replace, One::Remove, One::Fill] {
            for at in 0..8 {
                let plant = Some(Plant {
                    cause: Cause::LandBehind,
                    at,
                });
                all.push(vec![Step::One(plant, one), CLEAN, CLEAN]);
                all.push(vec![Step::One(plant, one), Step::TakeOver, CLEAN, CLEAN]);
            }
        }
        for act in [Act::Put, Act::Remove, Act::Cover] {
            all.push(vec![Step::Aim(None, act), CLEAN, CLEAN]);
            for at in 0..8 {
                let plant = Some(Plant {
                    cause: Cause::LandBehind,
                    at,
                });
                all.push(vec![Step::Aim(plant, act), CLEAN, CLEAN]);
                all.push(vec![Step::Aim(plant, act), Step::TakeOver, CLEAN, CLEAN]);
            }
            for cause in [Cause::LandWhole, Cause::LandTorn] {
                for at in 0..=ground.reads {
                    let plant = Some(Plant { cause, at });
                    all.push(vec![Step::Aim(plant, act), CLEAN, CLEAN]);
                    all.push(vec![Step::Start(plant), Step::Aim(None, act), CLEAN, CLEAN]);
                }
            }
        }
        all
    });
    assert!(counts.live > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

const SHARDS: usize = 28;

fn two_planted_starts(shard: usize) {
    let family = format!("F2.{shard:02}");
    let (counts, broken) = swept(&family, (false, false, false), |ground| {
        let plants = plants(ground, &CAUSES);
        (plants.iter().enumerate())
            .filter(|(index, _)| index % SHARDS == shard)
            .flat_map(|(_, first)| {
                (plants.iter()).map(|second| vec![planted(*first), planted(*second), CLEAN, CLEAN])
            })
            .collect()
    });
    assert!(counts.series > 0, "{counts:?}");
    assert_eq!(broken, Vec::<String>::new());
}

macro_rules! shards {
    ($($name:ident: $shard:expr,)*) => {
        $(
            #[test]
            fn $name() {
                two_planted_starts($shard);
            }
        )*
    };
}

shards! {
    two_planted_starts_00: 0, two_planted_starts_01: 1, two_planted_starts_02: 2, two_planted_starts_03: 3,
    two_planted_starts_04: 4, two_planted_starts_05: 5, two_planted_starts_06: 6, two_planted_starts_07: 7,
    two_planted_starts_08: 8, two_planted_starts_09: 9, two_planted_starts_10: 10, two_planted_starts_11: 11,
    two_planted_starts_12: 12, two_planted_starts_13: 13, two_planted_starts_14: 14, two_planted_starts_15: 15,
    two_planted_starts_16: 16, two_planted_starts_17: 17, two_planted_starts_18: 18, two_planted_starts_19: 19,
    two_planted_starts_20: 20, two_planted_starts_21: 21, two_planted_starts_22: 22, two_planted_starts_23: 23,
    two_planted_starts_24: 24, two_planted_starts_25: 25, two_planted_starts_26: 26, two_planted_starts_27: 27,
}

thread_local! {
    static SEALED: Cell<bool> = const { Cell::new(false) };
}

const FRESH: Plan = Plan {
    fill_to: 8,
    ..Plan::of(3_000, 40)
};

fn sealed_first(seed: u64) -> (World, Ever) {
    use crate::host::serve::loop_tests::staged_fresh;
    let store = super::super::capture_tests::fresh_store();
    let link: &'static Link = Box::leak(Box::default());
    let mut held = Held::new();
    let mut choices = Choices::of(seed);
    let (ran, media, table) = inline(|| {
        staged_fresh(store.clone(), |stage| {
            let (media, registry) = (stage.media.clone(), stage.registry.clone());
            let ledger = (&mut held, &mut choices);
            let ran = live(stage, link, first_host(), ledger, FRESH);
            let table = (registry.borrow().entries.clone(), registry.borrow().rtype);
            (ran, media, table)
        })
    });
    assert_eq!(ran.exit, Exit::Stopped, "the fresh tenure");
    let (head, durable) = ran.log.expect("the fresh tenure's log");
    assert_eq!(head, durable, "the fresh tenure stopped with its log idle");
    assert!(
        shard_record(&store).checkpoint.is_some(),
        "the fresh tenure published a checkpoint"
    );
    let registry = own_holds();
    registry.borrow_mut().entries = table.0;
    registry.borrow_mut().rtype = table.1;
    let world = World {
        volume: (store, media),
        registry,
        held,
        choices,
    };
    (world, ran.ever)
}

fn first_host() -> Identity {
    match SEALED.with(Cell::get) {
        true => Identity {
            pair: crate::failover::fresh::tests::own(),
            local: crate::failover::fresh::tests::local_record,
            ..Identity::owner()
        },
        false => Identity::owner(),
    }
}

#[path = "duties_read_wide_tests.rs"]
mod wide;
