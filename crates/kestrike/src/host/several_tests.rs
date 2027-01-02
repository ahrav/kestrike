use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use super::{
    Cost, Ground, Places, Planned, Ported, Ports, Road, Several, Unfit, Unplaced, Unplanned,
    Unstarted, gated, ported, road, stays, unwound,
};
use crate::bind::OwnerLock;
use crate::bind::authority_tests::Setup;
use crate::bind::{
    BudgetsRefusal, DEVICE_LOCKS, DeviceKind, Host, NvmeBinding, OwnerBudgets, Seating, Short,
};
use crate::failover::identity::Split;
use crate::failover::records::VolumeId;
use crate::failover::report::Ended;
use crate::host::config::Config;
use crate::host::link::Incarnation;
use crate::host::owner_body::{End, Entry, Held, Kept, Owner, Step, Tenure, body};
use crate::host::owners::{Ending, Pulse, Start};
use crate::host::plan::tests::{configured, cpus, shared_by};
use crate::host::plan::{Plan, Refused};
use crate::host::recover_reach_tests::mapped;
use crate::native::{
    ArenaRegistration, DeviceLease, DmaObserved, Environment, Watchdog, registration_tests,
};
use crate::storage::device::assume_supplies;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{BufferArena, EngineBudget, HostShare, Slice, Storage};

const DRIVE: &str = "vol-0123456789abcd";
const CAPACITY: u64 = 5_625_000_000_000;
const HUGEPAGE: u64 = 2 << 20;
const NEXT_END: &str = "each other owner serves until its own next end and starts no more";

fn entry(kind: DeviceKind, name: &str) -> NvmeBinding {
    NvmeBinding {
        volume: name.to_owned(),
        capacity: CAPACITY,
        ..mapped(kind)
    }
}

pub(crate) fn ranges(owners: u8) -> Several {
    let drive = entry(DeviceKind::Nvme, DRIVE);
    match road(&shared_by(owners), cpus(), &drive) {
        Ok(Road::Ranges(several)) => several,
        other => panic!("{owners} owners plan the ranges of the drive: {other:?}"),
    }
}

#[test]
fn a_supervisor_s_ranges_are_the_drive_s_name_with_the_count_and_each_index_and_a_drive_that_splits_into_none_is_refused_under_owners()
 {
    let drive = entry(DeviceKind::Nvme, DRIVE);
    assert_eq!(
        super::volumes(&configured(), &drive),
        Ok(Vec::new()),
        "a file of one owner names no range"
    );
    let names = [
        "vol-0123456789abcd30",
        "vol-0123456789abcd31",
        "vol-0123456789abcd32",
    ];
    let ranges = names.map(|name| VolumeId::new(name).expect("a range's name is a volume's"));
    assert_eq!(super::volumes(&shared_by(3), &drive), Ok(ranges.to_vec()));
    let whole = entry(DeviceKind::Nvme, "vol-0b");
    let refused = super::volumes(&shared_by(2), &whole).expect_err("the entry names no drive");
    assert_eq!(refused.keys, ["owners"]);
    let words = refused.to_string();
    assert!(
        words.starts_with(
            "the values of owners are refused: the mapped entry names no drive that splits into 2 ranges"
        ),
        "{words}"
    );
}

#[test]
fn a_file_of_one_owner_takes_the_whole_device_s_road_and_plans_as_the_start_plans() {
    let config = configured();
    assert_eq!(config.owners, 1);
    let rated = Config {
        volume_iops: Some(1),
        volume_bytes_per_sec: Some(1),
        ..config.clone()
    };
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd, DeviceKind::Nvme] {
        let device = entry(kind, DRIVE);
        assert!(
            matches!(road(&config, cpus(), &device), Ok(Road::Whole)),
            "{kind}"
        );
        assert!(
            Plan::starting(&rated, cpus(), Some(&device)).is_err(),
            "premise: the start's plan refuses a stated rate"
        );
        assert!(
            matches!(road(&rated, cpus(), &device), Ok(Road::Whole)),
            "{kind}: the road of one owner judges no plan, which stays the start's own"
        );
        let start = Plan::starting(&config, cpus(), Some(&device)).expect("a start plans");
        let owner = Plan::of_owner(&config, cpus(), Some(&device), 0).expect("owner 0 plans");
        assert_eq!(format!("{owner:?}"), format!("{start:?}"), "{kind}");
        assert_eq!(config.owner(0), Some(config.clone()), "{kind}");
    }
}

#[test]
fn several_owners_take_the_ranges_road_with_a_plan_a_state_directory_and_an_endpoint_each() {
    let base = configured();
    for owners in [2u8, 3, 4, 8] {
        let several = ranges(owners);
        assert_eq!(several.owners().len(), usize::from(owners));
        let mut end = 0;
        for (
            index,
            Planned {
                config,
                plan,
                range,
            },
        ) in several.owners().iter().enumerate()
        {
            let at = format!("{index} of {owners}");
            let own = Config {
                state: base.state.join(format!("owner.{index}")),
                endpoint: base.endpoint + index as u32,
                owners,
                ..base.clone()
            };
            assert_eq!(*config, own, "{at}");
            assert_eq!(*range, format!("{DRIVE}{owners}{index}"), "{at}");
            assert_eq!(plan.range(), Split::new(owners, index as u8), "{at}");
            let Some(Slice { base, length }) = plan.spdk().slice else {
                panic!("{at}: the plan covers a slice of the drive");
            };
            assert!(
                base == end && length > 0 && base + length <= CAPACITY,
                "{at}: the ranges lie in order, apart and inside the drive: {base} + {length}"
            );
            end = base + length;
        }
    }
}

#[test]
fn a_process_names_each_owner_whose_blocks_outrun_two_passes_over_its_region() {
    let drive = entry(DeviceKind::Nvme, DRIVE);
    let outrun = Config {
        volume_bytes: 32 << 30,
        keys_max: 3_000_000,
        object_bytes: 1_000,
        engine_bytes: 32 * crate::host::config::ENGINE_BYTES,
        ..shared_by(2)
    };
    let planned = |config: &Config| match road(config, cpus(), &drive) {
        Ok(Road::Ranges(several)) => several.owners,
        other => panic!("two owners plan the ranges of the drive: {other:?}"),
    };
    let line = |owner: u8| {
        format!(
            "owner {owner}: the volume's delta region holds 65539 blocks, which two capture passes of 3000000 \
             objects fill at 2299 blocks a second; its owner seals up to 4800, and a PUT past the lesser rate \
             can wait until a pass ends; no longer region is laid out for this volume"
        )
    };
    let quiet = planned(&shared_by(2));
    let both = planned(&outrun);
    let second = quiet
        .into_iter()
        .take(1)
        .chain(planned(&outrun).into_iter().skip(1));
    let rows = [
        (planned(&shared_by(2)), vec![]),
        (both, vec![line(0), line(1)]),
        (second.collect(), vec![line(1)]),
    ];
    for (owners, expected) in rows {
        assert_eq!(Several { owners }.region_lines(), expected);
    }
}

