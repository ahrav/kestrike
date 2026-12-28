use super::super::super::aside::move_kept;
use super::super::super::replay_control;
use super::starts::leaked;
use super::*;

const NAMINGS: [(&str, [bool; 2]); 4] = [
    ("neither", [false, false]),
    ("A names B", [true, false]),
    ("B names A", [false, true]),
    ("both", [true, true]),
];

const PAIR: [Holds; 2] = [EBS, EBS];
const PAIR_WITH_ENIS: [Holds; 2] = [EBS_ENI, EBS_ENI];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Attached,
    AttachedAndServing,
    Bound,
    NextBoot,
    NextBootFirstBound,
    NextBootSecondBound,
    NextBootExchanged,
    NextBootSecondAbsent,
    FirstLeftSecondAtItsAddress,
    SecondBoundAtTheFirstSAddress,
    SecondServesAtTheFirstSAddress,
    SecondDirectoryGone,
    SecondDirectoryNotMade,
    SecondOfAnotherFormat,
}

const STAGES: [Stage; 14] = [
    Stage::Attached,
    Stage::AttachedAndServing,
    Stage::Bound,
    Stage::NextBoot,
    Stage::NextBootFirstBound,
    Stage::NextBootSecondBound,
    Stage::NextBootExchanged,
    Stage::NextBootSecondAbsent,
    Stage::FirstLeftSecondAtItsAddress,
    Stage::SecondBoundAtTheFirstSAddress,
    Stage::SecondServesAtTheFirstSAddress,
    Stage::SecondDirectoryGone,
    Stage::SecondDirectoryNotMade,
    Stage::SecondOfAnotherFormat,
];

pub(super) fn placed(sets: [Holds; 2], a: Option<&'static str>, b: Option<&'static str>) -> Layout {
    let mut layout: Layout = Vec::new();
    layout.push((Device::DiskOf(false), a));
    layout.push((Device::DiskOf(true), b));
    for owner in [false, true] {
        if sets[usize::from(owner)].eni {
            let eni = Device::EniOf(owner);
            layout.push((eni, Some(recorded(eni))));
        }
    }
    for device in [Device::Root, Device::Primary] {
        layout.push((device, Some(recorded(device))));
    }
    layout
}

pub(super) fn later(sets: [Holds; 2], a: Option<&'static str>, b: Option<&'static str>) -> Host {
    Walk {
        sets,
        records: first_boot(sets),
        layout: placed(sets, a, b),
        replaced: false,
        boot: LATER_BOOT,
    }
    .host()
}

fn must(host: &Host, act: Act) {
    let (line, status, _) = host.act(act);
    assert_eq!(status, 0, "premise: {act:?}: {line}");
}

fn staged(sets: [Holds; 2], stage: Stage) -> Host {
    let today = |a, b| Host::new(sets, &placed(sets, a, b), BOOT, false);
    let mut host = match stage {
        Stage::Attached | Stage::AttachedAndServing | Stage::SecondDirectoryNotMade => {
            let host = today(Some(X), Some(Y));
            must(&host, Act::Bind(false));
            host
        }
        Stage::Bound => {
            let host = today(Some(X), Some(Y));
            must(&host, Act::Bind(false));
            must(&host, Act::Bind(true));
            host
        }
        Stage::NextBoot | Stage::SecondDirectoryGone | Stage::SecondOfAnotherFormat => {
            later(sets, Some(X), Some(Y))
        }
        Stage::NextBootFirstBound => {
            let host = later(sets, Some(X), Some(Y));
            must(&host, Act::Unit(false));
            host
        }
        Stage::NextBootSecondBound => {
            let host = later(sets, Some(X), Some(Y));
            must(&host, Act::Release(true));
            must(&host, Act::Bind(true));
            host
        }
        Stage::NextBootExchanged => later(sets, Some(Y), Some(X)),
        Stage::NextBootSecondAbsent => later(sets, Some(X), None),
        Stage::FirstLeftSecondAtItsAddress
        | Stage::SecondBoundAtTheFirstSAddress
        | Stage::SecondServesAtTheFirstSAddress => {
            let mut host = today(Some(X), None);
            must(&host, Act::Bind(false));
            host.world.leave(X);
            host.place(Device::DiskOf(true), X);
            host
        }
    };
    let second = host.world.dir(Owner::B);
    match stage {
        Stage::AttachedAndServing => host.world.fixture.hold(&host.world.group_node(X)),
        Stage::SecondBoundAtTheFirstSAddress | Stage::SecondServesAtTheFirstSAddress => {
            host.names = [false, false];
            must(&host, Act::Bind(true));
            if stage == Stage::SecondServesAtTheFirstSAddress {
                host.world.fixture.hold(&host.world.group_node(X));
            }
        }
        Stage::SecondDirectoryGone | Stage::SecondDirectoryNotMade => {
            fs::remove_dir_all(second).unwrap();
        }
        Stage::SecondOfAnotherFormat => {
            let path = mappings_path(&second);
            let text = fs::read_to_string(&path).unwrap();
            fs::write(&path, text.replacen("format=4\n", "format=5\n", 1)).unwrap();
        }
        _ => {}
    }
    host
}

