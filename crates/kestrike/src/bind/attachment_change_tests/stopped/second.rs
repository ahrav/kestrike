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

fn placed(sets: [Holds; 2], a: Option<&'static str>, b: Option<&'static str>) -> Layout {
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

fn later(sets: [Holds; 2], a: Option<&'static str>, b: Option<&'static str>) -> Host {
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

fn records(host: &Host) -> [Option<Vec<u8>>; 2] {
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
const PAGE: &str = "../../docs/runbooks/failover/RB-bind-volume.md";

fn page() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(PAGE);
    let text = fs::read_to_string(path).unwrap();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn between<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
    let (_, behind) = (text.split_once(from)).unwrap_or_else(|| panic!("the page holds {from:?}"));
    behind.split_once(to).unwrap().0
}

fn unit_state(first: u8) -> &'static str {
    let stays = ["Type=oneshot", "RemainAfterExit=yes"]
        .iter()
        .all(|line| UNIT.lines().any(|held| held == *line));
    match (first, stays) {
        (0, true) => "active",
        (0, false) => "inactive",
        _ => "failed",
    }
}

fn step_3_admits_the_release(state: &str) -> bool {
    let page = page();
    let gate = "Where the unit `kestrike-bind.service` is installed";
    let scope = between(&page, gate, "run that command only while");
    assert_eq!(scope, ", ", "the gate names a directory: read it again");
    let shown = between(
        &page,
        "run that command only while `systemctl show kestrike-bind.service -p ActiveState` prints ",
        " and `systemctl list-jobs",
    );
    shown.contains(&format!("`{state}`"))
}

fn second_by_step_3(host: &Host, state: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut typed = |act| {
        let (line, status, _) = host.act(act);
        lines.push(format!("{act:?} {line} {status}"));
        status
    };
    if typed(Act::Bind(true)) != 0 {
        if step_3_admits_the_release(state) {
            if typed(Act::Release(true)) == 0 {
                typed(Act::Bind(true));
            }
        } else {
            lines.push(format!("no release: the unit reads {state}"));
        }
    }
    lines
}

#[test]
fn a_second_owner_binds_by_step_3_in_a_boot_whose_unit_bound_the_first() {
    let barred = later(PAIR, None, Some(Y));
    let (_, first, _) = barred.act(Act::Unit(false));
    assert_eq!((first, unit_state(first)), (75, "failed"));
    second_by_step_3(&barred, unit_state(first));
    assert!(
        barred.bound(true),
        "control: a unit that ended failed admits the release"
    );

    let host = later(PAIR, Some(X), Some(Y));
    let (_, first, _) = host.act(Act::Unit(false));
    assert_eq!((first, unit_state(first)), (0, "active"));
    let stood = records(&host)[0].clone();
    let lines = second_by_step_3(&host, unit_state(first));

    let past = later(PAIR, Some(X), Some(Y));
    must(&past, Act::Unit(false));
    for act in [Act::Release(true), Act::Bind(true)] {
        let (line, status, writes) = past.act(act);
        assert_eq!(status, 0, "control: {act:?} past the gate: {line}");
        assert!(
            writes
                .iter()
                .all(|(path, value)| !path.contains(X) && value != X)
        );
    }
    assert!(past.bound(false) && past.bound(true));
    assert_eq!(
        records(&past)[0],
        stood,
        "control: the first owner's record"
    );

    assert!(host.bound(true), "{}", lines.join("; "));
}

fn clients_start_behind_the_unit(page: &str) -> bool {
    let listed = between(
        page,
        "Each unit of `{namespace_units}`, ",
        " names this unit in",
    );
    listed.contains("a hosted client, whatever its state directory")
        && page.contains(
            "`WantedBy=kestrike-bind.service` under `[Install]`, and enable that unit, where it was enabled",
        )
}

fn a_refused_client_start_bars_a_bind(page: &str) -> bool {
    page.contains("every line of an entry that the read prints leaves the stop unresolved")
        && page.contains("a start refused for its words or its mappings")
        && page.contains(
            "Make a bind or a release only where no hosted client ran on the present boot",
        )
}

#[test]
fn a_second_owner_that_hosts_a_client_binds_in_a_boot_whose_unit_bound_the_first() {
    let sets = [EBS, ENI_ALONE];
    let places = [
        (Device::DiskOf(false), X),
        (Device::EniOf(true), F),
        (Device::Root, ROOT_AT),
        (Device::Primary, PRIMARY_AT),
    ];
    let host = || {
        let host = Walk {
            sets,
            records: first_boot(sets),
            layout: places.map(|(device, at)| (device, Some(at))).to_vec(),
            replaced: false,
            boot: LATER_BOOT,
        }
        .host();
        must(&host, Act::Unit(false));
        host
    };
    let client = |host: &Host| {
        let mappings = host.record(true).unwrap();
        let shown = host.world.fixture.host.shown_instance_and_boot();
        let (instance, boot) = shown.unwrap();
        let judged = mappings.check_current(&instance, &boot);
        judged.map_err(|error| format!("{error:?}"))
    };

    let by_hand = host();
    must(&by_hand, Act::Release(true));
    must(&by_hand, Act::Bind(true));
    assert!(by_hand.bound(false) && by_hand.bound(true), "control");
    assert_eq!(
        client(&by_hand),
        Ok(()),
        "control: a client behind the bind"
    );

    let host = host();
    let page = page();
    assert!(clients_start_behind_the_unit(&page), "premise: item 4");
    let started = client(&host);
    assert_eq!(started, Err("Boot".to_owned()));
    if !a_refused_client_start_bars_a_bind(&page) {
        must(&host, Act::Release(true));
        must(&host, Act::Bind(true));
    }
    assert!(
        host.bound(true),
        "the client's start behind the unit ended {started:?}, and the page bars each bind of this boot"
    );
}

#[test]
fn the_first_owner_s_unit_binds_behind_the_second_owner_s_move_to_another_directory() {
    let page = page();
    let moved = between(
        &page,
        "**The other owners' state directories, ahead of an upgrade.**",
        "- **The checkout.**",
    );
    assert!(moved.contains("the operator file then names that directory"));
    let file_changes = ["bind.env", "KESTRIKE_BIND_OPTIONS"]
        .iter()
        .any(|name| moved.contains(name));
    let mut host = staged(PAIR, Stage::SecondDirectoryGone);
    host.names = [false, true];
    let (line, status, _) = host.act(Act::Unit(false));
    assert_eq!(
        status, 0,
        "control: a file that names no such directory: {line}"
    );

    let mut host = staged(PAIR, Stage::SecondDirectoryGone);
    host.names = [!file_changes, true];
    let (line, status, _) = host.act(Act::Unit(false));
    assert_eq!(
        status, 0,
        "the file names the directory that was left: {line}"
    );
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