fn by_owners(refused: Result<Road, Unplanned>) -> Option<(u8, bool)> {
    let unplanned = refused.err()?;
    Some((unplanned.owner, unplanned.refused.keys == ["owners"]))
}

#[test]
fn a_count_a_kind_or_a_name_that_plans_no_ranges_is_refused_with_the_first_owner_and_its_key() {
    let drive = entry(DeviceKind::Nvme, DRIVE);
    assert_eq!(
        by_owners(road(&shared_by(9), cpus(), &drive)),
        Some((0, true))
    );
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        let device = entry(kind, DRIVE);
        assert_eq!(
            by_owners(road(&shared_by(2), cpus(), &device)),
            Some((0, true)),
            "{kind}"
        );
    }
    let unsplit = entry(DeviceKind::Nvme, "vol-0a");
    assert_eq!(
        by_owners(road(&shared_by(2), cpus(), &unsplit)),
        Some((0, true))
    );
    let rated = Config {
        volume_iops: Some(1),
        volume_bytes_per_sec: Some(1),
        ..shared_by(2)
    };
    let refused = road(&rated, cpus(), &drive).expect_err("a stated rate waits");
    let Unplanned {
        owner,
        refused: Refused { keys, .. },
    } = refused;
    assert_eq!(
        (owner, keys),
        (0, &["volume_iops", "volume_bytes_per_sec"][..])
    );
}

#[test]
fn the_gate_refuses_a_local_drive_by_its_kind_and_answers_for_the_kind_a_test_selects_alone() {
    let drive = entry(DeviceKind::Nvme, DRIVE);
    let refused = Err(
        "this build's serving gate refuses a drive of kind nvme, so the run takes no lock and opens no \
         device"
            .to_owned(),
    );
    assert_eq!(gated(&drive), refused);
    {
        let _supplied = assume_supplies(DeviceKind::Nvme);
        assert_eq!(gated(&drive), Ok(()));
        assert!(gated(&entry(DeviceKind::Hdd, DRIVE)).is_err());
    }
    assert_eq!(gated(&drive), refused, "the selection ends with its guard");
}

fn cost_of(owners: u8) -> Cost {
    if owners == 1 {
        let drive = entry(DeviceKind::Nvme, DRIVE);
        let start = Plan::starting(&configured(), cpus(), Some(&drive)).expect("a start plans");
        let one = Cost::of(std::iter::once(&start)).expect("the arena validates");
        return one.expect("one plan");
    }
    ranges(owners).cost().expect("the arenas validate")
}

#[test]
fn the_cost_of_one_two_four_and_eight_owners_on_a_local_drive_is_each_owner_s_figure_times_the_count()
 {
    let one = cost_of(1);
    let kind = HostShare {
        bytes: 200_000_000,
        interval: 1_000_000,
        owners: 1,
    };
    assert_eq!(
        (
            one.arena.div_ceil(HUGEPAGE),
            one.journal,
            one.pass,
            one.share
        ),
        (41, 4_099, 30, kind),
        "one owner of the cases' configuration on a drive of 5,625 GB: {one:?}"
    );
    for (owners, pages, journals, passes) in [
        (1u8, 41, 4_099, 30),
        (2, 82, 8_198, 60),
        (4, 164, 16_396, 120),
        (8, 328, 32_792, 240),
    ] {
        let cost = cost_of(owners);
        let count = u64::from(owners);
        assert_eq!(
            (
                cost.owners,
                cost.arena,
                cost.budgets,
                cost.journal,
                cost.pass
            ),
            (owners, one.arena, one.budgets, one.journal, one.pass),
            "{owners}: an owner of a range takes the arena, the budgets, the delta region and the pass of one owner"
        );
        assert_eq!(
            (cost.arenas(), cost.memory(), cost.processors()),
            (
                count * one.arena,
                count * one.budgets,
                crate::bind::OWNER_PROCESSORS * usize::from(owners)
            ),
            "{owners}"
        );
        assert_eq!(
            (cost.hugepages(), cost.journals(), cost.passes()),
            (pages, journals, passes),
            "{owners}"
        );
        let share = HostShare {
            bytes: count * kind.bytes,
            owners: u32::from(owners),
            ..kind
        };
        assert_eq!(
            cost.share, share,
            "{owners}: the recovery share is the count times the kind's"
        );
    }
}

fn unbound(_: u32) -> std::io::Result<Option<std::io::Error>> {
    Ok(None)
}

pub(crate) const UNCONTAINED: DmaObserved = DmaObserved {
    guest_iommu: Some(false),
    vfio_no_iommu: Some(true),
    movable: None,
};

pub(crate) fn admitted_listed(owners: u8) -> super::Admitted {
    super::Admitted {
        ground: Ground::Files,
        ..admitted(owners)
    }
}

pub(crate) fn admitted(owners: u8) -> super::Admitted {
    let (setup, several) = (Setup::new(), ranges(owners));
    let cost = several.cost().unwrap();
    let permitted: Vec<u32> = (0..cost.processors() as u32).collect();
    let heap = 8;
    let locks = stated(setup.host(), cost.memory(), cost.hugepages() + heap);
    let seating = Seating {
        permitted: &permitted,
        standing: 64,
        controller: None,
        arena: 0,
        checks: 0,
        bind: &unbound,
    };
    several
        .admitted(setup.host(), &locks, &seating, Ok(()), UNCONTAINED)
        .unwrap()
}

pub(crate) fn stated(host: &Host, memory_bytes: u64, free_pages: u64) -> PathBuf {
    let meminfo = format!("MemTotal: {} kB\n", memory_bytes / 1024);
    std::fs::write(host.proc.join("meminfo"), meminfo).unwrap();
    let pool = host
        .sys
        .join("devices/system/node/node0/hugepages/hugepages-2048kB");
    std::fs::create_dir_all(&pool).unwrap();
    std::fs::write(pool.join("free_hugepages"), free_pages.to_string()).unwrap();
    host.under_root(Path::new(DEVICE_LOCKS))
}

fn entries(locks: &Path) -> Vec<String> {
    let Ok(listed) = std::fs::read_dir(locks) else {
        return Vec::new();
    };
    let names = listed.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name != "budgets.lock").collect()
}

