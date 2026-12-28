mod exchange;
mod instance;
mod marks;

use std::collections::BTreeSet;
use std::net::Ipv4Addr;

use super::super::binder::{EarlierRecord, EniRequest};
use super::super::binder_tests::{PEERS, SECONDARY_BDF, with_secondary};
use super::super::fixture::{BOOT, neighbor_entry};
use super::super::identity::IdentityError;
use super::super::kind::DeviceKind;
use super::*;

const Y: &str = "0000:00:1e.0";
const E: &str = ENI_BDF;
const F: &str = SECONDARY_BDF;
const ROOT_AT: &str = "0000:00:04.0";
const PRIMARY_AT: &str = "0000:00:05.0";
const PRIMARY_MAC: &str = "0a:00:00:00:00:01";
const SPARES: [&str; 4] = [
    "0000:00:10.0",
    "0000:00:11.0",
    "0000:00:12.0",
    "0000:00:13.0",
];
const ENI_B: &str = "eni-0bbbbbbbbbbbbbbbb";
const MAC_B: &str = "0a:77:77:77:77:77";
const MAC_C: &str = "0a:88:88:88:88:88";
const V3: &str = "vol-0cccccccccccccccc";
const BOOT_ID: &str = "proc/sys/kernel/random/boot_id";
const INSTANCE_MODEL: &str = "Amazon EC2 NVMe Instance Storage        \n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Disk {
    Ebs,
    Nvme,
    HddEbs,
    HddLocal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Holds {
    disk: Option<Disk>,
    eni: bool,
}

const NONE: Holds = Holds {
    disk: None,
    eni: false,
};

const fn holds(disk: Disk, eni: bool) -> Holds {
    Holds {
        disk: Some(disk),
        eni,
    }
}

const ENI_ALONE: Holds = Holds {
    disk: None,
    eni: true,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Device {
    DiskOf(bool),
    EniOf(bool),
    Root,
    Primary,
    Stranger(bool),
}

type Layout = Vec<(Device, Option<&'static str>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Act {
    Unit(bool),
    Alone(bool),
    Bind(bool),
    Release(bool),
}

struct Host {
    world: World,
    metadata: FakeMetadata,
    sets: [Holds; 2],
    replaced: bool,
    boot: &'static str,
    names: [bool; 2],
    one: bool,
    runs: std::cell::RefCell<Vec<String>>,
}

fn owner(b: bool) -> Owner {
    match b {
        true => Owner::B,
        false => Owner::A,
    }
}

fn recorded(device: Device) -> &'static str {
    match device {
        Device::DiskOf(false) => X,
        Device::DiskOf(true) => Y,
        Device::EniOf(false) => E,
        Device::EniOf(true) => F,
        Device::Root => ROOT_AT,
        Device::Primary => PRIMARY_AT,
        Device::Stranger(_) => Z,
    }
}

fn volume(b: bool) -> &'static str {
    if b { V2 } else { V1 }
}

fn stated(b: bool, new: bool) -> &'static str {
    match (b, new) {
        (false, false) => "AWS1F2E3D4C5B6A7980",
        (false, true) => "AWS1NEW0000000000A1",
        (true, false) => "AWS2F2E3D4C5B6A7980",
        (true, true) => "AWS2NEW0000000000B2",
    }
}

fn strip_eni(fixture: &Fixture, name: &str, bdf: &str) {
    let host = &fixture.host;
    fs::remove_dir_all(host.pci(bdf)).unwrap();
    let group = group_of(bdf);
    fs::remove_file(
        host.sys
            .join(format!("kernel/iommu_groups/{group}/devices/{bdf}")),
    )
    .unwrap();
    fs::remove_dir_all(host.sys.join("class/net").join(name)).unwrap();
    let listing = host.proc.join("thread-self/net/dev");
    let kept: String = (fs::read_to_string(&listing).unwrap().lines())
        .filter(|line| !line.trim_start().starts_with(&format!("{name}:")))
        .map(|line| format!("{line}\n"))
        .collect();
    fs::write(listing, kept).unwrap();
}

