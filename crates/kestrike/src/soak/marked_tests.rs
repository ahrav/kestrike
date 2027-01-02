use std::ffi::OsStr;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::PathBuf;
use std::time::Instant;

use super::super::bound::{Activated, first_build, registered, step_parks_over};
use super::super::marked::{held_files, under_mark, unmarked};
use super::*;
use crate::bind::authority_tests::{Setup, states};
use crate::bind::{BOOT_MARK_NAME, Custody, HeldStart, Unguarded, guarded};
use crate::exact_child::{self, ExactChild, Outcome};
use crate::native::DmaObserved;
use crate::storage::device::{NextOwner, Scripted, connect, marked_ahead, quiet_boot};

const PAGE: u64 = 2 << 20;

const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000001";

const PHYSICAL: DmaObserved = DmaObserved {
    guest_iommu: Some(false),
    vfio_no_iommu: Some(true),
    movable: None,
};

const TRANSLATED: DmaObserved = DmaObserved {
    guest_iommu: Some(true),
    vfio_no_iommu: Some(false),
    movable: None,
};

const ADMISSION: &str = "cell-unstopped holds this boot's id: a process may have taken this state directory's device \
                         in this boot, and no stop of it was proven; reboot the host before the next start";

pub(in crate::soak) const MARKED: &str = "cell-unstopped holds this boot's id: a process may have taken this state directory's device \
                      in this boot, and no stop of it was proven; start this state directory's owner once, whose \
                      proofs lift the mark, or reboot the host where no owner is set up here";

fn names(dir: &Path) -> Vec<String> {
    let listed = fs::read_dir(dir).unwrap();
    let mut names: Vec<String> = listed
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

pub(in crate::soak) struct Place {
    setup: Setup,
    boot: String,
    pool: PathBuf,
}

impl Place {
    pub(in crate::soak) fn new() -> Self {
        let setup = Setup::new();
        let boot = setup.lock.mappings().unwrap().boot;
        let user = fs::metadata("/proc/self").unwrap().uid();
        let pool = crate::scratch::own_dir(&states(user), "soak-pool", 0o700);
        Self { setup, boot, pool }
    }

    fn mark(&self) -> Option<String> {
        fs::read_to_string(self.setup.state.join(BOOT_MARK_NAME)).ok()
    }

    fn starts(&self) -> PathBuf {
        starts(&self.setup.state, &self.pool)
    }

    pub(in crate::soak) fn files(&self) -> HeldStart {
        let files = self.setup.lock.held_start(&self.pool).unwrap();
        files.paged(PAGE)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.pool);
    }
}

fn starts(state: &Path, pool: &Path) -> PathBuf {
    let state = fs::metadata(state).unwrap();
    pool.join(format!("kestrike-held-{:x}-{:x}", state.dev(), state.ino()))
}

struct Filed<'f> {
    steps: Steps,
    files: Option<&'f HeldStart>,
    behind: &'f mut dyn FnMut(usize, Option<&HeldStart>),
}

impl Attaching<'static, TestPlatform, Scripted> for Filed<'_> {
    fn register<'a>(
        &mut self,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        self.steps.register(env, arena)
    }

    fn attach(
        &mut self,
        registration: &mut ArenaRegistration<'_>,
        config: crate::storage::SpdkConfig,
    ) -> Result<SpdkDisk<'static, Scripted>, String> {
        let attached = self.steps.requests.len();
        let disk = self.steps.attach(registration, config)?;
        (self.behind)(attached, self.files);
        Ok(disk)
    }

    fn build(
        &mut self,
        shape: &AttachShape,
    ) -> Result<(Storage<TestPlatform>, BufferArena<TestPlatform>), String> {
        let (storage, spare) = self.steps.build(shape)?;
        release(spare)?;
        let platform = TestPlatform::heap(4096);
        let arena = arena_with(
            platform,
            Some(reservation_limits()),
            shape.maintenance_pool(self.steps.kind),
            shape,
            self.files,
        )?;
        Ok((storage, arena))
    }

    fn first_shape(&self) -> AttachShape {
        self.steps.first_shape()
    }
}

type Ran = Result<Option<SoakFailure>, String>;