/// Each byte of the root's name takes four in the entry's line, which is above the entry's 4,096 bytes and below the
/// kernel's bound on a path.
#[test]
fn a_process_whose_owners_names_exceed_an_entry_s_line_is_refused_ahead_of_the_host_s_table() {
    let setup = Setup::new();
    let config = crate::host::config::Config {
        state: PathBuf::from(format!("/{}", "\u{e9}".repeat(600))),
        ..shared_by(2)
    };
    let two = match road(&config, cpus(), &entry(DeviceKind::Nvme, DRIVE)) {
        Ok(Road::Ranges(several)) => several,
        other => panic!("two owners plan the ranges of the drive: {other:?}"),
    };
    let cost = two.cost().unwrap();
    let permitted: Vec<u32> = (0..cost.processors() as u32).collect();
    let locks = stated(setup.host(), cost.memory(), cost.hugepages() + 8);
    let seating = Seating {
        permitted: &permitted,
        standing: 64,
        controller: None,
        arena: 0,
        checks: 0,
        bind: &unbound,
    };
    let long = two.admitted(setup.host(), &locks, &seating, Ok(()), UNCONTAINED);
    let long = long.map(drop).expect_err("the second owner's own entry");
    assert_eq!(
        long.to_string(),
        format!(
            "the host's table of owner budgets in {}: the owner's name is empty or its line exceeds 4096 bytes",
            locks.display()
        )
    );
    assert!(!locks.join("budgets.lock").exists());
}

#[test]
fn a_process_that_the_host_s_memory_processors_or_hugepages_do_not_hold_is_refused_by_name_with_no_entry()
 {
    let setup = Setup::new();
    let host = setup.host();
    let two = ranges(2);
    let cost = two.cost().unwrap();
    let (memory, pages) = (cost.memory(), cost.hugepages());
    assert_eq!(memory % 1024, 0, "premise: the budgets are whole kilobytes");
    let seating = |permitted: &'static [u32]| Seating {
        permitted,
        standing: 64,
        controller: None,
        arena: 0,
        checks: 0,
        bind: &unbound,
    };
    let own = crate::bind::OWNER_PROCESSORS;
    let processors = |count: usize| -> &'static [u32] {
        Box::leak((0..count as u32).collect::<Vec<u32>>().into_boxed_slice())
    };
    let four = seating(processors(2 * own));
    let refused = |locks: &Path, seating: &Seating<'_>| match two.admitted(
        host,
        locks,
        seating,
        Ok(()),
        UNCONTAINED,
    ) {
        Err(Unfit::Host(BudgetsRefusal::Owners { owners: 2, short })) => short,
        other => panic!(
            "a process of two owners is refused whole: {:?}",
            other.map(|_| ())
        ),
    };
    let locks = stated(host, memory - 1024, pages);
    let short = refused(&locks, &four);
    assert!(
        matches!(short, Short::Memory { host, bytes, .. } if (host, bytes) == (memory - 1024, cost.budgets)),
        "{short:?}"
    );
    let locks = stated(host, memory, pages);
    let short = refused(&locks, &seating(processors(2 * own - 1)));
    assert!(
        matches!(short, Short::Processors { owner: 1, permitted, free, .. } if (permitted, free) == (own - 1, own - 1)),
        "{short:?}"
    );
    let locks = stated(host, memory, pages);
    let short = refused(&locks, &four);
    assert!(
        matches!(short, Short::Pages { node: 0, asked, holder: 1, free: Some(free) } if (asked, free) == (pages + 1, pages)),
        "{short:?}"
    );
    let locks = stated(host, memory, pages + 1);
    let Short::Pool {
        arenas,
        holder: 1,
        heap,
        list: 1,
        free,
    } = refused(&locks, &four)
    else {
        panic!(
            "the arenas' pages alone leave none for the native environment's heap and the start's list"
        );
    };
    assert_eq!((arenas, free), (pages, Some(pages + 1)));
    assert_eq!(
        entries(&locks),
        Vec::<String>::new(),
        "no refusal wrote an entry"
    );
    // The fixture's host runs VFIO in its no-IOMMU mode, so the start's list takes one page beside the heap's.
    let locks = stated(host, memory, pages + 2 + heap.div_ceil(HUGEPAGE));
    let older = crate::native::unkept(false, spdk_sys::ENA_START_MARK).map_or(Ok(()), Err);
    let lacking = match two.admitted(host, &locks, &four, older, UNCONTAINED) {
        Err(unfit @ Unfit::Rings(_)) => unfit.to_string(),
        other => panic!(
            "a driver that frees a ring its card addresses starts no owner: {:?}",
            other.map(|_| ())
        ),
    };
    let named = format!(
        "a process of several owners starts none: the linked ENA driver lacks {}: ",
        spdk_sys::ENA_START_MARK
    );
    assert!(
        lacking.starts_with(&named) && !lacking.ends_with('\n'),
        "the refusal names the mark that the driver lacks, on one line: {lacking}"
    );
    let locks = stated(host, memory - 1024, pages);
    let older = crate::native::unkept(false, spdk_sys::ENA_START_MARK).map_or(Ok(()), Err);
    assert!(
        matches!(
            two.admitted(host, &locks, &four, older, UNCONTAINED),
            Err(Unfit::Rings(_))
        ),
        "the driver is asked ahead of the host's table"
    );
    assert_eq!(
        entries(&locks),
        Vec::<String>::new(),
        "the refusal wrote no entry"
    );
    let locks = stated(host, memory, pages + 2 + heap.div_ceil(HUGEPAGE));
    let admitted = two.admitted(host, &locks, &four, Ok(()), UNCONTAINED).ok();
    assert_eq!(admitted.map(|admitted| admitted.cost()), Some(cost));
    assert_eq!(
        entries(&locks),
        Vec::<String>::new(),
        "the admission wrote no entry"
    );
}

fn lines(locks: &Path) -> Vec<String> {
    let mut lines: Vec<String> = entries(locks)
        .iter()
        .filter(|name| !name.ends_with(".held") && !name.ends_with(".checks"))
        .map(|name| std::fs::read_to_string(locks.join(name)).unwrap())
        .collect();
    lines.sort();
    lines
}