impl Host {
    fn new(sets: [Holds; 2], layout: &Layout, boot: &'static str, replaced: bool) -> Self {
        let (fixture, metadata) = with_secondary();
        fs::create_dir_all(fixture.root.join("owner-b")).unwrap();
        for address in ["10.0.1.9", "10.0.1.1"] {
            let mac = format!("0a:00:00:00:01:0{}", &address[7..]);
            fixture.neighbor("ens7", &neighbor_entry(address, Some(&mac), "REACHABLE"));
        }
        strip_eni(&fixture, ENI_NETDEV, E);
        strip_eni(&fixture, "ens7", F);
        let primary = layout.contains(&(Device::Primary, Some(PRIMARY_AT)));
        if !primary {
            strip_eni(&fixture, "ens5", PRIMARY_AT);
        }
        let mut world = World {
            fixture,
            at: BTreeMap::from([(X, "nvme1".to_owned()), (ROOT_AT, "nvme0".to_owned())]),
            next: 2,
        };
        world.leave(X);
        if layout.contains(&(Device::Root, Some(ROOT_AT))) {
            world.at.remove(ROOT_AT);
        } else {
            world.leave(ROOT_AT);
        }
        world.fixture.file(BOOT_ID, &format!("{boot}\n"));
        let mut host = Self {
            world,
            metadata,
            sets,
            replaced,
            boot,
            names: [true; 2],
            one: false,
            runs: std::cell::RefCell::default(),
        };
        for &(device, at) in layout {
            if let Some(at) = at {
                host.place(device, at);
            }
        }
        host
    }

    fn place(&mut self, device: Device, at: &'static str) {
        let (world, sets, replaced) = (&mut self.world, self.sets, self.replaced);
        {
            match device {
                Device::Root if at == ROOT_AT => {}
                Device::Primary if at == PRIMARY_AT => {}
                Device::Primary => {
                    world.fixture.netdev("ens5", at, PRIMARY_MAC, 0x1003);
                    world.fixture.file("sys/class/net/ens5/ifindex", "5\n");
                }
                Device::Root => {
                    let fixture = &world.fixture;
                    fixture.controller("nvme0", at, "vol0aaaaaaaaaaaaaaaaa", 4096);
                    fs::remove_file(fixture.host.dev.join("nvme0n1p1")).unwrap();
                    fixture.partition("nvme0n1", "nvme0n1p1");
                }
                Device::EniOf(b) => {
                    let (name, mac, index) = match b {
                        false => (ENI_NETDEV, ENI_MAC, 6),
                        true => ("ens7", MAC_B, 7),
                    };
                    world.fixture.netdev(name, at, mac, 0x1003);
                    let path = format!("sys/class/net/{name}/ifindex");
                    world.fixture.file(&path, &format!("{index}\n"));
                }
                Device::Stranger(false) => world.attach(V3, at),
                Device::Stranger(true) => {
                    world.fixture.netdev("ens8", at, MAC_C, 0x1003);
                    world.fixture.file("sys/class/net/ens8/ifindex", "8\n");
                }
                Device::DiskOf(b) => {
                    world.attach(volume(b), at);
                    let name = world.at[at].clone();
                    let pair = match sets[usize::from(b)].disk {
                        Some(Disk::Nvme) => "0xcd01\n",
                        Some(Disk::HddLocal) => "0xcd02\n",
                        _ => return,
                    };
                    let fixture = &world.fixture;
                    let class = format!("sys/class/nvme/{name}");
                    fixture.file(&format!("{class}/model"), INSTANCE_MODEL);
                    let serial = format!("{:<20}\n", stated(b, replaced));
                    fixture.file(&format!("{class}/serial"), &serial);
                    fixture.file(&format!("sys/bus/pci/devices/{at}/device"), pair);
                }
            }
        }
    }

    fn act(&self, act: Act) -> (String, u8, Vec<(String, String)>) {
        self.act_with(act, |_| ())
    }

