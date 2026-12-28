use std::path::PathBuf;

use super::*;
use crate::bind::authority_tests::{Placement, Setup};
use crate::native::registration_tests::{Posture, postured};
use crate::native::{DmaPolicy, EnvConfig, Environment};
use crate::soak::bound::{
    Shipped, claimed, current_cpu, first_build, receipted, started, unconnected,
};
use crate::storage::LinuxPlatform;
use crate::storage::device::{Scripted, recorded_serving_attach};

const BDF: &str = "0000:5b:1a.0";

#[derive(Clone, Copy, Default)]
struct Meet {
    posture: Posture,
    refused: bool,
    running_pages: bool,
    core: Option<u32>,
    /// `Some(false)` refuses the session, and `Some(true)` leaves each read of an open session unanswered.
    metadata: Option<bool>,
    lone: bool,
}

struct Start<'l, 'r> {
    shipped: Shipped<'l, 'r, Scripted>,
    built: Steps,
    meet: Meet,
}

impl<'l> Attaching<'l, TestPlatform, Scripted> for Start<'l, '_> {
    fn register<'a>(
        &mut self,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        let policy = DmaPolicy {
            allow_no_iommu: !self.meet.refused,
        };
        postured(env, arena, self.meet.posture, policy)
            .map_err(|error| format!("registration: {}", error.refusal()))
    }

    fn attach(
        &mut self,
        registration: &mut ArenaRegistration<'_>,
        config: crate::storage::SpdkConfig,
    ) -> Result<SpdkDisk<'l, Scripted>, String> {
        let disk = Attaching::<LinuxPlatform, _>::attach(&mut self.shipped, registration, config)?;
        (0..1 << 16).for_each(|_| scripted_registers(false));
        Ok(disk)
    }

    fn build(
        &mut self,
        shape: &AttachShape,
    ) -> Result<(Storage<TestPlatform>, BufferArena<TestPlatform>), String> {
        self.built.build(shape)
    }

    fn first_shape(&self) -> AttachShape {
        Attaching::<LinuxPlatform, _>::first_shape(&self.shipped)
    }
}

struct Unanswering;

impl crate::bind::Metadata for Unanswering {
    fn get(&self, _: &str) -> std::io::Result<String> {
        Err(std::io::ErrorKind::TimedOut.into())
    }
}

fn start(setup: &mut Setup, meet: Meet) -> String {
    match composed(setup, meet) {
        Err(refused) => format!("exit 2: {refused}"),
        Ok(Err(refused)) => format!("exit 2 behind the attach: {refused}"),
        Ok(Ok(Some(SoakFailure::Metadata {
            outcome: crate::storage::MetadataOutcome::Unfenced(_),
        }))) => "came through to its loop".to_owned(),
        Ok(Ok(ended)) => format!("ended {ended:?}"),
    }
}

type Ended = Result<Result<Option<SoakFailure>, String>, String>;