#[test]
fn each_owner_enters_the_host_s_table_once_and_keeps_its_processor_and_its_bytes_across_its_starts()
{
    let setup = Setup::new();
    let host = setup.host();
    let locks = stated(host, 1 << 20, 64);
    let bound = std::cell::RefCell::new(Vec::new());
    let bind = |processor: u32| -> std::io::Result<Option<std::io::Error>> {
        bound.borrow_mut().push(processor);
        Ok(None)
    };
    let seating = |permitted: &'static [u32]| Seating {
        permitted,
        standing: 64,
        controller: None,
        arena: 1,
        checks: 0,
        bind: &bind,
    };
    let six = seating(&[0, 1, 2, 3, 4, 5]);
    let names = [
        Path::new("/var/lib/kestrike/owner.0"),
        Path::new("/var/lib/kestrike/owner.1"),
    ];
    let places = Places::new(host, &locks, 2);
    let seats: Vec<u32> = (0..2)
        .map(|owner| {
            let seated = places.seat(owner, names[owner], 1_000, &six, None);
            seated.expect("each owner enters").0.processor()
        })
        .collect();
    assert_ne!(
        seats[0], seats[1],
        "each owner's thread takes a processor of its own"
    );
    let again = places
        .seat(0, names[0], 1_000, &six, None)
        .expect("the next start of owner 0");
    assert_eq!(
        again.0.processor(),
        seats[0],
        "an owner's next start keeps its processor"
    );
    assert_eq!(
        *bound.borrow(),
        [seats[0], seats[1], seats[0]],
        "each start binds its thread"
    );
    let entry = |owner: usize, bytes: u64| {
        let name = names[owner].display();
        format!("{bytes} \"{}\" {name}\n", seats[owner])
    };
    let mut standing = vec![entry(0, 1_000), entry(1, 1_000)];
    standing.sort();
    assert_eq!(
        lines(&locks),
        standing,
        "a second start of an owner writes no second entry"
    );
    places.grow(0, 500).expect("the kept bytes fit the host");
    let mut grown = vec![entry(0, 1_500), entry(1, 1_000)];
    grown.sort();
    assert_eq!(lines(&locks), grown);
    let over = places.grow(1, 1 << 20);
    assert!(
        matches!(over, Err(Unplaced::Host(BudgetsRefusal::Kept { .. }))),
        "{over:?}"
    );
    assert_eq!(
        lines(&locks),
        grown,
        "a refused growth keeps the entry's line"
    );
    assert!(matches!(
        places.seat(2, names[0], 1, &six, None),
        Err(Unplaced::Owner(2))
    ));
    assert!(matches!(places.grow(2, 1), Err(Unplaced::Owner(2))));
    assert_eq!(seats, [5, 4], "premise: each owner takes the highest one");
    let taken = &[4, 5];
    let beside = OwnerBudgets::admits(host, &locks, 1, 1, &seating(taken));
    assert!(
        matches!(
            beside,
            Err(BudgetsRefusal::Owners {
                short: Short::Processors { free: 0, .. },
                ..
            })
        ),
        "between two starts of an owner its entry holds its processor: {beside:?}"
    );
    drop(places);
    OwnerBudgets::admits(host, &locks, 1, 1, &seating(taken))
        .expect("the entries end with the process's places");
}

/// The process is admitted on an empty table. Owner 1's share is 1, 3, 5, 7 and 9, and between the two entries another
/// process's owner takes 9 to poll on and 5 to check on.
#[test]
fn an_owner_of_several_is_refused_at_its_entry_where_its_share_was_taken_behind_the_judgment() {
    let setup = Setup::new();
    let host = setup.host();
    let locks = stated(host, 1 << 20, 64);
    let seating = |permitted, checks| Seating {
        permitted,
        standing: 64,
        controller: None,
        arena: 1,
        checks,
        bind: &unbound,
    };
    let ten: Vec<u32> = (0..10).collect();
    OwnerBudgets::admits(host, &locks, 2, 1_000, &seating(&ten, 3)).expect("two shares of five");
    let places = Places::new(host, &locks, 2);
    let name = |owner: &str| PathBuf::from(format!("/var/lib/kestrike/{owner}"));
    let (even, odd) = ([0, 2, 4, 6, 8], [1, 3, 5, 7, 9]);
    let first = places.seat(0, &name("owner.0"), 1_000, &seating(&even, 3), None);
    assert_eq!(first.expect("owner 0 enters").0.processor(), 8);
    let beside = name("beside");
    let beside = OwnerBudgets::enter(host, &locks, &beside, 1_000, &seating(&[3, 5, 9], 1));
    let beside = beside.expect("another process's owner");
    assert_eq!(
        (beside.seat().processor(), beside.seat().checks()),
        (9, &[5][..])
    );
    let enter = || places.seat(1, &name("owner.1"), 1_000, &seating(&odd, 3), None);
    let refused = enter().expect_err("an entry with 1, 3 and 7 runs one checking thread of three");
    assert!(
        matches!(
            refused,
            Unplaced::Host(BudgetsRefusal::Owners {
                owners: 2,
                short: Short::Processors {
                    owner: 1,
                    free: 3,
                    ..
                }
            })
        ),
        "{refused}"
    );
    assert_eq!(lines(&locks).len(), 2, "the refused owner makes no entry");
    drop(beside);
    let (seat, _) = enter().expect("the share is clear again");
    assert_eq!((seat.processor(), seat.checks()), (9, &[3, 5, 7][..]));
}

/// The process lays its ranges' directories on its first thread, and each owner enters the host's table on its own.
/// Its next start is admitted behind the lift that gives the files back. A lift that leaves them leaves their memory
/// taken, and an admission that passed over them would refuse the second owner behind the first one's start.
#[test]
fn the_entries_of_an_ended_process_count_against_every_start_while_its_ranges_files_stand_and_against_none_behind_them()
 {
    let setup = Setup::new();
    let host = setup.host();
    let two = ranges(2);
    let cost = two.cost().unwrap();
    let locks = stated(host, cost.memory(), 1_000);
    let scratch = crate::bind::ScratchStart::new("several-budgets");
    let count = std::num::NonZeroU32::new(2).unwrap();
    let held = scratch.lock.held_ranges(scratch.pool(), count).unwrap();
    let permitted: Vec<u32> = (0..2 * crate::bind::OWNER_PROCESSORS as u32).collect();
    let seating = Seating {
        permitted: &permitted,
        standing: 64,
        controller: None,
        arena: 0,
        checks: 3,
        bind: &unbound,
    };
    let state = |owner: usize| &*two.owners()[owner].config.state;
    let places = Places::new(host, &locks, 2);
    std::thread::scope(|scope| {
        for owner in 0..2 {
            let range = held.range(owner as u32).map(std::sync::Arc::as_ref);
            let (places, permitted) = (&places, &permitted);
            scope.spawn(move || {
                let share = crate::bind::share(permitted, 2, owner as u8);
                let own = Seating {
                    permitted: &share,
                    standing: 64,
                    controller: None,
                    arena: 1,
                    checks: 3,
                    bind: &unbound,
                };
                let seated = places.seat(owner, state(owner), cost.budgets, &own, range);
                seated.expect("each owner enters on its own thread");
                let directory = range.unwrap().directory().unwrap();
                directory.mapped("arena", 4096, |_| Ok(())).unwrap();
            });
        }
    });
    drop(places);

    let other = || {
        let name = Path::new("/var/lib/another");
        OwnerBudgets::enter(host, &locks, name, 1, &seating)
    };
    let refused = other().expect_err("the host's memory holds the ended process alone");
    let next = two.admitted(host, &locks, &seating, Ok(()), UNCONTAINED);
    let next = next.expect_err("the process's next start asks the memory that its files hold");
    for said in [refused.to_string(), next.to_string()] {
        for owner in 0..2 {
            let range = held.range(owner).unwrap().made().unwrap().path();
            let ended = format!("(ended, its files stand under {})", range.display());
            assert!(said.contains(&ended), "{said}");
        }
    }
    stated(host, 2 * cost.memory(), 1_000);
    two.admitted(host, &locks, &seating, Ok(()), UNCONTAINED)
        .expect("the memory holds both, and no thread runs on an ended entry's processor");
    stated(host, cost.memory(), 1_000);
    held.clear_behind(true).unwrap();
    two.admitted(host, &locks, &seating, Ok(()), UNCONTAINED)
        .expect("no file stands, so the ended entries count nothing");
    other().expect("nor against another start");
}