    fn bound_volume(&self, b: bool) -> &'static str {
        volume(b && !self.one)
    }

    fn act_with(
        &self,
        act: Act,
        prepare: impl FnOnce(&Binder<FakeKernel>),
    ) -> (String, u8, Vec<(String, String)>) {
        let b = match act {
            Act::Unit(b) | Act::Alone(b) | Act::Bind(b) | Act::Release(b) => b,
        };
        let binder = self.world.tool(owner(b));
        prepare(&binder);
        let named = self.names[usize::from(b)] && !matches!(act, Act::Alone(_));
        let listed = self.sets[usize::from(!b)] != NONE && named;
        let others: Vec<PathBuf> = listed
            .then(|| self.world.dir(owner(!b)))
            .into_iter()
            .collect();
        let set = self.sets[usize::from(b)];
        let new = self.replaced && matches!(act, Act::Bind(_));
        let device = set.disk.map(|disk| match disk {
            Disk::Ebs => DeviceRequest::ebs(self.bound_volume(b)),
            Disk::Nvme => DeviceRequest {
                kind: DeviceKind::Nvme,
                volume: self.bound_volume(b),
                serial: Some(stated(b, new)),
            },
            Disk::HddEbs => DeviceRequest {
                kind: DeviceKind::Hdd,
                volume: self.bound_volume(b),
                serial: None,
            },
            Disk::HddLocal => DeviceRequest {
                kind: DeviceKind::Hdd,
                volume: self.bound_volume(b),
                serial: Some(stated(b, new)),
            },
        });
        let peers: &[Ipv4Addr] = if b { &PEERS[..1] } else { &PEERS };
        let manifest = Fixture::manifest_of(&binder.host);
        let request = BindRequest {
            device,
            eni: set.eni.then_some(EniRequest {
                id: if b { ENI_B } else { super::super::fixture::ENI },
                peers,
                metadata: &self.metadata,
            }),
            posture: ALLOWLISTED,
            wc: &manifest,
            others: &others,
        };
        let result = match act {
            Act::Unit(_) | Act::Alone(_) => {
                binder.bind_earlier(&request).0.map(|_| "bound".to_owned())
            }
            Act::Bind(_) => binder.bind(&request).map(|_| "bound".to_owned()),
            Act::Release(_) => (binder.release_kept(&others).0).map(|released| match released {
                Released::Cleared { .. } => "cleared".to_owned(),
                other => format!("{other:?}"),
            }),
        };
        let writes = binder.kernel.writes.take();
        self.runs.replace(binder.kernel.runs.take());
        match result {
            Ok(line) => (line, 0, writes),
            Err(error) => {
                let waits = match &error {
                    BindError::Identity(IdentityError::NotFound | IdentityError::Namespaces(0)) => {
                        matches!(act, Act::Unit(_))
                    }
                    BindError::Lock(held) => held.kind() == io::ErrorKind::WouldBlock,
                    _ => false,
                };
                let again = waits && !matches!(act, Act::Release(_));
                let word = match &error {
                    BindError::EarlierBoot(_) => "Mappings(Boot)".to_owned(),
                    BindError::AlreadyBound { .. } => "AlreadyBound".to_owned(),
                    BindError::OtherOwner { bdf, record, .. } => {
                        format!("OtherOwner({} {record:?})", &bdf[8..])
                    }
                    BindError::EarlierRecord(EarlierRecord::ThisBoot) => {
                        "EarlierRecord(ThisBoot)".to_owned()
                    }
                    other => format!("{other}"),
                };
                (word, if again { 75 } else { 1 }, writes)
            }
        }
    }

    fn record(&self, b: bool) -> Option<Mappings> {
        (!self.world.gone(owner(b)))
            .then(|| Mappings::read(&mappings_path(&self.world.dir(owner(b)))).unwrap())
    }

    fn bound(&self, b: bool) -> bool {
        self.record(b).is_some_and(|record| {
            let on = |bdf: &str| self.world.driver(bdf).as_deref() == Some("vfio-pci");
            record.boot == self.boot
                && record.nvme.is_none_or(|nvme| on(&nvme.bdf))
                && record.eni.is_none_or(|eni| on(&eni.eni.bdf))
        })
    }

    fn key(&self) -> [u8; 2] {
        [false, true].map(|b| match self.record(b) {
            None => 0,
            Some(record) if record.boot != self.boot => 1,
            Some(_) if self.bound(b) => 2,
            Some(_) => 3,
        })
    }
}

struct Walk {
    sets: [Holds; 2],
    records: [Option<Vec<u8>>; 2],
    layout: Layout,
    replaced: bool,
    boot: &'static str,
}

fn devices(sets: [Holds; 2]) -> Vec<Device> {
    [false, true]
        .into_iter()
        .flat_map(|b| {
            let set = sets[usize::from(b)];
            let disk = set.disk.map(|_| Device::DiskOf(b));
            disk.into_iter().chain(set.eni.then_some(Device::EniOf(b)))
        })
        .collect()
}

fn first_boot(sets: [Holds; 2]) -> [Option<Vec<u8>>; 2] {
    let layout: Layout = (devices(sets).into_iter())
        .chain([Device::Root, Device::Primary])
        .map(|device| (device, Some(recorded(device))))
        .collect();
    let host = Host::new(sets, &layout, BOOT, false);
    for b in [false, true] {
        if sets[usize::from(b)] != NONE {
            let (line, status, _) = host.act(Act::Bind(b));
            assert_eq!(
                status, 0,
                "premise: {sets:?} binds on the first boot: {line}"
            );
        }
    }
    host.world.records()
}

impl Walk {
    fn host(&self) -> Host {
        let host = Host::new(self.sets, &self.layout, self.boot, self.replaced);
        for (b, record) in [false, true].into_iter().zip(&self.records) {
            if let Some(record) = record {
                let path = mappings_path(&host.world.dir(owner(b)));
                fs::write(&path, record).unwrap();
                let mode = std::os::unix::fs::PermissionsExt::from_mode(0o644);
                fs::set_permissions(&path, mode).unwrap();
            }
        }
        host
    }