fn soaked(
    lock: &OwnerLock,
    (boot, files): (&str, Option<HeldStart>),
    (steps, patience): (Steps, Duration),
    behind: &mut dyn FnMut(usize, Option<&HeldStart>),
) -> Ran {
    under_mark(lock, boot, files, |files| {
        let mut steps = Filed {
            steps,
            files,
            behind,
        };
        let first = first_build(&mut steps)?;
        let begin = |shape: &AttachShape| {
            Ok(Activated {
                session: crate::storage::next_session(),
                records: None,
                line: driven_under(shape),
                label: None,
            })
        };
        let config = SoakConfig {
            patience,
            ..PATIENT
        };
        let (env, under) = (Environment::detached(), (serving(), begin));
        let (outcome, watchdog, arena) = connect::or_hold("run", || {
            attach_and_drive(
                &env,
                first,
                &mut steps,
                config,
                under,
                &QUICK_BOUND,
                Vec::new(),
            )
        })?;
        let _ = watchdog.disarm();
        drop(watchdog);
        release(arena)?;
        outcome
    })
}

const KILLED: &str =
    "soak::bound_tests::marked_tests::a_child_soaks_until_it_is_killed_behind_its_attach";
const KILLED_STATE: &str = "KESTRIKE_SOAK_KILLED_STATE";
const KILLED_POOL: &str = "KESTRIKE_SOAK_KILLED_POOL";
const KILLED_BOOT: &str = "KESTRIKE_SOAK_KILLED_BOOT";
const LARGEST: (u32, u32) = (QUEUE_ENTRIES, 262_144);

#[test]
fn a_child_soaks_until_it_is_killed_behind_its_attach() {
    if !exact_child::is_child(KILLED) {
        return;
    }
    exact_child::report(&exact_child::entered(KILLED));
    let handed = |name: &str| std::env::var_os(name).expect("premise: the parent's word");
    let lock = OwnerLock::acquire(Path::new(&handed(KILLED_STATE))).unwrap();
    let files = lock.held_start(Path::new(&handed(KILLED_POOL))).unwrap();
    let boot = handed(KILLED_BOOT).into_string().unwrap();
    let steps = Steps::new("scripted:soak-killed", &[LARGEST], &Log::default());
    let mut attached = |_: usize, _: Option<&HeldStart>| {
        exact_child::report("attached");
        std::thread::sleep(Duration::from_secs(120));
        std::process::exit(4);
    };
    let under = (boot.as_str(), Some(files.paged(PAGE)));
    let ran = soaked(&lock, under, (steps, PATIENT.patience), &mut attached);
    panic!("the soak ended ahead of its attach: {ran:?}");
}

fn killed_soak(state: &Path, pool: &Path, boot: &str) {
    let env = [
        (KILLED_STATE, state.as_os_str()),
        (KILLED_POOL, pool.as_os_str()),
        (KILLED_BOOT, OsStr::new(boot)),
    ];
    let mut child = ExactChild::spawn(KILLED, &env).expect("premise: the child starts");
    let until = Instant::now() + Duration::from_secs(60);
    let mut attached = false;
    while !attached {
        let Some(report) = child.next_report(until) else {
            break;
        };
        attached = report == "attached";
    }
    let outcome = child.kill();
    assert!(attached, "the child reports its attach: {outcome:?}");
    let signal = match outcome {
        Outcome::Crashed { signal, .. } => signal,
        other => panic!("the kill ends the child: {other:?}"),
    };
    assert_eq!(signal, libc::SIGKILL);
}