struct Lone {
    proves: bool,
    serial: super::Serial,
    guarded: Mutex<Vec<bool>>,
    ups: AtomicU32,
    downs: AtomicU32,
}

impl Ports<TestPlatform> for Lone {
    type Up<'t> = DeviceLease;
    type Refusal = String;

    fn up<'t>(
        &self,
        _: usize,
        _: &'t BufferArena<TestPlatform>,
        registration: &mut ArenaRegistration<'t>,
        _: &mut EngineBudget,
    ) -> Result<DeviceLease, String> {
        self.ups.fetch_add(1, Ordering::AcqRel);
        self.guarded
            .lock()
            .unwrap()
            .push(self.serial.try_hold().is_none());
        Ok(registration.device_attached())
    }

    fn down<'t>(
        &self,
        _: usize,
        up: DeviceLease,
        registration: &mut ArenaRegistration<'t>,
    ) -> bool {
        self.downs.fetch_add(1, Ordering::AcqRel);
        self.guarded
            .lock()
            .unwrap()
            .push(self.serial.try_hold().is_none());
        match self.proves {
            true => registration.device_stopped(up.stopped()).is_ok(),
            false => {
                std::mem::forget(up);
                false
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    Serves,
    Strikes,
    StrikesBare,
    Resumes,
    Overdue,
}

struct Framed {
    dir: PathBuf,
    ports: Lone,
    turn: Turn,
    asked: std::sync::Arc<crate::native::Asked>,
    ends: Mutex<Vec<End>>,
    ported: Mutex<Vec<Ported<u32>>>,
}

impl Framed {
    fn new(proves: bool, turn: Turn) -> Self {
        let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "several", 0o700);
        let mut made = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
        made.create(dir.join("owner.0"))
            .expect("the owner's state directory");
        Self {
            dir,
            ports: Lone {
                proves,
                serial: super::Serial::default(),
                guarded: Mutex::default(),
                ups: AtomicU32::new(0),
                downs: AtomicU32::new(0),
            },
            turn,
            asked: std::sync::Arc::default(),
            ends: Mutex::default(),
            ported: Mutex::default(),
        }
    }

    fn ran(&self) -> (Ending<Entry>, End, Option<Ported<u32>>) {
        let (_send, proof) = std::sync::mpsc::channel();
        let (stop, pulse) = (AtomicBool::new(false), Pulse::default());
        let start = Start {
            owner: 0,
            incarnation: Incarnation::new(1).unwrap(),
            ended: None,
            unsettled: false,
            seat: (),
            entry: None,
            stop: &stop,
            pulse: &pulse,
            proof,
        };
        let ending = body(self, start, &|| false);
        let end = self
            .ends
            .lock()
            .unwrap()
            .pop()
            .expect("the body tells its end");
        (ending, end, self.ported.lock().unwrap().pop())
    }
}

impl Drop for Framed {
    fn drop(&mut self) {
        let _removed = std::fs::remove_dir_all(&self.dir);
    }
}

impl Owner for Framed {
    type Platform = TestPlatform;
    type Seat = ();
    type Place = ();
    type Env = Environment;
    type Client = ();
    type Returned<'l>
        = ()
    where
        Self: 'l;
    type Serial<'g>
        = ()
    where
        Self: 'g;
    type Refusal = String;

    fn place(&self, _: usize, _: Kept) -> Result<(), String> {
        Ok(())
    }

    fn lock(&self, owner: usize) -> Result<OwnerLock, String> {
        let state = self.dir.join(format!("owner.{owner}"));
        OwnerLock::acquire(&state).map_err(|error| error.to_string())
    }

    fn storage(&self, _: usize) -> Result<Storage<TestPlatform>, String> {
        Ok(crate::storage::warm_sim::storage(1))
    }

    fn env(&self) -> Environment {
        Environment::detached()
    }

    fn arena(&self, _: usize) -> Result<BufferArena<TestPlatform>, String> {
        Ok(registration_tests::new_arena())
    }

    fn serial(&self) {}

    fn register<'a>(
        &self,
        _: usize,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        Ok(registration_tests::ready(env, arena))
    }

    fn tenure<'l>(&self, held: Held<'l, '_, '_, Self>) -> Tenure<(), ()> {
        let mut budget = EngineBudget::unlimited();
        let serve =
            |_: &mut DeviceLease, _: &mut ArenaRegistration<'_>, _: &mut EngineBudget| match self
                .turn
            {
                Turn::Serves | Turn::Overdue => {
                    let free = self.ports.serial.try_hold().is_some();
                    self.ports.guarded.lock().unwrap().push(!free);
                    7
                }
                Turn::Resumes => std::panic::resume_unwind(Box::new("raised again past the hook")),
                _ => panic!("planted in a turn behind the port"),
            };
        let ported = match self.turn {
            Turn::StrikesBare => {
                let mut up = self
                    .ports
                    .up(held.owner, held.arena, held.registration, &mut budget)
                    .unwrap();
                let served = serve(&mut up, held.registration, &mut budget);
                let proven = self.ports.down(held.owner, up, held.registration);
                Ported {
                    served: Some(served),
                    proven,
                }
            }
            _ => ported(
                &self.ports,
                held.owner,
                held.arena,
                held.registration,
                &mut budget,
                &self.ports.serial,
                serve,
            )
            .unwrap(),
        };
        self.ported.lock().unwrap().push(ported);
        Tenure {
            label: Some(match ported.served {
                Some(_) => Ended::Stopped,
                None => Ended::Rerun,
            }),
            planned: ported.served.is_some(),
            done: false,
            unpublished: None,
            client: None,
            returned: None,
            proof: None,
            stuck: Vec::new(),
            cause: None,
        }
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        if self.turn != Turn::Overdue {
            return Ok(registration_tests::watchdog());
        }
        let asked: std::sync::Arc<dyn crate::native::Supervisor> = self.asked.clone();
        Watchdog::arm(std::time::Duration::ZERO, asked).map_err(|error| error.to_string())
    }

    fn patience(&self) -> std::time::Duration {
        std::time::Duration::from_millis(50)
    }

    fn room(&self, _: &mut (), _: Kept) -> bool {
        true
    }

    fn refused(&self, owner: usize, step: Step, refusal: String) {
        panic!("owner {owner} is refused at {step:?}: {refusal}");
    }

    fn ended(&self, _: usize, end: End) {
        self.ends.lock().unwrap().push(end);
    }
}

