use std::cell::Cell;
use std::collections::VecDeque;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::binding::{
    BOOT, Check, Host, OwnerLock, Record, RecordStep, Recorded, Scripted, admitted_volume,
    controller_of, moved,
};
use super::device::{
    Bound, Sessions, Spdk, allows_no_iommu, arena, attachable, authorities, drawn, held_dir,
    held_dir_with, initialized, limits, started, taken_authorities, unmarked,
};
use super::measure::{
    Advance, Device, Standing, Untenured, advanced, as_admitted, held_to, marked, retired,
};
use super::measure_steps_tests::{freed, made_host};
use super::owner::{
    CellRig, Cut, KEEPING, KEPT, Opened, RETIRING, Refused, Shape, Storages, admit_store,
    clean_stop, cpus_of, drawn_behind_zero, identity, keep_store, open, recover_store,
    remove_store, settle_store, store_absent, zero,
};
use super::owner_tests::{Scratch, own_uid, scripted, shape};
use super::phases::{Bench, Plan, Runner, Stretch, five_phases};
use super::phases_tests::{TAPE, form, plan};
use super::record::Binding;
use super::sim::Sim;
use super::state;
use super::tape::Tape;
use crate::failover::evidence::Pair;
use crate::native::EnvConfig;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::test_platform::{Fail, Op};
use crate::storage::{BufferArena, CpuSet, ServingAuthority};

pub(crate) struct BuildScratch(PathBuf);

impl BuildScratch {
    pub(crate) fn new() -> Self {
        let executable = std::env::current_exe().unwrap();
        let beside = executable.parent().unwrap();
        Self(crate::scratch::own_dir(beside, "cell-store", 0o700))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for BuildScratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_mappings_file_with_an_eni_no_volume_or_another_instance_is_refused() {
    let mappings = Record::sample();
    let (nvme, current) = mappings.standing(Check::Current).unwrap();
    assert!(current);
    assert_eq!(mappings.standing(Check::Boot), Ok((nvme, false)));
    assert!(mappings.standing(Check::Instance).is_err());
    assert!(mappings.standing(Check::Version).is_err());
    let with_eni = mappings.with_eni().standing(Check::Current);
    assert_eq!(with_eni, Err("the mappings file records an ENI".to_owned()));
    assert!(mappings.without_volume().standing(Check::Current).is_err());
    if let Some(local) = mappings.of_another_kind() {
        assert!(local.standing(Check::Current).is_err());
    }
    let unnamed = mappings.swapped("volume", "0000:00:1e.0");
    let unnamed = unnamed.standing(Check::Current);
    assert!(
        unnamed.is_err() || unnamed.is_ok_and(|(nvme, _)| nvme.serial() == "volume"),
        "a record whose volume ID gives no serial stands under a serial it does not record"
    );
}

#[test]
fn the_rig_attaches_the_admitted_volume_of_this_boot_alone() {
    let scratch = Scratch::new();
    let mappings = Record::sample();
    mappings.write(scratch.path());
    let path = super::binding::mappings_path(scratch.path());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let host = mappings.pair();
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let admitted = admitted_volume(&lock, host, "vol0123456789abcdef0", Some(&held));
    assert_eq!(admitted.as_ref(), Ok(&held));
    let replaced = admitted_volume(&lock, host, "vol0123456789abcdef1", None);
    assert_eq!(replaced, Err(Refused::new("mappings-volume")));
    let elsewhere = moved(&held, "0000:00:1e.0");
    let elsewhere = admitted_volume(&lock, host, "vol0123456789abcdef0", Some(&elsewhere));
    assert_eq!(elsewhere, Err(Refused::new("mappings-volume")));
    let by_serial = admitted_volume(&lock, host, "vol0123456789abcdef0", None);
    assert_eq!(by_serial.as_ref(), Ok(&held));
    let controller = controller_of(&held, (held.nsid(), held.capacity()));
    assert!(controller.same_namespace(&held));
    let second = controller_of(&held, (held.nsid() + 1, held.capacity()));
    assert!(!second.same_namespace(&held));
    let resized = controller_of(&held, (held.nsid(), held.capacity() + 4096));
    assert!(!resized.same_namespace(&held));
    let rebooted = (host.0, "another boot");
    let stale = admitted_volume(&lock, rebooted, "vol0123456789abcdef0", None);
    assert_eq!(stale, Err(Refused::new("mappings")));
    std::fs::remove_file(&path).unwrap();
    let absent = admitted_volume(&lock, host, "vol0123456789abcdef0", None);
    assert_eq!(absent, Err(Refused::new("mappings")));
}

fn attached(host: &Host, state: &Path, binding: &Recorded) -> Result<Recorded, String> {
    freed(|| match attachable(host, state, binding) {
        Ok((_lock, nvme)) => Ok(nvme),
        Err(refused) if refused.code == "lock" => Err("the owner lock".to_owned()),
        Err(refused) => Err(refused.code),
    })
}

#[test]
fn the_check_ahead_of_the_tenures_holds_the_mappings_file_to_the_admitted_binding_under_the_lock() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    mappings.write(&state);
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    assert_eq!(attached(&host, &state, &held).as_ref(), Ok(&held));
    let elsewhere = moved(&held, "0000:00:1e.0");
    let rehomed = attached(&host, &state, &elsewhere);
    assert_eq!(rehomed, Err("mappings-volume".to_owned()));
    let rebooted = made_host(&scratch.path().join("later"), instance, BOOT);
    assert_ne!(boot, BOOT);
    let stale = attached(&rebooted, &state, &held);
    assert_eq!(stale, Err("mappings".to_owned()));
    let unnamed = made_host(&scratch.path().join("unnamed"), "no instance", boot);
    assert_eq!(attached(&unnamed, &state, &held), Err("host".to_owned()));

    let taken = freed(|| match attachable(&host, &state, &held) {
        Ok(taken) => Ok(taken),
        Err(_) => Err("the owner lock".to_owned()),
    });
    let (lock, nvme) = taken.unwrap();
    assert_eq!(nvme, held);
    assert!(OwnerLock::acquire(&state).is_err());
    let second = attachable(&host, &state, &held).map(|(_, nvme)| nvme);
    assert_eq!(second, Err(Refused::new("lock")));
    drop(lock);
}

#[test]
fn a_stop_mark_planted_behind_the_admission_refuses_the_tenure_under_its_lock_with_no_environment_started()
 {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    mappings.write(&state);
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let marker = state.join("cell-unstopped");
    let starts = Cell::new(0u32);
    let start = |nvme: &Recorded| {
        starts.set(starts.get() + 1);
        Ok(nvme.clone())
    };
    let reads = Cell::new(0u32);
    let read = |state: &std::path::Path, boot: &str| {
        reads.set(reads.get() + 1);
        let outside = OwnerLock::acquire(state);
        assert!(
            outside.is_err(),
            "the mark is read outside the tenure's lock"
        );
        marked(state, boot)
    };
    let tenure = |boot: &str| {
        let began = freed(
            || match unmarked(&host, (&state, boot), &held, read, start) {
                Err(refused) if refused.why() == "lock" => Err("the owner lock".to_owned()),
                began => Ok(began),
            },
        );
        began.unwrap()
    };
    let locked = || freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));

    assert_ne!(boot, BOOT);
    let rows = [
        (boot, boot, "unproven in this boot"),
        ("a mark of no boot", boot, "holds no boot's id"),
        (BOOT, "a host of no boot id", "boot id is malformed"),
    ];
    for (mark, boot, text) in rows {
        assert_eq!(retired(&state, boot), Ok(()));
        assert_eq!(marked(&state, boot), Ok(()));
        assert!(!marker.exists());
        std::fs::write(&marker, mark).unwrap();
        let given = marked(&state, boot).unwrap_err();
        assert!(given.contains(text), "{given}");

        let before = reads.get();
        let refused = tenure(boot).map(drop);
        let blocked = Err(Untenured::marked(given));
        assert_eq!(refused, blocked, "the tenure of the mark {mark:?}");
        assert_eq!(reads.get(), before + 1, "the reads of the mark {mark:?}");
        assert_eq!(starts.get(), 0, "an environment started under {mark:?}");
        assert_eq!(std::fs::read(&marker).unwrap(), mark.as_bytes());

        let other = locked().unwrap();
        let second = unmarked(&host, (&state, boot), &held, read, start).map(drop);
        assert_eq!(second, Err(Untenured::refused("lock".to_owned())));
        assert_eq!((reads.get(), starts.get()), (before + 1, 0));
        assert_eq!(std::fs::read(&marker).unwrap(), mark.as_bytes());
        drop(other);
        std::fs::remove_file(&marker).unwrap();
    }

    let before = reads.get();
    let (lock, nvme) = tenure(boot).unwrap();
    assert_eq!((nvme, starts.get()), (held.clone(), 1));
    assert_eq!(reads.get(), before + 1);
    assert!(OwnerLock::acquire(&state).is_err());
    drop(lock);
    std::fs::write(&marker, BOOT).unwrap();
    drop(tenure(boot).unwrap());
    assert_eq!(starts.get(), 2);
    assert_eq!(std::fs::read(&marker).unwrap(), BOOT.as_bytes());
}

/// When the shape lacks a CPU pair, `unmarked` returns `recovery-cpus` before environment startup and leaves the owner lock available.
#[test]
fn a_tenure_of_a_shape_with_no_cpu_pair_is_refused_ahead_of_the_environment() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    mappings.write(&state);
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let refused = unmarked(&host, (&state, boot), &held, marked, started(None)).map(drop);
    assert_eq!(refused, Err(Untenured::refused("recovery-cpus".to_owned())));
    let free = freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));
    assert!(free.is_ok());
}

#[test]
fn a_tenure_whose_owner_cpu_the_environment_refuses_ends_under_environment() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    mappings.write(&state);
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let beyond = spdk_sys::RTE_MAX_LCORE;
    let pair = cpus_of(Ok(CpuSet::from_cpus(&[5]).unwrap()), Ok(beyond)).unwrap();
    let refused = unmarked(&host, (&state, boot), &held, marked, started(Some(pair))).map(drop);
    assert_eq!(refused, Err(Untenured::refused("environment".to_owned())));
    let free = freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));
    assert!(free.is_ok());
}

#[test]
fn the_environment_s_initializer_receives_the_owner_cpu_of_its_pair() {
    let (held, _) = Record::sample().standing(Check::Current).unwrap();
    let set = CpuSet::from_cpus(&[3, 5, 9]).unwrap();
    for owner in [5, 9] {
        let pair = cpus_of(Ok(set), Ok(owner)).unwrap();
        let record = |config: &EnvConfig<'_>| Ok::<_, ()>(config.core);
        let handed = initialized(Some(pair), record)(&held);
        assert_eq!(handed, Ok(owner), "the pair of owner {owner}");
    }
}

#[test]
fn the_value_1_alone_allows_a_host_with_no_iommu() {
    assert!(allows_no_iommu(Some("1")));
    for other in [
        None,
        Some(""),
        Some("0"),
        Some("true"),
        Some("1 "),
        Some("11"),
    ] {
        assert!(!allows_no_iommu(other), "{other:?}");
    }
}

#[test]
fn a_refused_session_draw_and_a_refused_arena_are_values() {
    let scratch = Scratch::new();
    let mut lock = OwnerLock::acquire(scratch.path()).unwrap();
    let drawn = authorities(&mut lock, 3);
    assert_eq!(drawn.len(), 3);
    for draw in drawn {
        assert_eq!(draw.err(), Some(Refused::new("store")));
    }
    let oversized = Shape {
        concurrency: u32::MAX - 4,
        ..shape()
    };
    let refused = arena(&oversized, TestPlatform::heap(4096)).err();
    let named = Refused::new("arena concurrency: the buffer pools");
    assert_eq!(refused, Some(named));
    let platform = TestPlatform::heap(4096);
    let log = platform.log();
    let op = Op::MapHuge(crate::storage::os::HugepageSize::TwoMiB);
    platform.fail_at(Fail {
        op,
        ordinal: 1,
        code: crate::storage::os::OsCode(libc::ENOMEM),
        region: None,
    });
    let unmapped = arena(&shape(), platform).err().unwrap();
    assert!(unmapped.code.starts_with("arena "), "{}", unmapped.code);
    assert_eq!(log.calls(op).len(), 1);
    assert!(arena(&shape(), TestPlatform::heap(4096)).is_ok());
}

const FIRST_US: u64 = 5_000_000;
const STEP_US: u64 = 250;
const MARKER: u8 = 0xA5;

fn numbers(drawn: &VecDeque<Result<ServingAuthority, Refused>>) -> Vec<u64> {
    (drawn.iter())
        .map(|drawn| {
            drawn
                .as_ref()
                .map_or(0, |authority| authority.session().get())
        })
        .collect()
}

/// The clock advances `now` by `STEP_US` on each successful reading. `left == Some(0)` makes the clock return `None` before advancing `now`.
fn ticking<'c>(
    now: &'c Cell<u64>,
    left: &'c Cell<Option<u32>>,
) -> impl FnMut() -> Option<u64> + 'c {
    move || {
        match left.get() {
            Some(0) => return None,
            Some(readings) => left.set(Some(readings - 1)),
            None => {}
        }
        now.set(now.get() + STEP_US);
        Some(now.get())
    }
}

/// `Draw` holds the state `Stored::draw` reads before `damage` runs and the session numbers held after `Sessions::draw` returns.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Draw {
    opens: usize,
    /// The state directory held no soak store.
    store_absent: bool,
    /// Every byte of the metadata prefix read zero and the state directory held no owner file.
    zeroed: bool,
    /// The rig held no attached driver.
    idle: bool,
    /// The clock's last reading.
    at_us: u64,
    sessions: Vec<u64>,
}

type Damage = fn(&Path);