#[test]
fn a_soak_killed_behind_its_attach_leaves_its_files_and_its_mark_and_no_start_of_the_boot_follows()
{
    let user = fs::metadata("/proc/self").unwrap().uid();
    let [state, pool] = ["soak-killed", "soak-killed-pool"]
        .map(|tag| crate::scratch::own_dir(&states(user), tag, 0o700));
    killed_soak(&state, &pool, BOOT);

    let owner = starts(&state, &pool);
    let first = owner.join("0");
    let left = || {
        let mark = fs::read_to_string(state.join(BOOT_MARK_NAME)).ok();
        assert_eq!(mark.as_deref(), Some(BOOT), "the mark stands");
        assert_eq!(names(&first), ["arena"], "the arena's file stands");
        assert_eq!(fs::metadata(first.join("arena")).unwrap().len(), 6 * PAGE);
        assert_eq!(names(&owner), ["0"], "no later start has a directory");
    };
    left();

    let setup = Setup::new();
    let host = setup.host();
    let shown = host.shown_instance_and_boot().unwrap();
    assert_eq!(shown.1, BOOT, "premise: the fixture's host shows this boot");
    let lock = &OwnerLock::acquire(&state).expect("the kill ended the child's lock");
    let looked = unmarked(host, lock, true, || PHYSICAL);
    assert_eq!(looked, Err(MARKED.to_owned()), "the next soak's look");
    let mut ran = false;
    let files = lock.held_start(&pool).unwrap().paged(PAGE);
    let next = under_mark(lock, BOOT, Some(files), |_| {
        ran = true;
        Ok::<_, String>(())
    });
    assert_eq!(
        (next, ran),
        (Err(MARKED.to_owned()), false),
        "the next soak"
    );
    left();

    let shown = Some((shown.0.as_str(), BOOT));
    let ahead = marked_ahead(&state, shown);
    let refused = quiet_boot(host, lock, shown, &ahead, &pool).unwrap_err();
    let stand = format!(
        "1 file of {} bytes in length stands in {}",
        6 * PAGE,
        owner.display()
    );
    assert!(
        refused.starts_with("cell-unstopped holds this boot's id") && refused.contains(&stand),
        "the next owner's proof: {refused}"
    );
    let mut held = lock;
    let owner = guarded(&mut held, Some(BOOT), true, |_| Custody::Released(()));
    assert!(
        matches!(owner, Err(Unguarded::Marked(refused)) if refused.to_string() == ADMISSION),
        "the next owner's admission"
    );
    left();
    drop(setup);
    for made in [&state, &pool] {
        fs::remove_dir_all(made).unwrap();
    }
}

#[test]
fn an_owner_s_start_behind_a_killed_soak_proves_the_devices_gives_its_files_back_and_lifts_its_mark()
 {
    let user = fs::metadata("/proc/self").unwrap().uid();
    let state = crate::scratch::own_dir(&states(user), "soak-owner", 0o700);
    let pool = state.with_extension("pool");
    fs::create_dir(&pool).unwrap();
    fs::set_permissions(&pool, fs::Permissions::from_mode(0o700)).unwrap();
    killed_soak(&state, &pool, BOOT);
    let owner = NextOwner::over("0000:c7:01.0", &state);
    assert_eq!(owner.pool(), pool, "premise: one pool for both");
    let (host, lock) = owner.held();
    let stands = || {
        let mark = fs::read_to_string(state.join(BOOT_MARK_NAME)).ok();
        (mark, names(&starts(&state, &pool)))
    };
    let left = (Some(BOOT.to_owned()), vec!["0".to_owned()]);
    let look = || unmarked(host, lock, true, || PHYSICAL);
    assert_eq!((look(), stands()), (Err(MARKED.to_owned()), left.clone()));

    let refused = owner.start(false).expect("a card that never answers");
    assert!(
        refused.ends_with("; reboot the host before the next start"),
        "{refused}"
    );
    assert_eq!(stands(), left, "a refused start gives nothing back");

    let lifted = owner.start(true).expect("the lifting start ends");
    let back = "; 1 file of 12582912 bytes in length of this owner's earlier starts went back to the pool; \
                the next start goes on";
    assert!(lifted.ends_with(back), "{lifted}");
    assert_eq!(stands(), (None, Vec::new()));
    assert_eq!(owner.start(true), None, "the next start is admitted");
    assert_eq!(look(), Ok(()), "and so is the next soak");
    drop(owner);
    fs::remove_dir_all(&pool).unwrap();
}

#[derive(Debug, Default, PartialEq, Eq)]
struct AtAttach {
    mark: Option<String>,
    files: Vec<String>,
}