    fn at(&self, device: Device) -> Option<&'static str> {
        self.layout.iter().find(|(d, _)| *d == device)?.1
    }

    fn whole(&self, b: bool) -> bool {
        let set = self.sets[usize::from(b)];
        set != NONE
            && (set.disk.is_none() || self.at(Device::DiskOf(b)).is_some())
            && (!set.eni || self.at(Device::EniOf(b)).is_some())
    }

    fn own(&self, b: bool) -> Vec<&'static str> {
        [Device::DiskOf(b), Device::EniOf(b)]
            .into_iter()
            .filter_map(|device| self.at(device))
            .collect()
    }

    fn typed(&self, host: &Host, act: Act) -> (String, u8) {
        let b = match act {
            Act::Unit(b) | Act::Alone(b) | Act::Bind(b) | Act::Release(b) => b,
        };
        let (line, status, writes) = host.act(act);
        let own = self.own(b);
        for (path, value) in &writes {
            let named = own.iter().any(|bdf| path.contains(bdf) || value == bdf);
            assert!(
                named,
                "WRONG DEVICE {:?} {:?} {act:?}: {path}={value}",
                self.sets, self.layout
            );
        }
        if status == 0 && !matches!(act, Act::Release(_)) {
            let record = host.record(b).unwrap();
            let named: BTreeSet<String> = (record.nvme.map(|nvme| nvme.bdf).into_iter())
                .chain(record.eni.map(|eni| eni.eni.bdf))
                .collect();
            let own: BTreeSet<String> = own.iter().map(|bdf| (*bdf).to_owned()).collect();
            assert_eq!(named, own, "WRONG RECORD {:?} {:?}", self.sets, self.layout);
        }
        if status != 0 {
            assert!(writes.is_empty(), "WROTE AND REFUSED {act:?}: {writes:?}");
        }
        (line, status)
    }

    fn reach(&self, acts: &[Act]) -> Option<Vec<Act>> {
        self.reach_for(acts, |host| {
            [false, true]
                .iter()
                .all(|&b| !self.whole(b) || host.bound(b))
        })
    }

    fn reach_for(&self, acts: &[Act], done: impl Fn(&Host) -> bool) -> Option<Vec<Act>> {
        let mut seen = BTreeSet::new();
        let mut queue = VecDeque::from([Vec::new()]);
        while let Some(path) = queue.pop_front() {
            for next in std::iter::once(None).chain(acts.iter().copied().map(Some)) {
                let host = self.host();
                for &act in &path {
                    self.typed(&host, act);
                }
                if let Some(act) = next {
                    let (Act::Unit(b) | Act::Alone(b) | Act::Bind(b) | Act::Release(b)) = act;
                    if self.sets[usize::from(b)] == NONE || host.key()[usize::from(b)] == 2 {
                        continue;
                    }
                    if self.typed(&host, act).1 != 0 {
                        continue;
                    }
                }
                let mut taken = path.clone();
                taken.extend(next);
                if done(&host) {
                    return Some(taken);
                }
                if seen.insert(host.key()) && next.is_some() {
                    queue.push_back(taken);
                }
            }
        }
        None
    }

    fn firsts(&self) -> String {
        let acts = [
            Act::Unit(false),
            Act::Bind(false),
            Act::Release(false),
            Act::Unit(true),
            Act::Bind(true),
            Act::Release(true),
        ];
        let lines: Vec<String> = (acts.into_iter())
            .filter(
                |(Act::Unit(b) | Act::Alone(b) | Act::Bind(b) | Act::Release(b))| {
                    self.sets[usize::from(*b)] != NONE
                },
            )
            .map(|act| {
                let (line, status) = self.typed(&self.host(), act);
                format!("{act:?} {line} {status}")
            })
            .collect();
        lines.join("; ")
    }
}