/// `Stored` draws from the soak store of the state directory through [`Sessions`] and hands the simulated rig the sessions of the last draw for each stretch.
struct Stored<'a, 'b> {
    sim: Sim<'a>,
    sessions: Sessions<'b>,
    /// The authorities of the last draw's sessions, taken under the lock as the draw ends; `over` lends them to the simulated rig.
    taken: VecDeque<Result<ServingAuthority, Refused>>,
    dir: &'b Path,
    prefix: usize,
    stretches: Vec<Stretch>,
    draws: Vec<Draw>,
    /// `damage.1` runs over the state directory in the draw of ordinal `damage.0`, before `Sessions::draw`.
    damage: Option<(usize, Damage)>,
    /// `over` sets `left` to `interrupt.1` readings before it runs the stretch of ordinal `interrupt.0`.
    interrupt: Option<(usize, u32)>,
    retarget: Option<(usize, &'b dyn Fn())>,
    left: &'b Cell<Option<u32>>,
    now: &'b Cell<u64>,
}

impl<'a, 'b> Stored<'a, 'b> {
    fn new(
        arena: &'a BufferArena<crate::storage::owner_fixture::TestPlatform>,
        plan: &Plan,
        lock: &'b mut OwnerLock,
        dir: &'b Path,
        (now, left): (&'b Cell<u64>, &'b Cell<Option<u32>>),
    ) -> Self {
        Self {
            sim: Sim::new(arena, plan.shape.bytes),
            sessions: Sessions::new(lock),
            taken: VecDeque::new(),
            dir,
            prefix: usize::try_from(plan.shape.prefix().unwrap()).unwrap(),
            stretches: Vec::new(),
            draws: Vec::new(),
            damage: None,
            interrupt: None,
            retarget: None,
            left,
            now,
        }
    }

    fn zeroed(&self) -> bool {
        let owner = state::read(self.dir, state::OWNER).unwrap();
        let prefix = &self.sim.media.borrow()[..self.prefix];
        owner.is_none() && prefix.iter().all(|&byte| byte == 0)
    }
}

impl<'a> Bench<'a> for Stored<'a, '_> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        if let Some((_, readings)) = (self.interrupt).filter(|(at, _)| *at == self.stretches.len())
        {
            self.left.set(Some(readings));
        }
        if let Some((_, retarget)) = (self.retarget).filter(|(at, _)| *at == self.stretches.len()) {
            retarget();
        }
        self.stretches.push(stretch);
        self.sim.drawn = Some(std::mem::take(&mut self.taken));
        let ended = run.stretch(&mut self.sim, stretch);
        self.taken = self.sim.drawn.take().unwrap_or_default();
        ended
    }

    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        self.sessions.admits(dir)
    }

    fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        let standing = Draw {
            opens,
            store_absent: store_absent(self.dir).unwrap(),
            zeroed: self.zeroed(),
            idle: !self.sim.attached(),
            at_us: self.now.get(),
            sessions: Vec::new(),
        };
        if let Some((_, damage)) = (self.damage).filter(|(at, _)| *at == self.draws.len()) {
            damage(self.dir);
        }
        let drawn = self.sessions.draw(opens);
        self.taken = self.sessions.take();
        self.draws.push(Draw {
            sessions: numbers(&self.taken),
            ..standing
        });
        drawn
    }
}

fn behind_zero(opens: usize, sessions: &[u64]) -> Draw {
    Draw {
        opens,
        store_absent: true,
        zeroed: true,
        idle: true,
        at_us: 0,
        sessions: sessions.to_vec(),
    }
}

fn standings(draws: &[Draw]) -> Vec<Draw> {
    let untimed = |draw: &Draw| Draw {
        at_us: 0,
        ..draw.clone()
    };
    draws.iter().map(untimed).collect()
}

fn leftovers(dir: &Path) -> Vec<String> {
    let names = std::fs::read_dir(dir).unwrap();
    let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut left: Vec<String> = (names.filter(|name| name.starts_with("soak-store"))).collect();
    left.sort();
    left
}

/// `stored` writes the sample mappings and an owner file into `scratch`, draws three sessions from its soak store and returns the lock with those sessions.
fn stored(scratch: &BuildScratch) -> (OwnerLock, Vec<u64>) {
    stored_at(scratch.path())
}

fn stored_at(dir: &Path) -> (OwnerLock, Vec<u64>) {
    Record::sample().write(dir);
    let mut lock = OwnerLock::acquire(dir).unwrap();
    let earlier = numbers(&taken_authorities(&mut lock, 3));
    assert!(earlier[0] > 0 && earlier.windows(2).all(|pair| pair[0] < pair[1]));
    state::publish(dir, state::OWNER, b"an earlier owner file\n").unwrap();
    (lock, earlier)
}

/// A run draws twice, each time with no store standing, the metadata prefix and the owner file gone and no driver attached: directly behind a zeroing that ran to its end. Each draw starts the sessions of a fresh store, the load's and the restart's opens take sessions of the first draw, the refill's open takes one of the second, and the store that stands behind the run gives the session that follows the second draw's.
#[test]
fn each_draw_stands_behind_a_zeroing_that_ran_to_its_end_and_each_open_takes_its_session() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
    let mut bench = Stored::new(&arena, &plan, &mut lock, dir, (&now, &left));
    bench.sim.media.borrow_mut()[..bench.prefix].fill(MARKER);
    assert!(!bench.zeroed() && !store_absent(dir).unwrap());
    let ran = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
    assert_eq!(ran.cut, None);
    let order = [
        Stretch::Zero,
        Stretch::Serve,
        Stretch::Zero,
        Stretch::Refill,
    ];
    assert_eq!(bench.stretches, order);
    let first = &bench.draws[0].sessions;
    assert_eq!((first.len(), &first[..3]), (4, &earlier[..]));
    assert!(first[2] < first[3]);
    let expected = [behind_zero(2, first), behind_zero(1, &first[..2])];
    assert_eq!(standings(&bench.draws), expected);
    let (_, _, phases) = form(ran.samples.text());
    let names: Vec<&str> = phases.iter().map(|phase| phase.name.as_str()).collect();
    assert_eq!(names, ["load", "steady", "saturation", "restart", "refill"]);
    let (load, restart, refill) = (&phases[0], &phases[3], &phases[4]);
    assert!(bench.draws[0].at_us < load.begin_us);
    assert!(
        restart
            .end_us
            .is_some_and(|end_us| end_us < bench.draws[1].at_us)
    );
    assert!(bench.draws[1].at_us < refill.begin_us);
    let taken: Vec<u64> = (ran.opens.iter())
        .map(|open| open.session.unwrap())
        .collect();
    assert_eq!(taken.len(), 3);
    assert_eq!((taken[0], taken[2]), (first[0], first[0]));
    assert!(taken[0] < taken[1] && first.contains(&taken[1]));
    let draws = bench.draws.clone();
    drop(bench);
    assert_eq!(
        numbers(&taken_authorities(&mut lock, 1)),
        [draws[0].sessions[2]]
    );
    assert_eq!(leftovers(dir), ["soak-store"]);
}

/// A second zeroing that the clock cuts behind its first write keeps the store, which still gives a session above every session of the run's opens. The next run over the same medium and state directory zeroes first, draws from a fresh store behind that zeroing, and opens cold with no owner file under the first session of that draw.
#[test]
fn a_zeroing_cut_before_its_end_keeps_the_store_and_the_next_run_draws_behind_its_own_zeroing() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
    let mut bench = Stored::new(&arena, &plan, &mut lock, dir, (&now, &left));
    bench.interrupt = Some((2, 4));
    let cut = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
    assert_eq!(cut.cut, Some(Cut::new("clock")));
    let order = [Stretch::Zero, Stretch::Serve, Stretch::Zero];
    assert_eq!((&bench.stretches[..], bench.draws.len()), (&order[..], 1));
    let first = bench.draws[0].sessions.clone();
    assert_eq!(standings(&bench.draws), [behind_zero(2, &first)]);
    let span = super::owner::BUFFER_BYTES as usize;
    assert!(span < bench.prefix);
    let written = bench.sim.media.borrow()[..bench.prefix].to_vec();
    assert!(written[..span].iter().all(|&byte| byte == 0));
    assert!(written[span..].iter().any(|&byte| byte != 0));
    assert!(!bench.sim.attached() && !store_absent(dir).unwrap());
    let media = Rc::clone(&bench.sim.media);
    drop(bench);
    let last = (cut.opens.iter()).filter_map(|open| open.session).max();
    let next = numbers(&taken_authorities(&mut lock, 1));
    assert!(last.is_some_and(|last| first.contains(&last) && last < next[0]));
    assert!(first[3] < next[0]);

    left.set(None);
    let mut bench = Stored::new(&arena, &plan, &mut lock, dir, (&now, &left));
    bench.sim.media = media;
    let ran = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
    assert_eq!(ran.cut, None);
    assert_eq!(&first[..3], &earlier[..]);
    let expected = [behind_zero(2, &first), behind_zero(1, &first[..2])];
    assert_eq!(standings(&bench.draws), expected);
    let load = &ran.opens[0];
    assert_eq!(
        (load.open, load.owner_file, load.fallback),
        (Opened::Cold, false, false)
    );
    assert_eq!(load.session, Some(first[0]));
    assert_eq!(leftovers(dir), ["soak-store"]);
}

fn unreadable_watermark(dir: &Path) {
    let store = dir.join("soak-store");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&store)
        .unwrap();
    let watermark = store.join("watermark");
    std::fs::write(&watermark, b"no watermark\n").unwrap();
    std::fs::set_permissions(watermark, PermissionsExt::from_mode(0o600)).unwrap();
}

fn no_mappings(dir: &Path) {
    std::fs::remove_file(super::binding::mappings_path(dir)).unwrap();
}

/// After the second zeroing, a draw refusal triggers store removal and one retry from a fresh store. A successful retry opens the refill under the fresh store's first session. A second refusal cuts the run by name before the refill opens.
#[test]
fn a_refused_draw_behind_a_zeroing_is_drawn_again_from_a_fresh_store_and_cuts_the_run_where_refused_twice()
 {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
    let mut bench = Stored::new(&arena, &plan, &mut lock, dir, (&now, &left));
    bench.damage = Some((1, unreadable_watermark));
    let ran = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
    assert_eq!(ran.cut, None);
    let expected = [
        behind_zero(2, &bench.draws[0].sessions),
        behind_zero(1, &earlier[..2]),
    ];
    assert_eq!(standings(&bench.draws), expected);
    assert_eq!(ran.opens[2].session, Some(earlier[0]));
    assert!(!dir.join(KEPT).exists());
    assert_eq!(leftovers(dir), ["soak-store"]);
    drop(bench);
    assert_eq!(numbers(&taken_authorities(&mut lock, 1)), [earlier[2]]);

    let mut bench = Stored::new(&arena, &plan, &mut lock, dir, (&now, &left));
    bench.damage = Some((1, no_mappings));
    let ran = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
    let refused = Cut::new("the soak store refuses a session");
    assert_eq!(ran.cut, Some(refused));
    let order = [Stretch::Zero, Stretch::Serve, Stretch::Zero];
    assert_eq!((&bench.stretches[..], ran.opens.len()), (&order[..], 2));
    assert_eq!(standings(&bench.draws)[1], behind_zero(1, &[]));
    assert!(bench.zeroed() && store_absent(dir).unwrap());
    assert_eq!(leftovers(dir), Vec::<String>::new());
}

fn entries(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut found = Vec::new();
    let names = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<PathBuf> = names.map(|entry| entry.unwrap().path()).collect();
    names.sort();
    for path in names {
        if path.is_dir() {
            found.push((path.clone(), None));
            found.extend(entries(&path));
        } else {
            let bytes = std::fs::read(&path).unwrap();
            found.push((path, Some(bytes)));
        }
    }
    found
}

/// A refused draw retires the store in the lock's state directory, the one the draw read, and draws again from a fresh store there. A second state directory keeps its store's identity and every byte.
#[test]
fn a_refused_draw_retires_the_store_of_the_lock_s_directory_and_no_store_of_another() {
    let (ours, other) = (BuildScratch::new(), BuildScratch::new());
    let (_held, _) = stored(&other);
    let store = other.path().join("soak-store");
    let standing = || {
        let root = std::fs::File::open(&store).ok();
        let born = root.map(|root| identity(&root).unwrap().1);
        (born, entries(other.path()))
    };
    let before = standing();
    Record::sample().write(ours.path());
    let mut lock = OwnerLock::acquire(ours.path()).unwrap();
    unreadable_watermark(ours.path());
    let live = ours.path().join("soak-store");
    let refusing = identity_of(&live);
    let mut sessions = Sessions::new(&mut lock);
    let drawn = sessions.draw(1);
    assert_eq!(standing(), before, "the other directory's store");
    assert_eq!(drawn, Ok(()));
    let taken = numbers(&sessions.take());
    assert!(
        taken.len() == 2 && 0 < taken[0] && taken[0] < taken[1],
        "{taken:?}"
    );
    assert_ne!(identity_of(&live), refusing);
    assert_eq!(leftovers(ours.path()), ["soak-store"]);
}

