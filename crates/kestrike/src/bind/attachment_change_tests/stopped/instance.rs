use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::super::host::{INSTANCE_MARK, Kernel};
use super::*;

const PLACES: [&str; 3] = [X, Y, Z];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whose {
    Of(bool),
    Nobody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    whose: Whose,
    device: Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Call(Act),
    Detached(bool),
    Leave(usize),
    Arrive(usize, &'static str),
    Hand(usize, bool),
    Reboot([Option<&'static str>; 3]),
    CutBind(bool, usize),
    CutRelease(bool, usize),
    Swap(Act, Turn, usize),
}

type Held = Option<(&'static str, String, String)>;
type Named = Option<(Vec<(String, bool)>, bool)>;
type Key = (Vec<Held>, [Named; 2]);
type Instance = (usize, u64);

struct Live {
    host: Host,
    at: Vec<Option<&'static str>>,
    stands: BTreeMap<&'static str, Instance>,
    bound: [BTreeMap<String, Instance>; 2],
    boots: usize,
    next: u64,
}

#[derive(Clone)]
struct Graph {
    name: &'static str,
    sets: [Holds; 2],
    slots: Vec<Slot>,
    names: [bool; 2],
    one: bool,
    cuts: bool,
    swaps: bool,
    boots: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Unbound {
    whose: &'static str,
    driver: String,
    to: String,
    wrote: Vec<String>,
}

struct Edge {
    from: usize,
    to: usize,
    event: Event,
    line: String,
    unbound: Vec<Unbound>,
}

fn is_eni(device: Device) -> bool {
    matches!(device, Device::EniOf(_) | Device::Stranger(true))
}

fn netdev_of(device: Device) -> &'static str {
    match device {
        Device::EniOf(false) => ENI_NETDEV,
        Device::EniOf(true) => "ens7",
        _ => "ens8",
    }
}

fn eni_leaves(world: &World, device: Device, bdf: &str) {
    let host = &world.fixture.host;
    let on_vfio = world.driver(bdf).as_deref() == Some("vfio-pci");
    strip_eni(&world.fixture, netdev_of(device), bdf);
    if on_vfio {
        fs::remove_file(world.group_node(bdf)).unwrap();
        let group = format!("class/vfio/noiommu-{}", group_of(bdf));
        fs::remove_dir_all(host.sys.join(group)).unwrap();
    }
}

fn boot_ids() -> Vec<&'static str> {
    (0..64)
        .map(|n| leaked(format!("6f2a9a1c-0000-4000-8000-0000000001{n:02x}")))
        .collect()
}

impl Graph {
    fn owner_of(&self, slot: Slot, b: bool) -> bool {
        self.one && slot.whose != Whose::Nobody || slot.whose == Whose::Of(b)
    }

    fn arrive(live: &mut Live, slot: Slot, index: usize, at: &'static str, number: u64) {
        live.host.place(slot.device, at);
        let mark = live.host.world.fixture.host.pci(at).join(INSTANCE_MARK);
        fs::write(mark, format!("{number}\n")).unwrap();
        live.at[index] = Some(at);
        live.stands.insert(at, (live.boots, number));
    }

    fn booted(
        &self,
        boots: usize,
        records: [Option<Vec<u8>>; 2],
        at: [Option<&'static str>; 3],
    ) -> Live {
        let host = Walk {
            sets: self.sets,
            records,
            layout: vec![
                (Device::Root, Some(ROOT_AT)),
                (Device::Primary, Some(PRIMARY_AT)),
            ],
            replaced: false,
            boot: self.boots[boots],
        };
        let mut host = host.host();
        host.names = self.names;
        host.one = self.one;
        let mut live = Live {
            host,
            at: vec![None; self.slots.len()],
            stands: BTreeMap::new(),
            bound: Default::default(),
            boots,
            next: 1000,
        };
        let mode = std::env::var("WALK_NUMBERS").unwrap_or_default();
        let present = PLACES.map(|place| at.contains(&Some(place)));
        let boot = boots as u64 * 10_000;
        live.next = match mode.as_str() {
            "order" => 100 + present.iter().filter(|here| **here).count() as u64,
            "distinct" => boot + 1000,
            _ => 1000,
        };
        for (index, &slot) in self.slots.iter().enumerate() {
            if let Some(at) = at[index] {
                let place = PLACES.iter().position(|place| *place == at).unwrap();
                let number = match mode.as_str() {
                    "order" => 100 + present[..place].iter().filter(|here| **here).count() as u64,
                    "distinct" => boot + 100 + place as u64,
                    _ => 100 + place as u64,
                };
                Self::arrive(&mut live, slot, index, at, number);
            }
        }
        live
    }

    fn start(&self) -> Live {
        let mut at = [None; 3];
        for (index, slot) in self.slots.iter().enumerate() {
            if slot.whose != Whose::Nobody {
                at[index] = Some(PLACES[index]);
            }
        }
        self.booted(0, [None, None], at)
    }

    fn shown(live: &Live) -> BTreeMap<&'static str, (String, String)> {
        (live.stands.keys())
            .map(|&at| {
                let driver = live.host.world.driver(at);
                let stated = live.host.world.fixture.host.driver_override(at).flatten();
                let driver = driver.unwrap_or_else(|| "none".to_owned());
                (at, (driver, stated.unwrap_or_default()))
            })
            .collect()
    }

    fn recorded_at(record: &Mappings) -> Vec<String> {
        let disk = record.nvme.iter().map(|nvme| nvme.bdf.clone());
        disk.chain(record.eni.iter().map(|eni| eni.eni.bdf.clone()))
            .collect()
    }

    fn settle_bound(live: &mut Live, b: bool, before: Option<Vec<u8>>) {
        if std::env::var_os("WALK_DOWN").is_some() {
            as_format_4(&mappings_path(&live.host.world.dir(owner(b))));
        }
        let now = live.host.world.records()[usize::from(b)].clone();
        if now == before {
            return;
        }
        live.bound[usize::from(b)] = (live.host.record(b))
            .filter(|record| record.boot == live.host.boot)
            .map(|record| {
                (Self::recorded_at(&record).into_iter())
                    .filter_map(|at| Some((at.clone(), *live.stands.get(at.as_str())?)))
                    .collect()
            })
            .unwrap_or_default();
    }
}

impl Graph {
    fn whose(&self, live: &Live, at: &str, b: bool) -> &'static str {
        let index = live.at.iter().position(|held| *held == Some(at)).unwrap();
        let slot = self.slots[index];
        match slot.whose {
            Whose::Nobody => "nobody's",
            _ if self.owner_of(slot, b) => "his own, another instance",
            Whose::Of(_) => "the other owner's",
        }
    }

    fn unbound(
        &self,
        live: &Live,
        b: bool,
        releases: bool,
        bound: &BTreeMap<String, Instance>,
        stood: &BTreeMap<&'static str, (String, String)>,
        writes: &[(String, String)],
    ) -> Vec<Unbound> {
        let now = Self::shown(live);
        let mut found = Vec::new();
        for (&at, instance) in &live.stands {
            let wrote: Vec<String> = (writes.iter())
                .filter(|(path, value)| path.contains(at) || value == at)
                .map(|(path, value)| {
                    let mut words: Vec<&str> = path.rsplit('/').take(2).collect();
                    words.reverse();
                    match value == at {
                        true => words.join("/"),
                        false => format!("{}={}", words[1], value.trim()),
                    }
                })
                .collect();
            if wrote.is_empty() && now[at] == stood[at] {
                continue;
            }
            let index = live.at.iter().position(|held| *held == Some(at)).unwrap();
            let bound = match releases {
                true => bound.get(at) == Some(instance),
                false => self.owner_of(self.slots[index], b),
            };
            if !bound {
                found.push(Unbound {
                    whose: self.whose(live, at, b),
                    driver: format!("{} {:?}", stood[at].0, stood[at].1),
                    to: format!("{} {:?}", now[at].0, now[at].1),
                    wrote,
                });
            }
        }
        found
    }

    fn hand(live: &Live, slot: Slot, at: &'static str, to_vfio: bool) {
        let host = &live.host.world.fixture.host;
        let kernel = FakeKernel::new(host);
        let own = if is_eni(slot.device) { "ena" } else { "nvme" };
        let stated = host.pci(at).join("driver_override");
        let (from, to, word) = match to_vfio {
            true => (own, "vfio-pci", "vfio-pci"),
            false => ("vfio-pci", own, "\n"),
        };
        kernel.write(&stated, word).unwrap();
        kernel.write(&host.unbind_file(from), at).unwrap();
        kernel.write(&host.bind_file(to), at).unwrap();
    }

    fn detached(live: &Live, b: bool) -> (String, Vec<(String, String)>) {
        let binder = live.host.world.tool(owner(b));
        let others: Vec<PathBuf> = (live.host.names[usize::from(b)])
            .then(|| live.host.world.dir(owner(!b)))
            .into_iter()
            .collect();
        let volume = live.host.bound_volume(b);
        let line = match binder.release_expecting(&others, volume, true).0 {
            Ok(Released::Cleared { .. }) => "cleared 0".to_owned(),
            Ok(Released::Skipped { .. }) => "Skipped 0".to_owned(),
            Ok(released) => format!("{released:?} 0"),
            Err(error) => format!("{} 1", said(&error)),
        };
        (line, binder.kernel.writes.take())
    }
}

fn said(error: &BindError) -> String {
    let text = format!("{error:?}");
    let name = text.split(|c: char| !c.is_alphanumeric()).next();
    match error {
        BindError::OtherOwner { record, .. } => {
            let text = format!("{record:?}");
            let kind = text.split(|c: char| !c.is_alphanumeric()).next().unwrap();
            format!("OtherOwner({kind})")
        }
        _ => name.unwrap().to_owned(),
    }
}

fn cut_at(at: &str, own: &str, release: bool, n: usize) -> &'static str {
    let bind = [
        format!("{at}/driver_override=vfio-pci"),
        format!("{own}/unbind={at}"),
        format!("vfio-pci/bind={at}"),
    ];
    let back = [
        format!("vfio-pci/unbind={at}"),
        format!("{at}/driver_override={own}"),
        format!("{own}/bind={at}"),
        format!("{at}/driver_override=\n"),
    ];
    leaked(if release {
        back[n].clone()
    } else {
        bind[n].clone()
    })
}

impl Graph {
    fn cut(
        &self,
        live: &Live,
        b: bool,
        release: bool,
        n: usize,
    ) -> (String, Vec<(String, String)>) {
        let last = (self.slots.iter().zip(&live.at)).rfind(|(slot, _)| self.owner_of(**slot, b));
        let record = live.host.record(b);
        let recorded = record.as_ref().map(Self::recorded_at).unwrap_or_default();
        let (slot, at) = last.unwrap();
        let own = if is_eni(slot.device) { "ena" } else { "nvme" };
        let at = match release {
            true => recorded.last().map(String::as_str).unwrap_or("absent"),
            false => at.unwrap_or("absent"),
        };
        let width = if release { 4 } else { 3 };
        let write = cut_at(at, own, release, n % width);
        let act = if release {
            Act::Release(b)
        } else {
            Act::Unit(b)
        };
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            live.host.act_with(act, |binder| {
                if n < width {
                    let die: Box<dyn FnOnce()> = Box::new(|| std::panic::panic_any("killed"));
                    binder.kernel.after_write.replace(Some((write, die)));
                } else {
                    binder.kernel.fail.replace(Some(write));
                }
            })
        }));
        match ended {
            Ok((line, status, writes)) => (format!("{} {status}", worded(&line)), writes),
            Err(_) => ("killed".to_owned(), Vec::new()),
        }
    }

    fn step(&self, mut live: Live, event: Event) -> (Live, String, Vec<Unbound>) {
        let stood = Self::shown(&live);
        let records = live.host.world.records();
        let (b, releases, (line, writes)) = match event {
            Event::Call(act) => {
                let (Act::Unit(b) | Act::Alone(b) | Act::Bind(b) | Act::Release(b)) = act;
                let (line, status, writes) = live.host.act(act);
                let line = format!("{} {status}", worded(&line));
                (b, matches!(act, Act::Release(_)), (line, writes))
            }
            Event::Detached(b) => (b, true, Self::detached(&live, b)),
            Event::CutBind(b, n) => (b, false, self.cut(&live, b, false, n)),
            Event::CutRelease(b, n) => (b, true, self.cut(&live, b, true, n)),
            Event::Swap(act, turn, to) => return self.swap(live, act, turn, to),
            Event::Leave(index) => {
                let at = live.at[index].take().unwrap();
                match is_eni(self.slots[index].device) {
                    true => eni_leaves(&live.host.world, self.slots[index].device, at),
                    false => live.host.world.leave(at),
                }
                live.stands.remove(at);
                return (live, String::new(), Vec::new());
            }
            Event::Arrive(index, at) => {
                live.next += 1;
                let number = live.next;
                Self::arrive(&mut live, self.slots[index], index, at, number);
                return (live, String::new(), Vec::new());
            }
            Event::Hand(index, to_vfio) => {
                Self::hand(&live, self.slots[index], live.at[index].unwrap(), to_vfio);
                return (live, String::new(), Vec::new());
            }
            Event::Reboot(at) => {
                let live = self.booted(live.boots + 1, records, at);
                return (live, String::new(), Vec::new());
            }
        };
        let bound = live.bound[usize::from(b)].clone();
        let unbound = self.unbound(&live, b, releases, &bound, &stood, &writes);
        Self::settle_bound(&mut live, b, records[usize::from(b)].clone());
        (live, line, unbound)
    }

    fn replay(&self, path: &[Event]) -> Live {
        (path.iter()).fold(self.start(), |live, &event| self.step(live, event).0)
    }
}