#[test]
fn a_soak_that_returns_removes_its_files_and_lifts_its_mark_with_the_outcome_of_an_unmarked_one() {
    let narrow = (QUEUE_ENTRIES, 131_072);
    let refused = Err(REFUSED_ATTACH.to_owned());
    let rows = [
        ("one attach", [LARGEST].as_slice(), None, 1, None),
        ("two attaches", &[narrow, narrow], None, 2, None),
        (
            "a refused first attach",
            &[LARGEST],
            Some(0),
            0,
            Some(refused.clone()),
        ),
        (
            "a refused second attach",
            &[narrow, narrow],
            Some(1),
            1,
            Some(refused),
        ),
    ];
    for (row, (name, grants, refuses, attaches, ended)) in rows.into_iter().enumerate() {
        let place = Place::new();
        let ran = |address: &'static str, marked: bool| {
            let mut steps = Steps::new(address, grants, &Log::default());
            steps.refused = refuses;
            let mut seen = Vec::new();
            let mut behind = |attached: usize, files: Option<&HeldStart>| {
                let files = files.map(|files| files.made().expect("a directory").path());
                seen.push(AtAttach {
                    mark: place.mark(),
                    files: files.map(names).unwrap_or_default(),
                });
                if let (0, Some(files)) = (attached, files) {
                    fs::write(files.join("library"), "").unwrap();
                }
            };
            let under = (place.boot.as_str(), marked.then(|| place.files()));
            let steps = (steps, PATIENT.patience);
            let ran = soaked(&place.setup.lock, under, steps, &mut behind);
            (ran, seen)
        };
        let addresses = [
            ["scripted:soak-marked-0", "scripted:soak-unmarked-0"],
            ["scripted:soak-marked-1", "scripted:soak-unmarked-1"],
            ["scripted:soak-marked-2", "scripted:soak-unmarked-2"],
            ["scripted:soak-marked-3", "scripted:soak-unmarked-3"],
        ];
        let [marked, unmarked] = addresses[row];

        let (plain, seen) = ran(unmarked, false);
        let bare: Vec<AtAttach> = (0..attaches).map(|_| AtAttach::default()).collect();
        assert_eq!(
            seen, bare,
            "{name}: no mark and no file with no files given"
        );
        assert_eq!(names(&place.pool), [""; 0], "{name}: the pool stays empty");
        if let Some(ended) = ended {
            assert_eq!(plain, ended, "{name}");
        }

        let (under, seen) = ran(marked, true);
        assert_eq!(under, plain, "{name}: the outcome");
        let files = [["arena"].as_slice(), &["arena", "library"]];
        let held: Vec<AtAttach> = (files.iter().take(attaches))
            .map(|files| AtAttach {
                mark: Some(place.boot.clone()),
                files: files.iter().map(ToString::to_string).collect(),
            })
            .collect();
        assert_eq!(seen, held, "{name}: at each attach");
        assert_eq!(
            names(&place.starts()),
            [""; 0],
            "{name}: the start's directory is gone"
        );
        assert_eq!(place.mark(), None, "{name}: the mark is lifted");
        let kept = names(&place.setup.state);
        assert!(
            !kept.iter().any(|name| name.starts_with(BOOT_MARK_NAME)),
            "{name}: {kept:?}"
        );
    }
}

#[test]
fn a_soak_that_does_not_show_its_controller_off_keeps_its_files_and_its_mark() {
    exact_child::run(
        "soak::bound_tests::marked_tests::a_soak_that_does_not_show_its_controller_off_keeps_its_files_and_its_mark",
        Duration::from_secs(120),
        parked_and_unwound,
    );
}

pub(in crate::soak) const HELD_ACT: &str = "kestrike-soak: remedy: this process is parked and still holds the device's commands, and files under the mark of the boot keep its device memory once it has ended: start no run, release, bind or zeroing on this host, keep a soak's receipt as it stands, end this process with SIGKILL, then start this state directory's owner once, whose proofs lift the mark, or reboot the host where no owner is set up here or that start is refused, and escalate with these lines";

const ENDS: &str = "kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained";

