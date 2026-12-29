//! These tests run [`frames_held`] over a scratch host's `/proc` files and check that a registration refuses a host
//! that [`frames_held`] refuses.

use std::fs;
use std::path::PathBuf;

use super::dataplane_tests;
use super::dma::{DmaObserved, OpenRoad, OpenRoads, frames_held};
use super::env::Environment;
use super::registration::{RegistrationError, RegistrationStep};
use super::registration_tests::{ALLOWLISTED, Fake, IOMMU, new_arena, register, release, watchdog};
use crate::bind::{Host, STATUS_BYTES};
use crate::storage::Released;

pub(super) const BOTH: &str = "no IOMMU pins a huge page here, and the kernel may move one that a device addresses: CmaTotal: 65536 kB: take numa_cma= off the kernel's command line, add cma=0 there and boot the host; and vm.enable_soft_offline = 1: set vm.enable_soft_offline=0";
const AREA: &str = "no IOMMU pins a huge page here, and the kernel may move one that a device addresses: CmaTotal: 65536 kB: take numa_cma= off the kernel's command line, add cma=0 there and boot the host";
const SWITCH: &str = "no IOMMU pins a huge page here, and the kernel may move one that a device addresses: vm.enable_soft_offline = 1: set vm.enable_soft_offline=0";
const UNSWITCHED: &str = "no IOMMU pins a huge page here, and the kernel may move one that a device addresses: a kernel that offlines pages softly and has no vm.enable_soft_offline: boot a kernel that has it and set vm.enable_soft_offline=0";

const MEMINFO: &str = "meminfo";
const SOFT: &str = "sys/vm/enable_soft_offline";
const RECOVERY: &str = "sys/vm/memory_failure_recovery";
const AREAS: &str = "CmaTotal:          65536 kB\nCmaFree:           52896 kB\n";

fn meminfo(areas: &str) -> String {
    format!(
        "MemTotal:       259244576 kB\nMemFree:        248000000 kB\n{areas}HugePages_Total:       4\nHugepagesize:       2048 kB\nHugetlb:            8192 kB\n"
    )
}

fn set(host: &Host, file: &str, text: &str) {
    let path = host.proc.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn unset(host: &Host, file: &str) {
    fs::remove_file(host.proc.join(file)).unwrap();
}

pub(super) fn close(host: &Host) {
    let areas = "CmaTotal:              0 kB\nCmaFree:               0 kB\n";
    set(host, MEMINFO, &meminfo(areas));
    set(host, SOFT, "0\n");
    set(host, RECOVERY, "1\n");
}

pub(super) fn open(host: &Host) {
    set(host, MEMINFO, &meminfo(AREAS));
    set(host, SOFT, "1\n");
    set(host, RECOVERY, "1\n");
}

type Edit = fn(&Host);

struct MadeHost(Host, PathBuf);

impl MadeHost {
    fn closed() -> Self {
        let (host, root) = dataplane_tests::host();
        close(&host);
        Self(host, root)
    }
}

impl Drop for MadeHost {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.1);
    }
}

fn said(edit: impl FnOnce(&Host)) -> Result<(), String> {
    let made = MadeHost::closed();
    edit(&made.0);
    let fake = Fake::no_iommu();
    fake.over(&made.0);
    frames_held(&fake, Some(false), Some(true)).map_err(|roads| roads.to_string())
}

#[test]
fn a_host_that_shows_both_roads_closed_is_held() {
    let rows: [(&str, Edit); 4] = [
        ("an area of 0 and the switch at 0", |_| {}),
        ("a kernel built without the areas", |host| {
            set(host, MEMINFO, &meminfo(""));
        }),
        ("a kernel built without memory failures", |host| {
            unset(host, SOFT);
            unset(host, RECOVERY);
        }),
        ("a free count beside an area of 0", |host| {
            let areas = "CmaTotal:              0 kB\nCmaFree:           52896 kB\n";
            set(host, MEMINFO, &meminfo(areas));
        }),
    ];
    for (row, edit) in rows {
        assert_eq!(said(edit), Ok(()), "{row}");
    }
}

#[test]
fn each_open_road_is_refused_by_what_stood_and_its_act() {
    let rows: [(&str, Edit, &str); 5] = [
        ("an area", |host| set(host, MEMINFO, &meminfo(AREAS)), AREA),
        (
            "an area with no free page",
            |host| {
                let areas = "CmaTotal:          65536 kB\nCmaFree:               0 kB\n";
                set(host, MEMINFO, &meminfo(areas));
            },
            AREA,
        ),
        ("the switch at 1", |host| set(host, SOFT, "1\n"), SWITCH),
        (
            "no switch beside the memory failures' setting",
            |host| unset(host, SOFT),
            UNSWITCHED,
        ),
        ("both roads", open, BOTH),
    ];
    for (row, edit, words) in rows {
        assert_eq!(said(edit), Err(words.to_owned()), "{row}");
    }
}