pub(super) fn records(host: &Host) -> [Option<Vec<u8>>; 2] {
    [Owner::A, Owner::B].map(|owner| fs::read(mappings_path(&host.world.dir(owner))).ok())
}

fn drivers(host: &Host) -> String {
    let shown = [X, Y, E, F].map(|bdf| {
        let driver = host.world.driver(bdf).unwrap_or_else(|| "-".to_owned());
        format!("{}={driver}", named(Some(bdf)))
    });
    shown.join(" ")
}

fn volume_at(stage: Stage, bdf: &str) -> Option<bool> {
    let (a, b) = match stage {
        Stage::NextBootExchanged => (Some(Y), Some(X)),
        Stage::NextBootSecondAbsent => (Some(X), None),
        Stage::FirstLeftSecondAtItsAddress
        | Stage::SecondBoundAtTheFirstSAddress
        | Stage::SecondServesAtTheFirstSAddress => (None, Some(X)),
        _ => (Some(X), Some(Y)),
    };
    [(a, false), (b, true), (Some(E), false), (Some(F), true)]
        .into_iter()
        .find_map(|(at, owner)| (at == Some(bdf)).then_some(owner))
}

#[test]
fn second_owner_each_act_under_each_naming() {
    each_act(PAIR);
}

#[test]
fn second_owner_with_interfaces_each_act_under_each_naming() {
    each_act(PAIR_WITH_ENIS);
}

fn each_act(sets: [Holds; 2]) {
    for stage in STAGES {
        for (naming, names) in NAMINGS {
            for b in [false, true] {
                for act in [Act::Bind(b), Act::Unit(b), Act::Release(b)] {
                    let mut host = staged(sets, stage);
                    host.names = names;
                    let before = records(&host);
                    let stood = drivers(&host);
                    let (line, status, writes) = host.act(act);
                    let behind = records(&host);
                    let foreign: Vec<&(String, String)> = (writes.iter())
                        .filter(|(path, value)| {
                            [X, Y, E, F].into_iter().any(|bdf| {
                                (path.contains(bdf) || value == bdf)
                                    && volume_at(stage, bdf) == Some(!b)
                            })
                        })
                        .collect();
                    let runs = host.runs.take();
                    let interface = if b { "ens6" } else { "ens7" };
                    let named: Vec<&String> = (runs.iter())
                        .filter(|run| run.split_whitespace().any(|word| word == interface))
                        .collect();
                    assert!(named.is_empty(), "{stage:?} {naming} {act:?}: {named:?}");
                    if b {
                        let held = foreign.is_empty() && before[0] == behind[0];
                        assert!(held, "{stage:?} {naming} {act:?}: {writes:?}");
                    }
                    println!(
                        "TABLE | {sets:?} | {stage:?} | {naming} | {act:?} | {line} {status} | {stood} -> {} | other record {} | foreign writes {foreign:?}",
                        drivers(&host),
                        if before[usize::from(!b)] == behind[usize::from(!b)] {
                            "kept"
                        } else {
                            "CHANGED"
                        },
                    );
                }
                let host = staged(sets, stage);
                let before = records(&host);
                let mut told = Vec::new();
                let dir = host.world.dir(owner(b));
                let ended = move_kept(&dir, &mut |line| told.push(line));
                let same = records(&host) == before;
                if naming == "both" {
                    println!(
                        "TABLE | {sets:?} | {stage:?} | any | MoveKept({b}) | {} | records kept {same} | {told:?}",
                        match ended {
                            Ok(moved) => format!("moved {moved}"),
                            Err(_) => "refused".to_owned(),
                        }
                    );
                }
            }
        }
    }
}