/// For a mismatched, missing, relative, or final-symlink state path, `five_phases` returns the same `Cut` as `admits` before the first open, stretch, draw, or zeroing. The media prefix and both state directories stay unchanged. When an ancestor symlink leads to the lock's directory, `admits` returns its canonical path.
#[test]
fn a_run_over_another_directory_than_the_lock_s_is_cut_ahead_of_its_first_zeroing() {
    let (plan, ours, other) = (plan(), BuildScratch::new(), BuildScratch::new());
    let (mut lock, _) = stored(&ours);
    let (_held, _) = stored(&other);
    let standing = |scratch: &BuildScratch| {
        let store = identity_of(&scratch.path().join("soak-store"));
        (store, entries(scratch.path()))
    };
    let before = (standing(&ours), standing(&other));
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
    let links = BuildScratch::new();
    let (linked, missing) = (links.path().join("ours"), links.path().join("missing"));
    std::os::unix::fs::symlink(ours.path(), &linked).unwrap();
    let above = links.path().join("above");
    std::os::unix::fs::symlink(ours.path().parent().unwrap(), &above).unwrap();
    let through = above.join(ours.path().file_name().unwrap());
    let held = std::fs::canonicalize(ours.path()).unwrap();
    let upward = std::env::current_dir().unwrap();
    let upward = upward.components().skip(1).map(|_| "..");
    let relative = upward.collect::<PathBuf>();
    let relative = relative.join(held.strip_prefix("/").unwrap());
    assert_eq!(std::fs::canonicalize(&relative).unwrap(), held);
    let another = Cut::new("state-directory: the owner lock holds another");
    let unresolved = Cut::new("state-directory NotFound");
    let rows = [
        (other.path(), another),
        (missing.as_path(), unresolved),
        (relative.as_path(), Cut::new("state-directory")),
        (linked.as_path(), private()),
    ];
    let mut bench = Stored::new(&arena, &plan, &mut lock, other.path(), (&now, &left));
    bench.sim.media.borrow_mut()[..bench.prefix].fill(MARKER);
    for (dir, cut) in rows.clone() {
        let ran = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
        assert_eq!(ran.cut.as_ref(), Some(&cut), "{dir:?}");
        assert!(bench.stretches.is_empty() && bench.draws.is_empty() && ran.opens.is_empty());
        let medium = bench.sim.media.borrow()[..bench.prefix].to_vec();
        assert!(medium.iter().all(|&byte| byte == MARKER));
        assert_eq!((standing(&ours), standing(&other)), before, "{dir:?}");
        assert_eq!(bench.admits(dir), Err(cut), "{dir:?}");
    }
    assert_eq!(bench.admits(ours.path()).as_ref(), Ok(&held));
    assert_eq!(bench.admits(&through).as_ref(), Ok(&held));
    let env = crate::native::Environment::detached();
    let mut device = Bound {
        sessions: Sessions::new(&mut lock),
        env: &env,
        arena: &arena,
        serial: String::new(),
        run: super::sim::RUN.to_owned(),
        cycle: super::sim::CYCLE,
        bytes: plan.shape.bytes,
        depth: plan.shape.values().table_depth,
        unstopped: false,
        io: None,
        started: Vec::new(),
    };
    for (dir, cut) in rows {
        assert_eq!(admitted(&device, dir), Err(cut.clone()), "{dir:?}");
        let ran = five_phases(&mut device, dir, &plan, &tape, ticking(&now, &left));
        assert_eq!((ran.cut, ran.opens.len()), (Some(cut), 0), "{dir:?}");
        assert_eq!((standing(&ours), standing(&other)), before, "{dir:?}");
    }
    assert_eq!(admitted(&device, ours.path()).as_ref(), Ok(&held));
    assert_eq!(admitted(&device, &through).as_ref(), Ok(&held));
}

fn admitted<'a, B: Bench<'a>>(bench: &B, dir: &Path) -> Result<PathBuf, Cut> {
    bench.admits(dir)
}

fn private() -> Cut {
    Cut::new("the state directory is no private directory")
}

/// If an ancestor symlink changes target after admission, the run continues in the lock's directory. Each draw finds that directory zeroed with its store removed, and the symlink's new target keeps its owner file, its store's identity and every byte of its records.
#[test]
fn a_linked_ancestor_retargeted_behind_the_admission_leaves_the_run_in_the_lock_s_directory() {
    for at in [0, 2] {
        let (plan, links) = (plan(), BuildScratch::new());
        let (ours, other) = (BuildScratch::new(), BuildScratch::new());
        let (locked, elsewhere) = (ours.path().join("state"), other.path().join("state"));
        for dir in [&locked, &elsewhere] {
            std::fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
        }
        let alias = links.path().join("alias");
        std::os::unix::fs::symlink(ours.path(), &alias).unwrap();
        let given = alias.join("state");
        let (_held, _) = stored_at(&elsewhere);
        let (mut lock, earlier) = stored_at(&given);
        let standing = || {
            let root = std::fs::File::open(elsewhere.join("soak-store")).ok();
            let born = root.map(|root| identity(&root).unwrap().1);
            let owner = state::read(&elsewhere, state::OWNER).unwrap();
            (born, owner, entries(&elsewhere))
        };
        let before = standing();
        assert!(before.0.is_some() && before.1.is_some());
        let retarget = || {
            std::fs::remove_file(&alias).unwrap();
            std::os::unix::fs::symlink(other.path(), &alias).unwrap();
        };
        let tape = Tape::parse(TAPE).unwrap();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
        let mut bench = Stored::new(&arena, &plan, &mut lock, &locked, (&now, &left));
        bench.sim.media.borrow_mut()[..bench.prefix].fill(MARKER);
        bench.retarget = Some((at, &retarget));
        let ran = five_phases(&mut bench, &given, &plan, &tape, ticking(&now, &left));
        let resolved = std::fs::canonicalize(&given).unwrap();
        assert_eq!(resolved, std::fs::canonicalize(&elsewhere).unwrap());
        let after = standing();
        assert_eq!(
            after.1, before.1,
            "the other owner file, retargeted at {at}"
        );
        assert_eq!(after.0, before.0, "the other store, retargeted at {at}");
        assert!(after.2 == before.2, "the other records, retargeted at {at}");
        assert_eq!(ran.cut, None, "retargeted at {at}");
        let order = [
            Stretch::Zero,
            Stretch::Serve,
            Stretch::Zero,
            Stretch::Refill,
        ];
        assert_eq!(bench.stretches, order);
        let first = &bench.draws[0].sessions;
        assert_eq!((first.len(), &first[..3]), (4, &earlier[..]));
        let expected = [behind_zero(2, first), behind_zero(1, &first[..2])];
        assert_eq!(standings(&bench.draws), expected, "retargeted at {at}");
        let taken: Vec<Option<u64>> = ran.opens.iter().map(|open| open.session).collect();
        assert_eq!(taken.len(), 3);
        assert_eq!((taken[0], taken[2]), (Some(first[0]), Some(first[0])));
        let restart = &ran.opens[1];
        assert_eq!(
            (restart.owner_file, restart.session),
            (true, Some(first[2])),
            "{restart:?}"
        );
        assert_eq!(leftovers(&locked), ["soak-store"]);
    }
}

#[test]
fn the_tenure_reads_its_stop_mark_in_the_directory_its_lock_holds() {
    let _quiet = super::binding::spawn_quiet();
    let (scratch, links) = (Scratch::new(), Scratch::new());
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o750)).unwrap();
    let alias = links.path().join("alias");
    std::os::unix::fs::symlink(scratch.path(), &alias).unwrap();
    let given = alias.join("state");
    let mappings = Record::sample();
    mappings.write(&state);
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let read_in = std::cell::RefCell::new(None);
    let read = |state: &Path, _: &str| {
        read_in.replace(Some(state.to_owned()));
        Ok(())
    };
    let start = |nvme: &Recorded| Ok(nvme.clone());
    let began = freed(
        || match unmarked(&host, (&given, boot), &held, read, start) {
            Err(refused) if refused.why() == "lock" => Err("the owner lock".to_owned()),
            began => Ok(began),
        },
    );
    let (lock, _) = began.unwrap().unwrap();
    let locked = std::fs::canonicalize(&state).unwrap();
    assert_ne!(given, locked);
    assert_eq!(read_in.take(), Some(locked.clone()));
    assert_eq!(held_dir(&lock, &given), Err(private()));
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
    assert_eq!(held_dir(&lock, &given), Ok(locked));
}

#[test]
fn the_admission_reads_the_owner_and_the_mode_of_the_directory_it_returns() {
    for (locked_mode, other_mode) in [(0o700, 0o750), (0o750, 0o700)] {
        let (ours, other, links) = (Scratch::new(), Scratch::new(), Scratch::new());
        let (locked, elsewhere) = (ours.path().join("state"), other.path().join("state"));
        for (dir, mode) in [(&locked, locked_mode), (&elsewhere, other_mode)] {
            std::fs::create_dir(dir).unwrap();
            std::fs::set_permissions(dir, PermissionsExt::from_mode(mode)).unwrap();
        }
        let alias = links.path().join("alias");
        std::os::unix::fs::symlink(ours.path(), &alias).unwrap();
        let given = alias.join("state");
        let lock = freed(|| OwnerLock::acquire(&given).map_err(|_| "the owner lock".to_owned()));
        let lock = lock.unwrap();
        let held = std::fs::canonicalize(&locked).unwrap();
        let switched = || {
            std::fs::remove_file(&alias).unwrap();
            std::os::unix::fs::symlink(other.path(), &alias).unwrap();
        };
        let admitted = held_dir_with(&lock, &given, switched);
        let through = std::fs::canonicalize(&given).unwrap();
        assert_eq!(through, std::fs::canonicalize(&elsewhere).unwrap());
        let expected = match locked_mode {
            0o700 => Ok(held),
            _ => Err(private()),
        };
        assert_eq!(admitted, expected, "{locked_mode:o} {other_mode:o}");
    }
}

fn identity_of(root: &Path) -> String {
    identity(&std::fs::File::open(root).unwrap()).unwrap().1
}

/// Store removal publishes the retirement marker, syncs the directory after renaming the store to staging, syncs it again after removing staging, then unlinks the marker and syncs the directory.
const RETIREMENT: [RecordStep; 14] = [
    RecordStep::TemporaryUnlink,
    RecordStep::Create,
    RecordStep::Write,
    RecordStep::FileSync,
    RecordStep::Rename,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
    RecordStep::Unlink,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];
const MARKER_FILE_SYNC: usize = 3;
const MARKER_RENAME: usize = 4;
const SYNC_BEHIND_MARKER: usize = 6;
const SYNC_BEHIND_STAGING: usize = 8;
const SYNC_BEHIND_REMOVAL: usize = 10;
const MARKER_UNLINK: usize = 11;
const SYNC_BEHIND_UNLINK: usize = 13;

fn retirement_steps() -> Vec<RecordStep> {
    let scratch = BuildScratch::new();
    unreadable_watermark(scratch.path());
    let removal = || remove_store(scratch.path());
    let (removed, reached) = scripted(Vec::new(), Box::new(|_| {}), removal);
    assert_eq!(removed, Ok(()));
    assert_eq!(leftovers(scratch.path()), Vec::<String>::new());
    reached.into_iter().map(|(step, _)| step).collect()
}

/// `refusing_behind_zero` returns the owner lock, the first sessions from the store used before zeroing, and the identity of the store installed at `soak-store` with an unreadable watermark after zeroing.
fn refusing_behind_zero(
    scratch: &BuildScratch,
    rig: &mut Sim<'_>,
) -> (OwnerLock, Vec<u64>, String) {
    let dir = scratch.path();
    let (lock, earlier) = stored(scratch);
    assert_eq!(zero(rig, dir, &shape(), &mut || Ok(())), Ok(()));
    assert_eq!(leftovers(dir), Vec::<String>::new());
    unreadable_watermark(dir);
    let refusing = identity_of(&dir.join("soak-store"));
    (lock, earlier, refusing)
}

fn opened_under(
    rig: &mut Sim<'_>,
    dir: &Path,
    taken: VecDeque<Result<ServingAuthority, Refused>>,
) -> (Opened, Option<u64>) {
    rig.drawn = Some(taken);
    let storages = Storages::default();
    let (record, tenure) = open(rig, dir, &shape(), &storages, &mut || Ok(()));
    let tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    clean_stop(rig, tenure, &mut || Ok(())).unwrap();
    assert!(!record.fallback, "{record:?}");
    (record.open, record.session)
}

/// Settlement and recovery, recovery first where `cut` is set, must each preserve `created` at `soak-store` and allow the device to reopen warm with a session greater than its last open's session (`roots`).
fn settled_and_recovered_under(
    rig: &mut Sim<'_>,
    (dir, lock): (&Path, &mut OwnerLock),
    (created, cut): (&str, bool),
    mut roots: u64,
) {
    type Step<'s> = (&'s str, &'s dyn Fn() -> Result<(), Cut>);
    let mut steps: [Step<'_>; 2] = [
        ("the settlement", &|| settle_store(dir, true)),
        ("the next start", &|| recover_store(dir)),
    ];
    if cut {
        steps.reverse();
    }
    for (step, run) in steps {
        assert_eq!(run(), Ok(()), "{step}");
        assert_eq!(identity_of(&dir.join("soak-store")), created, "{step}");
        assert!(!dir.join(KEPT).exists() && !dir.join(KEEPING).exists());
        let next = taken_authorities(lock, 2);
        let session = numbers(&next)[0];
        assert!(session > roots, "{step}: {session} {roots}");
        let warm = opened_under(rig, dir, next);
        assert_eq!(warm, (Opened::Warm, Some(session)), "{step}");
        roots = session;
    }
}