fn worded(line: &str) -> String {
    let word = line.split([' ', '{', '(']).next().unwrap();
    match line.strip_prefix("OtherOwner(") {
        Some(rest) => {
            let kind = rest.split_whitespace().nth(1).unwrap_or_default();
            let kind = kind.split(|c: char| !c.is_alphanumeric()).next().unwrap();
            format!("OtherOwner({kind})")
        }
        None => word.to_owned(),
    }
}

impl Graph {
    fn owners(&self) -> Vec<bool> {
        [false, true]
            .into_iter()
            .filter(|&b| self.one || self.sets[usize::from(b)] != NONE)
            .collect()
    }

    fn events(&self, live: &Live) -> Vec<Event> {
        let mut events = Vec::new();
        if self.swaps {
            events.extend(self.swap_events(live));
        }
        for b in self.owners() {
            events.extend([Act::Unit(b), Act::Bind(b), Act::Release(b)].map(Event::Call));
            events.push(Event::Detached(b));
            if self.cuts {
                events.extend((0..6).map(|n| Event::CutBind(b, n)));
                if live.host.record(b).is_some() {
                    events.extend((0..8).map(|n| Event::CutRelease(b, n)));
                }
            }
        }
        for (index, slot) in self.slots.iter().enumerate() {
            match live.at[index] {
                Some(at) => {
                    events.push(Event::Leave(index));
                    if slot.whose == Whose::Nobody {
                        let on_vfio = live.host.world.driver(at).as_deref() == Some("vfio-pci");
                        let own = if is_eni(slot.device) { "ena" } else { "nvme" };
                        let on_own = live.host.world.driver(at).as_deref() == Some(own);
                        if on_vfio || on_own {
                            events.push(Event::Hand(index, !on_vfio));
                        }
                    }
                }
                None => events.extend(
                    (PLACES.into_iter())
                        .filter(|at| !live.at.contains(&Some(at)))
                        .map(|at| Event::Arrive(index, at)),
                ),
            }
        }
        let places = || PLACES.into_iter().map(Some).chain([None]);
        let third: Vec<Option<&'static str>> = match self.slots.len() {
            3 => places().collect(),
            _ => vec![None],
        };
        for a in places() {
            for b in places().filter(|b| b.is_none() || *b != a) {
                for &c in &third {
                    if c.is_none() || (c != a && c != b) {
                        let b = if self.slots.len() > 1 { b } else { None };
                        let event = Event::Reboot([a, b, c]);
                        if !events.contains(&event) {
                            events.push(event);
                        }
                    }
                }
            }
        }
        events
    }

    fn key(&self, live: &Live) -> Key {
        let shown = Self::shown(live);
        let held = (live.at.iter())
            .map(|at| at.map(|at| (at, shown[at].0.clone(), shown[at].1.clone())))
            .collect();
        let named = [false, true].map(|b| {
            live.host.record(b).map(|record| {
                let bound = &live.bound[usize::from(b)];
                let each = (Self::recorded_at(&record).into_iter())
                    .map(|at| {
                        let stands = live.stands.get(at.as_str());
                        let same = stands.is_some() && bound.get(&at) == stands;
                        (at, same)
                    })
                    .collect();
                (each, record.boot == live.host.boot)
            })
        });
        (held, named)
    }

    fn whole(&self, key: &Key, b: bool) -> bool {
        let Some((each, true)) = &key.1[usize::from(b)] else {
            return false;
        };
        let own: Vec<usize> = (0..self.slots.len())
            .filter(|&index| self.owner_of(self.slots[index], b))
            .collect();
        own.len() == each.len()
            && own.iter().all(|&index| {
                key.0[index].as_ref().is_some_and(|(at, driver, _)| {
                    let same = each.iter().any(|(recorded, same)| recorded == at && *same);
                    same && driver == "vfio-pci"
                })
            })
    }

    fn attached(&self, key: &Key, b: bool) -> bool {
        (0..self.slots.len())
            .filter(|&index| self.owner_of(self.slots[index], b))
            .all(|index| key.0[index].is_some())
    }

    fn done(&self, key: &Key) -> bool {
        let owners = self.owners();
        match self.one {
            true => !self.attached(key, false) || owners.iter().any(|&b| self.whole(key, b)),
            false => (owners.iter()).all(|&b| self.whole(key, b) || !self.attached(key, b)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    Ahead(&'static str),
    Behind(usize),
    Second(&'static str),
}

const BIND_TURNS: [Turn; 9] = [
    Turn::Ahead("owner"),
    Turn::Ahead("bindPreflight"),
    Turn::Ahead("deviceLock"),
    Turn::Ahead("consultRecords"),
    Turn::Ahead("publish"),
    Turn::Ahead("secondCapture"),
    Turn::Behind(0),
    Turn::Behind(1),
    Turn::Behind(2),
];

const RELEASE_TURNS: [Turn; 11] = [
    Turn::Ahead("owner"),
    Turn::Ahead("readRecord"),
    Turn::Ahead("releaseConsult"),
    Turn::Ahead("markRead"),
    Turn::Second("markRead"),
    Turn::Ahead("groupGuard"),
    Turn::Behind(0),
    Turn::Behind(1),
    Turn::Behind(2),
    Turn::Behind(3),
    Turn::Ahead("unlink"),
];

struct Swapped {
    driver: Option<String>,
    stated: Option<String>,
    log: u64,
}

fn leaves_raw(world: &World, slot: Slot, name: &str, at: &str) {
    if is_eni(slot.device) {
        return eni_leaves(world, slot.device, at);
    }
    let host = &world.fixture.host;
    let on_vfio = host.driver(at).as_deref() == Some("vfio-pci");
    let group = group_of(at);
    fs::remove_dir_all(host.pci(at)).unwrap();
    let member = format!("kernel/iommu_groups/{group}/devices/{at}");
    fs::remove_file(host.sys.join(member)).unwrap();
    fs::remove_dir_all(host.sys.join("class/nvme").join(name)).unwrap();
    fs::remove_dir_all(host.sys.join("block").join(format!("{name}n1"))).unwrap();
    fs::remove_dir_all(host.sys.join("class/block").join(format!("{name}n1"))).unwrap();
    fs::remove_file(host.dev.join(format!("{name}n1"))).unwrap();
    fs::remove_file(host.dev.join(name)).unwrap();
    if on_vfio {
        fs::remove_file(world.group_node(at)).unwrap();
        fs::remove_dir_all(host.sys.join(format!("class/vfio/noiommu-{group}"))).unwrap();
    }
}

fn arrives_raw(world: &World, slot: Slot, name: &str, at: &str, number: u64) {
    let fixture = &world.fixture;
    match slot.device {
        Device::EniOf(_) | Device::Stranger(true) => {
            let netdev = netdev_of(slot.device);
            let (mac, index) = match netdev {
                ENI_NETDEV => (ENI_MAC, 6),
                "ens7" => (MAC_B, 7),
                _ => (MAC_C, 8),
            };
            fixture.netdev(netdev, at, mac, 0x1003);
            fixture.file(
                &format!("sys/class/net/{netdev}/ifindex"),
                &format!("{index}\n"),
            );
        }
        device => {
            let volume = match device {
                Device::DiskOf(b) => volume(b),
                _ => V3,
            };
            fixture.controller(name, at, &volume.replacen('-', "", 1), 4096);
        }
    }
    let mark = fixture.host.pci(at).join(INSTANCE_MARK);
    fs::write(mark, format!("{number}\n")).unwrap();
}

impl Graph {
    fn swap(
        &self,
        mut live: Live,
        act: Act,
        turn: Turn,
        to: usize,
    ) -> (Live, String, Vec<Unbound>) {
        let (Act::Unit(b) | Act::Alone(b) | Act::Bind(b) | Act::Release(b)) = act;
        let releases = matches!(act, Act::Release(_));
        let records = live.host.world.records();
        let at = self.swapped_at(&live, b, releases).unwrap();
        let from = live.at.iter().position(|held| *held == Some(at)).unwrap();
        let (slot, comes) = (self.slots[from], self.slots[to]);
        let own = if is_eni(slot.device) { "ena" } else { "nvme" };
        live.next += 1;
        let number = live.next;
        let name = live.host.world.at.get(at).cloned().unwrap_or_default();
        let named = format!("nvme{}", live.host.world.next);
        let log = live.host.world.fixture.root.join("walk.log");
        let journal = super::super::super::fixture::Journal {
            log: fs::File::create(&log).unwrap(),
            record: mappings_path(&live.host.world.dir(owner(b))),
        };
        let old = live.stands[at];
        let host = Rc::new(live.host);
        let seen: Rc<std::cell::RefCell<Option<Swapped>>> = Rc::default();
        let turned: Box<dyn FnOnce()> = {
            let (host, seen, name, named) = (host.clone(), seen.clone(), name, named.clone());
            let log = log.clone();
            Box::new(move || {
                leaves_raw(&host.world, slot, &name, at);
                arrives_raw(&host.world, comes, &named, at, number);
                seen.replace(Some(Swapped {
                    driver: host.world.driver(at),
                    stated: host.world.fixture.host.driver_override(at).flatten(),
                    log: fs::metadata(&log).unwrap().len(),
                }));
            })
        };
        let (line, status) = match turn {
            Turn::Second(phase) => {
                use super::super::super::replay_control::ahead_of as control;
                let later = Rc::new(std::cell::RefCell::new(None));
                let kept = later.clone();
                let ahead = control(phase, move || {
                    kept.replace(Some(control(phase, turned)));
                });
                let (line, status, _) = host.act_with(act, |binder| {
                    binder.kernel.journal.replace(Some(journal));
                });
                drop(ahead);
                later.take();
                (line, status)
            }
            Turn::Ahead(phase) => {
                let ahead = super::super::super::replay_control::ahead_of(phase, turned);
                let (line, status, _) = host.act_with(act, |binder| {
                    binder.kernel.journal.replace(Some(journal));
                });
                drop(ahead);
                (line, status)
            }
            Turn::Behind(n) => {
                let (line, status, _) = host.act_with(act, |binder| {
                    binder.kernel.journal.replace(Some(journal));
                    let write = cut_at(at, own, releases, n);
                    binder.kernel.after_write.replace(Some((write, turned)));
                });
                (line, status)
            }
        };
        live.host = Rc::try_unwrap(host).unwrap_or_else(|_| panic!("the act is over"));
        let line = format!("{} {status}", worded(&line));
        let mut unbound = Vec::new();
        if let Some(swapped) = seen.take() {
            live.host.world.at.remove(at);
            if !is_eni(comes.device) {
                live.host.world.at.insert(at, named);
                live.host.world.next += 1;
            }
            live.at[from] = None;
            live.at[to] = Some(at);
            live.stands.insert(at, (live.boots, number));
            let text = fs::read_to_string(&log).unwrap();
            let wrote: Vec<String> = (text[usize::try_from(swapped.log).unwrap()..].lines())
                .filter(|line| line.starts_with("write ") && line.contains(at))
                .map(|line| line.split_whitespace().nth(1).unwrap().to_owned())
                .map(|line| line.rsplit('/').take(2).collect::<Vec<_>>().join(" of "))
                .collect();
            let now = &Self::shown(&live)[at];
            let stood = format!(
                "{:?} {:?}",
                swapped.driver,
                swapped.stated.unwrap_or_default()
            );
            let own_bind = !releases && self.owner_of(comes, b);
            if !wrote.is_empty() && !own_bind {
                unbound.push(Unbound {
                    whose: self.whose(&live, at, b),
                    driver: stood,
                    to: format!("{} {:?}", now.0, now.1),
                    wrote,
                });
            }
        }
        fs::remove_file(log).unwrap();
        Self::settle_bound(&mut live, b, records[usize::from(b)].clone());
        if !releases && line.starts_with("Unrestored") {
            live.bound[usize::from(b)] = BTreeMap::from([(at.to_owned(), old)]);
        }
        (live, line, unbound)
    }

    fn swapped_at(&self, live: &Live, b: bool, releases: bool) -> Option<&'static str> {
        let own = (0..self.slots.len()).rfind(|&index| self.owner_of(self.slots[index], b))?;
        let recorded = live
            .host
            .record(b)
            .map(|r| Self::recorded_at(&r))
            .unwrap_or_default();
        let at = match releases {
            true => recorded.last()?.as_str(),
            false => live.at[own]?,
        };
        (live.at.iter().flatten())
            .find(|held| **held == at)
            .copied()
    }

    fn swap_events(&self, live: &Live) -> Vec<Event> {
        let mut events = Vec::new();
        for b in self.owners() {
            for (act, turns) in [
                (Act::Unit(b), &BIND_TURNS[..]),
                (Act::Bind(b), &BIND_TURNS),
                (Act::Release(b), &RELEASE_TURNS),
            ] {
                let releases = matches!(act, Act::Release(_));
                let Some(at) = self.swapped_at(live, b, releases) else {
                    continue;
                };
                let from = live.at.iter().position(|held| *held == Some(at)).unwrap();
                for to in (0..self.slots.len()).filter(|&to| to == from || live.at[to].is_none()) {
                    if is_eni(self.slots[to].device) == is_eni(self.slots[from].device) {
                        events.extend(turns.iter().map(|&turn| Event::Swap(act, turn, to)));
                    }
                }
            }
        }
        events
    }
}

type States = Vec<(Key, Vec<Event>, Vec<String>)>;

impl Graph {
    fn passes(&self, live: &Live) -> Vec<String> {
        let mut passed = Vec::new();
        let host = &live.host.world.fixture.host;
        for b in self.owners() {
            if let Some(record) = live.host.record(b).filter(|r| r.boot != live.host.boot) {
                for at in Self::recorded_at(&record) {
                    if marks::gone(&live.host.world, owner(b), &record, &at) == Some(false) {
                        let whose = self.whose(live, &at, b);
                        passed.push(format!("EQUAL NUMBER of an earlier boot, {whose}"));
                    }
                }
                if record.nvme.is_none() && crate::native::claims_interface(host, &record) {
                    passed.push("client over an earlier boot's record".to_owned());
                }
            }
            let Some(record) = live.host.record(b).filter(|r| r.boot == live.host.boot) else {
                continue;
            };
            let bound = &live.bound[usize::from(b)];
            let on_vfio = |at: &str| host.driver(at).as_deref() == Some("vfio-pci");
            let own = |at: &str| bound.get(at).is_some() && bound.get(at) == live.stands.get(at);
            let held = |at: &str| marks::gone(&live.host.world, owner(b), &record, at);
            for at in Self::recorded_at(&record) {
                match held(&at) {
                    Some(gone) if gone == own(&at) => {
                        passed.push(format!("MARK LIES, gone {gone}"))
                    }
                    Some(_) => passed.push("mark true".to_owned()),
                    None => {}
                }
            }
            if let Some(nvme) = &record.nvme
                && on_vfio(&nvme.bdf)
                && crate::storage::device::DeviceClaim::acquire(host, nvme).is_ok()
            {
                let whose = match own(&nvme.bdf) {
                    true => "its own instance",
                    false => self.whose(live, &nvme.bdf, b),
                };
                let word = if held(&nvme.bdf) == Some(true) {
                    "soak refused over"
                } else {
                    "soak over"
                };
                passed.push(format!("{word} {whose}"));
            }
            if let (Some(eni), None) = (&record.eni, &record.nvme)
                && crate::native::claims_interface(host, &record)
            {
                let whose = match own(&eni.eni.bdf) {
                    true => "its own instance",
                    false => self.whose(live, &eni.eni.bdf, b),
                };
                let word = if held(&eni.eni.bdf) == Some(true) {
                    "client refused over"
                } else {
                    "client over"
                };
                passed.push(format!("{word} {whose}"));
            }
        }
        passed
    }

    fn beside_a_server(&self, live: &Live) -> Vec<String> {
        let mut said = Vec::new();
        for b in self.owners() {
            let Some(record) = live.host.record(b).filter(|r| r.boot == live.host.boot) else {
                continue;
            };
            let bound = &live.bound[usize::from(b)];
            let other = |at: &&String| {
                let stands = live.stands.get(at.as_str());
                stands.is_some()
                    && bound.get(*at) != stands
                    && live.host.world.driver(at).as_deref() == Some("vfio-pci")
            };
            let recorded = Self::recorded_at(&record);
            let Some(at) = recorded.iter().find(other) else {
                continue;
            };
            let whose = self.whose(live, at, b);
            let lock = live.host.world.fixture.lock_device(at);
            live.host
                .world
                .fixture
                .hold(&live.host.world.group_node(at));
            let (line, status, writes) = live.host.act(Act::Release(b));
            let kept = live.host.world.driver(at).as_deref() == Some("vfio-pci");
            let record = if live.host.record(b).is_some() {
                "kept"
            } else {
                "gone"
            };
            let wrote = writes
                .iter()
                .any(|(path, value)| path.contains(at.as_str()) || value == at);
            said.push(format!(
                "SERVED over {whose}: {} {status}, record {record}, driver kept {kept}, wrote {wrote}",
                worded(&line)
            ));
            drop(lock);
            return said;
        }
        said
    }

    fn explored(&self) -> (States, Vec<Edge>) {
        let first = self.start();
        let mut states: States = vec![(self.key(&first), Vec::new(), self.passes(&first))];
        let mut seen = HashMap::from([(states[0].0.clone(), 0)]);
        let mut edges = Vec::new();
        let mut level = 0..1;
        while !level.is_empty() {
            let next = AtomicUsize::new(level.start);
            let found = Mutex::new(Vec::new());
            let threads = std::thread::available_parallelism().unwrap().get();
            std::thread::scope(|scope| {
                for _ in 0..threads {
                    scope.spawn(|| {
                        loop {
                            let from = next.fetch_add(1, Ordering::Relaxed);
                            if from >= level.end {
                                return;
                            }
                            let path: &[Event] = &states[from].1;
                            for event in self.events(&self.replay(path)) {
                                let live = self.replay(path);
                                let (live, line, unbound) = self.step(live, event);
                                let (passes, key) = (self.passes(&live), self.key(&live));
                                let passes = passes
                                    .into_iter()
                                    .chain(self.beside_a_server(&live))
                                    .collect();
                                let entry = (from, event, key, line, unbound, passes);
                                found.lock().unwrap().push(entry);
                            }
                        }
                    });
                }
            });
            let start = states.len();
            for (from, event, key, line, unbound, passes) in found.into_inner().unwrap() {
                let to = *seen.entry(key.clone()).or_insert_with(|| {
                    let mut path: Vec<Event> = states[from].1.clone();
                    path.push(event);
                    states.push((key, path, passes));
                    states.len() - 1
                });
                edges.push(Edge {
                    from,
                    to,
                    event,
                    line,
                    unbound,
                });
            }
            level = start..states.len();
        }
        (states, edges)
    }
}

fn settles(edges: &[Edge], done: &[bool], acts: impl Fn(&Edge) -> bool) -> Vec<bool> {
    let mut reach: Vec<bool> = done.to_vec();
    loop {
        let mut moved = false;
        for edge in edges.iter().filter(|edge| acts(edge)) {
            if reach[edge.to] && !reach[edge.from] {
                reach[edge.from] = true;
                moved = true;
            }
        }
        if !moved {
            return reach;
        }
    }
}

fn kind_of(event: Event) -> &'static str {
    match event {
        Event::Call(Act::Unit(_) | Act::Alone(_)) => "--earlier-boot",
        Event::Call(Act::Bind(_)) => "bind",
        Event::Call(Act::Release(_)) => "release",
        Event::Detached(_) => "release --detached",
        Event::CutBind(..) => "--earlier-boot, killed or failed",
        Event::CutRelease(..) => "release, killed or failed",
        Event::Swap(Act::Release(_), ..) => "release, exchanged under it",
        Event::Swap(..) => "bind, exchanged under it",
        _ => "",
    }
}

fn walked(graph: &Graph) {
    let (states, edges) = graph.explored();
    digested(graph, &states, &edges);
    let name = graph.name;
    let done: Vec<bool> = (states.iter()).map(|(key, ..)| graph.done(key)).collect();
    let call = |event: Event| matches!(event, Event::Call(_) | Event::Detached(_));
    let reach = settles(&edges, &done, |edge| call(edge.event));
    let honest = settles(&edges, &done, |edge| match edge.event {
        Event::Detached(b) => {
            let own = |index: &usize| graph.owner_of(graph.slots[*index], b);
            let disk = |index: &usize| {
                graph.sets[usize::from(b)].disk.is_none() != !is_eni(graph.slots[*index].device)
            };
            let mut own = (0..graph.slots.len()).filter(own).filter(disk);
            own.all(|index| states[edge.from].0.0[index].is_none())
        }
        _ => call(edge.event),
    });
    let unsaid = honest.iter().filter(|reached| !**reached).count();
    let plain = settles(&edges, &done, |edge| matches!(edge.event, Event::Call(_)));
    let unhelped = plain.iter().filter(|reached| !**reached).count();
    let of_nobody = |key: &Key| {
        (graph.slots.iter().zip(&key.0))
            .find(|(slot, _)| slot.whose == Whose::Nobody)
            .and_then(|(_, held)| held.as_ref())
            .map(|(at, ..)| *at)
    };
    let behind = |key: &Key| {
        key.1.iter().all(|r| r.as_ref().is_none_or(|(_, now)| !now))
            && key.1.iter().any(Option::is_some)
            && (key.0.iter()).all(|at| at.as_ref().is_none_or(|(_, d, _)| d != "vfio-pci"))
    };
    let other = |key: &Key| {
        (key.1.iter().flatten()).any(|(each, now)| {
            *now && each
                .iter()
                .any(|(at, same)| !same && (key.0.iter().flatten()).any(|(held, ..)| held == at))
        })
    };
    let count = |of: &dyn Fn(&Key) -> bool| {
        let all: Vec<usize> = (0..states.len()).filter(|&i| of(&states[i].0)).collect();
        let stuck = all.iter().filter(|&&i| !reach[i]).count();
        format!("{stuck} of {}", all.len())
    };
    println!();
    println!(
        "ROW | {name} | states {} | edges {} | stuck {} | with --detached for a device that is away alone {unsaid} | with no --detached {unhelped} | behind a reboot {} | a record beside another instance at its address {} | nobody's away {}",
        states.len(),
        edges.len(),
        count(&|_| true),
        count(&behind),
        count(&other),
        count(&|key| of_nobody(key).is_none()),
    );
    if graph.owners().len() == 2 && !graph.one {
        let first: Vec<bool> = (states.iter())
            .map(|(key, ..)| graph.whole(key, false) || !graph.attached(key, false))
            .collect();
        let his = |event: Event| {
            let (Event::Call(Act::Unit(b) | Act::Alone(b) | Act::Bind(b) | Act::Release(b))
            | Event::Detached(b)) = event
            else {
                return None;
            };
            Some(b)
        };
        let alone = settles(&edges, &first, |edge| his(edge.event) == Some(false));
        let detached = settles(&edges, &first, |edge| {
            his(edge.event) == Some(false) || edge.event == Event::Detached(true)
        });
        let released = settles(&edges, &first, |edge| {
            his(edge.event) == Some(false) || edge.event == Event::Call(Act::Release(true))
        });
        let of: Vec<usize> = (0..states.len())
            .filter(|&i| !graph.attached(&states[i].0, true) && states[i].0.1[1].is_some())
            .collect();
        let bars = |reach: &[bool]| of.iter().filter(|&&i| !reach[i]).count();
        println!(
            "SECOND | {name} | the second away with his record standing {} | the first not bound by his own commands {} | nor with the second's --detached {} | nor with the second's release {}",
            of.len(),
            bars(&alone),
            bars(&detached),
            bars(&released)
        );
    }
    let mut acts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut wrote: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for edge in edges.iter().filter(|edge| !kind_of(edge.event).is_empty()) {
        let kind = kind_of(edge.event);
        let entry = acts.entry(kind.to_owned()).or_default();
        entry.0 += 1;
        entry.1 += usize::from(!edge.unbound.is_empty());
        for unbound in &edge.unbound {
            let from = &states[edge.from];
            let what = format!(
                "{kind} | {} | {} -> {} | {} | {}",
                unbound.whose,
                unbound.driver,
                unbound.to,
                unbound.wrote.join(", "),
                edge.line
            );
            let first = format!("{:?} by {:?} then {:?}", from.0, from.1, edge.event);
            wrote.entry(what).or_insert((0, first)).0 += 1;
        }
    }
    for (kind, (all, unbound)) in &acts {
        println!("ACTS | {name} | {kind} | {all} | to an instance never bound {unbound}");
    }
    for (what, (count, first)) in &wrote {
        println!("WROTE | {name} | {count} | {what} | first {first}");
    }
    let mut passes: BTreeMap<&str, (usize, String)> = BTreeMap::new();
    for (key, path, passed) in &states {
        for what in passed {
            let first = || (0, format!("{key:?} by {path:?}"));
            passes.entry(what).or_insert_with(first).0 += 1;
        }
    }
    for (what, (count, first)) in &passes {
        println!("CLAIM | {name} | {count} states | {what} | first {first}");
    }
    let mut kinds: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for i in (0..states.len()).filter(|&i| !reach[i]) {
        let mut says: Vec<String> = (edges.iter())
            .filter(|edge| edge.from == i && call(edge.event) && edge.to == i)
            .map(|edge| format!("{:?} {}", edge.event, edge.line))
            .collect();
        says.sort();
        let entry = kinds
            .entry(says.join("; "))
            .or_insert_with(|| (0, format!("{:?} by {:?}", states[i].0, states[i].1)));
        entry.0 += 1;
    }
    for (what, (count, first)) in &kinds {
        println!("STUCK | {name} | {count} | {what} | first {first}");
    }
}

const OF_A: Whose = Whose::Of(false);
const OF_B: Whose = Whose::Of(true);

fn slots(devices: &[(Whose, Device)]) -> Vec<Slot> {
    (devices.iter())
        .map(|&(whose, device)| Slot { whose, device })
        .collect()
}

fn row(name: &'static str, sets: [Holds; 2], devices: &[(Whose, Device)], cuts: bool) -> Graph {
    Graph {
        name,
        sets,
        slots: slots(devices),
        names: [true, true],
        one: false,
        cuts,
        swaps: false,
        boots: boot_ids(),
    }
}

const DISK_A: (Whose, Device) = (OF_A, Device::DiskOf(false));
const DISK_B: (Whose, Device) = (OF_B, Device::DiskOf(true));
const ENI_OF_A: (Whose, Device) = (OF_A, Device::EniOf(false));
const ENI_OF_B: (Whose, Device) = (OF_B, Device::EniOf(true));
const DISK_C: (Whose, Device) = (Whose::Nobody, Device::Stranger(false));
const ENI_C: (Whose, Device) = (Whose::Nobody, Device::Stranger(true));

fn quietly(rows: impl FnOnce()) {
    let reported = std::panic::take_hook();
    std::panic::set_hook(Box::new(|info| {
        if info.payload().downcast_ref::<&str>() != Some(&"killed") {
            eprintln!("{info}");
        }
    }));
    rows();
    std::panic::set_hook(reported);
}

fn small(cuts: bool) {
    walked(&row("volume", [EBS, NONE], &[DISK_A], cuts));
    walked(&row(
        "volume, nobody's volume",
        [EBS, NONE],
        &[DISK_A, DISK_C],
        cuts,
    ));
    walked(&row("interface", [ENI_ALONE, NONE], &[ENI_OF_A], cuts));
    walked(&row(
        "interface, nobody's interface",
        [ENI_ALONE, NONE],
        &[ENI_OF_A, ENI_C],
        cuts,
    ));
}

#[test]
fn instance_small() {
    small(false);
}

#[test]
fn instance_small_with_killed_and_failed_runs() {
    quietly(|| small(true));
}

fn two(name: &'static str, cuts: bool) {
    let mut graph = match name {
        "two volumes" => row("two volumes", [EBS, EBS], &[DISK_A, DISK_B], cuts),
        "two interfaces" => row(
            "two interfaces",
            [ENI_ALONE; 2],
            &[ENI_OF_A, ENI_OF_B],
            cuts,
        ),
        _ => row(
            "volume, other's interface",
            [EBS, ENI_ALONE],
            &[DISK_A, ENI_OF_B],
            cuts,
        ),
    };
    walked(&graph);
    graph.names = [true, false];
    graph.name = leaked(format!("{name}, A alone names B"));
    walked(&graph);
    graph.names = [false, false];
    graph.name = leaked(format!("{name}, neither names the other"));
    walked(&graph);
}

#[test]
fn instance_two_volumes() {
    two("two volumes", false);
}

#[test]
fn instance_two_volumes_with_killed_and_failed_runs() {
    quietly(|| two("two volumes", true));
}

#[test]
fn instance_two_interfaces() {
    two("two interfaces", false);
}

#[test]
fn instance_two_interfaces_with_killed_and_failed_runs() {
    quietly(|| two("two interfaces", true));
}

#[test]
fn instance_volume_and_interface() {
    two("volume, other's interface", false);
}

#[test]
fn instance_one_volume_two_directories() {
    let mut graph = row("one volume, two directories", [EBS, EBS], &[DISK_A], false);
    graph.one = true;
    walked(&graph);
}

#[test]
fn instance_volume_and_interface_of_one_owner() {
    walked(&row(
        "volume with its interface",
        [EBS_ENI, NONE],
        &[DISK_A, ENI_OF_A],
        false,
    ));
}

#[test]
fn instance_volume_and_interface_of_one_owner_beside_nobodys() {
    let volume = [DISK_A, ENI_OF_A, DISK_C];
    walked(&row(
        "volume with its interface, nobody's volume",
        [EBS_ENI, NONE],
        &volume,
        false,
    ));
    let interface = [DISK_A, ENI_OF_A, ENI_C];
    walked(&row(
        "volume with its interface, nobody's interface",
        [EBS_ENI, NONE],
        &interface,
        false,
    ));
}

fn exchanged(name: &'static str, sets: [Holds; 2], devices: &[(Whose, Device)]) {
    let mut graph = row(name, sets, devices, false);
    graph.swaps = true;
    walked(&graph);
}

#[test]
fn exchanged_under_a_run_volume() {
    exchanged(
        "volume, nobody's volume, exchanged",
        [EBS, NONE],
        &[DISK_A, DISK_C],
    );
}

#[test]
fn exchanged_under_a_run_interface() {
    exchanged(
        "interface, nobody's interface, exchanged",
        [ENI_ALONE, NONE],
        &[ENI_OF_A, ENI_C],
    );
}

#[test]
fn instance_one_volume_two_directories_that_name_nobody() {
    let mut graph = row(
        "one volume, two directories, neither names the other",
        [EBS, EBS],
        &[DISK_A],
        false,
    );
    graph.one = true;
    graph.names = [false, false];
    walked(&graph);
}

fn as_format_4(path: &std::path::Path) {
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    if text.starts_with("format=5\n") {
        let kept: String = (text.lines())
            .filter(|line| !line.starts_with("nvme.mark=") && !line.starts_with("eni.mark="))
            .map(|line| format!("{}\n", line.replacen("format=5", "format=4", 1)))
            .collect();
        fs::write(path, kept).unwrap();
    }
}

fn digested(graph: &Graph, states: &States, edges: &[Edge]) {
    let mut lines: Vec<String> = (edges.iter())
        .map(|edge| {
            let (from, to) = (&states[edge.from].0, &states[edge.to].0);
            format!(
                "{from:?} {:?} {} {:?} {to:?}",
                edge.event, edge.line, edge.unbound
            )
        })
        .collect();
    lines.sort();
    let digest = super::super::super::wc::sha256(lines.join("\n").as_bytes());
    println!("\nDIGEST | {} | {} | {digest}", graph.name, lines.len());
    let equal = |i: usize| {
        let other = |said: &String| {
            said.starts_with("EQUAL") && !said.ends_with("his own, another instance")
        };
        states[i].2.iter().any(other)
    };
    let mut said: BTreeMap<String, usize> = BTreeMap::new();
    for edge in edges
        .iter()
        .filter(|edge| equal(edge.from) && !kind_of(edge.event).is_empty())
    {
        let foreign = if edge.unbound.is_empty() {
            ""
        } else {
            " AND WROTE"
        };
        *said
            .entry(format!("{} | {}{foreign}", kind_of(edge.event), edge.line))
            .or_default() += 1;
    }
    println!(
        "EQUAL | {} | states {}",
        graph.name,
        (0..states.len()).filter(|&i| equal(i)).count()
    );
    for (what, count) in said {
        println!("EQUAL | {} | {count} | {what}", graph.name);
    }
}

#[test]
fn instance_volume_and_interface_with_killed_and_failed_runs() {
    quietly(|| two("volume, other's interface", true));
}
