use std::panic::{AssertUnwindSafe, catch_unwind, panic_any};

use super::super::replay_control;
use super::*;

const V3: &str = "vol-0aaaabbbbccccdddd";
const THIRD_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000003";
const BOOT_ID: &str = "proc/sys/kernel/random/boot_id";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stands {
    Nothing,
    OnNvme,
    OnVfioUnlisted,
    OnVfioListed,
    OnVfioHeld,
    OnNoDriver,
    OverrideNoDriver,
    HalfBoundUnlisted,
    NeverLeft,
    CameBack,
}

const STANDS: [Stands; 10] = [
    Stands::Nothing,
    Stands::OnNvme,
    Stands::OnVfioUnlisted,
    Stands::OnVfioListed,
    Stands::OnVfioHeld,
    Stands::OnNoDriver,
    Stands::OverrideNoDriver,
    Stands::HalfBoundUnlisted,
    Stands::NeverLeft,
    Stands::CameBack,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Typed {
    Plain,
    Volume,
    Detached,
}

const TYPED: [Typed; 3] = [Typed::Plain, Typed::Volume, Typed::Detached];

#[derive(Debug, Clone, Copy)]
struct Killed;

fn off_driver(world: &World, bdf: &str, value: &str) {
    fs::remove_file(world.fixture.host.pci(bdf).join("driver")).unwrap();
    let path = format!("sys/bus/pci/devices/{bdf}/driver_override");
    world.fixture.file(&path, value);
}

fn world_of(stands: Stands) -> World {
    let mut world = match stands {
        Stands::NeverLeft => {
            let world = World::new();
            world.bound(Owner::A, true);
            return world;
        }
        Stands::OnVfioUnlisted | Stands::OnVfioListed | Stands::OnVfioHeld => {
            let world = two_records_of_one_address();
            if stands == Stands::OnVfioHeld {
                world.fixture.hold(&world.group_node(X));
            }
            return world;
        }
        _ => World::detached(true),
    };
    match stands {
        Stands::Nothing => return world,
        Stands::CameBack => world.attach(V1, X),
        _ => world.attach(V2, X),
    }
    match stands {
        Stands::OnNoDriver => off_driver(&world, X, "(null)\n"),
        Stands::OverrideNoDriver => off_driver(&world, X, "vfio-pci\n"),
        Stands::HalfBoundUnlisted => {
            let binder = world.tool(Owner::B);
            binder.kernel.after_write.replace(Some((
                "nvme/unbind=0000:00:1f.0",
                Box::new(|| panic_any(Killed)),
            )));
            let ended = catch_unwind(AssertUnwindSafe(|| {
                world.run(&binder, Op::Bind(Owner::B), false)
            }));
            assert!(ended.is_err(), "premise: owner B's bind is killed");
            assert_eq!(world.driver(X), None, "premise: behind its unbind");
        }
        _ => {}
    }
    world
}

fn printed(result: Result<Option<Released>, BindError>, dir: &std::path::Path) -> (String, u8) {
    match result {
        Ok(None) => (
            format!("nothing to release: the state directory {dir:?} holds no mappings record"),
            0,
        ),
        Ok(Some(Released::Restored)) => ("released".to_owned(), 0),
        Ok(Some(Released::Skipped { bdf })) => (
            format!(
                "skipped the controller {bdf}, whose PCI function has left the host, and removed the record"
            ),
            0,
        ),
        Ok(Some(Released::Cleared { boot })) => {
            (format!("cleared the record of the earlier boot {boot}"), 0)
        }
        Err(error) => (format!("kestrike-bind: {error}"), 1),
    }
}

fn typed(binder: &Binder<FakeKernel>, typed: Typed, others: &[PathBuf]) -> (String, u8) {
    let result = match typed {
        Typed::Plain => binder.release_found(others).0,
        Typed::Volume => binder.release_expecting(others, V1, false).0.map(Some),
        Typed::Detached => binder.release_expecting(others, V1, true).0.map(Some),
    };
    printed(result, &binder.state_dir)
}

fn short(world: &World, text: &str) -> String {
    text.replace(world.fixture.root.to_str().unwrap(), "<root>")
}

fn at(world: &World, bdf: &str) -> String {
    if !world.fixture.host.pci(bdf).exists() {
        return "nothing".to_owned();
    }
    let name = world.at.get(bdf).cloned().unwrap_or_default();
    let class = world.fixture.host.sys.join("class/nvme").join(name);
    let serial = fs::read_to_string(class.join("serial")).unwrap_or_default();
    let named = |volume: &str| serial.trim() == volume.replacen('-', "", 1);
    let volume = match () {
        () if named(V1) => "V1",
        () if named(V2) => "V2",
        () if named(V3) => "V3",
        () => "?",
    };
    let driver = world.driver(bdf).unwrap_or_else(|| "none".to_owned());
    let held = world.fixture.host.driver_override(bdf).flatten();
    format!("{volume} {driver}/{}", held.as_deref().unwrap_or("(null)"))
}

fn record_of(world: &World, owner: Owner) -> String {
    if world.gone(owner) {
        return "none".to_owned();
    }
    let read = Mappings::read(&mappings_path(&world.dir(owner))).unwrap();
    let boot = &read.boot[read.boot.len() - 1..];
    let nvme = read.nvme.unwrap();
    let volume = match nvme.volume.as_str() {
        V1 => "V1",
        V2 => "V2",
        _ => "V3",
    };
    format!("{volume}@{} boot{boot}", &nvme.bdf[8..])
}

fn writes(binder: &Binder<FakeKernel>) -> String {
    let writes = binder.kernel.writes.take();
    let shown: Vec<String> = (writes.iter())
        .map(|(path, value)| {
            let path = path.trim_start_matches("bus/pci/");
            let value = if value == "\n" { "<clear>" } else { value };
            format!("{path}={value}")
        })
        .collect();
    if shown.is_empty() {
        return "-".to_owned();
    }
    shown.join(", ")
}

fn row(
    world: &World,
    label: &str,
    run: impl FnOnce(&Binder<FakeKernel>) -> (String, u8),
) -> (String, u8) {
    let binder = world.tool(Owner::A);
    let before = at(world, X);
    let (line, status) = run(&binder);
    println!(
        "ROW | {label} | {before} -> {} | A {} B {} | {} | {} | exit {status}",
        at(world, X),
        record_of(world, Owner::A),
        record_of(world, Owner::B),
        writes(&binder),
        short(world, &line),
    );
    (line, status)
}

#[test]
fn walk_what_stands_against_what_is_typed() {
    for stands in STANDS {
        for word in TYPED {
            let world = world_of(stands);
            let unlisted = matches!(
                stands,
                Stands::OnVfioUnlisted | Stands::OnVfioHeld | Stands::HalfBoundUnlisted
            );
            let others: Vec<PathBuf> = (!unlisted)
                .then(|| world.dir(Owner::B))
                .into_iter()
                .collect();
            for turn in ["first", "again"] {
                row(
                    &world,
                    &format!("{stands:?} | {word:?} | {turn}"),
                    |binder| typed(binder, word, &others),
                );
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Back {
    NothingAnywhere,
    OtherAtX,
    OtherAtZ,
    SameAtX,
    SameAtZ,
    SameAtZOtherAtX,
    OtherPairAtX,
}

const BACK: [Back; 7] = [
    Back::NothingAnywhere,
    Back::OtherAtX,
    Back::OtherAtZ,
    Back::SameAtX,
    Back::SameAtZ,
    Back::SameAtZOtherAtX,
    Back::OtherPairAtX,
];

fn reboot(world: &mut World, boot: &str, back: Back) {
    for bdf in [X, Z] {
        if world.fixture.host.pci(bdf).exists() {
            world.leave(bdf);
        }
    }
    world.fixture.file(BOOT_ID, &format!("{boot}\n"));
    match back {
        Back::NothingAnywhere => {}
        Back::OtherAtX => world.attach(V3, X),
        Back::OtherAtZ => world.attach(V3, Z),
        Back::SameAtX => world.attach(V1, X),
        Back::SameAtZ => world.attach(V1, Z),
        Back::SameAtZOtherAtX => {
            world.attach(V1, Z);
            world.attach(V3, X);
        }
        Back::OtherPairAtX => {
            world.attach(V3, X);
            let device = format!("sys/bus/pci/devices/{X}/device");
            world.fixture.file(&device, "0x0065\n");
        }
    }
}

fn bind_as(
    binder: &Binder<FakeKernel>,
    volume: &str,
    earlier: bool,
    others: &[PathBuf],
) -> (String, u8) {
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(volume)),
        eni: None,
        posture: ALLOWLISTED,
        wc: &manifest,
        others,
    };
    let bound = match earlier {
        true => binder.bind_earlier(&request).0.map(|(_, bound)| bound),
        false => binder.bind(&request),
    };
    match bound {
        Ok(bound) => (format!("bound at {}", bound.nvme.unwrap().bdf), 0),
        Err(BindError::Identity(IdentityError::NotFound)) if earlier => {
            ("kestrike-bind: identity: not-found".to_owned(), 75)
        }
        Err(error) => (format!("kestrike-bind: {error}"), 1),
    }
}

#[test]
fn walk_each_command_behind_a_reboot_over_the_record_that_stayed() {
    for back in BACK {
        for command in 0..7 {
            let mut world = World::detached(true);
            reboot(&mut world, LATER_BOOT, back);
            let others = [world.dir(Owner::B)];
            let (label, act): (&str, Box<dyn Fn(&Binder<FakeKernel>) -> (String, u8)>) =
                match command {
                    0 => ("release", Box::new(|b| typed(b, Typed::Plain, &others))),
                    1 => (
                        "release --volume V1",
                        Box::new(|b| typed(b, Typed::Volume, &others)),
                    ),
                    2 => (
                        "release --volume V1 --detached",
                        Box::new(|b| typed(b, Typed::Detached, &others)),
                    ),
                    3 => (
                        "unit: --earlier-boot V1",
                        Box::new(|b| bind_as(b, V1, true, &others)),
                    ),
                    4 => ("bind V1", Box::new(|b| bind_as(b, V1, false, &others))),
                    5 => (
                        "--earlier-boot V3",
                        Box::new(|b| bind_as(b, V3, true, &others)),
                    ),
                    _ => ("bind V3", Box::new(|b| bind_as(b, V3, false, &others))),
                };
            row(&world, &format!("reboot {back:?} | {label}"), act);
        }
    }
}

type Shared = Rc<std::cell::RefCell<World>>;

fn arrives(world: &Shared, on_nvme: bool) -> Box<dyn FnOnce()> {
    let world = Rc::clone(world);
    Box::new(move || {
        let mut world = world.borrow_mut();
        if world.fixture.host.pci(X).exists() {
            world.leave(X);
        }
        world.attach(V2, X);
        if !on_nvme {
            off_driver(&world, X, "(null)\n");
        }
    })
}

fn shared_row(
    world: &Shared,
    label: &str,
    run: impl FnOnce(&Binder<FakeKernel>) -> (String, u8),
) -> (String, u8) {
    let (binder, before) = {
        let world = world.borrow();
        (world.tool(Owner::A), at(&world, X))
    };
    let (line, status) = run(&binder);
    let world = world.borrow();
    println!(
        "ROW | {label} | {before} -> {} | A {} B {} | {} | {} | exit {status}",
        at(&world, X),
        record_of(&world, Owner::A),
        record_of(&world, Owner::B),
        writes(&binder),
        short(&world, &line),
    );
    (line, status)
}

const PLAIN_WRITES: [&str; 4] = [
    "vfio-pci/unbind=0000:00:1f.0",
    "0000:00:1f.0/driver_override=nvme",
    "nvme/bind=0000:00:1f.0",
    "0000:00:1f.0/driver_override=\n",
];

#[test]
fn walk_another_volume_arrives_ahead_of_each_write_of_a_release() {
    for on_nvme in [true, false] {
        for word in [Typed::Plain, Typed::Volume] {
            for ahead in PLAIN_WRITES {
                let world = World::new();
                world.bound(Owner::A, true);
                let world: Shared = Rc::new(std::cell::RefCell::new(world));
                let label = format!(
                    "V2 (on nvme {on_nvme}) ahead of {} | {word:?}",
                    ahead.trim()
                );
                let others = [world.borrow().dir(Owner::B)];
                let act = arrives(&world, on_nvme);
                shared_row(&world, &format!("{label} | first"), |binder| {
                    binder.kernel.before_write.replace(Some((ahead, act)));
                    typed(binder, word, &others)
                });
                shared_row(&world, &format!("{label} | then --detached"), |binder| {
                    typed(binder, Typed::Detached, &others)
                });
            }
        }
    }
}

#[test]
fn walk_another_volume_arrives_inside_a_detached_release() {
    exact_child::run(
        "bind::attachment_change_tests::walk::walk_another_volume_arrives_inside_a_detached_release",
        CHILD_DEADLINE,
        arrivals_inside_a_detached_release,
    );
}

fn arrivals_inside_a_detached_release() {
    for read in [1, 2] {
        let mut world = World::detached(true);
        let listing = fs::canonicalize(world.fixture.host.sys.join("bus/pci/devices")).unwrap();
        world.attach(V2, X);
        let aside = world.fixture.root.join("aside");
        fs::rename(world.fixture.host.pci(X), &aside).unwrap();
        let place = world.fixture.host.pci(X);
        let mut reads = 0;
        let (line, status) = listened(
            &reporting(&[libc::SYS_getdents64]),
            || typed(&world.tool(Owner::A), Typed::Detached, &[]),
            |call| {
                if opened_on(call).as_deref() == Some(listing.as_path()) {
                    reads += 1;
                    if reads == read {
                        fs::rename(&aside, &place).unwrap();
                    }
                }
                None
            },
        );
        assert!(reads >= read, "premise: V2 arrived ahead of read {read}");
        assert!(line.contains("NotRecorded"), "read {read}: {line}");
        assert_eq!(
            (status, at(&world, X), record_of(&world, Owner::A)),
            (1, "V2 nvme/(null)".to_owned(), "V1@1f.0 boot1".to_owned()),
            "V2 ahead of read {read} of the listing"
        );
    }
    let world: Shared = Rc::new(std::cell::RefCell::new(World::detached(true)));
    let ahead = replay_control::ahead_of("unlink", arrives(&world, true));
    let binder = world.borrow().tool(Owner::A);
    let (line, status) = typed(&binder, Typed::Detached, &[]);
    drop(ahead);
    let world = world.borrow();
    assert!(line.starts_with("skipped the controller"), "{line}");
    assert_eq!(
        (
            status,
            at(&world, X),
            record_of(&world, Owner::A),
            writes(&binder)
        ),
        (
            0,
            "V2 nvme/(null)".to_owned(),
            "none".to_owned(),
            "-".to_owned()
        ),
        "V2 ahead of the unlink"
    );
}

#[test]
fn walk_the_owner_of_the_arrived_volume_lists_the_record_that_stayed() {
    for word in TYPED {
        let mut world = World::detached(true);
        world.attach(V2, X);
        let binder = world.tool(Owner::B);
        let refused = bind_as(&binder, V2, false, &[world.dir(Owner::A)]);
        println!(
            "ROW | B binds V2, A listed | {} | {}",
            at(&world, X),
            short(&world, &refused.0)
        );
        assert_eq!(refused.1, 1, "{refused:?}");
        let others = [world.dir(Owner::B)];
        let label = format!("B refused, then A releases with B listed | {word:?}");
        row(&world, &label, |binder| typed(binder, word, &others));
        let bound = bind_as(&world.tool(Owner::B), V2, false, &[world.dir(Owner::A)]);
        println!(
            "ROW | then B binds V2 again | {} | {}",
            at(&world, X),
            short(&world, &bound.0)
        );
    }
}

#[derive(Debug, Clone)]
enum Cut {
    Write(&'static str),
    Command(String),
    Unlink,
}

fn killed_at(binder: &Binder<FakeKernel>, cut: &Cut, word: Typed, others: &[PathBuf]) {
    let ahead = match cut {
        Cut::Write(pattern) => {
            let kill: Box<dyn FnOnce()> = Box::new(|| panic_any(Killed));
            binder.kernel.after_write.replace(Some((*pattern, kill)));
            None
        }
        Cut::Command(line) => {
            let kill: Box<dyn FnOnce()> = Box::new(|| panic_any(Killed));
            binder.kernel.during_run.replace(Some((line.clone(), kill)));
            None
        }
        Cut::Unlink => Some(replay_control::ahead_of("unlink", || panic_any(Killed))),
    };
    let ended = catch_unwind(AssertUnwindSafe(|| typed(binder, word, others)));
    drop(ahead);
    let payload = ended.expect_err("premise: the run ends at its cut");
    assert!(payload.is::<Killed>(), "premise: the run's own cut");
}

fn cuts_of(world: &World, word: Typed, others: &[PathBuf]) -> Vec<Cut> {
    let binder = world.tool(Owner::A);
    let _ = typed(&binder, word, others);
    let writes = binder
        .kernel
        .writes
        .take()
        .into_iter()
        .map(|(path, value)| Cut::Write(Box::leak(format!("{path}={value}").into_boxed_str())));
    let commands = binder.kernel.runs.take().into_iter().map(Cut::Command);
    writes.chain(commands).chain([Cut::Unlink]).collect()
}

fn eni_at(world: &World) -> String {
    let held = world.fixture.host.driver_override(ENI_BDF).flatten();
    let driver = world.driver(ENI_BDF).unwrap_or_else(|| "none".to_owned());
    format!("{driver}/{}", held.as_deref().unwrap_or("(null)"))
}

#[test]
fn walk_a_plain_release_killed_behind_each_write_over_another_volume() {
    for stands in [
        Stands::OnVfioUnlisted,
        Stands::HalfBoundUnlisted,
        Stands::OnNvme,
        Stands::OverrideNoDriver,
    ] {
        for cut in cuts_of(&world_of(stands), Typed::Plain, &[]) {
            for next in TYPED {
                let world = world_of(stands);
                let killed = world.tool(Owner::A);
                killed_at(&killed, &cut, Typed::Plain, &[]);
                let label = format!("{stands:?} | release killed at {cut:?} | then {next:?}");
                row(&world, &label, |binder| typed(binder, next, &[]));
            }
        }
    }
}

#[test]
fn walk_a_detached_release_with_an_eni_killed_at_each_act() {
    let after = [
        ("the same command", Back::NothingAnywhere, false),
        ("reboot, nothing at X", Back::NothingAnywhere, true),
        ("reboot, V3 at X on nvme", Back::OtherAtX, true),
    ];
    for cut in cuts_of(&World::detached_with_eni(), Typed::Detached, &[]) {
        for (then, back, reboots) in after {
            let mut world = World::detached_with_eni();
            let killed = world.tool(Owner::A);
            killed_at(&killed, &cut, Typed::Detached, &[]);
            let left = eni_at(&world);
            if reboots {
                reboot(&mut world, LATER_BOOT, back);
                let driver = world.fixture.host.pci(ENI_BDF).join("driver");
                let _ = fs::remove_file(&driver);
                symlink(world.fixture.host.sys.join("bus/pci/drivers/ena"), driver).unwrap();
                let held = format!("sys/bus/pci/devices/{ENI_BDF}/driver_override");
                world.fixture.file(&held, "(null)\n");
            }
            let label = format!("V1+ENI --detached killed at {cut:?}, ENI {left} | {then}");
            row(&world, &label, |binder| typed(binder, Typed::Detached, &[]));
            println!("     ENI now {}", eni_at(&world));
        }
    }
}

fn inspected(world: &World) -> Vec<String> {
    use super::super::record_reads::{Asked, Sysfs, bounded, record_reads};
    let asked = Asked::new(world.dir(Owner::A), V1, X, None).unwrap();
    let mut out = Vec::new();
    let read = |read: Sysfs<'_>| bounded(&crate::bind::SysfsKernel, read);
    record_reads(&world.fixture.host, &asked, read, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    text.lines().map(|line| short(world, line)).collect()
}

#[test]
fn walk_the_record_condition_s_read() {
    for stands in STANDS {
        let world = world_of(stands);
        for line in inspected(&world) {
            println!("INSPECT | {stands:?} | {line}");
        }
    }
    let mut world = World::detached(true);
    reboot(&mut world, LATER_BOOT, Back::OtherAtZ);
    for line in inspected(&world) {
        println!("INSPECT | behind a reboot | {line}");
    }
}

#[test]
fn walk_two_reboots_over_the_record_that_stayed() {
    let ahead = World::detached(true);
    let (line, status) = row(&ahead, "control: ahead of the reboot", |binder| {
        typed(binder, Typed::Detached, &[])
    });
    assert_eq!(status, 0, "premise: {line}");
    let mut world = World::detached(true);
    let mut ended = Vec::new();
    for (boot, name) in [(LATER_BOOT, "boot 2"), (THIRD_BOOT, "boot 3")] {
        reboot(&mut world, boot, Back::OtherAtZ);
        let before = world.bytes(Owner::A);
        for word in TYPED {
            let label = format!("{name}, V3 at Z, nothing at X | release {word:?}");
            ended.push(row(&world, &label, |binder| typed(binder, word, &[])).1);
        }
        for (volume, earlier) in [(V1, true), (V1, false), (V3, true), (V3, false)] {
            let label = format!("{name}, V3 at Z, nothing at X | bind {volume} earlier {earlier}");
            ended.push(row(&world, &label, |b| bind_as(b, volume, earlier, &[])).1);
        }
        assert!(
            world.bytes(Owner::A) == before,
            "{name}: the record's bytes"
        );
    }
    assert!(
        ended.contains(&0),
        "a command of the pages ends the record behind the reboot: {ended:?}"
    );
}

#[test]
fn walk_two_records_of_one_address_where_each_command_lists_the_other() {
    let states = [
        ("V2 stands on vfio-pci", false, None),
        ("V2 left as well", true, None),
        ("reboot, V2 at X on nvme", true, Some(true)),
        ("reboot, nothing at X", true, Some(false)),
    ];
    let commands = [
        "A release",
        "A release --volume V1 --detached",
        "B release",
        "B release --volume V2 --detached",
        "B --earlier-boot V2",
        "A release --volume V1 --detached, B left out",
        "B release, A left out",
        "B --earlier-boot V2, A left out",
    ];
    for (state, leaves, reboots) in states {
        for command in commands {
            let mut world = two_records_of_one_address();
            if leaves {
                world.leave(X);
            }
            if let Some(stands) = reboots {
                world.fixture.file(BOOT_ID, &format!("{LATER_BOOT}\n"));
                if stands {
                    world.attach(V2, X);
                }
            }
            let owner = if command.starts_with('A') {
                Owner::A
            } else {
                Owner::B
            };
            let other = if owner == Owner::A {
                Owner::B
            } else {
                Owner::A
            };
            let others = [world.dir(other)];
            let binder = world.tool(owner);
            let (line, status) = match command {
                "A release" | "B release" => typed(&binder, Typed::Plain, &others),
                "A release --volume V1 --detached" => typed(&binder, Typed::Detached, &others),
                "A release --volume V1 --detached, B left out" => {
                    typed(&binder, Typed::Detached, &[])
                }
                "B release, A left out" => typed(&binder, Typed::Plain, &[]),
                "B --earlier-boot V2, A left out" => bind_as(&binder, V2, true, &[]),
                "B release --volume V2 --detached" => {
                    let ended = binder.release_expecting(&others, V2, true).0.map(Some);
                    printed(ended, &binder.state_dir)
                }
                _ => bind_as(&binder, V2, true, &others),
            };
            println!(
                "ROW | two records: {state} | {command} | {} | A {} B {} | {} | {} | exit {status}",
                at(&world, X),
                record_of(&world, Owner::A),
                record_of(&world, Owner::B),
                writes(&binder),
                short(&world, &line),
            );
        }
    }
}

#[test]
fn a_release_told_of_the_detach_ends_the_record_behind_a_reboot_that_left_the_address_empty() {
    let ahead = World::detached(true);
    let control = typed(&ahead.tool(Owner::A), Typed::Detached, &[]);
    assert_eq!(
        (control.1, ahead.gone(Owner::A)),
        (0, true),
        "control: {control:?}"
    );
    let mut world = World::detached(true);
    reboot(&mut world, LATER_BOOT, Back::OtherAtZ);
    let binder = world.tool(Owner::A);
    let (line, status) = typed(&binder, Typed::Detached, &[]);
    assert_eq!(
        binder.kernel.writes.take(),
        [],
        "the release's driver writes"
    );
    assert_eq!(
        (status, world.gone(Owner::A)),
        (0, true),
        "the same command one boot later: {line}"
    );
}
