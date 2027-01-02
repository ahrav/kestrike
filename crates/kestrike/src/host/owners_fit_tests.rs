use std::fs;
use std::path::{Path, PathBuf};

use super::super::plan::Plan;
use super::super::plan::tests::shared_by;
use super::fits;
use crate::bind::fixture::{host_at, tmpfs_or_temp_dir};
use crate::bind::{DeviceKind, Host, Mappings, NvmeBinding, OwnerPlace, PORT_HEAP, PROBE_HEAP};
use crate::host::config::Config;
use crate::host::recover_reach_tests::mapped;
use crate::storage::CpuSet;

const HUGEPAGE: u64 = 2 << 20;

struct Scene {
    root: PathBuf,
    host: Host,
}

impl Scene {
    fn new() -> Self {
        let root = crate::scratch::own_dir(&tmpfs_or_temp_dir(), "owners-fit", 0o700);
        let root = fs::canonicalize(root).unwrap();
        let host = host_at(&root);
        fs::create_dir_all(&host.proc).unwrap();
        fs::write(host.proc.join("meminfo"), "MemTotal: 268435456 kB\n").unwrap();
        fs::create_dir(root.join("state")).unwrap();
        Self { root, host }
    }

    fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    fn free(&self, pages: u64) {
        let pool = "devices/system/node/node0/hugepages/hugepages-2048kB";
        let pool = self.host.sys.join(pool);
        fs::create_dir_all(&pool).unwrap();
        fs::write(pool.join("free_hugepages"), pages.to_string()).unwrap();
    }

    fn judged(&self, config: &Config, index: u8, processors: usize) -> Result<(), String> {
        let state = self.state();
        let place = OwnerPlace {
            root: &state,
            index,
            drive: drive(),
        };
        let recovery: Vec<usize> = (1..processors).collect();
        let recovery = CpuSet::from_cpus(&recovery).unwrap();
        let locks = self.root.join("locks");
        fits(&self.host, &locks, config, &place, (recovery, 0))
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn drive() -> Mappings {
    Mappings {
        nvme: Some(NvmeBinding {
            volume: "vol-0123456789abcd".to_owned(),
            capacity: 5_625_000_000_000,
            ..mapped(DeviceKind::Nvme)
        }),
        ..crate::bind::mappings_tests::sample(None)
    }
}

fn shared(state: &Path, owners: u8) -> Config {
    Config {
        state: state.to_owned(),
        ..shared_by(owners)
    }
}

#[test]
fn each_owner_s_bind_judges_the_pages_of_every_arena_and_of_the_environment_s_heap() {
    let scene = Scene::new();
    for owners in [2_u8, 4] {
        let config = shared(&scene.state(), owners);
        let cpus = CpuSet::from_cpus(&[1, 2, 3]).unwrap();
        let plan = Plan::of_owner(&config, cpus, drive().nvme.as_ref(), 0).unwrap();
        let arenas = u64::from(owners) * plan.backing().unwrap().div_ceil(HUGEPAGE);
        let heap = PROBE_HEAP + u64::from(owners) * PORT_HEAP;
        let holder = 1;
        let asked = arenas + holder + heap.div_ceil(HUGEPAGE);
        let processors = 5 * usize::from(owners);
        for index in 0..owners {
            scene.free(asked);
            assert_eq!(scene.judged(&config, index, processors), Ok(()));
            scene.free(asked - 1);
            let short = scene.judged(&config, index, processors).unwrap_err();
            let sum = format!(
                "this start's {owners} owners ask {asked} free 2 MiB hugepages of the host, {arenas} for their \
                 arenas"
            );
            assert!(short.starts_with(&sum), "{short}");
        }
        scene.free(asked);
        let few = scene.judged(&config, 0, processors - 1).unwrap_err();
        let last = owners - 1;
        let sum =
            format!("owner {last} of this start's {owners} owners takes 5 processors of its share");
        assert!(few.starts_with(&sum), "{few}");
    }
}

#[test]
fn a_file_of_another_state_or_of_fewer_owners_is_refused_ahead_of_the_host_s_table() {
    let scene = Scene::new();
    scene.free(1_000);
    let elsewhere = scene.root.join("elsewhere");
    let absent = scene.judged(&shared(&elsewhere, 2), 0, 6).unwrap_err();
    assert!(absent.starts_with("the file's state "), "{absent}");
    fs::create_dir(&elsewhere).unwrap();
    let other = scene.judged(&shared(&elsewhere, 2), 0, 6).unwrap_err();
    assert!(other.contains("is another directory than"), "{other}");
    let third = scene.judged(&shared(&scene.state(), 2), 2, 6).unwrap_err();
    assert!(third.contains("owner 2 is none of the 2 owners"), "{third}");
    assert!(!scene.root.join("locks").exists());
}

/// The directories stand, so the root resolves, and each byte of their names takes four in an entry's line.
#[test]
fn a_root_whose_owners_names_exceed_an_entry_s_line_is_refused_at_the_bind() {
    let scene = Scene::new();
    scene.free(1_000);
    let deep = (0..6).fold(scene.state(), |deep, _| deep.join("\u{e9}".repeat(100)));
    fs::create_dir_all(&deep).unwrap();
    let place = OwnerPlace {
        root: &deep,
        index: 0,
        drive: drive(),
    };
    let cpus = CpuSet::from_cpus(&(1..10).collect::<Vec<usize>>()).unwrap();
    let locks = scene.root.join("locks");
    let long = fits(&scene.host, &locks, &shared(&deep, 2), &place, (cpus, 0)).unwrap_err();
    assert!(long.ends_with("its line exceeds 4096 bytes"), "{long}");
}