fn parked_and_unwound() {
    let unproven = "the volume's stop stayed unproven";
    let panicked = "run: planted behind the attach\nkestrike: the run unwound with its controller's stop unproven";
    for (address, words, panics, filed) in [
        ("scripted:soak-marked-unproven", unproven, false, true),
        ("scripted:soak-marked-panicked", panicked, true, true),
        ("scripted:soak-unmarked-unproven", unproven, false, false),
        ("scripted:soak-unmarked-panicked", panicked, true, false),
    ] {
        let (saved, reader, writer) = piped_standard_error();
        let (parking, parked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let place = Place::new();
            let (state, pool) = (place.setup.state.clone(), place.pool.clone());
            let (boot, at_park) = (place.boot.clone(), parking.clone());
            HELD.set(Some(Box::new(move |why: &str| {
                let _ = at_park.send(Ok((why.to_owned(), state, pool, boot)));
            })));
            let mut behind = |_: usize, _: Option<&HeldStart>| {
                assert!(!panics, "planted behind the attach");
                (0..1 << 21).for_each(|_| scripted_registers(false));
            };
            let steps = Steps::new(address, &[LARGEST], &Log::default());
            let (under, patience) = (
                (place.boot.as_str(), filed.then(|| place.files())),
                Duration::from_millis(5),
            );
            let ran = soaked(&place.setup.lock, under, (steps, patience), &mut behind);
            let _ = parking.send(Err(ran));
        });
        let park = parked.recv_timeout(Duration::from_secs(60));
        let printed = String::from_utf8(drained(saved, reader, writer)).unwrap();
        let (why, state, pool, boot) = park
            .expect("the soak parks or returns")
            .expect("the soak parks");
        assert_eq!(why, words);
        let act = if filed { HELD_ACT } else { PARK_ACT };
        let notice = format!(
            "\n{act}\nkestrike: {words}; custody stays held until the host is contained\n{ENDS}\n"
        );
        assert!(printed.ends_with(&notice), "{address}: {printed}");
        let marked = fs::read_to_string(state.join(BOOT_MARK_NAME)).ok();
        assert_eq!(marked, filed.then_some(boot), "{address}: the mark");
        let first = starts(&state, &pool).join("0");
        match filed {
            true => assert_eq!(names(&first), ["arena"], "{address}: the arena's file"),
            false => assert_eq!(names(&pool), [""; 0], "{address}: no file"),
        }
        fs::remove_dir_all(&pool).unwrap();
        fs::remove_dir_all(state.parent().unwrap()).unwrap();
    }

    for filed in [true, false] {
        let (saved, reader, writer) = piped_standard_error();
        let (parking, parked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let place = Place::new();
            let files = filed.then(|| place.files());
            let limits = Some(reservation_limits());
            let arena = arena_with(
                TestPlatform::heap(4096),
                limits,
                EBS.maintenance_pool(DeviceKind::Ebs),
                &EBS,
                files.as_ref(),
            );
            step_parks_over(&arena.unwrap());
            let (state, pool) = (place.setup.state.clone(), place.pool.clone());
            HELD.set(Some(Box::new(move |_: &str| {
                let _ = parking.send((state, pool));
            })));
            connect::hold("the acceptance step outlived its deadline")
        });
        let park = parked.recv_timeout(Duration::from_secs(60));
        let printed = String::from_utf8(drained(saved, reader, writer)).unwrap();
        let (state, pool) = park.expect("the step parks");
        fs::remove_dir_all(&pool).unwrap();
        fs::remove_dir_all(state.parent().unwrap()).unwrap();
        let act = if filed { HELD_ACT } else { "" };
        let notice = format!(
            "kestrike: the acceptance step outlived its deadline; custody stays held until the host is \
             contained\n{ENDS}\n"
        );
        let expected = [act, &notice].join(if filed { "\n" } else { "" });
        assert_eq!(
            printed, expected,
            "an acceptance step, its arena in a file: {filed}"
        );
    }

    let place = Place::new();
    let (lock, files) = (&place.setup.lock, place.files());
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        under_mark(lock, &place.boot, Some(files), |files| {
            files.unwrap().directory_of(PAGE)?;
            panic!("planted ahead of the attach");
            #[expect(unreachable_code, reason = "the closure's type")]
            Ok::<(), String>(())
        })
    }));
    assert!(unwound.is_err());
    assert_eq!(
        place.mark(),
        Some(place.boot.clone()),
        "an unwind keeps the mark"
    );
    assert_eq!(
        names(&place.starts()),
        ["0"],
        "an unwind keeps the directory"
    );
}

#[test]
fn a_mark_and_files_belong_to_a_listed_host_whose_devices_take_physical_frames_alone() {
    let place = Place::new();
    let (host, lock) = (place.setup.host(), &place.setup.lock);
    let unread = DmaObserved {
        guest_iommu: None,
        ..PHYSICAL
    };
    let guarded_vfio = DmaObserved {
        vfio_no_iommu: Some(false),
        ..PHYSICAL
    };
    let _laid = lock.lay_boot_mark(&place.boot).unwrap();
    for (listed, shown) in [
        (false, PHYSICAL),
        (false, TRANSLATED),
        (true, TRANSLATED),
        (true, guarded_vfio),
        (true, unread),
    ] {
        let looked = unmarked(host, lock, listed, || shown);
        assert_eq!(looked, Ok(()), "{listed} {shown:?}");
    }
    assert_eq!(
        unmarked(host, lock, true, || PHYSICAL),
        Err(MARKED.to_owned())
    );
    for shown in [TRANSLATED, guarded_vfio, unread] {
        assert!(held_files(lock, shown).unwrap().is_none(), "{shown:?}");
    }
    assert!(held_files(lock, PHYSICAL).unwrap().is_some());
    let ran = under_mark(lock, &place.boot, None, |files| {
        assert!(files.is_none());
        Ok::<_, String>(place.mark())
    });
    assert_eq!(
        ran,
        Ok(Some(place.boot.clone())),
        "a run with no files leaves the mark alone"
    );
    assert_eq!(place.mark(), Some(place.boot.clone()));
}