const UNIT: &str = include_str!("../../../../kestrike-bind.service");

pub(super) const PAGE_OF_THE_BIND: &str = "../../docs/runbooks/failover/RB-bind-volume.md";

pub(super) fn page_of(path: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    let text = fs::read_to_string(path).unwrap();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn between<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
    let (_, behind) = (text.split_once(from)).unwrap_or_else(|| panic!("the page holds {from:?}"));
    behind.split_once(to).unwrap().0
}

pub(super) fn unit_state(first: u8) -> &'static str {
    let stays = ["Type=oneshot", "RemainAfterExit=yes"]
        .iter()
        .all(|line| UNIT.lines().any(|held| held == *line));
    match (first, stays) {
        (0, true) => "active",
        (0, false) => "inactive",
        _ => "failed",
    }
}

fn beside(host: Host, at: &'static str, step: Result<&'static str, &'static str>) -> [String; 2] {
    let host = std::rc::Rc::new(host);
    let second = std::rc::Rc::new(std::cell::RefCell::new("not reached".to_owned()));
    let run = {
        let (host, second) = (host.clone(), second.clone());
        move || {
            let (line, status, _) = host.act(Act::Unit(true));
            second.replace(format!("{line} {status}"));
        }
    };
    let (line, status) = match step {
        Ok(phase) => {
            let ahead = replay_control::ahead_of(phase, run);
            let (line, status, _) = host.act(Act::Unit(false));
            drop(ahead);
            (line, status)
        }
        Err(write) => {
            let write = leaked(match write {
                "driver_override=vfio-pci" => format!("{at}/{write}"),
                _ => format!("{write}={at}"),
            });
            let (line, status, _) = host.act_with(Act::Unit(false), |binder| {
                let act: Box<dyn FnOnce()> = Box::new(run);
                binder.kernel.after_write.replace(Some((write, act)));
            });
            (line, status)
        }
    };
    let second = second.borrow().clone();
    [
        format!("{line} {status} bound {}", host.bound(false)),
        format!("{second} bound {}", host.bound(true)),
    ]
}

#[test]
fn a_unit_for_each_owner_binds_beside_the_other_s_run_at_each_of_its_steps() {
    let steps = [
        Ok("owner"),
        Ok("readRecord"),
        Ok("bindPreflight"),
        Ok("deviceLock"),
        Ok("consultRecords"),
        Ok("consultRead"),
        Ok("publish"),
        Ok("secondCapture"),
        Err("driver_override=vfio-pci"),
        Err("nvme/unbind"),
        Err("vfio-pci/bind"),
    ];
    let mut barred = 0;
    for sets in [PAIR, PAIR_WITH_ENIS] {
        for (a, b, in_place) in [(X, Y, true), (Z, Y, true), (X, Z, true), (Y, X, false)] {
            for step in steps {
                let ends = beside(later(sets, Some(a), Some(b)), a, step);
                println!(
                    "BESIDE | {sets:?} | {a} {b} | {step:?} | {} | {}",
                    ends[0], ends[1]
                );
                let both = ends.iter().all(|end| end == "bound 0 bound true");
                if in_place {
                    assert!(both, "{sets:?} {a} {b} {step:?}: {ends:?}");
                }
                barred += u32::from(!both);
            }
        }
    }
    println!("BESIDE | not both bound: {barred}");
}