fn mounted(host: &Host, record: &str) {
    let table = host.proc.join("thread-self/mountinfo");
    let own = fs::read_to_string(&table).unwrap();
    fs::write(table, format!("{own}{record}")).unwrap();
}

/// A read that gives no value refuses, and its refusal names the setting. In each row the file's own text, or its
/// absence, reads as a closed road to a reader that takes a failed read as 0, that takes a cut text as whole, or
/// that ignores the mount over the file. A directory in the place of `meminfo` and a link there that leads to no
/// file each refuse by their own cause: a reader that takes either for an absent file, or the directory for a
/// malformed text, gives other words.
#[test]
fn a_reading_that_fails_is_malformed_or_stands_under_a_mount_is_refused_by_its_setting() {
    let area = "CmaTotal of /proc/meminfo gives no reading, since ";
    let soft = "vm.enable_soft_offline gives no reading, since ";
    let malformed = "its text is malformed or past its bound";
    let covered = "a mount covers its file, or that file or the mount table does not read whole";
    let absent = "its read failed: entity not found";
    let irregular = "its read failed: invalid input parameter";
    let rows: [(&str, &str, &str, Edit); 19] = [
        ("no meminfo", area, absent, |host| unset(host, MEMINFO)),
        ("a directory in meminfo's place", area, irregular, |host| {
            unset(host, MEMINFO);
            fs::create_dir(host.proc.join(MEMINFO)).unwrap();
        }),
        (
            "a meminfo link that leads to no file",
            area,
            covered,
            |host| {
                unset(host, MEMINFO);
                std::os::unix::fs::symlink("gone", host.proc.join(MEMINFO)).unwrap();
            },
        ),
        ("an empty meminfo", area, malformed, |host| {
            set(host, MEMINFO, "")
        }),
        (
            "a meminfo cut ahead of the areas",
            area,
            malformed,
            |host| {
                set(
                    host,
                    MEMINFO,
                    "MemTotal:       259244576 kB\nMemFree:        248000000 kB\n",
                );
            },
        ),
        ("a meminfo past its bound", area, malformed, |host| {
            let long = usize::try_from(STATUS_BYTES).unwrap();
            set(
                host,
                MEMINFO,
                &(meminfo("CmaTotal: 0 kB\n") + &"\n".repeat(long)),
            );
        }),
        ("an area with no colon", area, malformed, |host| {
            set(host, MEMINFO, &meminfo("CmaTotal          65536 kB\n"));
        }),
        ("an area in another unit", area, malformed, |host| {
            set(host, MEMINFO, &meminfo("CmaTotal:             64 MB\n"));
        }),
        ("an area with no count", area, malformed, |host| {
            set(host, MEMINFO, &meminfo("CmaTotal:  kB\n"));
        }),
        ("two areas' lines", area, malformed, |host| {
            set(
                host,
                MEMINFO,
                &meminfo("CmaTotal: 0 kB\nCmaTotal: 65536 kB\n"),
            );
        }),
        ("a free count and no total", area, malformed, |host| {
            set(host, MEMINFO, &meminfo("CmaFree:               0 kB\n"));
        }),
        ("a mount over meminfo", area, covered, |host| {
            mounted(host, "40 20 0:40 / /proc/meminfo rw - tmpfs tmpfs rw\n");
        }),
        ("an empty switch", soft, malformed, |host| {
            set(host, SOFT, "")
        }),
        ("a switch at 2", soft, malformed, |host| {
            set(host, SOFT, "2\n")
        }),
        ("a switch of words", soft, malformed, |host| {
            set(host, SOFT, "off\n")
        }),
        (
            "a directory in the switch's place",
            soft,
            malformed,
            |host| {
                unset(host, SOFT);
                fs::create_dir(host.proc.join(SOFT)).unwrap();
            },
        ),
        ("a mount over the switch", soft, covered, |host| {
            mounted(
                host,
                "40 20 0:40 / /proc/sys/vm/enable_soft_offline rw - tmpfs tmpfs rw\n",
            );
        }),
        ("a mount that hides both settings", soft, covered, |host| {
            unset(host, SOFT);
            unset(host, RECOVERY);
            mounted(host, "40 20 0:40 / /proc/sys/vm rw - tmpfs tmpfs rw\n");
        }),
        ("a mount over the other setting", soft, covered, |host| {
            unset(host, SOFT);
            unset(host, RECOVERY);
            mounted(
                host,
                "40 20 0:40 / /proc/sys/vm/memory_failure_recovery rw - tmpfs tmpfs rw\n",
            );
        }),
    ];
    let head =
        "no IOMMU pins a huge page here, and the kernel may move one that a device addresses: ";
    for (row, setting, cause, edit) in rows {
        let act = match setting == area {
            true => "lift that cause and start where the kernel's own /proc/meminfo reads",
            false => "lift that cause and start where the kernel's own /proc/sys/vm reads",
        };
        let words = format!("{head}{setting}{cause}, and a start needs it at 0: {act}");
        assert_eq!(said(edit), Err(words), "{row}");
    }
}