#[test]
fn an_arena_refused_for_want_of_pages_names_what_stands_in_the_pool_and_no_other_refusal_does() {
    use crate::storage::HugepageSize::TwoMiB;
    let place = Place::new();
    let earlier = place.files();
    let left = fs::File::create(earlier.directory().unwrap().path().join("arena")).unwrap();
    left.set_len(3 * PAGE).unwrap();
    let files = place.files();
    let refused = |(op, code), files| {
        let platform = TestPlatform::heap(4096);
        platform.fail_at(Fail {
            op,
            ordinal: 1,
            code: OsCode(code),
            region: None,
        });
        arena_with(
            platform,
            Some(reservation_limits()),
            EBS.maintenance_pool(DeviceKind::Ebs),
            &EBS,
            files,
        )
        .map(|_| ())
        .expect_err("the platform refuses the arena")
    };
    for (fail, short) in [
        ((Op::MapHuge(TwoMiB), libc::ENOMEM), true),
        ((Op::Populate, libc::EFAULT), true),
        ((Op::MapHuge(TwoMiB), libc::EINVAL), false),
        ((Op::Populate, libc::EIO), false),
    ] {
        let (own, line) = (refused(fail, None), refused(fail, Some(&files)));
        let more = line.strip_prefix(own.as_str());
        let more = more.unwrap_or_else(|| panic!("{fail:?}: the arena's own words: {line}"));
        let pool = format!("; the hugepage pool {} ", place.pool.display());
        let held = format!(
            "; earlier starts of this owner left 1 file of 6291456 bytes in length under {}",
            place.starts().display()
        );
        assert_eq!(
            [more.starts_with(&pool), more.contains(&held)],
            [short; 2],
            "{fail:?}: a short pool's line that names no file asks for more pages where files hold them: {line}"
        );
        assert!(
            short || more.is_empty(),
            "{fail:?}: the pool is not short: {line}"
        );
    }
}

#[test]
fn a_start_whose_directory_holds_the_arena_alone_is_refused_ahead_of_its_registration() {
    let place = Place::new();
    let files = place.files();
    let platform = TestPlatform::heap(4096);
    let arena = arena_with(
        platform,
        Some(reservation_limits()),
        EBS.maintenance_pool(DeviceKind::Ebs),
        &EBS,
        Some(&files),
    )
    .unwrap();
    let env = Environment::detached();
    let policy = crate::native::DmaPolicy {
        allow_no_iommu: true,
    };
    let asked = |files| registered(&env, &arena, policy, files).map(|_| ());
    let directory = files.made().expect("the arena's directory").path();
    assert_eq!(names(directory), ["arena"], "premise: no file of a library");
    let own = asked(None);
    assert!(
        own.as_ref()
            .is_err_and(|error| error.starts_with("registration: Mode")),
        "premise: the registration refuses an environment that was never started: {own:?}"
    );
    let refused = Err(format!(
        "the native library made no file in {}, so its hugepage memory stands outside the start's files, \
         where a kill gives it back while the controller may still write it; the run attaches nothing: \
         escalate with this output to the owner of the host's bindings",
        directory.display()
    ));
    assert_eq!(
        asked(Some(&files)),
        refused,
        "a start that registers here gives the controller memory that no file holds"
    );
    fs::write(directory.join("held-pages"), "").unwrap();
    assert_eq!(
        asked(Some(&files)),
        refused,
        "the start's list of its pages is no file of the library"
    );
    fs::write(directory.join("library"), "").unwrap();
    assert_eq!(
        asked(Some(&files)),
        own,
        "beside a file of the library the start reaches its registration"
    );
    release(arena).unwrap();
}