struct Batched {
    batch: usize,
    position: usize,
    drawn: Option<super::binding::Draw>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Second {
    Eager,
    Deferred,
    Refused,
}

/// After a refused draw, one removal completes through its last `DirectorySync` before the retry, and the retry finds the list of store entries empty. An eager retry creates the replacement store; a deferred retry leaves creation to the next take. The replacement retains the `soak-store` name through settlement and recovery, and the device reopens warm under its sessions. A second refusal ends the run after two draws; the next take creates a fresh store.
#[test]
fn a_store_refused_behind_a_zeroing_is_removed_before_the_second_draw_and_no_later_step_installs_it()
 {
    assert_eq!(retirement_steps(), RETIREMENT);
    let seconds = [Second::Eager, Second::Deferred, Second::Refused];
    for (second, refused) in seconds
        .into_iter()
        .flat_map(|second| (0..3).map(move |at| (second, at)))
    {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let (mut lock, earlier, refusing) = refusing_behind_zero(&scratch, &mut rig);
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let noted = Rc::clone(&seen);
        let (mut calls, mut ahead, mut found) = (0, 0, None);
        let draw = || {
            calls += 1;
            let batch = calls;
            let of = |position, drawn| Batched {
                batch,
                position,
                drawn,
            };
            if calls == 1 {
                let mut first: VecDeque<_> = (0..3).map(|at| Ok(of(at, None))).collect();
                first[refused] = authorities(&mut lock, 1)
                    .pop_front()
                    .unwrap()
                    .map(|drawn| of(refused, Some(drawn)));
                ahead = seen.borrow().len();
                return first;
            }
            found = Some((leftovers(dir), seen.borrow()[ahead..].to_vec()));
            match second {
                Second::Eager => {
                    let drawn = authorities(&mut lock, 2).into_iter().enumerate();
                    drawn
                        .map(|(at, drawn)| drawn.map(|drawn| of(at, Some(drawn))))
                        .collect()
                }
                Second::Deferred => VecDeque::from([Ok(of(0, None))]),
                Second::Refused => VecDeque::from([Ok(of(0, None)), Err(Refused::new("store"))]),
            }
        };
        let observe = Box::new(move |step| noted.borrow_mut().push(step));
        let (drawn, _) = scripted(Vec::new(), observe, || drawn_behind_zero(dir, draw));
        let case = format!("{second:?}, the first batch's refusal at {refused}");
        assert_eq!(calls, 2, "{case}");
        let at_redraw = (Vec::<String>::new(), RETIREMENT.to_vec());
        assert_eq!(found, Some(at_redraw), "{case}");
        if second == Second::Refused {
            let twice = Cut::new("the soak store refuses a session");
            assert_eq!(drawn.err(), Some(twice), "{case}");
            assert_eq!(recover_store(dir), Ok(()));
            assert_eq!(leftovers(dir), Vec::<String>::new());
            let fresh = numbers(&taken_authorities(&mut lock, 1));
            assert_eq!(
                (fresh, leftovers(dir)),
                (vec![earlier[0]], vec!["soak-store".to_owned()])
            );
            continue;
        }
        let drawn: Vec<Batched> = drawn.unwrap().into_iter().map(Result::unwrap).collect();
        let places: Vec<(usize, usize)> = drawn
            .iter()
            .map(|drawn| (drawn.batch, drawn.position))
            .collect();
        let of_the_second = if second == Second::Eager {
            vec![(2, 0), (2, 1)]
        } else {
            vec![(2, 0)]
        };
        assert_eq!(places, of_the_second, "{case}");
        let mut taken = VecDeque::new();
        for drawn in drawn.into_iter().filter_map(|drawn| drawn.drawn) {
            taken.push_back(Ok(drawn.take(&lock.0).unwrap().authority));
        }
        if second == Second::Deferred {
            assert_eq!(leftovers(dir), Vec::<String>::new());
            taken = taken_authorities(&mut lock, 2);
        }
        assert_eq!(numbers(&taken), &earlier[..2], "{case}");
        let created = identity_of(&dir.join("soak-store"));
        assert_ne!(created, refusing, "{case}");
        let cold = opened_under(&mut rig, dir, taken);
        assert_eq!(cold, (Opened::Cold, Some(earlier[0])), "{case}");
        settled_and_recovered_under(&mut rig, (dir, &mut lock), (&created, false), earlier[0]);
        assert_eq!(leftovers(dir), ["soak-store"], "{case}");
    }
}

#[test]
fn a_removal_cut_behind_a_refused_draw_makes_one_draw_and_no_later_step_installs_a_store() {
    assert_eq!(retirement_steps(), RETIREMENT);
    let marked = ["soak-store", RETIRING];
    let staged = ["soak-store.removed", RETIRING];
    let cuts: [(&str, usize, &[&str]); 7] = [
        ("the marker's file sync", MARKER_FILE_SYNC, &marked[..1]),
        ("the marker's rename", MARKER_RENAME, &marked[..1]),
        (
            "the sync behind the marker's rename",
            SYNC_BEHIND_MARKER,
            &marked,
        ),
        (
            "the sync behind the store's rename",
            SYNC_BEHIND_STAGING,
            &staged,
        ),
        (
            "the sync behind the staging directory's removal",
            SYNC_BEHIND_REMOVAL,
            &staged[1..],
        ),
        ("the marker's unlink", MARKER_UNLINK, &staged[1..]),
        (
            "the sync behind the marker's unlink",
            SYNC_BEHIND_UNLINK,
            &[],
        ),
    ];
    let batches = [
        vec![true],
        vec![true, false, false],
        vec![false, true, false],
        vec![false, false, true],
    ];
    for ((cut, place, left), batch) in cuts
        .into_iter()
        .flat_map(|cut| batches.iter().map(move |batch| (cut, batch)))
    {
        let case = format!("{cut}, a first batch refused at {batch:?}");
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let live = dir.join("soak-store");
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let (mut lock, earlier, refusing) = refusing_behind_zero(&scratch, &mut rig);
        let failed = (RETIREMENT[place], Scripted::Errno(libc::EIO));
        let passed = |step: &&RecordStep| **step == failed.0;
        let passed = RETIREMENT[..place].iter().filter(passed).count();
        let mut script = vec![(failed.0, Scripted::Pass); passed];
        script.push(failed);
        let mut calls = 0;
        let draw = || {
            calls += 1;
            let drawn = |refused: &bool| {
                if *refused {
                    Err(Refused::new("store"))
                } else {
                    Ok(())
                }
            };
            batch.iter().map(drawn).collect::<VecDeque<_>>()
        };
        let (drawn, reached) = scripted(script, Box::new(|_| {}), || drawn_behind_zero(dir, draw));
        let outcome = |at: usize| match (RETIREMENT[at] == failed.0, at == place) {
            (true, true) => Some(failed.1),
            (true, false) => Some(Scripted::Pass),
            (false, _) => None,
        };
        let through: Vec<_> = (0..=place)
            .map(|at| (RETIREMENT[at], outcome(at)))
            .collect();
        assert_eq!(reached, through, "{case}");
        assert_eq!(
            drawn,
            Err(Cut::new("soak-store InputOutputError")),
            "{case}"
        );
        assert_eq!(calls, 1, "{case}");
        assert!(!dir.join(KEPT).exists() && !dir.join(KEEPING).exists());
        assert_eq!(leftovers(dir), left, "{case}");
        if place <= SYNC_BEHIND_MARKER {
            let standing = || (identity_of(&live), leftovers(dir));
            let stands = standing();
            assert_eq!(stands.0, refusing, "{case}");
            assert_eq!(numbers(&taken_authorities(&mut lock, 1)), [0]);
            assert_eq!(recover_store(dir), Ok(()));
            assert_eq!(standing(), stands, "{case}");
            assert_eq!(zero(&mut rig, dir, &shape(), &mut || Ok(())), Ok(()));
            assert_eq!(leftovers(dir), Vec::<String>::new());
            continue;
        }
        assert!(!live.exists(), "{case}");
        let taken = taken_authorities(&mut lock, 2);
        assert_eq!(numbers(&taken), &earlier[..2], "{case}");
        let created = identity_of(&live);
        let cold = opened_under(&mut rig, dir, taken);
        assert_eq!(cold, (Opened::Cold, Some(earlier[0])), "{case}");
        settled_and_recovered_under(&mut rig, (dir, &mut lock), (&created, true), earlier[0]);
        assert_eq!(remove_store(dir), Ok(()), "{case}");
        assert_eq!(leftovers(dir), Vec::<String>::new(), "{case}");
    }
}

#[test]
fn a_store_whose_removal_ended_behind_its_marker_gives_no_session_until_a_draw_behind_a_zeroing_finishes_it()
 {
    let sync = RecordStep::DirectorySync;
    for fails in [false, true] {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let live = dir.join("soak-store");
        let (mut lock, earlier) = stored(&scratch);
        let marked = identity_of(&live);
        let mixed = || VecDeque::from([Ok(()), Err(Refused::new("store"))]);
        let ahead = RETIREMENT[..SYNC_BEHIND_MARKER].iter();
        let mut script = vec![(sync, Scripted::Pass); ahead.filter(|step| **step == sync).count()];
        script.push((sync, Scripted::Errno(libc::EIO)));
        let (cut, _) = scripted(script, Box::new(|_| {}), || drawn_behind_zero(dir, mixed));
        assert_eq!(cut, Err(Cut::new("soak-store InputOutputError")));
        assert_eq!(leftovers(dir), ["soak-store", RETIRING]);
        let marker = || state::read(dir, RETIRING).unwrap();
        assert_eq!(
            marker().as_deref(),
            Some(marked.as_str()),
            "premise: the marker names the live store"
        );

        let standing = || (identity_of(&live), entries(dir));
        let stands = standing();
        for draw in authorities(&mut lock, 2) {
            assert_eq!(draw.err(), Some(Refused::new("store")), "{fails}");
        }
        assert_eq!(drawn(&mut lock), Err(Refused::new("store")), "{fails}");
        assert_eq!(numbers(&taken_authorities(&mut lock, 2)), [0, 0]);
        assert_eq!(recover_store(dir), Ok(()), "{fails}");
        assert_eq!(
            standing(),
            stands,
            "a draw or the recovery wrote the state directory: {fails}"
        );
        let held = dir.join("held-marker");
        std::fs::rename(dir.join(RETIRING), &held).unwrap();
        let next = numbers(&taken_authorities(&mut lock, 1));
        std::fs::rename(&held, dir.join(RETIRING)).unwrap();
        assert!(
            next[0] > earlier[2],
            "premise: with the marker held aside the same store gives its next session: {next:?}"
        );
        assert_eq!(identity_of(&live), marked, "{fails}");

        let mut sessions = Sessions::new(&mut lock);
        if fails {
            let script = vec![(sync, Scripted::Errno(libc::EIO))];
            let (again, _) = scripted(script, Box::new(|_| {}), || sessions.draw(1));
            assert_eq!(again, Err(Cut::new("soak-store InputOutputError")));
            assert_eq!(leftovers(dir), ["soak-store.removed", RETIRING]);
            assert_eq!(identity_of(&dir.join("soak-store.removed")), marked);
            assert_eq!(
                marker().as_deref(),
                Some(marked.as_str()),
                "the marker stands behind the retry that failed"
            );
        }
        assert_eq!(sessions.draw(1), Ok(()), "{fails}");
        let taken = numbers(&sessions.take());
        assert_eq!(taken, &earlier[..2], "a fresh store's sessions: {fails}");
        assert_ne!(identity_of(&live), marked, "{fails}");
        let left: &[&str] = match fails {
            true => &["soak-store", "soak-store.removed", RETIRING],
            false => &["soak-store"],
        };
        assert_eq!(leftovers(dir), left, "{fails}");
        drop(sessions);
        assert_eq!(
            numbers(&taken_authorities(&mut lock, 1)),
            [earlier[2]],
            "the live store, which no marker names, gives its next session: {fails}"
        );
        assert_eq!(remove_store(dir), Ok(()), "{fails}");
        assert_eq!(leftovers(dir), Vec::<String>::new(), "{fails}");
    }
}

type Plant = fn(&Path);

fn staging_taken(dir: &Path) {
    let taken = dir.join("soak-store.removed");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(taken)
        .unwrap();
}

fn record_gone(dir: &Path) {
    std::fs::remove_file(dir.join("soak-store.removed/watermark")).unwrap();
}

fn staging_filled(dir: &Path) {
    std::fs::write(dir.join("soak-store.removed/left"), b"left\n").unwrap();
}

/// At the record step preceding the store rename, watermark unlink, or staging directory removal, the observer changes the directory so the filesystem call fails. `drawn_behind_zero` returns the corresponding `Cut` after exactly one draw. The refused store retains its identity at `soak-store` if the rename fails and at `soak-store.removed` if either later call fails.
#[test]
fn a_removal_that_fails_between_two_record_steps_makes_one_draw() {
    let marked = ["soak-store", "soak-store.removed", RETIRING];
    let plants: [(&str, usize, Plant, &str, &[&str]); 3] = [
        (
            "the store's rename to the staging name",
            SYNC_BEHIND_MARKER,
            staging_taken,
            "soak-store AlreadyExists",
            &marked,
        ),
        (
            "a record's unlink",
            SYNC_BEHIND_STAGING,
            record_gone,
            "soak-store NotFound",
            &marked[1..],
        ),
        (
            "the staging directory's removal",
            SYNC_BEHIND_STAGING,
            staging_filled,
            "soak-store DirectoryNotEmpty",
            &marked[1..],
        ),
    ];
    for (call, place, plant, cut, left) in plants {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let (_lock, _, refusing) = refusing_behind_zero(&scratch, &mut rig);
        let (state, mut reached) = (dir.to_owned(), 0);
        let observe = Box::new(move |_| {
            if reached == place {
                plant(&state);
            }
            reached += 1;
        });
        let mut calls = 0;
        let draw = || {
            calls += 1;
            VecDeque::from([Ok(()), Err(Refused::new("store"))])
        };
        let (drawn, reached) = scripted(Vec::new(), observe, || drawn_behind_zero(dir, draw));
        let steps: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
        assert_eq!(steps, RETIREMENT[..=place], "{call}");
        assert_eq!((drawn, calls), (Err(Cut::new(cut)), 1), "{call}");
        assert_eq!(leftovers(dir), left, "{call}");
        let moved = if place == SYNC_BEHIND_MARKER {
            "soak-store"
        } else {
            "soak-store.removed"
        };
        assert_eq!(identity_of(&dir.join(moved)), refusing, "{call}");
    }
}

/// `Opens` monitors opens and reads of watched directories and their immediate entries. Inotify can coalesce identical unread events.
struct Opens(std::fs::File);

impl Opens {
    fn of(dirs: &[&Path]) -> Self {
        use std::os::fd::FromRawFd;
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: `inotify_init1` takes flags alone and returns a new descriptor or -1.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(fd >= 0, "{}", std::io::Error::last_os_error());
        // SAFETY: `fd` is an open descriptor that this function alone owns.
        let watch = unsafe { std::fs::File::from_raw_fd(fd) };
        for dir in dirs {
            let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).unwrap();
            let mask = libc::IN_OPEN | libc::IN_ACCESS;
            // SAFETY: `path` owns its NUL-terminated string for the duration of the call.
            let added = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) };
            assert!(added >= 0, "{}", std::io::Error::last_os_error());
        }
        Self(watch)
    }

    /// `taken` drains the queue and returns the number of events it held.
    fn taken(&mut self) -> usize {
        use std::io::Read;
        const HEADER: usize = 16;
        let (mut events, mut buffer) = (0, [0_u8; 4096]);
        loop {
            let read = match self.0.read(&mut buffer) {
                Ok(0) => return events,
                Ok(read) => read,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return events,
                Err(error) => panic!("{error}"),
            };
            let mut at = 0;
            while at < read {
                let name = buffer[at + HEADER - 4..at + HEADER].try_into().unwrap();
                at += HEADER + u32::from_ne_bytes(name) as usize;
                events += 1;
            }
        }
    }
}