#[test]
fn a_mount_table_that_does_not_read_leaves_both_roads_open() {
    let refused = said(|host| unset(host, "thread-self/mountinfo")).expect_err("no table");
    for setting in ["CmaTotal of /proc/meminfo", "vm.enable_soft_offline"] {
        assert!(
            refused.contains(&format!("{setting} gives no reading")),
            "{refused}"
        );
    }
}

fn refused_as(roads: OpenRoads) -> RegistrationError {
    RegistrationError {
        step: RegistrationStep::Frames(roads),
        code: None,
        page: None,
        retained: false,
    }
}

/// A registration that no earlier read of the posture stands ahead of refuses at its mode's step: DPDK is given no
/// address, and the arena is free to release. Each road refuses alone.
#[test]
fn a_registration_under_no_iommu_refuses_each_open_road_ahead_of_every_native_call() {
    let area = OpenRoad::ContiguousMemory { bytes: 64 << 20 };
    let rows: [(Edit, OpenRoads, &str); 3] = [
        (
            |host| set(host, MEMINFO, &meminfo(AREAS)),
            OpenRoads(area, None),
            AREA,
        ),
        (
            |host| set(host, SOFT, "1\n"),
            OpenRoads(OpenRoad::SoftOffline, None),
            SWITCH,
        ),
        (open, OpenRoads(area, Some(OpenRoad::SoftOffline)), BOTH),
    ];
    for (edit, roads, words) in rows {
        let made = MadeHost::closed();
        edit(&made.0);
        let fake = Fake::no_iommu();
        fake.over(&made.0);
        let (env, arena) = (Environment::detached(), new_arena());
        let refused = register(&env, &arena, &fake, ALLOWLISTED).expect_err(words);
        assert_eq!(refused, refused_as(roads));
        assert_eq!(refused.refusal(), format!("Frames: {words}"));
        assert_eq!(fake.calls(), [], "{words}: a native call");
        assert_eq!(release(arena), Ok(Released::Complete));
        close(&made.0);
        let (env, arena) = (Environment::detached(), new_arena());
        let registered = register(&env, &arena, &fake, ALLOWLISTED);
        let registered = registered.expect("the same host with both roads closed registers");
        registered.unregister(&watchdog()).unwrap();
        assert_eq!(release(arena), Ok(Released::Complete));
    }
}

#[test]
fn with_an_iommu_a_registration_goes_on_with_both_roads_open_and_reads_neither() {
    let made = MadeHost::closed();
    open(&made.0);
    let fake = Fake::iommu();
    fake.over(&made.0);
    for policy in [IOMMU, ALLOWLISTED] {
        assert_eq!(DmaObserved::read(&fake).movable, None);
        let (env, arena) = (Environment::detached(), new_arena());
        let registered = register(&env, &arena, &fake, policy);
        let registered = registered.expect("an IOMMU's mapping pins each page");
        registered.unregister(&watchdog()).unwrap();
        assert_eq!(release(arena), Ok(Released::Complete));
    }
    assert_eq!(fake.asked(), 0, "a road was read under an IOMMU");
}

/// A host that the policy does not list is refused for its mode. No act on the two settings would admit it.
#[test]
fn a_policy_that_forbids_the_posture_refuses_the_mode_and_names_no_road() {
    let made = MadeHost::closed();
    open(&made.0);
    let fake = Fake::no_iommu();
    fake.over(&made.0);
    let (env, arena) = (Environment::detached(), new_arena());
    let refused = register(&env, &arena, &fake, IOMMU).expect_err("an unlisted host");
    assert_eq!(refused.step, RegistrationStep::Mode);
    assert_eq!(release(arena), Ok(Released::Complete));
}
