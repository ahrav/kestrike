use std::panic::{AssertUnwindSafe, catch_unwind, panic_any};

use super::super::super::replay_control;
use super::*;

const THIRD_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000003";

#[derive(Debug, Clone, Copy)]
struct Killed;

type Placed<'a> = ([Holds; 2], &'a [(Device, &'static str)]);

#[derive(Debug, Clone)]
enum Cut {
    Ahead(&'static str),
    Behind(&'static str),
    FailedThenAhead(&'static str, &'static str),
    FailedThenBehind(&'static str, &'static str),
}

fn walk(sets: [Holds; 2], places: &[(Device, &'static str)], replaced: bool) -> Walk {
    let mut layout: Layout = places
        .iter()
        .map(|&(device, at)| (device, Some(at)))
        .collect();
    for device in [Device::Root, Device::Primary] {
        if layout.iter().all(|(held, _)| *held != device) {
            layout.push((device, Some(recorded(device))));
        }
    }
    Walk {
        sets,
        records: first_boot(sets),
        layout,
        replaced,
        boot: LATER_BOOT,
    }
}

const PAGES: [Act; 5] = [
    Act::Unit(false),
    Act::Bind(false),
    Act::Release(false),
    Act::Bind(true),
    Act::Release(true),
];

const EVERY: [Act; 6] = [
    Act::Unit(false),
    Act::Bind(false),
    Act::Release(false),
    Act::Unit(true),
    Act::Bind(true),
    Act::Release(true),
];

#[test]
fn two_owners_whose_devices_exchanged_their_addresses_both_bind_by_some_order_of_their_acts() {
    let exchanged = [(Device::DiskOf(false), Y), (Device::DiskOf(true), X)];
    let one_pair = walk([EBS, EBS], &exchanged, false);
    assert_eq!(
        one_pair.reach(&PAGES),
        Some(vec![Act::Release(true), Act::Unit(false), Act::Bind(true)]),
        "control: two volumes of one PCI pair"
    );
    let two_pairs = walk([EBS, NVME], &exchanged, false);
    assert!(
        two_pairs.reach(&EVERY).is_some(),
        "a volume and an instance storage disk: {}",
        two_pairs.firsts()
    );
}

#[test]
fn a_volume_that_came_back_at_the_address_of_a_replaced_disk_binds() {
    let bound = |host: &Host| host.bound(false);
    for at in [X, SPARES[1]] {
        let beside = [
            (Device::DiskOf(false), X),
            (Device::DiskOf(true), SPARES[1]),
        ];
        let control = walk([EBS, NVME], &beside, true);
        assert!(control.reach_for(&EVERY, bound).is_some(), "control");
        let places = [(Device::DiskOf(false), Y), (Device::DiskOf(true), at)];
        let walk = walk([EBS, NVME], &places, true);
        assert!(
            walk.reach_for(&EVERY, bound).is_some(),
            "the new disk at {at}: {}",
            walk.firsts()
        );
    }
}

#[test]
fn an_owner_bound_by_hand_whose_volume_came_back_at_another_address_binds_by_step_3() {
    let step_3 = [Act::Bind(false), Act::Release(false)];
    let at_its_own = walk([EBS, NONE], &[(Device::DiskOf(false), X)], false);
    assert_eq!(
        at_its_own.reach(&step_3),
        Some(vec![Act::Release(false), Act::Bind(false)]),
        "control: the volume at its recorded address"
    );
    let moved = walk([EBS, NONE], &[(Device::DiskOf(false), Z)], false);
    assert_eq!(
        moved.reach(&[Act::Unit(false)]),
        Some(vec![Act::Unit(false)]),
        "control: the same bind with --earlier-boot"
    );
    assert!(
        moved.reach(&step_3).is_some(),
        "the volume at another address: {}",
        moved.firsts()
    );
}

fn state(host: &Host, own: &[&'static str]) -> String {
    let record = host.record(false).map_or("none".to_owned(), |record| {
        let boot = record.boot[record.boot.len() - 1..].to_owned();
        let disk = record.nvme.map(|nvme| nvme.bdf[8..].to_owned());
        let eni = record.eni.map(|eni| eni.eni.bdf[8..].to_owned());
        format!("boot{boot} {disk:?} {eni:?}")
    });
    let shown: Vec<String> = (own.iter())
        .map(|bdf| {
            let driver = host.world.driver(bdf).unwrap_or_else(|| "none".to_owned());
            let held = host.world.fixture.host.driver_override(bdf).flatten();
            format!("{} {driver}/{}", &bdf[8..], held.as_deref().unwrap_or("-"))
        })
        .collect();
    format!("record {record} | {}", shown.join(", "))
}

fn killed(host: &Host, cut: &Cut) {
    let die = || -> Box<dyn FnOnce()> { Box::new(|| panic_any(Killed)) };
    let (failed, phase, write) = match cut {
        Cut::Ahead(phase) => (None, Some(*phase), None),
        Cut::Behind(write) => (None, None, Some(*write)),
        Cut::FailedThenAhead(failed, phase) => (Some(*failed), Some(*phase), None),
        Cut::FailedThenBehind(failed, write) => (Some(*failed), None, Some(*write)),
    };
    let ahead = phase.map(|phase| replay_control::ahead_of(phase, || panic_any(Killed)));
    let ended = catch_unwind(AssertUnwindSafe(|| {
        host.act_with(Act::Unit(false), |binder| {
            binder.kernel.fail.replace(failed);
            binder
                .kernel
                .after_write
                .replace(write.map(|write| (write, die())));
        })
    }));
    drop(ahead);
    let payload = ended.expect_err(&format!("premise: the start ends at {cut:?}"));
    assert!(payload.is::<Killed>(), "premise: {cut:?}");
}

fn unit(walk: &Walk, host: &Host, from: usize) -> (Vec<String>, &'static str) {
    let mut lines = Vec::new();
    for start in from..=4 {
        let (line, status) = walk.typed(host, Act::Unit(false));
        lines.push(format!("start {start}: {line} {status}"));
        match status {
            0 => return (lines, "active"),
            75 => {}
            _ => return (lines, "failed"),
        }
    }
    (lines, "failed")
}

pub(super) fn leaked(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn cuts(disk: &str, eni: Option<&str>) -> Vec<Cut> {
    let phases = [
        "owner",
        "readRecord",
        "bindPreflight",
        "deviceLock",
        "consultRecords",
        "publish",
        "secondCapture",
    ];
    let mut cuts: Vec<Cut> = phases.into_iter().map(Cut::Ahead).collect();
    let forward = |bdf: &str, kernel: &str| {
        [
            leaked(format!("{bdf}/driver_override=vfio-pci")),
            leaked(format!("{kernel}/unbind={bdf}")),
            leaked(format!("vfio-pci/bind={bdf}")),
        ]
    };
    let back = |bdf: &str, kernel: &str| {
        [
            leaked(format!("vfio-pci/unbind={bdf}")),
            leaked(format!("{bdf}/driver_override={kernel}")),
            leaked(format!("{kernel}/bind={bdf}")),
            leaked(format!("{bdf}/driver_override=\n")),
        ]
    };
    let disk_writes = forward(disk, "nvme");
    cuts.extend(disk_writes.map(Cut::Behind));
    cuts.push(Cut::FailedThenAhead(disk_writes[1], "republish"));
    if let Some(eni) = eni {
        cuts.push(Cut::Ahead("resolveHops"));
        let eni_writes = forward(eni, "ena");
        cuts.extend(eni_writes.map(Cut::Behind));
        for write in back(disk, "nvme") {
            cuts.push(Cut::FailedThenBehind(eni_writes[1], write));
        }
        cuts.push(Cut::FailedThenAhead(eni_writes[1], "republish"));
    }
    cuts
}

#[test]
fn starts_behind_a_start_that_was_killed_and_behind_a_second_stop() {
    let alone = [(Device::DiskOf(false), X)];
    let moved = [(Device::DiskOf(false), Z)];
    let pair = [(Device::DiskOf(false), X), (Device::EniOf(false), E)];
    let crossed = [(Device::DiskOf(false), E), (Device::EniOf(false), X)];
    let worlds: [Placed<'_>; 4] = [
        ([EBS, NONE], &alone),
        ([EBS, NONE], &moved),
        ([EBS_ENI, NONE], &pair),
        ([EBS_ENI, NONE], &crossed),
    ];
    for (sets, places) in worlds {
        let walk = walk(sets, places, false);
        let eni = places.get(1).map(|(_, at)| *at);
        for cut in cuts(places[0].1, eni) {
            let host = walk.host();
            killed(&host, &cut);
            let own = walk.own(false);
            let behind = state(&host, &own);
            let (lines, ended) = unit(&walk, &host, 2);
            let stood = state(&host, &own);
            let again = Walk {
                records: host.world.records(),
                layout: vec![
                    (Device::DiskOf(false), Some(SPARES[2])),
                    (Device::EniOf(false), eni.map(|_| SPARES[3])),
                    (Device::Root, Some(places[0].1)),
                    (Device::Primary, Some(eni.unwrap_or(PRIMARY_AT))),
                ],
                boot: THIRD_BOOT,
                ..Walk {
                    sets,
                    records: [None, None],
                    layout: Vec::new(),
                    replaced: false,
                    boot: THIRD_BOOT,
                }
            };
            let third = again.host();
            let (next, last) = unit(&again, &third, 1);
            println!(
                "KILL | {sets:?} | {places:?} | {cut:?} | {behind} | {} -> {ended} | {stood} | stopped again: {} -> {last}",
                lines.join("; "),
                next.join("; ")
            );
        }
    }
}

#[test]
fn starts_beside_a_device_that_arrives_late() {
    let sets = [EBS_ENI, EBS];
    for (late, held) in [
        (Device::DiskOf(false), (Device::EniOf(false), E)),
        (Device::EniOf(false), (Device::DiskOf(false), X)),
    ] {
        for at in [recorded(late), Z, Y] {
            for ahead_of in 2..=5 {
                let absent = walk(sets, &[held, (Device::DiskOf(true), SPARES[1])], false);
                let mut host = absent.host();
                let mut lines = Vec::new();
                let mut ended = "failed";
                for start in 1..ahead_of {
                    let (line, status) = absent.typed(&host, Act::Unit(false));
                    lines.push(format!("start {start}: {line} {status}"));
                    if status != 75 {
                        break;
                    }
                }
                host.place(late, at);
                let mut layout = absent.layout.clone();
                layout.push((late, Some(at)));
                let present = Walk {
                    layout,
                    records: absent.records.clone(),
                    ..absent
                };
                let spent = lines.last().is_some_and(|line| !line.ends_with("75"));
                if !spent && ahead_of <= 4 {
                    let (next, last) = unit(&present, &host, ahead_of);
                    lines.extend(next);
                    ended = last;
                }
                let stood = state(&host, &present.own(false));
                let by_hand = match ended {
                    "failed" => {
                        let (next, last) = unit(&present, &host, 1);
                        format!("{} -> {last}", next.join("; "))
                    }
                    _ => "-".to_owned(),
                };
                println!(
                    "LATE | {late:?} at {} ahead of start {ahead_of} | {} -> {ended} | {stood} | by hand: {by_hand}",
                    named(Some(at)),
                    lines.join("; ")
                );
            }
        }
    }
}

#[test]
fn starts_behind_a_start_that_was_refused_behind_its_record() {
    let sets = [EBS_ENI, NONE];
    for places in [
        [(Device::DiskOf(false), X), (Device::EniOf(false), E)],
        [(Device::DiskOf(false), E), (Device::EniOf(false), X)],
        [(Device::DiskOf(false), Z), (Device::EniOf(false), Y)],
    ] {
        let walk = walk(sets, &places, false);
        let (disk, eni) = (places[0].1, places[1].1);
        for (failed, ignored) in [
            (format!("{disk}/driver_override=vfio-pci"), None),
            (format!("nvme/unbind={disk}"), None),
            (format!("vfio-pci/bind={disk}"), None),
            (format!("{eni}/driver_override=vfio-pci"), None),
            (format!("ena/unbind={eni}"), None),
            (format!("vfio-pci/bind={disk}"), Some("nvme/bind")),
            (format!("ena/unbind={eni}"), Some("nvme/bind")),
        ] {
            let host = walk.host();
            let failed = leaked(failed);
            let (line, status, _) = host.act_with(Act::Unit(false), |binder| {
                binder.kernel.fail.replace(Some(failed));
                binder.kernel.ignore.replace(ignored);
            });
            let own = walk.own(false);
            let behind = state(&host, &own);
            let (next, ended) = unit(&walk, &host, 1);
            let again = Walk {
                sets,
                records: host.world.records(),
                layout: vec![
                    (Device::DiskOf(false), Some(SPARES[2])),
                    (Device::EniOf(false), Some(SPARES[3])),
                    (Device::Root, Some(disk)),
                    (Device::Primary, Some(eni)),
                ],
                replaced: false,
                boot: THIRD_BOOT,
            };
            let last = match host.bound(false) {
                true => "-".to_owned(),
                false => {
                    let (lines, last) = unit(&again, &again.host(), 1);
                    format!("{} -> {last}", lines.join("; "))
                }
            };
            println!(
                "REFUSED | {places:?} | {failed} ignored {ignored:?} | {} {status} | {behind} | by hand: {} -> {ended} | stopped again: {last}",
                line.split(';').next().unwrap(),
                next.join("; ")
            );
        }
    }
}

#[test]
#[should_panic(expected = "WRONG DEVICE")]
fn negative_control_a_write_outside_the_owner_s_addresses_fails_the_walk() {
    let stands = walk([EBS, NONE], &[(Device::DiskOf(false), X)], false);
    let judged = walk([EBS, NONE], &[(Device::DiskOf(false), Z)], false);
    judged.typed(&stands.host(), Act::Unit(false));
}

#[derive(Debug, Clone, Copy)]
enum Wait {
    OwnerLock,
    DeviceLock,
    LeavesNvme,
    NamespaceGone,
}

#[test]
fn starts_behind_a_start_that_waits_ahead_of_its_record_and_behind_it() {
    for wait in [
        Wait::OwnerLock,
        Wait::DeviceLock,
        Wait::LeavesNvme,
        Wait::NamespaceGone,
    ] {
        for at in [X, Z] {
            for next in [at, SPARES[2], Y] {
                let sets = [EBS, EBS];
                let beside = (Device::DiskOf(true), SPARES[1]);
                let first = walk(sets, &[(Device::DiskOf(false), at), beside], false);
                let mut host = first.host();
                let fixture = &host.world.fixture;
                let name = host.world.at[at].clone();
                let class = fixture.host.sys.join("class/nvme").join(&name);
                let place = match wait {
                    Wait::NamespaceGone => class.join(format!("{name}n1")),
                    _ => class,
                };
                let aside = fixture.root.join("aside");
                let owner = matches!(wait, Wait::OwnerLock)
                    .then(|| super::super::super::lock::OwnerLock::acquire(&fixture.state_dir()));
                let device = matches!(wait, Wait::DeviceLock).then(|| fixture.lock_device(at));
                let ahead = matches!(wait, Wait::LeavesNvme | Wait::NamespaceGone).then(|| {
                    let (from, to) = (place.clone(), aside.clone());
                    replay_control::ahead_of("secondCapture", move || {
                        fs::rename(from, to).unwrap();
                    })
                });
                let (line, status) = first.typed(&host, Act::Unit(false));
                drop((owner, device, ahead));
                assert_eq!(status, 75, "{wait:?} at {at}: {line}");
                let behind = state(&host, &[at]);
                if aside.exists() {
                    fs::rename(&aside, &place).unwrap();
                }
                host.world.leave(at);
                host.place(Device::DiskOf(false), next);
                let second = walk(sets, &[(Device::DiskOf(false), next), beside], false);
                let (lines, ended) = unit(&second, &host, 2);
                println!(
                    "WAIT | {wait:?} | at {} then {} | start 1: {line} {status} | {behind} | {} -> {ended} | {}",
                    named(Some(at)),
                    named(Some(next)),
                    lines.join("; "),
                    state(&host, &[next])
                );
            }
        }
    }
}

#[test]
fn a_volume_that_another_owner_s_record_of_an_earlier_boot_names_at_another_address_binds() {
    let sets = [EBS, EBS];
    let mut taken_over = walk(sets, &[(Device::DiskOf(false), Z)], false);
    let [own, _] = taken_over.records.clone();
    taken_over.records = [None, own];
    let host = taken_over.host();
    let (line, status) = taken_over.typed(&host, Act::Bind(false));
    assert_eq!((line.as_str(), status), ("bound", 0));
    let mut in_place = walk(sets, &[(Device::DiskOf(false), X)], false);
    in_place.records = taken_over.records.clone();
    let (line, status) = in_place.typed(&in_place.host(), Act::Bind(false));
    assert_eq!((line.as_str(), status), ("OtherOwner(1f.0)", 1));
}