#[test]
fn a_panic_in_a_turn_behind_a_port_stops_the_port_inside_its_call_and_the_owner_does_not_end_held()
{
    let bare = Framed::new(true, Turn::StrikesBare);
    let (ending, end, ported) = bare.ran();
    assert_eq!(
        (ending.held, end.unproven, end.unwound, ported.is_none()),
        (true, true, true, true),
        "premise: a tenure that unwinds past its port leaves the port's lease out, and the owner ends held"
    );
    assert_eq!(
        bare.ports.downs.load(Ordering::Acquire),
        0,
        "premise: no stop ran"
    );

    let framed = Framed::new(true, Turn::Strikes);
    let (ending, end, ported) = framed.ran();
    let ports = [&framed.ports.ups, &framed.ports.downs].map(|count| count.load(Ordering::Acquire));
    assert_eq!(
        ports,
        [1, 1],
        "the port is stopped once, inside the call that brought it up"
    );
    assert_eq!(
        ported,
        Some(Ported {
            served: None,
            proven: true
        })
    );
    assert!(
        !ending.held && !end.unproven && end.undo.is_none() && end.kept.is_none(),
        "the registration is undone on the port's proof and the owner starts again: {end:?}"
    );
    assert_eq!(
        (ending.label, ending.planned, end.note.is_some()),
        (Some(Ended::Rerun), false, true),
        "the end names the panic"
    );

    let served = Framed::new(true, Turn::Serves);
    let (ending, end, ported) = served.ran();
    assert_eq!(
        ported,
        Some(Ported {
            served: Some(7),
            proven: true
        })
    );
    assert!(
        !ending.held && end.undo.is_none() && end.note.is_none(),
        "{end:?}"
    );
    assert_eq!(
        *served.ports.guarded.lock().unwrap(),
        [true, false, true],
        "the port comes up and goes down under the serial guard, and the owner serves outside it"
    );

    let unproven = Framed::new(false, Turn::Strikes);
    let (ending, end, ported) = unproven.ran();
    assert_eq!(
        ported,
        Some(Ported {
            served: None,
            proven: false
        })
    );
    assert!(
        ending.held && end.unproven && !end.kept.is_none(),
        "a port whose stop is unproven keeps its owner held: {end:?}"
    );
}

struct Counts(u32);

impl crate::host::owners::Holding for Counts {
    type Seat = ();

    fn lend(&mut self, _: usize) -> Option<()> {
        None
    }

    fn turn(&mut self, _: u64) -> crate::storage::Turn {
        self.0 += 1;
        match self.0 {
            1 => crate::storage::Turn::Lending,
            _ => crate::storage::Turn::Closing,
        }
    }

    fn turn_beside(&mut self, now_us: u64) -> crate::storage::Turn {
        self.turn(now_us)
    }

    fn close(&mut self, _: u64) {}

    fn ended_proof(&mut self, _: usize) -> Option<crate::native::DeviceStopped> {
        None
    }
}

#[test]
fn the_holder_s_turn_runs_under_the_serial_lock_and_is_passed_over_one_drain_bound_while_an_owner_holds_it()
 {
    use super::{PASSED_US, Serial, guarded, passed};
    use crate::host::owners::Holding;
    use crate::storage::Turn;

    let serial = Serial::default();
    let lines = std::cell::RefCell::new(Vec::new());
    let said = |line: String| lines.borrow_mut().push(line);
    let mut guarded = guarded(Counts(0), &serial, &said);
    let held = serial.hold(Some(1));
    assert_eq!(
        guarded.turn(1),
        Turn::Lending,
        "no turn ran yet, and none runs under an owner's hold"
    );
    drop(held);
    assert_eq!(
        guarded.turn(2),
        Turn::Lending,
        "the first turn of the holder"
    );
    assert_eq!(guarded.turn(3), Turn::Closing);
    let held = serial.hold(Some(1));
    assert_eq!(
        guarded.turn(4),
        Turn::Closing,
        "a passed turn answers as the last one did"
    );
    assert_eq!(guarded.turn(3 + PASSED_US), Turn::Closing);
    assert!(
        lines.borrow().is_empty(),
        "one microsecond short of the bound the holder is still passed over"
    );
    assert_eq!(guarded.turn(4 + PASSED_US), Turn::Closing);
    assert_eq!(guarded.turn(5 + PASSED_US), Turn::Closing);
    assert_eq!(
        *lines.borrow(),
        [passed(Some(1), PASSED_US / 1_000_000)],
        "behind the bound the owner that holds the lock is named once"
    );
    drop(held);
    assert_eq!(guarded.turn(6 + PASSED_US), Turn::Closing);
    assert_eq!(
        guarded.into_inner().0,
        5,
        "the holder turned twice with the lock free, twice behind the bound and once more behind the release"
    );
}

struct Lends {
    lent: Vec<bool>,
    closed: bool,
}

impl crate::host::owners::Holding for Lends {
    type Seat = ();

    fn lend(&mut self, range: usize) -> Option<()> {
        let free = !self.closed && !std::mem::replace(self.lent.get_mut(range)?, true);
        free.then_some(())
    }

    fn turn(&mut self, _: u64) -> crate::storage::Turn {
        match self.closed {
            true => crate::storage::Turn::Stopped,
            false => crate::storage::Turn::Lending,
        }
    }

    fn turn_beside(&mut self, now_us: u64) -> crate::storage::Turn {
        self.turn(now_us)
    }

    fn close(&mut self, _: u64) {
        self.closed = true;
    }

    fn ended_proof(&mut self, _: usize) -> Option<crate::native::DeviceStopped> {
        None
    }
}

struct Crowd {
    dir: PathBuf,
    ports: Lone,
    began: Vec<AtomicU32>,
    ends: Mutex<Vec<(usize, bool)>>,
}

impl Drop for Crowd {
    fn drop(&mut self) {
        let _removed = std::fs::remove_dir_all(&self.dir);
    }
}

impl Owner for Crowd {
    type Platform = TestPlatform;
    type Seat = ();
    type Place = ();
    type Env = Environment;
    type Client = ();
    type Returned<'l>
        = ()
    where
        Self: 'l;
    type Serial<'g>
        = super::Serialized<'g>
    where
        Self: 'g;
    type Refusal = String;