/// When every session accepts, `drawn_behind_zero` calls `draw` once, executes zero state-directory record steps, and preserves the directory entries and store identity.
#[test]
fn a_draw_that_every_session_accepts_is_made_once_and_reaches_no_file_of_the_state_directory() {
    for marked in [false, true] {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let (_lock, _) = stored(&scratch);
        if marked {
            state::publish(dir, RETIRING, b"an earlier retirement\n").unwrap();
        }
        let standing = || {
            let names = std::fs::read_dir(dir).unwrap();
            let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            (names, identity_of(&dir.join("soak-store")))
        };
        let before = standing();
        let mut calls = 0;
        let draw = || {
            calls += 1;
            VecDeque::from([Ok::<_, Refused>(()), Ok(())])
        };
        let mut opens = Opens::of(&[dir, &dir.join("soak-store")]);
        let (drawn, reached) = scripted(Vec::new(), Box::new(|_| {}), || {
            drawn_behind_zero(dir, draw)
        });
        let opened = opens.taken();
        assert_eq!(drawn.map(|drawn| drawn.len()), Ok(2));
        assert_eq!((calls, reached, opened), (1, Vec::new(), 0), "{marked}");
        let (read, steps) = scripted(Vec::new(), Box::new(|_| {}), || match marked {
            true => state::read(dir, RETIRING).is_ok_and(|marker| marker.is_some()),
            false => admit_store(dir).is_ok(),
        });
        assert!(read && steps.is_empty(), "{marked}");
        assert_ne!(opens.taken(), 0, "{marked}");
        assert_eq!(standing(), before, "{marked}");
    }
}

#[test]
fn the_soak_store_draws_rising_sessions_and_the_advance_passes_the_last_one_behind_a_zeroing() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = BuildScratch::new();
    let state = scratch.path();
    Record::sample().write(state);
    let locked = || freed(|| OwnerLock::acquire(state).map_err(|_| "the owner lock".to_owned()));
    let mut lock = locked().unwrap();
    assert_eq!(recover_store(state), Ok(()));
    let sessions = |lock: &mut OwnerLock, count: usize| -> Vec<u64> {
        authorities(lock, count)
            .into_iter()
            .map(|draw| {
                draw.unwrap()
                    .take(&lock.0)
                    .unwrap()
                    .authority
                    .session()
                    .get()
            })
            .collect()
    };
    let ahead = sessions(&mut lock, 6);
    assert!(ahead.windows(2).all(|pair| pair[0] < pair[1]), "{ahead:?}");
    let last = ahead[5];

    assert_eq!(keep_store(state), Ok(()));
    assert_eq!(store_absent(state), Ok(true));
    let fresh = drawn(&mut lock).unwrap();
    assert!(fresh <= last, "{fresh} {last}");
    assert_eq!(recover_store(state), Ok(()));
    let resumed = drawn(&mut lock).unwrap();
    assert!(resumed > last, "{resumed} {last}");

    assert_eq!(keep_store(state), Ok(()));
    assert_eq!(recover_store(state), Ok(()));
    let recovered = drawn(&mut lock).unwrap();
    assert!(recovered > resumed, "{recovered} {resumed}");

    let step = ahead[1] - ahead[0];
    let needed = usize::try_from((recovered - ahead[0]) / step).unwrap() + 2;
    let tries = usize::try_from(recovered).unwrap().saturating_add(2);
    assert!(needed <= tries, "{needed} {tries}");
    assert_eq!(remove_store(state), Ok(()));
    assert_eq!(store_absent(state), Ok(true));
    assert_eq!(settle_store(state, false), Ok(()));
    let short = advanced(|| drawn(&mut lock), || true, recovered, needed - 1);
    assert_eq!(short, Advance::Behind);
    assert_eq!(remove_store(state), Ok(()));
    let mut draws = 0;
    let counted = |lock: &mut OwnerLock, draws: &mut usize| {
        *draws += 1;
        drawn(lock)
    };
    let passed = advanced(|| counted(&mut lock, &mut draws), || true, recovered, tries);
    assert_eq!(passed, Advance::Passed);
    assert_eq!(draws, needed);
    let next = drawn(&mut lock).unwrap();
    assert!(next > recovered, "{next} {recovered}");
    drop(lock);

    let mut lock = locked().unwrap();
    let reopened = drawn(&mut lock).unwrap();
    assert!(reopened > next, "{reopened} {next}");
}

#[test]
fn a_fresh_bind_is_held_to_the_admitted_serial_controller_and_namespace() {
    let (held, _) = Record::sample().standing(Check::Current).unwrap();
    let whole = controller_of(&held, (held.nsid(), held.capacity()));
    let admitted = Device {
        serial: held.serial().to_owned(),
        namespace: whole.namespace().to_owned(),
        size: held.capacity(),
        step: Binding::Bind,
        bound: None,
        resolved: Some(whole),
        boot: super::binding::BOOT.to_owned(),
    };
    assert_eq!(as_admitted(&admitted, held.clone()), Ok(held.clone()));

    let why = "bind: the bound volume is not the admitted controller and namespace";
    let refusal =
        |wrote: &Recorded| Err((why.to_owned(), Standing::Misbound(Box::new(wrote.clone()))));
    let elsewhere = moved(&held, "0000:00:1e.0");
    assert_eq!(
        as_admitted(&admitted, elsewhere.clone()),
        refusal(&elsewhere)
    );
    let renumbered = (held.nsid() + 1, held.capacity());
    let resized = (held.nsid(), held.capacity() + 4096);
    for (nsid, capacity) in [renumbered, resized] {
        let other = Device {
            resolved: Some(controller_of(&held, (nsid, capacity))),
            ..admitted.clone()
        };
        assert_eq!(as_admitted(&other, held.clone()), refusal(&held));
    }
    let renamed = Device {
        serial: "vol0123456789abcdef1".to_owned(),
        ..admitted.clone()
    };
    assert_eq!(as_admitted(&renamed, held.clone()), refusal(&held));
    let unresolved = Device {
        resolved: None,
        ..admitted
    };
    assert_eq!(as_admitted(&unresolved, held.clone()), refusal(&held));
}

#[test]
fn a_release_behind_a_refused_bind_is_held_to_the_stale_record_for_a_reuse_alone() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    mappings.write(&state);
    let pair = mappings.pair();
    let _host = made_host(scratch.path(), pair.0, pair.1);
    let lock = freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));
    let lock = lock.unwrap();
    let (published, _) = mappings.standing(Check::Current).unwrap();
    let stale = moved(&published, "0000:00:1e.0");
    let serial = published.serial();

    assert_eq!(held_to(Binding::Reuse, Some(&stale), None), Some(&stale));
    assert_eq!(held_to(Binding::Reuse, None, None), None);
    for step in [Binding::Bind, Binding::RemoveThenBind, Binding::Refuse] {
        assert_eq!(held_to(step, Some(&stale), None), None, "{step:?}");
        let wrote = held_to(step, Some(&stale), Some(&published));
        assert_eq!(wrote, Some(&published), "{step:?}");
    }
    let admitted = |whole| admitted_volume(&lock, pair, serial, whole);
    let refusal = Err(Refused::new("mappings-volume"));
    assert_eq!(admitted(Some(&stale)), refusal);
    assert_eq!(
        admitted(held_to(Binding::Reuse, Some(&stale), None)),
        refusal
    );
    let behind_removal = held_to(Binding::RemoveThenBind, Some(&stale), None);
    assert_eq!(admitted(behind_removal), Ok(published.clone()));

    let source = include_str!("measure.rs");
    assert!(source.contains("let whole = held_to(device.step, device.bound.as_ref(), wrote);"));
    assert!(!source.contains("release(&device.serial, device.bound.as_ref()"));
}

fn refusal(reason: &str) -> Result<&'static Path, Refused> {
    Err(Refused {
        reason: Some(reason.to_owned()),
        ..Refused::new("device-directory")
    })
}

/// `admitted_device_dir` refuses the device directory if the parent grants group or other write permission, preserving the directory's prior existence and contents. For a mode-0700 parent, admission also requires the expected owner.
#[test]
fn a_device_directory_whose_parent_its_group_or_others_can_write_is_refused() {
    use super::device::admitted_device_dir;
    let scratch = super::commands_tests::private_scratch();
    use super::owner_tests::private as made;
    let upper = scratch.path().join("upper");
    made(&upper);
    let parent = upper.join("parent");
    made(&parent);
    let device = parent.join("device");
    let same = |path: &Path| match path.ends_with("device") && !device.exists() {
        true => Err(std::io::ErrorKind::NotFound.into()),
        false => Ok((7, 11, 1)),
    };
    let shared = format!("parent {}", parent.display());
    for present in [false, true] {
        if present {
            made(&device);
            std::fs::write(device.join("entry"), b"kept\n").unwrap();
        }
        for mode in [0o720, 0o702, 0o770, 0o707] {
            std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(mode)).unwrap();
            let admitted = admitted_device_dir(&device, own_uid(), &same);
            assert_eq!(admitted, refusal(&shared), "{mode:o} {present}");
            assert_eq!(device.exists(), present, "{mode:o}");
        }
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
        let admitted = admitted_device_dir(&device, own_uid(), &same);
        assert_eq!(admitted.map(Path::to_owned), Ok(device.clone()));
    }
    assert_eq!(std::fs::read(device.join("entry")).unwrap(), b"kept\n");
    std::fs::set_permissions(&upper, std::fs::Permissions::from_mode(0o702)).unwrap();
    let above = admitted_device_dir(&device, own_uid(), &same);
    assert_eq!(above, refusal(&format!("parent {}", upper.display())));
    std::fs::set_permissions(&upper, std::fs::Permissions::from_mode(0o700)).unwrap();
    if own_uid() != 0 {
        let other = admitted_device_dir(&device, own_uid() + 1, &same);
        assert_eq!(other, refusal(&shared), "a parent of another owner");
    }
}