fn composed(setup: &mut Setup, meet: Meet) -> Ended {
    let host = setup.host().clone();
    let (_, _, (nvme, _, prepared, claim)) = receipted(&host, &mut setup.lock, |_| Ok(()))?;
    let claim = claimed(&host, &nvme, claim)?;
    let core = current_cpu().ok_or("the current CPU")?;
    let recovery = recovery(core)?;
    if meet.running_pages {
        let arena = arena_with(LinuxPlatform, Some(reservation_limits()), &EBS)?;
        panic!("premise: the running host holds no free hugepage: {arena:?}");
    }
    let metadata = meet.metadata;
    let mut steps = Start {
        shipped: Shipped {
            host,
            lock: &setup.lock,
            metadata: Box::new(move || match metadata {
                None => Ok(Box::new(Placement)),
                Some(true) => Ok(Box::new(Unanswering)),
                Some(false) => Err(unconnected(&std::io::ErrorKind::ConnectionRefused.into())),
            }),
            nvme: &nvme,
            limits: Some(reservation_limits()),
            claim,
            policy: DmaPolicy {
                allow_no_iommu: !meet.refused,
            },
            built: (&SMOKE, &QUICK_BOUND, recovery),
            native: std::marker::PhantomData,
        },
        built: Steps::new(BDF, &[], &Log::default()),
        meet,
    };
    let built = first_build(&mut steps)?;
    if let Some(core) = meet.core {
        let allowed = [];
        let config = EnvConfig {
            core,
            hugepage_dir: Path::new("/dev/hugepages"),
            allowed: &allowed,
        };
        let mut reservation = Environment::reserve();
        started(|log| Environment::initialize_reserved(&config, &mut reservation, Some(log)))
            .map_err(|error| format!("environment: {error:?}"))?;
    }
    let env = Environment::detached();
    let bound = BoundConfig {
        run: Duration::from_millis(50),
        ..QUICK_BOUND
    };
    let wide = Bounds::new(3, 1, 1 << 40, 10, 1 << 20, 0).unwrap();
    let (mut client, mut written) = (None, Vec::new());
    let line = |session, _: &AttachShape| format!("{{\"tenure_session\": {session}}}");
    let run = (wide, prepared, &mut client, line);
    let ended = super::super::bound::attach_and_bump(
        &env,
        built,
        &mut steps,
        PATIENT,
        run,
        &bound,
        &mut written,
    );
    ended.map(|(outcome, _watchdog, arena)| {
        assert_eq!(release(arena), Ok(()));
        outcome
    })
}

/// Each entry the store holds, with the shard record's attempts, or `none`.
fn stored(setup: &Setup) -> String {
    let Some(files) = store_files(&setup.state) else {
        return "no store".to_owned();
    };
    let names: Vec<_> = files
        .iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    let attempts = match names.iter().any(|name| name == "shard-1") {
        true => super::super::store::tests::shard_record(&setup.state)
            .attempts
            .to_string(),
        false => "none".to_owned(),
    };
    format!("{} attempts={attempts}", names.join("+"))
}

