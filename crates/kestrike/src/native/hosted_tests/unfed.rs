//! The rows of the case of a start whose initialization failed on a host that gives no memory (`native::hosted::boundary::calls_tests`): what a row gives the scripted stages, and the client program's start over them, with the program's own reader of the host's free hugepages over a pool directory of the row's own that holds two page sizes. The scripted stages refuse every allocation of every thread from the return of their initialization on. For the program they end that refusal where the polling thread asks them for their log, its first call behind the arming of the starter's half of the hold, and go on refusing that thread's own allocations to the drop of its stages, behind the telling of its refusal.

use std::os::fd::BorrowedFd;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::super::bringup::Stage;
use super::super::bringup_tests::{Hooks, Plant, Process, Script, Step, hosted_started};
use super::super::dataplane_tests::mappings;
use super::super::env::EnvError;
use super::super::hosted::{Given, kernel_counts};
use super::super::pin_tests::Made;
use super::{
    Bound, DEADLINE, RUN, SIZES, UNROUTED, credential, held, record, scratch, start_with, value,
};
use crate::bind::STAND_IN_TYPE;
use crate::bind::local_fs::{Magic, type_of};
use crate::storage::device::connect::HELD;

/// What a row gives its scripted start.
#[derive(Clone)]
pub(crate) struct Row {
    /// The command register the scripted function reads from the environment's stage on.
    pub(crate) register: u16,
    /// The refusal of the environment's stage, where the row sets one: unset, the scripted stages' own, of a failed initialization whose log holds a probe's line.
    pub(crate) refusal: Option<EnvError>,
    /// The made kernel and library the start pins over, where the row gives them: the scripted host then gives a device frames.
    pub(crate) made: Option<Made>,
    /// Whether the kernel refuses the unmap of the start's arena.
    pub(crate) unmapped: bool,
}

impl Row {
    /// Scripts a start for the row: its environment's stage refuses behind its initialization's entry, and every allocation of every thread is refused from that initialization's return on.
    pub(crate) fn scripts(&self, script: &Script) {
        script.fail.set(Some(Stage::Environment));
        script.function.set(Some(self.register));
        if let Some(refusal) = &self.refusal {
            script.refusal.replace(Some(refusal.clone()));
        }
        if let Some(made) = &self.made {
            script.physical.set(true);
            script.made.replace(Some(made.clone()));
        }
        if self.unmapped {
            script.plant.set(Some(Plant::Unmappable));
        }
        script.unfed.set(true);
    }
}

/// The inode of the row's pool directory, which the start's two threads read as a directory of sysfs.
static POOLS: AtomicU64 = AtomicU64::new(0);

/// The file system type of `held` as the start's two threads read it: sysfs for the row's pool directory, which the program's reader holds its pools to, and the descriptor's own type for every other, so the start's lock and its records stand on the scratch file system as they are.
fn typed(held: BorrowedFd<'_>) -> std::io::Result<Magic> {
    let inode = std::fs::File::from(held.try_clone_to_owned()?)
        .metadata()?
        .ino();
    if inode == POOLS.load(Ordering::SeqCst) {
        return Ok(libc::SYSFS_MAGIC);
    }
    type_of(held)
}

/// What the program's start showed once its starter had parked.
pub(crate) struct Parked {
    /// The notice the starter parked with.
    pub(crate) notice: String,
    /// The end record's first count, read ahead of the start.
    pub(crate) first: String,
    /// The end record's count behind the arena's stage, the last count ahead of the initialization.
    pub(crate) arena: String,
    /// The end record's count ahead of the arena's release, which the start makes under the refusal.
    pub(crate) ahead: String,
    /// The stage the end record names as the one the release is held at, or `none`.
    pub(crate) held: String,
}

/// The program's `start-fail` under `row`, and what it showed once its starter had parked.
///
/// The pools read 10 free pages of 2048 kB and none of 1048576 kB until the environment's stage begins, and 9 and none from then on, so a count made behind that stage reads 9 only where it reads the pool again. With `unkept`, the directory gains an entry that is no pool where the arena's stage begins, so the count behind that stage, the last ahead of the initialization, reads nothing.
pub(crate) fn program(row: Row, unkept: bool) -> Parked {
    let pools = scratch("unfed-pools");
    POOLS.store(std::fs::metadata(&pools).unwrap().ino(), Ordering::SeqCst);
    for (size, free) in [("2048", "10\n"), ("1048576", "0\n")] {
        let pool = pools.join(format!("hugepages-{size}kB"));
        std::fs::create_dir(&pool).unwrap();
        std::fs::write(pool.join("free_hugepages"), free).unwrap();
    }
    let state = scratch("unfed-program");
    // Whether the starter reached its park, and the notice it parked with.
    let parked = Arc::new(AtomicBool::new(false));
    let notice = Arc::new(Mutex::new(None));
    let (at_park, told) = (Arc::clone(&parked), Arc::clone(&notice));
    let served = state.clone();
    let start = std::thread::spawn(move || {
        // The starter's counts and the polling thread's go through the program's reader, which takes the row's pool directory for the kernel's.
        STAND_IN_TYPE.set(Some(typed));
        HELD.set(Some(Box::new(move |why: &str| {
            *told.lock().unwrap() = Some(why.to_owned());
            at_park.store(true, Ordering::SeqCst);
        })));
        let posture: &[(&str, &str)] = match row.made {
            Some(_) => &[("--no-iommu", "allowed")],
            None => &[],
        };
        let (kind, words) = start_with("start-fail", &served, UNROUTED, posture);
        let state = held(&served);
        let read = kernel_counts(&pools);
        let prepare = move |process: &Process| {
            STAND_IN_TYPE.set(Some(typed));
            let script = &process.script;
            script.sized.set(Some(SIZES));
            script.unwritable.set(true);
            row.scripts(script);
            script.fed_at_its_log.set(true);
            let changed = move |step: Step| match step {
                Step::Up(Stage::Arena) if unkept => {
                    std::fs::create_dir(pools.join("other")).unwrap();
                }
                Step::Up(Stage::Environment) => {
                    let count = pools.join("hugepages-2048kB/free_hugepages");
                    std::fs::write(count, "9\n").unwrap();
                }
                _ => {}
            };
            script.watch.replace(Some(Box::new(changed)));
            Hooks::default()
        };
        let given = Given {
            kind,
            words: &words,
            credential: &credential(),
            run: RUN,
            state: &state,
            mappings: &mappings(false),
        };
        let (_bound, lock) = Bound::locked();
        let _ = hosted_started(given, lock, prepare, &read, |_, _| Ok(()));
    });
    // The case's thread allocates nothing while it waits: the refusal stands on every thread until the polling thread has armed the hold.
    let began = Instant::now();
    while !parked.load(Ordering::SeqCst) {
        assert!(!start.is_finished(), "the start returned with no park");
        assert!(began.elapsed() < DEADLINE, "the starter parks");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    // The starter is parked for the life of this process.
    std::mem::forget(start);
    let end = record(&state, "end");
    let notice = notice.lock().unwrap().take();
    Parked {
        notice: notice.expect("the park's notice"),
        first: value(&end, "first"),
        arena: value(&end, "arena"),
        ahead: value(&end, "noview"),
        held: value(&end, "held"),
    }
}