/// `admitted_device_dir` requires matching readings, in the caller's view and in the view of process 1, of the mount namespace, the root directory, the parent, and the device directory or its absence. It returns a `device-directory` refusal if a pair differs or a host read fails with `PermissionDenied`.
#[test]
fn a_device_directory_seen_in_another_mount_view_or_in_none_is_refused() {
    use super::device::admitted_device_dir;
    type Reading = Result<Option<(u64, u64, u64)>, std::io::ErrorKind>;
    let scratch = super::commands_tests::private_scratch();
    let device = scratch.path().join("device");
    let host = Path::new("/proc/1/root").join(scratch.path().strip_prefix("/").unwrap());
    let paths = [
        PathBuf::from("/proc/thread-self/ns/mnt"),
        PathBuf::from("/proc/1/ns/mnt"),
        PathBuf::from("/proc/thread-self/root"),
        PathBuf::from("/proc/1/root"),
        scratch.path().to_owned(),
        host.clone(),
        device.clone(),
        host.join("device"),
    ];
    let reads = std::cell::RefCell::new(Vec::new());
    let views = |readings: [Reading; 8]| {
        let (reads, paths) = (&reads, paths.clone());
        move |path: &Path| {
            reads.borrow_mut().push(path.to_owned());
            let at = paths.iter().position(|named| named == path);
            let at = at.unwrap_or_else(|| panic!("an unexpected reading of {path:?}"));
            match readings[at] {
                Ok(Some(view)) => Ok(view),
                Ok(None) => Err(std::io::ErrorKind::NotFound.into()),
                Err(kind) => Err(kind.into()),
            }
        }
    };
    let denied = Err(std::io::ErrorKind::PermissionDenied);
    let (space, root) = (Ok(Some((3, 4, 20))), Ok(Some((5, 2, 21))));
    let (parent, mounted) = (Ok(Some((7, 11, 22))), Ok(Some((9, 1, 23))));
    let at = |pair: usize, caller: Reading, host: Reading| {
        let mut readings = [space, space, root, root, parent, parent, Ok(None), Ok(None)];
        (readings[2 * pair], readings[2 * pair + 1]) = (caller, host);
        readings
    };
    let differs = refusal("mount view");
    let host_denied = refusal("host view PermissionDenied");
    let rows: [([Reading; 8], Result<&Path, Refused>); 20] = [
        (at(3, Ok(None), Ok(None)), Ok(&device)),
        (at(3, mounted, mounted), Ok(&device)),
        (at(0, space, Ok(Some((3, 5, 20)))), differs.clone()),
        (at(0, space, denied), host_denied.clone()),
        (at(1, root, Ok(Some((6, 2, 21)))), differs.clone()),
        (at(1, root, Ok(Some((5, 2, 30)))), differs.clone()),
        (
            at(1, root, Err(std::io::ErrorKind::InvalidData)),
            refusal("host view InvalidData"),
        ),
        (at(1, root, denied), host_denied.clone()),
        (at(2, parent, Ok(Some((7, 12, 22)))), differs.clone()),
        (at(2, parent, Ok(Some((7, 11, 31)))), differs.clone()),
        (at(2, parent, Ok(Some((8, 11, 22)))), differs.clone()),
        (at(2, parent, denied), host_denied.clone()),
        (at(3, mounted, Ok(None)), differs.clone()),
        (at(3, Ok(None), mounted), differs.clone()),
        (at(3, mounted, Ok(Some((9, 2, 23)))), differs.clone()),
        (at(3, mounted, Ok(Some((9, 1, 32)))), differs),
        (at(3, Ok(None), denied), host_denied),
        (at(0, Ok(None), Ok(None)), refusal("view NotFound")),
        (at(1, Ok(None), Ok(None)), refusal("view NotFound")),
        (at(2, Ok(None), Ok(None)), refusal("view NotFound")),
    ];
    for (row, (readings, expected)) in rows.into_iter().enumerate() {
        let stands = expected.is_ok() && readings[6] != Ok(None);
        if stands {
            std::fs::create_dir(&device).unwrap();
        }
        let admitted = admitted_device_dir(&device, own_uid(), &views(readings));
        assert_eq!(admitted, expected, "row {row}");
        if stands {
            std::fs::remove_dir(&device).unwrap();
        }
    }
    let unlisted = admitted_device_dir(&device, own_uid(), &views(at(3, mounted, mounted)));
    assert_eq!(unlisted, refusal("view NotFound"), "no directory to list");
    reads.take();
    admitted_device_dir(&device, own_uid(), &views(at(3, Ok(None), Ok(None)))).unwrap();
    assert_eq!(reads.take(), paths);
    assert!(!device.exists());
}

#[test]
fn the_bound_rig_admits_its_fixed_device_directory_for_root_through_the_real_reader() {
    use super::device::{DEVICE_DIR, viewed};
    let scratch = Scratch::new();
    let target = scratch.path().join("target");
    std::fs::create_dir(&target).unwrap();
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert_eq!(viewed(&link).unwrap(), viewed(&target).unwrap());
    assert_ne!(viewed(&target).unwrap(), viewed(scratch.path()).unwrap());
    let missing = viewed(&scratch.path().join("missing")).unwrap_err();
    assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(DEVICE_DIR, "/var/lib/kestrike-cell");
    let source = include_str!("device.rs");
    let wired = "fn device_dir(&self) -> Result<&Path, Refused> {\n        admitted_device_dir(Path::new(DEVICE_DIR), 0, &viewed)\n    }";
    assert_eq!(source.matches(wired).count(), 1);
}

#[test]
fn the_real_reader_reads_one_mount_id_inside_a_mount_and_another_across_mounts() {
    use super::device::viewed;
    let scratch = Scratch::new();
    let inside = scratch.path().join("inside");
    std::fs::create_dir(&inside).unwrap();
    let (outer, inner) = (viewed(scratch.path()).unwrap(), viewed(&inside).unwrap());
    assert_eq!(outer.2, inner.2);
    assert_ne!((outer.0, outer.1), (inner.0, inner.1));
    let (root, proc) = (
        viewed(Path::new("/")).unwrap(),
        viewed(Path::new("/proc")).unwrap(),
    );
    assert_ne!(root.2, proc.2);
    let table = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
    let mut mounted = table.lines().filter_map(|line| {
        let mut fields = line.split(' ');
        let id = fields.next()?.parse::<u64>().ok()?;
        (fields.nth(3)? == "/proc").then_some(id)
    });
    assert_eq!(mounted.next_back(), Some(proc.2), "the mount id of /proc");
}

#[repr(C)]
struct MarkedStatx {
    aligned: [libc::statx; 0],
    bytes: [u8; size_of::<libc::statx>()],
}

#[inline(never)]
fn stained() {
    std::hint::black_box([u64::MAX; 1024]);
}

/// For the calling thread's lifetime, the filter answers `statx` with `SECCOMP_RET_ERRNO` (errno 0) and allows every other system call.
fn answer_statx_with_no_record() {
    let statement = |code: u32, jt: u8, k: u32| libc::sock_filter {
        code: code as u16,
        jt,
        jf: 0,
        k,
    };
    // The system call's number is the first word of `seccomp_data`.
    let filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
        statement(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            1,
            libc::SYS_statx as u32,
        ),
        statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ERRNO),
    ];
    crate::seccomp::install(&filter, 0);
}

/// When `statx` returns 0 and leaves the record unchanged, `identified` and `viewed` return `InvalidData` even though `fdinfo` still reports the mount ID that `identified` read before filtering.
#[test]
fn a_statx_answer_that_writes_no_record_reads_invalid_data_through_the_real_reader() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::device_tests::",
        "a_statx_answer_that_writes_no_record_reads_invalid_data_through_the_real_reader",
    );
    assert_eq!(super::tools::children_awaited(), Ok(()));
    crate::exact_child::run(
        id,
        std::time::Duration::from_secs(60),
        a_filtered_statx_is_refused,
    );
}

fn a_filtered_statx_is_refused() {
    use super::device::{identified, mount_id, viewed};
    use std::io::ErrorKind;
    use std::os::unix::io::AsRawFd;
    type View = std::io::Result<(u64, u64, u64)>;
    let scratch = Scratch::new();
    let dir = std::fs::File::open(scratch.path()).unwrap();
    let real = identified(&dir).unwrap();
    assert_eq!(viewed(scratch.path()).unwrap(), real, "premise: one view");
    assert_eq!(mount_id(&dir).unwrap(), real.2, "premise: one mount ID");
    let alone: fn(&std::fs::File) -> std::io::Result<u64> = std::hint::black_box(mount_id);
    let direct: fn(&std::fs::File) -> View = std::hint::black_box(identified);
    let through: fn(&Path) -> View = std::hint::black_box(viewed);
    let (answer, read, table) = std::thread::scope(|scope| {
        let filtered = scope.spawn(|| {
            answer_statx_with_no_record();
            let mut marked = MarkedStatx {
                aligned: [],
                bytes: [0xa5; size_of::<libc::statx>()],
            };
            let (fd, flags) = (dir.as_raw_fd(), libc::AT_EMPTY_PATH);
            let record = (&raw mut marked).cast::<libc::statx>();
            // SAFETY: the path is a NUL-terminated empty string, `dir` keeps its descriptor open across the call, and `marked` is writable storage with the size and alignment of one `statx` record.
            let answer =
                unsafe { libc::statx(fd, c"".as_ptr(), flags, libc::STATX_MNT_ID, record) };
            let untouched = marked.bytes == [0xa5; size_of::<libc::statx>()];
            stained();
            let alone = alone(&dir).map_err(|error| error.kind());
            stained();
            let direct = direct(&dir).map_err(|error| error.kind());
            stained();
            let through = through(scratch.path()).map_err(|error| error.kind());
            let table = std::fs::read_to_string(format!("/proc/thread-self/fdinfo/{fd}"));
            (
                (answer, untouched),
                (alone, direct, through),
                table.unwrap(),
            )
        });
        filtered.join().expect("the filtered thread returns")
    });
    assert_eq!(
        answer,
        (0, true),
        "premise: the filter answers `statx` with 0 and nothing is written"
    );
    let listed = format!("mnt_id:\t{}\n", real.2);
    assert_eq!(table.matches(&listed).count(), 1, "premise: {table}");
    let (alone, direct, through) = read;
    assert_eq!(alone, Err(ErrorKind::InvalidData));
    assert_eq!(direct, Err(ErrorKind::InvalidData));
    assert_eq!(through, Err(ErrorKind::InvalidData));
}

#[test]
fn a_not_found_behind_a_successful_open_reads_invalid_data_and_an_absent_path_reads_not_found() {
    use super::device::viewed_by;
    use std::io::ErrorKind;
    let scratch = Scratch::new();
    let failing = |kind: ErrorKind| move |_: &std::fs::File| Err(kind.into());
    let lost = viewed_by(scratch.path(), &failing(ErrorKind::NotFound)).unwrap_err();
    assert_eq!(lost.kind(), ErrorKind::InvalidData);
    let denied = viewed_by(scratch.path(), &failing(ErrorKind::PermissionDenied)).unwrap_err();
    assert_eq!(denied.kind(), ErrorKind::PermissionDenied);
    let unread = |_: &std::fs::File| -> std::io::Result<(u64, u64, u64)> {
        panic!("an absent path gives no descriptor to read")
    };
    let missing = viewed_by(&scratch.path().join("missing"), &unread).unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    assert_eq!(
        viewed_by(scratch.path(), &|_| Ok((1, 2, 3))).unwrap(),
        (1, 2, 3)
    );
}

