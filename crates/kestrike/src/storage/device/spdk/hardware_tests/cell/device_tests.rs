use std::cell::Cell;
use std::collections::VecDeque;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::binding::{
    BOOT, Check, Host, OwnerLock, Record, Recorded, admitted_volume, controller_of, moved,
};
use super::device::{
    Sessions, allows_no_iommu, arena, attachable, authorities, drawn, initialized, started,
    unmarked,
};
use super::measure::{
    Advance, Device, Standing, Untenured, advanced, as_admitted, held_to, marked, retired,
};
use super::measure_steps_tests::{freed, made_host};
use super::owner::{
    Cut, KEPT, Opened, Refused, Shape, cpus_of, keep_store, recover_store, remove_store,
    settle_store, store_absent,
};
use super::owner_tests::{Scratch, own_uid, shape};
use super::phases::{Bench, Plan, Runner, Stretch, five_phases};
use super::phases_tests::{TAPE, form, plan};
use super::record::Binding;
use super::sim::Sim;
use super::state;
use super::tape::Tape;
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
    dir: &'b Path,
    prefix: usize,
    stretches: Vec<Stretch>,
    draws: Vec<Draw>,
    /// `damage.1` runs over the state directory in the draw of ordinal `damage.0`, before `Sessions::draw`.
    damage: Option<(usize, Damage)>,
    /// `over` sets `left` to `interrupt.1` readings before it runs the stretch of ordinal `interrupt.0`.
    interrupt: Option<(usize, u32)>,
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
            sessions: Sessions::new(lock, dir),
            dir,
            prefix: usize::try_from(plan.shape.prefix().unwrap()).unwrap(),
            stretches: Vec::new(),
            draws: Vec::new(),
            damage: None,
            interrupt: None,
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
        self.stretches.push(stretch);
        self.sim.drawn = Some(std::mem::take(&mut self.sessions.drawn));
        let ended = run.stretch(&mut self.sim, stretch);
        self.sessions.drawn = self.sim.drawn.take().unwrap_or_default();
        ended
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
        self.draws.push(Draw {
            sessions: numbers(&self.sessions.drawn),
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
    Record::sample().write(scratch.path());
    let mut lock = OwnerLock::acquire(scratch.path()).unwrap();
    let earlier = numbers(&authorities(&mut lock, 3));
    assert!(earlier[0] > 0 && earlier.windows(2).all(|pair| pair[0] < pair[1]));
    state::publish(scratch.path(), state::OWNER, b"an earlier owner file\n").unwrap();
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
    assert_eq!(numbers(&authorities(&mut lock, 1)), [draws[0].sessions[2]]);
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
    let next = numbers(&authorities(&mut lock, 1));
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

/// A store that refuses the draw behind the second zeroing is moved aside once, the draw is made again from a fresh store, and the store moved aside is removed: the refill opens under the first session of a fresh store. Where the second draw is refused too, the run is cut by name with no open behind that zeroing, and nothing but the fresh store's directory entry is left.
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
    assert_eq!(numbers(&authorities(&mut lock, 1)), [earlier[2]]);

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
        let drawn = authorities(lock, count).into_iter();
        drawn.map(|draw| draw.unwrap().session().get()).collect()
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