#[derive(Clone, Copy)]
enum Take {
    Nothing,
    Gone(&'static str),
    Text(&'static str, &'static str),
    Driver(Option<&'static str>),
}

fn aside(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".aside");
    name.into()
}

fn at(setup: &Setup, entry: &str) -> PathBuf {
    let host = setup.host();
    let below = entry.replace("BDF", BDF);
    match below.split_once('/') {
        Some(("sys", rest)) => host.sys.join(rest),
        Some(("proc", rest)) => host.proc.join(rest),
        _ => panic!("no scratch entry: {entry}"),
    }
}

fn take(setup: &Setup, taken: Take) {
    match taken {
        Take::Nothing => {}
        Take::Gone(entry) => {
            let path = at(setup, entry);
            fs::rename(&path, aside(&path)).unwrap();
        }
        Take::Text(entry, text) => {
            let path = at(setup, entry);
            fs::rename(&path, aside(&path)).unwrap();
            fs::write(&path, text).unwrap();
        }
        Take::Driver(driver) => {
            let path = at(setup, "sys/bus/pci/devices/BDF/driver");
            fs::rename(&path, aside(&path)).unwrap();
            if let Some(driver) = driver {
                let target = setup.host().sys.join("bus/pci/drivers").join(driver);
                fs::create_dir_all(&target).unwrap();
                std::os::unix::fs::symlink(target, &path).unwrap();
            }
        }
    }
}

fn put_back(setup: &Setup, taken: Take) {
    let entry = match taken {
        Take::Nothing => return,
        Take::Gone(entry) | Take::Text(entry, _) => entry,
        Take::Driver(_) => "sys/bus/pci/devices/BDF/driver",
    };
    let path = at(setup, entry);
    let _ = fs::remove_file(&path);
    fs::rename(aside(&path), &path).unwrap();
}

type Row = (&'static str, Take, Meet);

fn rows() -> Vec<Row> {
    use crate::native::IovaMode::{Pa, Va};
    const PCI: &str = "sys/bus/pci/devices/BDF";
    let meet = Meet::default();
    let posture = |iova, guest_iommu, no_iommu| Posture {
        iova,
        guest_iommu,
        no_iommu,
        ..Posture::default()
    };
    let met = |posture, refused| Meet {
        posture,
        refused,
        ..meet
    };
    let tag = "sys/devices/virtual/dmi/id/board_asset_tag";
    let boot = "proc/sys/kernel/random/boot_id";
    let later = "6f2a9a1c-0000-4000-8000-000000000002\n";
    vec![
        ("the instance's tag gone", Take::Gone(tag), meet),
        (
            "another instance's tag",
            Take::Text(tag, "i-0fffffffffffffff0\n"),
            meet,
        ),
        ("the boot ID gone", Take::Gone(boot), meet),
        ("another boot's ID", Take::Text(boot, later), meet),
        (
            "the mount table gone",
            Take::Gone("proc/self/mountinfo"),
            meet,
        ),
        ("no PCI function at the address", Take::Gone(PCI), meet),
        (
            "another PCI pair at the address",
            Take::Text("sys/bus/pci/devices/BDF/device", "0xec20\n"),
            meet,
        ),
        ("the function on no driver", Take::Driver(None), meet),
        ("the function on nvme", Take::Driver(Some("nvme")), meet),
        (
            "one permitted CPU",
            Take::Nothing,
            Meet { lone: true, ..meet },
        ),
        (
            "no free hugepage",
            Take::Nothing,
            Meet {
                running_pages: true,
                ..meet
            },
        ),
        (
            "the thread on CPU 128",
            Take::Nothing,
            Meet {
                core: Some(128),
                ..meet
            },
        ),
        (
            "the IOMMU class unread",
            Take::Nothing,
            met(posture(Va, None, Some(false)), false),
        ),
        (
            "no IOMMU, VFIO in no-IOMMU mode, the word not given",
            Take::Nothing,
            met(posture(Pa, Some(false), Some(true)), true),
        ),
        (
            "no IOMMU, VFIO's no-IOMMU mode off",
            Take::Nothing,
            met(posture(Pa, Some(false), Some(false)), false),
        ),
        (
            "an IOMMU, VFIO in no-IOMMU mode",
            Take::Nothing,
            met(posture(Va, Some(true), Some(true)), false),
        ),
        (
            "a memlock limit of 8 MiB less a page",
            Take::Nothing,
            met(
                Posture {
                    memlock: (8 << 20) - 4096,
                    ..Posture::default()
                },
                false,
            ),
        ),
        (
            "no free memseg list",
            Take::Nothing,
            met(
                Posture {
                    free_lists: 0,
                    ..Posture::default()
                },
                false,
            ),
        ),
        (
            "the metadata service refuses the session",
            Take::Nothing,
            Meet {
                metadata: Some(false),
                ..meet
            },
        ),
        (
            "the metadata service answers no read",
            Take::Nothing,
            Meet {
                metadata: Some(true),
                ..meet
            },
        ),
    ]
}

fn started_under(setup: &mut Setup, meet: Meet) -> String {
    if !meet.lone {
        return start(setup, meet);
    }
    let allowed = CpuSet::current().unwrap();
    let first = allowed.cpus().next().unwrap();
    CpuSet::from_cpus(&[first])
        .unwrap()
        .apply_current()
        .unwrap();
    let ended = start(setup, meet);
    allowed.apply_current().unwrap();
    ended
}

#[test]
fn morning_soak_rows() {
    for (what, taken, meet) in rows() {
        for ran in [false, true] {
            let mut setup = recorded_serving_attach(BDF);
            if ran {
                let ended = start(&mut setup, Meet::default());
                assert_eq!(ended, "came through to its loop", "premise: {what}");
            }
            let ahead = stored(&setup);
            take(&setup, taken);
            let gone = started_under(&mut setup, meet).replace('\n', " // ");
            let behind = stored(&setup);
            put_back(&setup, taken);
            let back = start(&mut setup, Meet::default()).replace('\n', " // ");
            let ran = if ran { "after one run" } else { "first run" };
            crate::native::morning_env_tests::morning_row(&format!(
                "ROW|soak|{what}|{ran}|{gone}|store {ahead} -> {behind}|attached {}|back: {back}|store {}",
                scripted_attached(BDF),
                stored(&setup)
            ));
        }
    }
}

fn refused_line(taken: Take, meet: Meet) -> String {
    let mut setup = recorded_serving_attach(BDF);
    take(&setup, taken);
    let refused = started_under(&mut setup, meet);
    put_back(&setup, taken);
    assert!(refused.starts_with("exit 2: "), "premise: {refused}");
    refused
}

/// The scheduler puts a start on any CPU its thread is permitted, and the native environment names no CPU from 128
/// up. The hosted client holds its thread below that bound. A soak start refused there names the CPU.
#[test]
fn a_soak_start_on_a_cpu_the_environment_cannot_name_is_told_which_cpu() {
    let meet = Meet {
        core: Some(128),
        ..Meet::default()
    };
    let soak = refused_line(Take::Nothing, meet);
    let config = EnvConfig {
        core: 128,
        hugepage_dir: Path::new("/dev/hugepages"),
        allowed: &[],
    };
    let acceptance = crate::soak::acceptance::environment(|log| {
        Environment::initialize_held(&config, log).map(drop)
    });
    let lines = [
        soak,
        acceptance.expect_err("the environment refuses CPU 128"),
    ];
    assert!(
        lines.iter().all(|line| line.contains("CPU 128")),
        "{lines:#?}"
    );
}

/// RB-bind-volume says of the soak that its lines name what it refused and what to do.
#[test]
fn a_soak_start_refused_over_its_host_names_the_thing_and_the_act() {
    use crate::native::IovaMode::Pa;
    let mode = |no_iommu, refused| Meet {
        posture: Posture {
            iova: Pa,
            guest_iommu: Some(false),
            no_iommu: Some(no_iommu),
            ..Posture::default()
        },
        refused,
        ..Meet::default()
    };
    let tag = "sys/devices/virtual/dmi/id/board_asset_tag";
    let other = Take::Text(tag, "i-0fffffffffffffff0\n");
    let rows = [
        (Take::Nothing, mode(true, true), "KESTRIKE_ALLOW_NO_IOMMU"),
        (
            Take::Nothing,
            mode(false, false),
            "enable_unsafe_noiommu_mode",
        ),
        (other, Meet::default(), "another instance"),
    ];
    let unnamed: Vec<_> = rows
        .into_iter()
        .map(|(taken, meet, word)| (word, refused_line(taken, meet)))
        .filter(|(word, line)| !line.contains(word))
        .collect();
    assert!(unnamed.is_empty(), "{unnamed:#?}");
}

#[test]
fn morning_soak_open_files() {
    if std::env::var_os("MORNING_ALONE").is_none() {
        return;
    }
    for ran in [false, true] {
        let mut last = String::new();
        for more in 0..48 {
            let mut setup = recorded_serving_attach(BDF);
            if ran {
                start(&mut setup, Meet::default());
            }
            let gone = crate::native::morning_env_tests::within_files(more, || {
                start(&mut setup, Meet::default())
            });
            let gone = gone.replace('\n', " // ");
            let behind = stored(&setup);
            let back = start(&mut setup, Meet::default()).replace('\n', " // ");
            let row = format!(
                "{gone}|store {behind}|back: {back}|store {}",
                stored(&setup)
            );
            if row != last {
                crate::native::morning_env_tests::morning_row(&format!(
                    "ROW|soak files|ran {ran}|{more} more|{row}"
                ));
            }
            last = row;
        }
    }
}