#[test]
fn a_link_at_the_device_directory_s_name_and_a_directory_inside_it_are_refused() {
    use super::device::{admitted_device_dir, viewed};
    let scratch = super::commands_tests::private_scratch();
    use super::owner_tests::private as made;
    let target = scratch.path().join("target");
    made(&target);
    let same = |_: &Path| Ok((7, 11, 1));
    let fed = scratch.path().join("fed");
    std::os::unix::fs::symlink(&target, &fed).unwrap();
    let admitted = admitted_device_dir(&fed, own_uid(), &same);
    assert_eq!(admitted, refusal("view InvalidData"), "fed views");
    let slashed = PathBuf::from(format!("{}/", fed.display()));
    let spelled = admitted_device_dir(&slashed, own_uid(), &same);
    assert_eq!(spelled, refusal("parent"), "a trailing separator");
    let direct = admitted_device_dir(&target, own_uid(), &same);
    assert_eq!(direct.map(Path::to_owned), Ok(target.clone()));
    let rows = [
        ("dangling", scratch.path().join("missing"), "view NotFound"),
        ("linked", target.clone(), "view InvalidData"),
    ];
    for (name, to, reason) in rows {
        let link = scratch.path().join(name);
        std::os::unix::fs::symlink(&to, &link).unwrap();
        let admitted = admitted_device_dir(&link, own_uid(), &viewed);
        assert_eq!(admitted, refusal(reason), "{name}");
        assert_eq!(std::fs::read_link(&link).unwrap(), to, "{name}");
    }

    let device = scratch.path().join("device");
    made(&device);
    std::fs::write(device.join("entry"), b"kept\n").unwrap();
    let admitted = admitted_device_dir(&device, own_uid(), &same);
    assert_eq!(admitted.map(Path::to_owned), Ok(device.clone()));
    std::os::unix::fs::symlink(&target, device.join("linked")).unwrap();
    let holding = admitted_device_dir(&device, own_uid(), &same);
    assert_eq!(holding.map(Path::to_owned), Ok(device.clone()), "a link");
    made(&device.join("inner"));
    let held = admitted_device_dir(&device, own_uid(), &same);
    assert_eq!(held, refusal("entry directory"));
    assert!(device.join("inner").is_dir());
    std::fs::remove_dir(device.join("inner")).unwrap();
    if own_uid() != 0 {
        std::fs::set_permissions(&device, std::fs::Permissions::from_mode(0o300)).unwrap();
        let unlisted = admitted_device_dir(&device, own_uid(), &same);
        assert_eq!(unlisted, refusal("view PermissionDenied"));
        std::fs::set_permissions(&device, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let admitted = admitted_device_dir(&device, own_uid(), &same);
    assert_eq!(admitted.map(Path::to_owned), Ok(device.clone()));
    assert_eq!(std::fs::read(device.join("entry")).unwrap(), b"kept\n");
}

#[test]
fn a_device_directory_with_no_absolute_parent_or_no_name_is_refused_ahead_of_any_reading() {
    use super::device::admitted_device_dir;
    let unread = |path: &Path| -> std::io::Result<(u64, u64, u64)> {
        panic!("an unexpected reading of {path:?}")
    };
    let spellings = [
        "relative/device",
        "device",
        "/",
        "/parent/..",
        "/parent/device/",
        "/parent/device/.",
        "/parent//device",
    ];
    for dir in spellings {
        let admitted = admitted_device_dir(Path::new(dir), own_uid(), &unread);
        assert_eq!(admitted, refusal("parent"), "{dir}");
    }
}

#[test]
fn each_rig_closes_the_volume_in_the_arm_that_latches_a_read_step_failure_ahead_of_its_poll() {
    let latch = "Some(format!(\"{failure:?}\"));\n            let _ = volume.close();\n        }\n";
    let rigs = [
        (
            include_str!("device.rs"),
            "        let _ = volume.poll_storage(0, out);\n",
        ),
        (
            include_str!("sim.rs"),
            "        step(\n            volume,\n",
        ),
    ];
    for (source, poll) in rigs {
        let arm = format!("{latch}{poll}");
        assert_eq!(source.matches(&arm).count(), 1, "{poll}");
        assert_eq!(source.matches("volume.close()").count(), 1, "{poll}");
    }
}

/// A rig attaches under the pair its sessions were drawn under: `Bound::over` and `tenure` take the fixture pair that
/// `device::authorities` draws under, and `Spdk::start` passes the rig's `pair` field to `binding::attach`. Each of
/// those three bodies names `pair` once, so a further spelling there fails the case. Across the non-test sources of
/// `cell/`, the case requires exactly two rig constructors, one in `device.rs` and one in `commands.rs`, and an empty
/// pair-write list from `rig_spellings` for each source, since a third constructor or a write can hand `attach` another
/// pair.
#[test]
fn the_measure_rig_and_the_fixture_owner_s_rig_attach_under_the_fixture_pair() {
    fn body<'s>(source: &'s str, from: &str, end: &str) -> Vec<&'s str> {
        let text = &source[source.find(from).unwrap()..];
        crate::oracle::guard_tests::tokens(&text[..text.find(end).unwrap()])
    }
    let own = crate::storage::gate_fixture::own();
    assert_eq!(own.exhid.bytes(), [1; 16]);
    assert_eq!(own.key.encode(), (1 << 32) | 1);
    let device = include_str!("device.rs");
    let commands = include_str!("commands.rs");
    let over = body(
        device,
        "\n    fn over<C: FnMut() -> Option<u64>>(",
        "\n    }\n",
    );
    let tenure = body(commands, "\nfn tenure(", "\n}\n");
    let header =
        "\n    fn start(&mut self, pair: Pair) -> Result<Capped<SpdkDisk<'l>>, Refused> {\n";
    assert_eq!(device.matches(header).count(), 1);
    let opened = device.find(header).unwrap() + header.len() - 1;
    let start = body(&device[opened..], "\n", "\n    }\n");
    let forward = "self.start_by(pair,ArenaRegistration::register,attach)";
    assert_eq!(start.concat(), forward, "{start:?}");
    let started = body(device, "\n    pub(super) fn start_by(", "\n    }\n");
    let admitted = body(device, "\n    pub(super) fn admitted(", "\n    }\n").concat();
    let tried = body(device, "\n    fn try_attach<'s>(", "\n    }\n").concat();
    let driven = body(device, "\n    fn driver(&mut self)", "\n    }\n").concat();
    for (rig, indent) in [(device, "        "), (commands, "    ")] {
        let opened = format!("\n{indent}let mut rig = Spdk {{\n");
        let literal = &rig[rig.find(&opened).unwrap()..];
        let literal = body(literal, "\n", &format!("\n{indent}}};\n")).concat();
        assert_eq!(literal.matches(",pair:").count(), 1, "{literal}");
        let field = ",pair:crate::storage::gate_fixture::own(),";
        assert_eq!(literal.matches(field).count(), 1, "{literal}");
    }
    let attach = "letattached=bind(&self.host,self.lock,&mutregistration,requested(self.depth),pair,limits,);";
    assert_eq!(started.concat().matches(attach).count(), 1, "{started:?}");
    assert!(!started.contains(&"gate_fixture"), "{started:?}");
    for body in [&start, &started] {
        assert_eq!(body.concat().matches("self.pair").count(), 0, "{body:?}");
    }
    let compared = "letpair=self.pair;ifsuper::binding::authority_pair(authority)!=Some(pair){\
                    returnErr(Refused::new(\"\"));}Ok(pair)";
    assert_eq!(admitted.matches(compared).count(), 1, "{admitted}");
    assert_eq!(admitted.matches("pair").count(), 5, "{admitted}");
    let handed = "letpair=self.admitted(&authority)?;letdisk=self.start(pair)?;";
    assert_eq!(tried.matches(handed).count(), 1, "{tried}");
    assert_eq!(tried.matches("pair").count(), 2, "{tried}");
    assert!(driven.ends_with("{self.start(self.pair)"), "{driven}");
    let starts = crate::oracle::guard_tests::tokens(device).concat();
    assert_eq!(starts.matches(".start(").count(), 2, "{starts}");
    assert_eq!(starts.matches(".start_by(").count(), 1, "{starts}");
    assert_eq!(starts.matches(".admitted(").count(), 1, "{starts}");
    for named in [&over, &tenure, &start] {
        let pairs = named.iter().filter(|token| **token == "pair").count();
        assert_eq!(pairs, 1, "{named:?}");
    }
    let drawn = body(device, "\npub(crate) fn authorities(", "\n}\n").concat();
    let draw = "letpair=crate::storage::gate_fixture::own();\
                catch_unwind(AssertUnwindSafe(||super::binding::draw(&mutlock.0,pair)))";
    assert_eq!(drawn.matches(draw).count(), 1, "{drawn}");
    assert_eq!(drawn.matches("pair").count(), 2, "{drawn}");
    let source_module = |path: &str| {
        let mut parts = path.rsplit('/');
        let name = parts.next().unwrap_or_default();
        !(name.ends_with("_tests.rs") || parts.any(|dir| dir.ends_with("_tests")))
    };
    assert!(source_module("soak_tests_plan.rs"));
    assert!(!source_module("device_tests.rs") && !source_module("owner_tests/fixture.rs"));
    let cell =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    tree.retain(|(path, _)| source_module(path));
    assert!(tree.iter().any(|(path, _)| path == "device.rs"));
    for (path, source) in &tree {
        let (literals, writes) = rig_spellings(source);
        assert!(writes.is_empty(), "{path}: {writes:?}");
        let rig = path == "device.rs" || path == "commands.rs";
        assert_eq!(literals, usize::from(rig), "{path}");
    }
}

#[test]
fn a_rig_whose_pair_differs_from_its_authority_s_is_refused_with_no_driver_made_and_one_whose_pair_equals_it_reaches_the_registration()
 {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let (mut lock, _) = stored(&scratch);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let storage = plan.shape.storage(false).unwrap();
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let foreign = crate::storage::gate_fixture::foreign();
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    let pair_of = |exhid: Pair, key: Pair| Pair {
        exhid: exhid.exhid,
        key: key.key,
    };
    let rows = [
        (foreign, None, own),
        (own, None, own),
        (own, Some(foreign), foreign),
        (foreign, Some(foreign), foreign),
        (pair_of(foreign, own), None, own),
        (pair_of(own, foreign), None, own),
    ];
    for (pair, minted, carried) in rows {
        let authorities = authorities(&mut lock, 1);
        let mut rig = Spdk {
            lock: &lock,
            host: Host::system(),
            env: &env,
            arena: &arena,
            registration: None,
            authorities,
            pair,
            records: None,
            failed: None,
            serial: String::new(),
            run: super::sim::RUN.to_owned(),
            cycle: super::sim::CYCLE,
            bytes: plan.shape.bytes,
            depth: plan.shape.values().table_depth,
            unstopped: false,
            io: None,
            started: Vec::new(),
        };
        let authority = match minted {
            Some(under) => {
                let session = crate::storage::recovery::session_at(3, 0);
                ServingAuthority::fixture_pair_under(limits().unwrap(), session, under)
            }
            None => rig.authority().unwrap(),
        };
        let carried = if head { carried } else { own };
        assert_eq!(super::binding::authority_pair(&authority), Some(carried));
        let expected = if carried == pair {
            "registration"
        } else {
            "pair"
        };
        let refused = rig.try_attach(&storage, authority).err();
        let refused = refused.map(|refused| refused.code);
        assert_eq!(refused.as_deref(), Some(expected), "{pair:?} {minted:?}");
        let driverless = rig.registration.is_none() && rig.io.is_none() && !rig.unstopped;
        assert!(
            driverless && rig.started.is_empty(),
            "a driver stands behind {expected}, the only place of a Register or an Acquire"
        );
    }
}

#[test]
fn the_binding_receives_the_pair_the_admission_accepted_when_the_rig_s_field_changes_behind_it() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let (mut lock, _) = stored(&scratch);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let foreign = crate::storage::gate_fixture::foreign();
    let authorities = authorities(&mut lock, 1);
    let mut rig = Spdk {
        lock: &lock,
        host: Host::system(),
        env: &env,
        arena: &arena,
        registration: None,
        authorities,
        pair: own,
        records: None,
        failed: None,
        serial: String::new(),
        run: super::sim::RUN.to_owned(),
        cycle: super::sim::CYCLE,
        bytes: plan.shape.bytes,
        depth: plan.shape.values().table_depth,
        unstopped: false,
        io: None,
        started: Vec::new(),
    };
    let authority = rig.authority().unwrap();
    let accepted = rig.admitted(&authority);
    assert_eq!(accepted, Ok(own));
    rig.pair = foreign;
    assert_eq!(rig.admitted(&authority), Err(Refused::new("pair")));
    let handed = Cell::new(None);
    let refused = rig.start_by(
        accepted.unwrap(),
        |env, arena, _| Ok(crate::native::registration_tests::registered(env, arena)),
        |_, _, _, _, pair, _| {
            handed.set(Some(pair));
            Err(crate::storage::SpdkAttachError::Config)
        },
    );
    assert_eq!(
        handed.get(),
        Some(own),
        "the binding's pair, against the pair the admission accepted"
    );
    let refused = refused.err().map(|refused| refused.code);
    assert_eq!(refused.as_deref(), Some("Config"));
    assert!(rig.registration.is_none() && !rig.unstopped);
}

/// `guard_tests::tokens` drops comments and string literals before `rig_spellings` matches tokens. In a source that
/// names the token `Spdk`, `rig_spellings` counts qualified and unqualified `Spdk {` expressions and `Self {`
/// expressions inside `impl` blocks of `Spdk`. `rig_spellings` reads an `impl` header's implementing type as the path
/// that starts after the header's last `for` (or at the header's start otherwise) and ends at the first `<` or
/// `where`, or at the end of the header. A path that ends in `Spdk` marks a block of `Spdk`, except that a `(` in the
/// path marks a function type or a signature such as `impl Fn(..) -> Spdk`. A `(` in the trait's arguments or in a
/// `where` clause lies outside the path. `->`, `impl`, `for` and `struct` ahead of the name mark a type, and `let`
/// ahead of it, fields that end in `..`, or a closing brace before `=`, `=>`, `|`, `if` or `in` mark a pattern.
/// `rig_spellings` reports the target's tokens for each write to `.pair` or a field nested in it: an assignment `=`, a
/// `&mut` borrow with any `(` or `*` tokens between `&mut` and the target, a tuple, array, tuple-struct or braced
/// struct target of an assignment, a `.clone_from(` call, and a rig pattern that binds `pair` beside `mut` or against a
/// `&mut` value. A `]` whose `[` follows a name, `)` or `]` closes an index and ends the search for an enclosing
/// assignment target, since an index reads its contents. `rig_spellings` treats a `}` whose `{` follows a name as a
/// struct's closing brace, and any other `}` closes a block and ends the search. `rig_spellings` judges spellings
/// alone. A source without the token `Spdk` yields `(0, [])`.
fn rig_spellings(source: &str) -> (usize, Vec<String>) {
    let tokens = crate::oracle::guard_tests::tokens(source);
    if !tokens.contains(&"Spdk") {
        return (0, Vec::new());
    }
    let at = |i: usize| tokens.get(i).copied().unwrap_or("");
    let before = |i: usize| i.checked_sub(1).map_or("", at);
    let keyword = |token: &str| {
        matches!(
            token,
            "as" | "box"
                | "break"
                | "dyn"
                | "else"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "match"
                | "move"
                | "mut"
                | "ref"
                | "return"
                | "unsafe"
                | "where"
                | "while"
        )
    };
    let named = |token: &str| {
        !token.is_empty()
            && !keyword(token)
            && token.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
    };
    let close = |open: usize| {
        let mut depth = 0_usize;
        (open..tokens.len()).find(|&j| {
            match at(j) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                _ => return false,
            }
            depth == 0
        })
    };
    let open = |shut: usize| {
        let mut depth = 0_usize;
        (0..=shut).rev().find(|&j| {
            match at(j) {
                ")" | "]" | "}" => depth += 1,
                "(" | "[" | "{" => depth = depth.saturating_sub(1),
                _ => return false,
            }
            depth == 0
        })
    };
    let based = |opened: usize| named(before(opened)) || matches!(before(opened), ")" | "]");
    let mut impls = Vec::new();
    for i in (0..tokens.len()).filter(|&i| at(i) == "impl") {
        let mut k = i + 1;
        if at(k) == "<" {
            let mut depth = 0_usize;
            while k < tokens.len() {
                depth = match at(k) {
                    "<" => depth + 1,
                    ">" => depth.saturating_sub(1),
                    _ => depth,
                };
                k += 1;
                if depth == 0 {
                    break;
                }
            }
        }
        let Some(brace) = (k..tokens.len()).find(|&j| matches!(at(j), "{" | ";")) else {
            continue;
        };
        let header = &tokens[k..brace];
        let from = header.iter().rposition(|token| *token == "for");
        let target = &header[from.map_or(0, |at| at + 1)..];
        let ends = target
            .iter()
            .position(|token| matches!(*token, "<" | "where"));
        let path = &target[..ends.unwrap_or(target.len())];
        let typed = at(brace) == "{" && !path.contains(&"(");
        if let (true, Some(&"Spdk"), Some(end)) = (typed, path.last(), close(brace)) {
            impls.push(brace..end);
        }
    }
    let mut literals = 0;
    let mut writes = Vec::new();
    for i in 0..tokens.len() {
        let inside = impls.iter().any(|block| block.contains(&i));
        let rig = at(i) == "Spdk" || (at(i) == "Self" && inside);
        let Some(shut) = (rig && at(i + 1) == "{").then(|| close(i + 1)).flatten() else {
            continue;
        };
        let mut head = i;
        while before(head) == "::" && named(at(head.saturating_sub(2))) {
            head -= 2;
        }
        let arrow = before(head) == ">" && at(head.saturating_sub(2)) == "-";
        if arrow || matches!(before(head), "impl" | "for" | "struct") {
            continue;
        }
        let rest = at(shut - 1) == "." && at(shut - 2) == ".";
        let (next, then) = (at(shut + 1), at(shut + 2));
        let bound = next == "=" && then != "=";
        if !(before(head) == "let" || rest || bound || matches!(next, "|" | "if" | "in")) {
            literals += 1;
            continue;
        }
        let mut fields = vec![Vec::new()];
        let mut depth = 0_usize;
        for &token in &tokens[i + 2..shut] {
            match token {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                "," if depth == 0 => {
                    fields.push(Vec::new());
                    continue;
                }
                _ => {}
            }
            fields.last_mut().unwrap().push(token);
        }
        let binds = |field: &Vec<&str>| {
            let name = field.iter().find(|token| !matches!(**token, "ref" | "mut"));
            name == Some(&"pair")
        };
        let Some(field) = fields.iter().find(|field| binds(field)) else {
            continue;
        };
        let mut against = (at(shut + 2), at(shut + 3));
        if !(bound && then != ">") {
            against = ("", "");
            let mut depth = 0_usize;
            let mut j = head;
            while j > 0 {
                j -= 1;
                match at(j) {
                    ")" | "]" | "}" => depth += 1,
                    "(" | "[" | "{" if depth > 0 => depth -= 1,
                    "{" => {
                        let mut m = j;
                        while m > 0 && !matches!(at(m - 1), ";" | "{" | "}" | "match") {
                            m -= 1;
                        }
                        if before(m) == "match" {
                            against = (at(m), at(m + 1));
                        }
                        break;
                    }
                    "(" | "[" => break,
                    _ => {}
                }
            }
        }
        if field.contains(&"mut") || against == ("&", "mut") {
            writes.push(format!("{}{{pair}}", at(i)));
        }
    }
    for i in 0..tokens.len() {
        if !(at(i) == "." && at(i + 1) == "pair" && at(i + 2) != "(") {
            continue;
        }
        let mut end = i + 2;
        while at(end) == "." && named(at(end + 1)) && at(end + 2) != "(" {
            end += 2;
        }
        let mut place = i;
        loop {
            let token = before(place);
            if matches!(token, ")" | "]") {
                let Some(opened) = open(place - 1) else {
                    break;
                };
                place = opened;
            } else if named(token) {
                place -= 1;
            } else {
                break;
            }
            if matches!(before(place), "." | "::") {
                place -= 1;
                continue;
            }
            if !(matches!(at(place), "(" | "[") && based(place)) {
                break;
            }
        }
        let mut lead = place;
        while matches!(before(lead), "(" | "*") {
            lead -= 1;
        }
        let borrowed = before(lead) == "mut" && at(lead.saturating_sub(2)) == "&";
        let assigned = at(end) == "=" && !matches!(at(end + 1), "=" | ">");
        let cloned = at(end) == "." && at(end + 1) == "clone_from" && at(end + 2) == "(";
        let mut depth = 0_usize;
        let mut tupled = false;
        for j in end..tokens.len() {
            match at(j) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" if depth > 0 => depth -= 1,
                "]" if open(j).is_some_and(based) => break,
                "}" if !open(j).is_some_and(|opened| named(before(opened))) => break,
                ")" | "]" | "}" => {
                    if at(j + 1) == "=" && !matches!(at(j + 2), "=" | ">") {
                        tupled = true;
                        break;
                    }
                    if !matches!(at(j + 1), ")" | "]" | "}" | ",") {
                        break;
                    }
                }
                ";" => break,
                _ => {}
            }
        }
        if assigned || borrowed || cloned || tupled {
            writes.push(tokens[place..end].concat());
        }
    }
    (literals, writes)
}

