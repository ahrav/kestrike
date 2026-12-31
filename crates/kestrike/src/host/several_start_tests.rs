//! Each case runs [`readied`] over a drive's root with two owners' records, a host's table and a pool of ordinary
//! files. The lift is scripted: its own steps and proofs have their cases beside `quiet_boot`.

use std::cell::Cell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::{Readied, Site, Unreadied, readied};
use crate::bind::authority_tests::Setup;
use crate::bind::fixture::{acquired_once_free, once_free, owner_dir};
use crate::bind::mappings_tests::{eni, sample};
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::bind::{
    BOOT_MARK_NAME, DEVICE_LOCKS, DeviceKind, Mappings, NvmeBinding, OWNER_PROCESSORS, OwnerLock,
    PAGED_RANGES, Seating, ahead_of,
};
use crate::host::config::Config;
use crate::host::plan::tests::{cpus, shared_by};
use crate::host::recover_reach_tests::mapped;
use crate::host::several::tests::UNCONTAINED;
use crate::host::several::{Road, Several, road};

const EARLIER: &str = "f0e1d2c3-b4a5-4968-8776-5a4b3c2d1e0f";
const PAGE: u64 = 2 << 20;

pub(crate) struct World {
    setup: Setup,
    several: Several,
    base: PathBuf,
    root: PathBuf,
    pool: PathBuf,
    pub(crate) drive: Mappings,
    record: Mappings,
}

impl World {
    /// A drive's root with two owners below it, each with a record of an interface alone, on a host with the memory
    /// and the pages of both. A `listed` host may run without an IOMMU.
    fn new(listed: bool) -> Self {
        let record = Mappings {
            nvme: None,
            eni: Some(eni(0)),
            ..sample(None)
        };
        Self::over(listed, [record.clone(), record])
    }

    /// [`World::new`] over the two owners' records `owners`, with the drive's record of their instance and boot.
    pub(crate) fn over(listed: bool, owners: [Mappings; 2]) -> Self {
        let base = crate::bind::fixture::temp_base();
        let base = crate::scratch::own_dir(&base, "several-start", 0o700);
        let [root, pool] = ["root", "pool"].map(|name| base.join(name));
        let config = Config {
            state: root.clone(),
            no_iommu: listed,
            ..shared_by(2)
        };
        let drive = NvmeBinding {
            volume: "vol-0123456789abcd".to_owned(),
            capacity: 5_625_000_000_000,
            ..mapped(DeviceKind::Nvme)
        };
        let several = match road(&config, cpus(), &drive) {
            Ok(Road::Ranges(several)) => several,
            other => panic!("two owners plan the ranges of the drive: {other:?}"),
        };
        let world = Self {
            setup: Setup::new(),
            several,
            base,
            root,
            pool,
            drive: Mappings {
                nvme: Some(drive),
                eni: None,
                ..owners[0].clone()
            },
            record: owners[0].clone(),
        };
        for made in [&world.root, &world.pool, &world.owner(0), &world.owner(1)] {
            owner_dir(made).unwrap();
        }
        world.drive.write(&world.root.join("mappings")).unwrap();
        for (owner, record) in owners.iter().enumerate() {
            world.recorded(owner, record);
        }
        let memory = world.several.cost().unwrap().memory() / 1024;
        let meminfo = format!("MemTotal: {memory} kB\n");
        fs::write(world.setup.host().proc.join("meminfo"), meminfo).unwrap();
        world.free(1_000);
        world
    }

    pub(crate) fn owner(&self, owner: usize) -> PathBuf {
        self.root.join(format!("owner.{owner}"))
    }

    fn recorded(&self, owner: usize, record: &Mappings) {
        record.write(&self.owner(owner).join("mappings")).unwrap();
    }

    /// Sets the host's count of free pages of 2 MiB.
    fn free(&self, pages: u64) {
        let node = "devices/system/node/node0/hugepages/hugepages-2048kB";
        let node = self.setup.host().sys.join(node);
        fs::create_dir_all(&node).unwrap();
        fs::write(node.join("free_hugepages"), pages.to_string()).unwrap();
    }

    pub(crate) fn mark(&self) -> PathBuf {
        self.root.join(BOOT_MARK_NAME)
    }