    fn place(&self, _: usize, _: Kept) -> Result<(), String> {
        Ok(())
    }

    fn lock(&self, owner: usize) -> Result<OwnerLock, String> {
        let state = self.dir.join(format!("owner.{owner}"));
        OwnerLock::acquire(&state).map_err(|error| error.to_string())
    }

    fn storage(&self, _: usize) -> Result<Storage<TestPlatform>, String> {
        Ok(crate::storage::warm_sim::storage(1))
    }

    fn env(&self) -> Environment {
        Environment::detached()
    }

    fn arena(&self, _: usize) -> Result<BufferArena<TestPlatform>, String> {
        Ok(registration_tests::new_arena())
    }

    fn serial(&self) -> super::Serialized<'_> {
        self.ports.serial.hold(None)
    }

    fn register<'a>(
        &self,
        _: usize,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        Ok(registration_tests::ready(env, arena))
    }

    fn tenure<'l>(&self, held: Held<'l, '_, '_, Self>) -> Tenure<(), ()> {
        let (owner, stop) = (held.owner, held.stop);
        let mut budget = EngineBudget::unlimited();
        let serve = |_: &mut DeviceLease, _: &mut ArenaRegistration<'_>, _: &mut EngineBudget| {
            self.began[owner].fetch_add(1, Ordering::AcqRel);
            while !stop.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
        };
        let serial = &self.ports.serial;
        let ported = ported(
            &self.ports,
            owner,
            held.arena,
            held.registration,
            &mut budget,
            serial,
            serve,
        );
        let proven = ported.is_ok_and(|ported| ported.proven && ported.served.is_some());
        Tenure {
            label: Some(Ended::Stopped),
            planned: proven,
            done: false,
            unpublished: None,
            client: None,
            returned: None,
            proof: None,
            stuck: Vec::new(),
            cause: None,
        }
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        Ok(registration_tests::watchdog())
    }

    fn room(&self, _: &mut (), _: Kept) -> bool {
        true
    }

    fn refused(&self, owner: usize, step: Step, refusal: String) {
        panic!("owner {owner} is refused at {step:?}: {refusal}");
    }

    fn ended(&self, owner: usize, end: End) {
        let whole = end.kept.is_none() && end.undo.is_none() && !end.unproven && !end.unwound;
        self.ends.lock().unwrap().push((owner, whole));
    }
}

#[test]
fn eight_owners_of_one_process_each_serve_behind_their_own_port_and_hold_a_processor_and_an_entry_each()
 {
    use crate::host::link::StatusCell;
    use crate::host::owners::{Over, Owned, Owners};
    use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};
    use crate::host::time_namespace::Source;

    const OWNERS: usize = 8;
    let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "several-eight", 0o700);
    for owner in 0..OWNERS {
        let mut made = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
        made.create(dir.join(format!("owner.{owner}")))
            .expect("the owner's state directory");
    }
    let crowd = Crowd {
        dir,
        ports: Lone {
            proves: true,
            serial: super::Serial::default(),
            guarded: Mutex::default(),
            ups: AtomicU32::new(0),
            downs: AtomicU32::new(0),
        },
        began: (0..OWNERS).map(|_| AtomicU32::new(0)).collect(),
        ends: Mutex::default(),
    };
    let begun = || {
        crowd
            .began
            .iter()
            .map(|began| began.load(Ordering::Acquire))
            .sum::<u32>()
    };
    let (clock, stop) = (std::cell::Cell::new(0_u64), AtomicBool::new(false));
    let words: Vec<AtomicBool> = (0..OWNERS).map(|_| AtomicBool::new(false)).collect();
    let cells: Vec<StatusCell> = (0..OWNERS).map(|_| StatusCell::default()).collect();
    let ranges: Vec<Owned<'_>> = (0..OWNERS)
        .map(|owner| Owned {
            stop: &words[owner],
            cell: &cells[owner],
        })
        .collect();
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 42_000_000,
        start_us: 10_000_000,
        tries: PUBLISH_TRIES,
    };
    let mut now_us = || {
        clock.set(clock.get() + 1);
        clock.get()
    };
    let mut turns = 0_u32;
    let mut park = || {
        turns += 1;
        assert!(
            turns < 4_000_000,
            "the loop ends: {} of {OWNERS} began",
            begun()
        );
        stop.store(begun() == OWNERS as u32, Ordering::Release);
        std::thread::yield_now();
    };
    let told = Mutex::new(Vec::new());
    let said = |line: String| told.lock().unwrap().push(line);
    let owners = Owners {
        holder: Lends {
            lent: vec![false; OWNERS],
            closed: false,
        },
        ranges: &ranges,
        policy: Policy::new(terms, None).unwrap(),
        ended: None,
        time: &Source::INITIAL,
        stop: &stop,
        now_us: &mut now_us,
        park: &mut park,
    };
    let ran = super::bodies(owners, &crowd, Ground::Iommu, &said)
        .expect("the initial time namespace is admitted");
    assert_eq!(
        (ran.over, &ran.held[..], told.lock().unwrap().len()),
        (Over::Requested, &[][..], 0),
        "the eight owners end whole by the stop of all"
    );
    let mut ends = crowd.ends.lock().unwrap().clone();
    ends.sort_unstable();
    let whole: Vec<(usize, bool)> = (0..OWNERS).map(|owner| (owner, true)).collect();
    assert_eq!(ends, whole);
    let ports = [&crowd.ports.ups, &crowd.ports.downs].map(|count| count.load(Ordering::Acquire));
    assert_eq!(
        ports,
        [8, 8],
        "each owner's port came up once and went down once"
    );
    let guarded = crowd.ports.guarded.lock().unwrap().clone();
    assert_eq!(
        guarded, [true; 16],
        "each port came up and went down under the process's lock"
    );

    let setup = Setup::new();
    let host = setup.host();
    let locks = stated(host, 1 << 30, 64);
    let own = crate::bind::OWNER_PROCESSORS;
    let permitted: Vec<u32> = (0..(OWNERS * own) as u32).collect();
    let places = Places::new(host, &locks, OWNERS);
    let mut seats = Vec::new();
    for owner in 0..OWNERS {
        let share = crate::bind::share(&permitted, OWNERS as u8, owner as u8);
        let seating = Seating {
            permitted: &share,
            standing: u32::MAX,
            controller: None,
            arena: 1,
            checks: 3,
            bind: &unbound,
        };
        let name = PathBuf::from(format!("/var/lib/kestrike/owner.{owner}"));
        let seated = places.seat(owner, &name, 1_000, &seating, None);
        let (seat, _) = seated.expect("each owner enters on its share");
        let taken: Vec<u32> = (seat.checks().iter().copied())
            .chain([seat.processor()])
            .collect();
        assert_eq!(taken.len(), 4, "owner {owner} polls and runs three checks");
        assert!(
            taken.iter().all(|processor| share.contains(processor)),
            "owner {owner} stands on its own share"
        );
        let checks = locks.join(format!("budgets.{owner}.checks"));
        let named: Vec<String> = seat.checks().iter().map(u32::to_string).collect();
        assert_eq!(
            std::fs::read_to_string(checks).unwrap(),
            format!("{}\n", named.join(" "))
        );
        seats.extend(taken);
    }
    seats.sort_unstable();
    seats.dedup();
    assert_eq!(
        (seats.len(), lines(&locks).len()),
        (4 * OWNERS, OWNERS),
        "eight owners hold four processors each and eight entries of the host's table"
    );
}