fn layouts(devices: &[Device], places: &[&'static str], movable: &[Device]) -> Vec<Layout> {
    let mut all: Vec<Layout> = vec![Vec::new()];
    for (index, &device) in devices.iter().enumerate() {
        all = (all.into_iter())
            .flat_map(|taken| {
                let free = places
                    .iter()
                    .copied()
                    .filter(|at| taken.iter().all(|(_, held)| *held != Some(*at)))
                    .map(Some)
                    .chain([Some(SPARES[index]), None]);
                free.map(|at| {
                    let mut next = taken.clone();
                    next.push((device, at));
                    next
                })
                .collect::<Vec<_>>()
            })
            .collect();
    }
    for device in [Device::Root, Device::Primary] {
        all = (all.into_iter())
            .flat_map(|taken| {
                let moved: Vec<&'static str> = (places.iter().copied())
                    .filter(|at| {
                        movable.contains(&device)
                            && taken.iter().all(|(_, held)| *held != Some(*at))
                    })
                    .collect();
                std::iter::once(recorded(device))
                    .chain(moved)
                    .map(|at| {
                        let mut next = taken.clone();
                        next.push((device, Some(at)));
                        next
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    all
}

fn named(at: Option<&str>) -> &'static str {
    match at {
        None => "absent",
        Some(X) => "X",
        Some(Y) => "Y",
        Some(E) => "E",
        Some(F) => "F",
        Some(ROOT_AT | PRIMARY_AT) => "own",
        Some(_) => "free",
    }
}

fn walked(sets: [Holds; 2], movable: &[Device], replaced: bool) {
    let records = first_boot(sets);
    let held = devices(sets);
    let places: Vec<&'static str> = held.iter().map(|&device| recorded(device)).collect();
    let layouts = layouts(&held, &places, movable);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().unwrap().get();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(layout) = layouts.get(index) else {
                        return;
                    };
                    let walk = Walk {
                        sets,
                        records: records.clone(),
                        layout: layout.clone(),
                        replaced,
                        boot: LATER_BOOT,
                    };
                    let pages = [
                        Act::Unit(false),
                        Act::Bind(false),
                        Act::Release(false),
                        Act::Bind(true),
                        Act::Release(true),
                    ];
                    let every: Vec<Act> = pages.into_iter().chain([Act::Unit(true)]).collect();
                    let by_page = walk.reach(&pages);
                    let by_every = walk.reach(&every);
                    let alone: Vec<Act> = (every.iter().copied())
                        .chain([Act::Alone(false), Act::Alone(true)])
                        .collect();
                    let by_alone = walk.reach(&alone);
                    let shown: Vec<String> = (layout.iter())
                        .map(|(device, at)| format!("{device:?}@{}", named(*at)))
                        .collect();
                    println!(
                        "ROW | {:?} | {} | replaced {replaced} | whole {} {} | page {by_page:?} | every {by_every:?} | alone {by_alone:?} | {}",
                        sets,
                        shown.join(" "),
                        walk.whole(false),
                        walk.whole(true),
                        walk.firsts()
                    );
                }
            });
        }
    });
    println!(
        "COUNT | {sets:?} | {movable:?} | replaced {replaced} | {}",
        layouts.len()
    );
}

const BOTH: [Device; 2] = [Device::Root, Device::Primary];
const EBS: Holds = holds(Disk::Ebs, false);
const EBS_ENI: Holds = holds(Disk::Ebs, true);
const NVME: Holds = holds(Disk::Nvme, false);
const HDD: Holds = holds(Disk::HddEbs, false);
const HDD_LOCAL: Holds = holds(Disk::HddLocal, false);

#[test]
fn stopped_one_owner() {
    for set in [EBS, EBS_ENI, NVME, HDD, HDD_LOCAL, ENI_ALONE] {
        walked([set, NONE], &BOTH, false);
    }
}

#[test]
fn stopped_one_owner_with_a_new_disk() {
    for set in [NVME, HDD_LOCAL] {
        walked([set, NONE], &BOTH, true);
    }
}

#[test]
fn stopped_two_owners_of_volumes() {
    for sets in [[EBS, EBS], [EBS, HDD]] {
        walked(sets, &BOTH, false);
    }
}

#[test]
fn stopped_two_owners_of_two_kinds() {
    for sets in [[EBS, NVME], [NVME, EBS], [NVME, NVME], [EBS, HDD_LOCAL]] {
        walked(sets, &BOTH, false);
        walked(sets, &BOTH, true);
    }
}

#[test]
fn stopped_two_owners_and_one_interface() {
    for sets in [[EBS_ENI, EBS], [EBS, EBS_ENI], [EBS, ENI_ALONE]] {
        walked(sets, &BOTH, false);
    }
}

#[test]
fn stopped_two_owners_and_two_interfaces() {
    walked([EBS_ENI, EBS_ENI], &[], false);
}

#[test]
fn stopped_two_owners_with_interfaces() {
    for sets in [
        [EBS_ENI, EBS],
        [EBS, EBS_ENI],
        [EBS_ENI, EBS_ENI],
        [EBS_ENI, ENI_ALONE],
    ] {
        walked(sets, &[], false);
    }
    walked([EBS_ENI, NVME], &[], true);
}

fn leaked(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}