    fn changed(
        &self,
        change: impl FnOnce(&mut Site<'_>),
        lift: impl FnOnce(&OwnerLock) -> Result<(), String>,
    ) -> Result<Readied, Unreadied> {
        let host = self.setup.host();
        let permitted: Vec<u32> = (0..2 * OWNER_PROCESSORS as u32).collect();
        let mut site = Site {
            host,
            root: &self.root,
            mapped: self.drive.nvme.as_ref().unwrap(),
            locks: &host.under_root(Path::new(DEVICE_LOCKS)),
            seating: Seating {
                permitted: &permitted,
                standing: 64,
                controller: None,
                arena: 0,
                checks: 3,
                bind: &|_| Ok(None),
            },
            pool: &self.pool,
            shown: Some((&self.record.instance, &self.record.boot)),
            observed: UNCONTAINED,
            rings: Ok(()),
            gate: Ok(()),
        };
        change(&mut site);
        readied(&self.several, site, lift)
    }

    /// A start on a pool of 2 MiB pages behind a lift that found no mark.
    pub(crate) fn ready(&self) -> Readied {
        PAGED_RANGES.set(Some(PAGE));
        ready(self.started(|_| Ok(())))
    }

    fn started(
        &self,
        lift: impl FnOnce(&OwnerLock) -> Result<(), String>,
    ) -> Result<Readied, Unreadied> {
        self.changed(|_| {}, lift)
    }

    /// A start that runs `act` at the first `phase` of an owner's lock.
    fn acting(
        &self,
        phase: &'static str,
        act: impl FnOnce() + 'static,
    ) -> Result<Readied, Unreadied> {
        let mut armed = None;
        self.started(|_| {
            armed = Some(ahead_of(phase, act));
            Ok(())
        })
    }

    /// The line of a start that fails behind a lift that found no mark.
    fn refused(&self) -> String {
        let line = match self.started(|_| Ok(())).map(drop) {
            Err(Unreadied::Failed(line)) => line,
            other => panic!("the start fails: {other:?}"),
        };
        assert!(!self.mark().exists(), "no mark is left: {line}");
        assert_eq!(self.starts(), 0, "no start's directory is left: {line}");
        line
    }

    /// The count of the directories that starts hold in the pool.
    pub(crate) fn starts(&self) -> usize {
        let listed = |dir: &Path| -> Vec<PathBuf> {
            let entries = fs::read_dir(dir).unwrap();
            entries.map(|entry| entry.unwrap().path()).collect()
        };
        listed(&self.pool).iter().map(|own| listed(own).len()).sum()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _removed = fs::remove_dir_all(&self.base);
    }
}

fn ready(started: Result<Readied, Unreadied>) -> Readied {
    started.unwrap_or_else(|refused| panic!("the start takes every step: {refused:?}"))
}

/// The ended process's files hold every page of a host that is sized for one process. An admission ahead of the lift
/// refuses this start and each one behind it until the host boots.
#[test]
fn a_start_over_an_ended_process_s_files_ends_at_the_lift_and_the_start_behind_it_is_admitted() {
    let world = World::new(false);
    world.free(0);
    let lifted = "the lift gave the files back; the next start goes on";
    let first = world.started(|_| {
        world.free(1_000);
        Err(lifted.to_owned())
    });
    assert_eq!(first.map(drop), Err(Unreadied::Marked(lifted.to_owned())));
    ready(world.started(|_| Ok(())));
    world.free(0);
    let short = world.refused();
    assert!(
        short.contains("free 2 MiB hugepages"),
        "control: no page is free behind a lift that found nothing: {short}"
    );
}

#[test]
fn a_build_that_keeps_no_rings_or_does_not_serve_the_drive_is_refused_ahead_of_the_drive_s_lock() {
    let world = World::new(true);
    type Change = fn(&mut Site<'_>);
    let changes: [(Change, &str); 2] = [
        (
            |site| site.rings = Err("no mark".to_owned()),
            "a process of several owners starts none: no mark",
        ),
        (|site| site.gate = Err("no gate".to_owned()), "no gate"),
    ];
    for (change, line) in changes {
        let refused = world.changed(change, |_| panic!("{line}: the lift runs behind the lock"));
        assert_eq!(refused.map(drop), Err(Unreadied::Refused(line.to_owned())));
        assert!(!world.root.join("bind.lock").exists(), "{line}");
    }
}

/// A binder that comes ahead of an owner's lock reads the mark, and one that holds the lock refuses the start.
#[test]
fn a_listed_start_lays_its_mark_ahead_of_the_first_owner_s_lock_and_its_directories_behind_the_records()
 {
    let world = World::new(true);
    PAGED_RANGES.set(Some(PAGE));
    let seen = Rc::new(Cell::new(None));
    let (read, mark, pool) = (Rc::clone(&seen), world.mark(), world.pool.clone());
    let started = ready(world.acting("ownerLockFile", move || {
        let directories = fs::read_dir(&pool).unwrap().count();
        read.set(Some((fs::read_to_string(&mark).ok(), directories)));
    }));
    let boot = world.record.boot.clone();
    assert_eq!(
        seen.take(),
        Some((Some(boot.clone()), 0)),
        "at the first owner's lock the mark stands and the pool holds no directory of the start"
    );
    let held = started.held.as_ref().expect("the ranges' directories");
    assert!(
        held.range(0).is_some()
            && held.range(1).is_some()
            && started.laid.take().is_some_and(|laid| {
                started.laid.set(Some(laid));
                true
            })
    );
    assert_eq!(fs::read_to_string(world.mark()).unwrap(), boot);
    for owner in 0..2 {
        let second = OwnerLock::acquire(&world.owner(owner)).map(drop);
        let second = second.map_err(|error| error.kind());
        assert_eq!(second, Err(std::io::ErrorKind::WouldBlock), "owner {owner}");
    }
    assert_eq!(started.undone(), Vec::<String>::new());
    assert_eq!((world.starts(), world.mark().exists()), (0, false));

    let binder = OwnerLock::acquire(&world.owner(1)).unwrap();
    let refused = world.refused();
    let named = format!("owner 1 in {}: its lock: ", world.owner(1).display());
    assert!(refused.starts_with(&named), "{refused}");
    drop(binder);
    fs::rename(world.owner(1), world.root.join("one")).unwrap();
    std::os::unix::fs::symlink("one", world.owner(1)).unwrap();
    let refused = world.refused();
    assert!(refused.starts_with(&format!("{named}a link ")), "{refused}");

    let world = World::new(false);
    let started = ready(world.started(|_| Ok(())));
    assert!(started.laid.take().is_none() && started.held.is_none() && !world.mark().exists());
}

/// A bind that ended between the start's own lock and the owner's wrote the record that stands.
#[test]
fn an_owner_s_record_is_read_behind_its_lock_and_a_later_start_of_the_owner_reads_it_again() {
    let world = World::new(false);
    let mut later = world.record.clone();
    later.eni.as_mut().unwrap().eni.id = "eni-0bbbbbbbbbbbbbbbb".to_owned();
    let (path, bound) = (world.owner(0).join("mappings"), later.clone());
    let started = ready(world.acting("ownerLockHeld", move || bound.write(&path).unwrap()));
    assert_eq!(started.cards.record(0), Some(&later));

    let state = world.owner(0);
    let lock = || started.cards.lock(0, &state).map(drop);
    assert_eq!(
        lock(),
        Ok(()),
        "the first start takes the lock of the record"
    );
    assert_eq!(lock(), Ok(()), "a later start takes it again");
    world.recorded(0, &world.record);
    let refused = lock().expect_err("the process attached another function");
    let named = "name another network function than the process took";
    assert!(refused.contains(named), "{refused}");
}

#[test]
fn a_refusal_behind_the_mark_s_lay_leaves_no_directory_and_no_mark() {
    let world = World::new(true);
    let named = |why: &str| format!("owner 1 in {}: {why}", world.owner(1).display());
    let earlier = Mappings {
        boot: EARLIER.to_owned(),
        ..world.record.clone()
    };
    world.recorded(1, &earlier);
    let other = "the mappings are not this host's from this boot: Boot";
    assert_eq!(world.refused(), named(other));
    world.recorded(1, &world.drive);
    assert_eq!(
        world.refused(),
        named("the mappings record no network function")
    );
    world.recorded(1, &world.record);
    let ordinary = world.refused();
    assert!(
        ordinary.contains("other than hugetlbfs"),
        "the pool is judged behind the ranges' lay: {ordinary}"
    );
    let mut moved = world.drive.clone();
    moved.nvme.as_mut().unwrap().bdf = "0000:00:1e.0".to_owned();
    moved.write(&world.root.join("mappings")).unwrap();
    // The owner's record is refused as well, so the line shows that the drive's record is read ahead of it.
    world.recorded(1, &earlier);
    let another = "the mappings record another device entry under the owner lock than the owners were planned on: ";
    let refused = world.refused();
    assert!(refused.starts_with(another), "{refused}");
}

/// The host has no free page. An admission ahead of the mark's judgment would answer with the pages, which is no act
/// for a person and another status.
#[test]
fn a_mark_that_the_lift_left_refuses_the_start_ahead_of_the_host_s_table_and_every_owner_s_lock() {
    let world = World::new(true);
    world.free(0);
    fs::write(world.mark(), "no boot's id").unwrap();
    let touched = Rc::new(Cell::new(false));
    let seen = Rc::clone(&touched);
    let refused = world.acting("ownerLockFile", move || seen.set(true));
    let Err(Unreadied::Marked(line)) = refused.map(drop) else {
        panic!("the mark holds no boot's id");
    };
    assert!(line.contains("holds no boot's id"), "{line}");
    fs::write(world.mark(), &world.record.boot).unwrap();
    let unread = world.changed(|site| site.shown = None, |_| Ok(()));
    let Err(Unreadied::Marked(line)) = unread.map(drop) else {
        panic!("the host's boot id does not read, so the lift passes the mark over");
    };
    assert!(
        line.contains("the host's boot id cannot be read; reboot the host"),
        "{line}"
    );
    assert!(!touched.get() && world.mark().exists());
}

/// A process that served from `owner.<k>` by itself, or a client there, ended with no stop shown. Its mark stands in
/// that directory alone.
#[test]
fn an_owner_s_own_mark_refuses_the_process_ahead_of_its_record_and_each_later_start_of_that_owner()
{
    let world = World::new(true);
    PAGED_RANGES.set(Some(PAGE));
    let own = world.owner(0).join(BOOT_MARK_NAME);
    let earlier = Mappings {
        boot: EARLIER.to_owned(),
        ..world.record.clone()
    };
    world.recorded(0, &earlier);
    let (at, boot) = (own.clone(), world.record.boot.clone());
    let refused = world.acting("ownerLockHeld", move || fs::write(&at, boot).unwrap());
    let Err(Unreadied::Marked(line)) = refused.map(drop) else {
        panic!(
            "a mark that reaches the directory ahead of its lock's holder is read behind the lock"
        );
    };
    let named = format!(
        "owner 0 in {}: {BOOT_MARK_NAME} holds this boot's id: ",
        world.owner(0).display()
    );
    let act = "reboot the host before the next start";
    assert!(line.starts_with(&named) && line.ends_with(act), "{line}");
    assert!(own.exists(), "the owner's mark stays");
    assert_eq!((world.starts(), world.mark().exists()), (0, false));

    world.recorded(0, &world.record);
    fs::write(&own, EARLIER).unwrap();
    let started = world.ready();
    assert!(!own.exists(), "a mark of an earlier boot ends with it");
    let state = world.owner(0);
    let lock = || started.cards.lock(0, &state).map(drop);
    assert_eq!(lock(), Ok(()), "the first start takes the kept lock");
    fs::write(&own, &world.record.boot).unwrap();
    let refused = lock().expect_err("a process served there between two starts of the owner");
    assert!(refused.contains("holds this boot's id"), "{refused}");
}

/// A lift takes the mark away and leaves the files of a range whose lock is held. The table counts the ended owner
/// while they stand, so a host sized for one process has room for this one only behind their removal. A mark that a
/// person removed is no lift, and the files behind it stay.
#[test]
fn a_start_tries_the_files_that_a_lift_left_again_ahead_of_the_host_s_table() {
    let world = World::new(false);
    ready(world.started(|_| Ok(())));
    let locks = world.setup.host().under_root(Path::new(DEVICE_LOCKS));
    let left = {
        let lock = OwnerLock::acquire(&world.root).unwrap();
        let two = std::num::NonZeroU32::new(2).unwrap();
        lock.held_ranges(&world.pool, two).unwrap()
    };
    let range = left.range(0).unwrap().made().unwrap();
    range.mapped("arena", 4096, |_| Ok(())).unwrap();
    let (state, dir) = (world.owner(0), range.path().to_owned());
    let line = format!("4096 \"0\" {}\n", state.display());
    fs::write(locks.join("budgets.0"), line).unwrap();
    let held = locks.join("budgets.0.held");
    fs::write(&held, format!("{}\n", dir.display())).unwrap();

    let counted = format!("(ended, its files stand under {})", dir.display());
    let kept = |named: &str| {
        let short = world.started(|_| Ok(())).map(drop);
        let Err(Unreadied::Failed(short)) = short else {
            panic!("the file stays, and the host has no room beside it: {short:?}");
        };
        assert!(short.contains(&counted) && short.contains(named), "{short}");
        assert!(dir.join("arena").exists(), "{short}");
    };
    left.start().made().unwrap().proven().unwrap();
    kept("no lock shows that its start ended");
    left.killed_but(u32::MAX);
    let start = left.start().made().unwrap().path().to_owned();
    fs::set_permissions(&start, fs::Permissions::from_mode(0o1700)).unwrap();
    kept("no lift and no clean end proved its devices stopped");

    left.start().made().unwrap().proven().unwrap();
    ready(world.started(|_| Ok(())));
    assert_eq!(
        world.starts(),
        0,
        "the ended process's directories are gone"
    );
    assert!(!held.exists(), "and its entry counts no more");
}

/// What the second try gave back is gone whatever the start comes to, and what it left is a person's to know. Each
/// step behind it that refuses the start says both.
#[test]
fn every_refusal_behind_the_second_try_says_what_went_back_and_what_stays() {
    type Step = (&'static str, fn(&World));
    let steps: [Step; 3] = [
        ("cell-unstopped", |_| ()),
        ("owner 1 in ", |world| {
            let earlier = Mappings {
                boot: EARLIER.to_owned(),
                ..world.record.clone()
            };
            world.recorded(1, &earlier);
        }),
        ("the hugepage pool ", |_| ()),
    ];
    for (step, (refusal, plant)) in steps.into_iter().enumerate() {
        let world = World::new(true);
        let two = std::num::NonZeroU32::new(2).unwrap();
        let left = |stays: bool| {
            let lock = acquired_once_free(&world.root).unwrap();
            let left = lock.held_ranges(&world.pool, two).unwrap();
            let range = left.range(0).unwrap().made().unwrap();
            let laid = match stays {
                true => fs::create_dir(range.path().join("no-file")).is_ok(),
                false => range.mapped("arena", 4096, |_| Ok(())).is_ok(),
            };
            assert!(laid, "premise: the ended start's entry");
            left.start().made().unwrap().proven().unwrap();
            left.killed_but(u32::MAX);
        };
        left(false);
        left(true);
        plant(&world);
        let fault = (RecordStep::Create, Scripted::Errno(libc::EIO));
        let faults: &[_] = if step == 0 { &[fault] } else { &[] };
        // A child that another case of this process forks holds a copy of each open lock until its exec.
        let held = |ended: &Result<(), Unreadied>| matches!(ended, Err(Unreadied::Failed(line)) if line.contains("lock is held") || line.contains(": its lock: "));
        let started = || once_free(|| world.started(|_| Ok(())).map(drop), held);
        let (refused, _) = scripted_run(faults, |_| {}, started);
        let Err(Unreadied::Failed(line)) = refused else {
            panic!("step {step} fails: {refused:?}");
        };
        let went =
            "1 file of 4096 bytes in length of this owner's earlier starts went back to the pool";
        assert!(line.contains(refusal), "{step}: {line}");
        assert!(line.contains(went), "{step}: {line}");
        assert!(line.contains(" stay: "), "{step}: {line}");
    }
}