/// The fixture-pair guard relies on `rig_spellings` to count constructors and list pair-write targets, so each row
/// pins one spelling to its count and list.
#[test]
fn the_rig_spellings_count_constructors_and_list_pair_writes_in_a_source_that_names_the_rig() {
    let named = "use super::device::Spdk;";
    let found: [(&str, usize, &[&str]); 30] = [
        ("rig.pair = other;", 0, &["rig.pair"]),
        ("rig.pair.key = key;", 0, &["rig.pair.key"]),
        ("self.pair.exhid = exhid;", 0, &["self.pair.exhid"]),
        ("rigs[i].pair = other;", 0, &["rigs[i].pair"]),
        (
            "rig.pair = a; rig.pair.key = b;",
            0,
            &["rig.pair", "rig.pair.key"],
        ),
        (
            "std::mem::swap(&mut rig.pair, &mut pair);",
            0,
            &["rig.pair"],
        ),
        ("let key = &mut (rig.pair.key);", 0, &["rig.pair.key"]),
        ("let slot = &mut rigs[0].pair;", 0, &["rigs[0].pair"]),
        ("let held = &mut (*rig).pair;", 0, &["(*rig).pair"]),
        ("(rig.pair, rig.depth) = (foreign(), 1);", 0, &["rig.pair"]),
        ("[rig.pair, spare] = pairs;", 0, &["rig.pair"]),
        ("Held(rig.pair) = held;", 0, &["rig.pair"]),
        (
            "Pair { exhid: rig.pair.exhid, key: rig.pair.key } = next;",
            0,
            &["rig.pair.exhid", "rig.pair.key"],
        ),
        (
            "Pair { key: rig.pair.key, .. } = next;",
            0,
            &["rig.pair.key"],
        ),
        ("Held { value: rig.pair } = held;", 0, &["rig.pair"]),
        (
            "Spdk { pair: rig.pair, .. } = replacement;",
            0,
            &["rig.pair"],
        ),
        (
            "(Pair { key: rig.pair.key, .. }, depth) = next;",
            0,
            &["rig.pair.key"],
        ),
        (
            "Held { value: (rig.pair, rig.depth) } = held;",
            0,
            &["rig.pair"],
        ),
        ("rig.pair.clone_from(&other);", 0, &["rig.pair"]),
        ("let Spdk { pair, .. } = &mut rig;", 0, &["Spdk{pair}"]),
        (
            "let device::Spdk { ref mut pair, .. } = rig;",
            0,
            &["Spdk{pair}"],
        ),
        (
            "match &mut rig { Spdk { pair, .. } => *pair = own() }",
            0,
            &["Spdk{pair}"],
        ),
        ("hand(Spdk { lock, pair });", 1, &[]),
        ("let rig = device::Spdk { pair: own() };", 1, &[]),
        (
            "let spare = match kind { Kind::Paired => Spdk { pair: other }, _ => todo!() };",
            1,
            &[],
        ),
        ("let rig = Spdk { pair: foreign(), ..rig };", 1, &[]),
        (
            "impl Spdk { fn new() -> Self { Self { pair: own() } } }",
            1,
            &[],
        ),
        (
            "impl<'a> Rig<'a> for Spdk<'a> { fn of() -> Self { Self { pair } } }",
            1,
            &[],
        ),
        (
            "impl<'a, 'l> From<(Spdk<'a, 'l>, Pair)> for Spdk<'a, 'l> { fn from((rig, pair): (Spdk<'a, 'l>, Pair)) -> \
             Self { Self { pair, ..rig } } }",
            1,
            &[],
        ),
        (
            "impl<F> Rig<F> for Spdk where F: Fn(u8) -> Pair { fn of() -> Self { Self { pair } } }",
            1,
            &[],
        ),
    ];
    for (source, literals, writes) in found {
        let source = format!("{named} {source}");
        let (counted, listed) = rig_spellings(&source);
        assert_eq!(counted, literals, "{source}");
        assert_eq!(listed, writes, "{source}");
    }
    let passed = [
        "assert!(rig.pair == own());",
        "assert!(rig.pair != own());",
        "attach(self.pair, limits);",
        "control.state_single_reach(reach.pair, reach.reach);",
        "let found = match held { Some(found) if found == rig.pair => true, _ => false };",
        "let (pair, depth) = (rig.pair, rig.depth);",
        "seen[usize::from(rig.pair == expected)] = true;",
        "counts[slot(rig.pair)] = 1;",
        "if ready { rig.pair } else { own() };",
        "let held = Held { value: rig.pair };",
        "match rig.pair { found => found } == own();",
        "(held, depth) = (Held { value: rig.pair }, 1);",
        "let raw: [u8; { sizes.pair }] = [0; 2];",
        "counts[match kind { _ => slot(rig.pair) }] = 1;",
        "counts.pair += 1;",
        "let key = rig.pair.key.encode();",
        "let pairs = record.pair();",
        "// rig.pair = other; let rig = Spdk { pair };",
        "let text = \"rig.pair = other; Spdk { pair }\";",
        "let Spdk { pair, .. } = rig;",
        "let Spdk { lock, .. } = &mut rig;",
        "let found = match rig { Spdk { pair, .. } => pair };",
        "assert!(matches!(&rig, Spdk { unstopped: false, .. }));",
        "let (Spdk { pair, .. }, depth) = held;",
        "fn rig() -> Spdk { todo!() }",
        "impl Rig for Spdk { }",
        "pub(crate) struct Spdk { pair: Pair }",
        "impl Sessions { fn new() -> Self { Self { lock } } }",
        "impl Sessions { fn rig(self, make: impl Fn(Self) -> Spdk) -> Spdk { make(Self { lock: self.lock }) } }",
    ];
    for source in passed {
        let source = format!("{named} {source}");
        assert_eq!(rig_spellings(&source), (0, Vec::new()), "{source}");
    }
    let reach = "reach.pair = next;";
    assert_eq!(rig_spellings(reach), (0, Vec::new()));
    let listed = vec!["reach.pair".to_owned()];
    assert_eq!(rig_spellings(&format!("{named} {reach}")), (0, listed));
}

/// Each source module of `mod.rs` is `pub(super)` and each test module private, and each item a sibling owner names
/// stands `pub(crate)` once: the rig and every field of it, `Shape` and its four sizing methods, the command entry
/// points with `Var`, `Owner` and `Kind`, and the `measure` and `ops` items a sibling's steps call.
#[test]
fn the_cell_opens_each_source_module_and_each_item_a_sibling_owner_reads() {
    let modules = include_str!("mod.rs");
    let mut sources = 0;
    for line in modules.lines().filter(|line| line.contains("mod ")) {
        let name = line.rsplit(' ').next().unwrap().trim_end_matches(';');
        if name.ends_with("_tests") {
            assert_eq!(line, format!("mod {name};"), "{line}");
        } else {
            assert_eq!(line, format!("pub(super) mod {name};"), "{line}");
            sources += 1;
        }
    }
    assert!(sources > 0, "{modules}");
    let device = include_str!("device.rs");
    let rig = &device[device.find("\npub(crate) struct Spdk<'a, 'l> {\n").unwrap()..];
    let rig = &rig[..rig.find("\n}\n").unwrap()];
    let fields = rig
        .lines()
        .skip(2)
        .filter(|line| !line.trim_start().starts_with("///"));
    let mut named = 0;
    for field in fields {
        assert!(field.starts_with("    pub(crate) "), "{field}");
        named += 1;
    }
    assert!(named > 0, "{rig}");
    let opened = [
        (include_str!("owner.rs"), "\npub(crate) struct Shape {\n"),
        (
            include_str!("owner.rs"),
            "    pub(crate) fn largest(&self) -> ",
        ),
        (
            include_str!("owner.rs"),
            "    pub(crate) fn payload(&self, layout: &Layout) -> ",
        ),
        (
            include_str!("owner.rs"),
            "    pub(crate) fn roots(&self) -> ",
        ),
        (
            include_str!("owner.rs"),
            "    pub(crate) fn guard(&self) -> ",
        ),
        (device, "\npub(crate) struct Spdk<'a, 'l> {\n"),
        (device, "    pub(crate) pair: Pair,\n"),
        (include_str!("commands.rs"), "\npub(crate) type Var<'v> = "),
        (
            include_str!("commands.rs"),
            "\npub(crate) trait Owner: Steps {\n",
        ),
        (include_str!("commands.rs"), "\npub(crate) type Kind<'k> = "),
        (
            include_str!("commands.rs"),
            "\npub(crate) fn start_of(var: Var<'_>, kind: Kind<'_>) -> i32 {",
        ),
        (
            include_str!("commands.rs"),
            "\npub(crate) fn fill_command(var: Var<'_>) -> i32 {",
        ),
        (
            include_str!("commands.rs"),
            "\npub(crate) fn check_command(var: Var<'_>) -> i32 {",
        ),
        (
            include_str!("commands.rs"),
            "\npub(crate) fn run(command: fn(Var<'_>) -> i32) -> ! {",
        ),
        (include_str!("measure.rs"), "\npub(crate) trait Reads {\n"),
        (
            include_str!("measure.rs"),
            "\npub(crate) trait Steps: Reads {\n",
        ),
        (
            include_str!("measure.rs"),
            "\npub(crate) fn mark(state: &Path, boot: &str) -> ",
        ),
        (
            include_str!("measure.rs"),
            "\npub(crate) fn marked(state: &Path, boot: &str) -> ",
        ),
        (include_str!("measure.rs"), "\npub(crate) fn custody_begun("),
        (include_str!("measure.rs"), "\npub(crate) fn custody_ended<"),
        (include_str!("measure.rs"), "\npub(crate) fn admit(\n"),
        (include_str!("measure.rs"), "\npub(crate) fn admit_by(\n"),
        (include_str!("ops.rs"), "\npub(crate) trait Ops {\n"),
        (include_str!("ops.rs"), "\npub(crate) struct Request {\n"),
        (include_str!("ops.rs"), "\npub(crate) enum Outcome {\n"),
        (
            include_str!("ops.rs"),
            "\npub(crate) fn key_bytes(key: u64) -> ",
        ),
        (
            include_str!("ops.rs"),
            "\npub(crate) fn content(seed: u64, key: u64, version: u64, len: usize) -> ",
        ),
        (include_str!("ops.rs"), "\npub(crate) struct Pattern {\n"),
    ];
    for (source, item) in opened {
        assert_eq!(source.matches(item).count(), 1, "{item}");
    }
}
