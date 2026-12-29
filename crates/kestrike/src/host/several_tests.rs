use std::path::{Path, PathBuf};

use super::{Cost, Planned, Road, Several, Unfit, Unplanned, road};
use crate::bind::authority_tests::Setup;
use crate::bind::{BudgetsRefusal, DEVICE_LOCKS, DeviceKind, Host, NvmeBinding, Seating, Short};
use crate::failover::identity::Split;
use crate::host::config::Config;
use crate::host::plan::tests::{configured, cpus, shared_by};
use crate::host::plan::{Plan, Refused};
use crate::host::recover_reach_tests::mapped;
use crate::storage::{HostShare, Slice};

const DRIVE: &str = "vol-0123456789abcde";
const CAPACITY: u64 = 5_625_000_000_000;
const HUGEPAGE: u64 = 2 << 20;

fn entry(kind: DeviceKind, name: &str) -> NvmeBinding {
    NvmeBinding {
        volume: name.to_owned(),
        capacity: CAPACITY,
        ..mapped(kind)
    }
}

fn ranges(owners: u8) -> Several {
    let drive = entry(DeviceKind::Nvme, DRIVE);
    match road(&shared_by(owners), cpus(), &drive) {
        Ok(Road::Ranges(several)) => several,
        other => panic!("{owners} owners plan the ranges of the drive: {other:?}"),
    }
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
    for owners in [2u8, 3, 4] {
        let several = ranges(owners);
        assert_eq!(several.owners().len(), usize::from(owners));
        let mut end = 0;
        for (index, Planned { config, plan }) in several.owners().iter().enumerate() {
            let at = format!("{index} of {owners}");
            let own = Config {
                state: base.state.join(format!("owner.{index}")),
                endpoint: base.endpoint + index as u32,
                owners,
                ..base.clone()
            };
            assert_eq!(*config, own, "{at}");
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

fn by_owners(refused: Result<Road, Unplanned>) -> Option<(u8, bool)> {
    let unplanned = refused.err()?;
    Some((unplanned.owner, unplanned.refused.keys == ["owners"]))
}

#[test]
fn a_count_a_kind_or_a_name_that_plans_no_ranges_is_refused_with_the_first_owner_and_its_key() {
    let drive = entry(DeviceKind::Nvme, DRIVE);
    assert_eq!(
        by_owners(road(&shared_by(5), cpus(), &drive)),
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
fn the_cost_of_one_two_and_four_owners_on_a_local_drive_is_each_owner_s_figure_times_the_count() {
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
        (35, 4_099, 28, kind),
        "one owner of the cases' configuration on a drive of 5,625 GB: {one:?}"
    );
    for (owners, pages, journals, passes) in [
        (1u8, 35, 4_099, 28),
        (2, 70, 8_198, 56),
        (4, 140, 16_396, 112),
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
                2 * usize::from(owners)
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

fn stated(host: &Host, memory_bytes: u64, free_pages: u64) -> PathBuf {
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
        bind: &unbound,
    };
    let four = seating(&[0, 1, 2, 3]);
    let refused = |locks: &Path, seating: &Seating<'_>| match two.admitted(host, locks, seating) {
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
    let short = refused(&locks, &seating(&[0, 1, 2]));
    assert!(
        matches!(
            short,
            Short::Processors {
                asked: 4,
                permitted: 3,
                free: 3,
                ..
            }
        ),
        "{short:?}"
    );
    let locks = stated(host, memory, pages - 1);
    let short = refused(&locks, &four);
    assert!(
        matches!(short, Short::Pages { node: 0, asked, free: Some(free) } if (asked, free) == (pages, pages - 1)),
        "{short:?}"
    );
    assert_eq!(
        entries(&locks),
        Vec::<String>::new(),
        "no refusal wrote an entry"
    );
    let locks = stated(host, memory, pages);
    assert_eq!(two.admitted(host, &locks, &four).ok(), Some(cost));
    assert_eq!(
        entries(&locks),
        Vec::<String>::new(),
        "the admission wrote no entry"
    );
}