#[test]
fn a_held_end_and_a_contained_panic_say_first_that_the_others_serve_then_the_range_that_is_out_and_the_act_of_their_ground()
 {
    for (ground, own, other) in [
        (
            Ground::Iommu,
            "the host's IOMMU contains its device",
            "the boot's mark",
        ),
        (
            Ground::Files,
            "its range's files and the boot's mark stay behind this process's end",
            "IOMMU",
        ),
    ] {
        for (line, neighbours) in [
            (stays(5, 8, false, ground), "the other owners serve on"),
            (unwound(5, 8, false, ground), "the other owners serve on"),
            (stays(5, 8, true, ground), NEXT_END),
            (unwound(5, 8, true, ground), NEXT_END),
        ] {
            let at = |words: &str| {
                line.find(words)
                    .unwrap_or_else(|| panic!("{ground:?} lacks {words:?}: {line}"))
            };
            let serves = at(neighbours);
            let out = at("range 5 of the drive's 8 is out until this process starts again");
            let never = at("the owner starts no more in this process");
            let act = at("stop this process at its next planned restart");
            assert!(
                serves < out && out < never && never < at(own) && at(own) < act,
                "{ground:?}: the neighbours, the range, the owner, the ground and the act, in that order: {line}"
            );
            for gone in [
                "keep this process running",
                "gives the kernel memory",
                other,
            ] {
                assert!(!line.contains(gone), "{ground:?} says {gone:?}: {line}");
            }
        }
    }
    assert_eq!(
        (admitted(2).ground(), Ground::of(true), Ground::of(false)),
        (Ground::Iommu, Ground::Files, Ground::Iommu),
        "a plan that admits no host without an IOMMU stands on the IOMMU"
    );
    let next = stays(0, 2, false, Ground::Files);
    assert!(
        next.ends_with("its next start proves the device quiet or asks for a reboot"),
        "{next}"
    );
}

#[test]
fn an_owner_whose_teardown_passes_its_deadline_ends_held_behind_a_supervisor_that_returns() {
    let overdue = Framed::new(true, Turn::Overdue);
    let (ending, end, ported) = overdue.ran();
    assert_eq!(
        ported,
        Some(Ported {
            served: Some(7),
            proven: true
        }),
        "premise: the port's own stop is proven"
    );
    let step = end.undo.map(|refused| refused.step);
    assert_eq!(
        (step, overdue.asked.requests()),
        (Some(crate::native::RegistrationStep::Watchdog), 1),
        "the undo stops at the deadline, and the supervisor is asked once and returns: {end:?}"
    );
    assert!(
        ending.held && end.unproven && end.kept.arena > 0,
        "the owner starts no more and its arena stays mapped: {end:?}"
    );
    assert!(
        !ending.lost,
        "a deadline is no lost port: the neighbours' next starts stand"
    );
}

#[test]
fn a_serving_that_unwinds_past_the_hook_counts_against_its_owner_with_no_note() {
    let id = "host::several::tests::a_serving_that_unwinds_past_the_hook_counts_against_its_owner_with_no_note";
    crate::exact_child::run(id, std::time::Duration::from_secs(120), || {
        let beside = crate::host::panic_note::mark(1);
        let resumed = Framed::new(true, Turn::Resumes);
        let (ending, end, ported) = resumed.ran();
        assert_eq!(
            ported,
            Some(Ported {
                served: None,
                proven: true
            })
        );
        assert_eq!(
            (end.note.is_some(), end.unwound, end.struck, ending.held),
            (false, false, true, false),
            "the hook saw no panic and the port's call contained the unwind, and the end still counts one: {end:?}"
        );
        assert!(
            !beside.struck(),
            "the neighbour's mark reads no panic of owner 0"
        );
        let served = Framed::new(true, Turn::Serves);
        let (_, end, _) = served.ran();
        assert!(!end.struck, "a whole tenure counts none: {end:?}");
    });
}

struct Closes {
    undrained: Option<usize>,
    failed: Option<usize>,
}

impl crate::host::owners::Holding for Closes {
    type Seat = ();

    fn lend(&mut self, _: usize) -> Option<()> {
        None
    }

    fn turn(&mut self, _: u64) -> crate::storage::Turn {
        crate::storage::Turn::Closing
    }

    fn turn_beside(&mut self, now_us: u64) -> crate::storage::Turn {
        self.turn(now_us)
    }

    fn close(&mut self, _: u64) {}

    fn undrained(&self) -> Option<usize> {
        self.undrained
    }

    fn failed(&self) -> Option<usize> {
        self.failed
    }

    fn ended_proof(&mut self, _: usize) -> Option<crate::native::DeviceStopped> {
        None
    }
}

#[test]
fn a_drive_that_closes_for_one_owner_is_said_once_with_that_owner_s_index_and_its_cause() {
    use crate::host::owners::Holding;

    let (two, four) = (Some(2), Some(4));
    for (undrained, failed, silent, expected) in [
        (two, None, None, vec![super::unanswered(2)]),
        (None, four, None, vec![super::unwritten(4)]),
        (None, None, Some(1), vec![super::silent(1)]),
        (None, None, None, vec![]),
    ] {
        let lines = std::cell::RefCell::new(Vec::new());
        let said = |line: String| lines.borrow_mut().push(line);
        let (closing, behind) = (std::cell::Cell::new(false), super::Behind::of(8));
        let holder = Closes { undrained, failed };
        let mut watched = super::Watched {
            holder,
            closing: &closing,
            said: &said,
            behind: &behind,
            cause: &|_| None,
        };
        silent.into_iter().for_each(|range| watched.silent(range));
        watched.turn(1);
        watched.turn(2);
        assert_eq!(*lines.borrow(), expected);
        for line in &expected {
            assert!(
                line.contains("the drive closes") && line.contains("every owner of this process"),
                "{line}"
            );
        }
    }
}
