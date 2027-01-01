//! The plan of a duties' tenure: at the workload's sizes, at the bounds of what it takes, and against a rig.

use super::super::cell::binding::filtered;
use super::super::cell::ops::Class;
use super::super::cell::owner::{CellRig, Shape, cpus_of};
use super::super::cell::shape::{Planner, Record, Values};
use super::super::cell::sim::Sim;
use super::super::gated::owner::{BOUNDS, WINDOW_US};
use super::client::Objects;
use super::client_tests::SEED;
use super::front::Front;
use super::host_form;
use super::sizing::{Asked, Cased, Journal, Plan, RECORD, Seats};
use super::tenure::{capturing, timed};
use super::tenure_tests::limits;
use crate::failover::records::delta_blocks;
use crate::host::{HostGate, Lane};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::{
    BufferArena, BufferConfig, CpuSet, Decision, EngineBudget, HugepageSize, IO_UNIT, NodeMask,
    PoolKind, PoolSpec, ReservationLimits, TickConfig, WorkBudget, test_volume_with,
};

/// What the module's cases state of their volume and driver: the two rates that a volume of the kind is provisioned at,
/// 16,000 operations and 4,000 MiB a second, and the double's limits. They state no table of the host's, so a plan is
/// seated as on a host that runs no other owner.
pub(super) fn asked() -> Asked<'static> {
    Asked {
        rates: (16_000, 4_000 << 20),
        limits: limits(),
        seats: None,
    }
}

/// A host of a case's own: the kernel's state of its CPUs' memory nodes and of its memory, and a lock directory that no
/// owner has entered, in a directory that goes with the value. A case that states a CPU pair seats it here, so that the
/// pair's CPUs and nodes are the case's whatever the machine that runs it holds.
pub(super) struct Tabled {
    root: std::path::PathBuf,
    pub(super) host: crate::bind::Host,
    pub(super) locks: std::path::PathBuf,
}

impl Tabled {
    /// A host that states the node of each CPU of `nodes` and 128 GiB of memory.
    pub(super) fn on(nodes: &[(u32, &[u32])]) -> Self {
        static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("kestrike-io2-duties-case-{}-{made}", std::process::id());
        let root = std::env::temp_dir().join(name);
        for (node, cpus) in nodes {
            for cpu in *cpus {
                let entry = format!("sys/devices/system/cpu/cpu{cpu}/node{node}");
                std::fs::create_dir_all(root.join(entry)).unwrap();
            }
        }
        std::fs::create_dir_all(root.join("proc")).unwrap();
        std::fs::write(root.join("proc/meminfo"), "MemTotal:       134217728 kB\n").unwrap();
        let host = crate::bind::Host {
            sys: root.join("sys"),
            proc: root.join("proc"),
            ..crate::bind::Host::system()
        };
        Self {
            locks: root.join("locks"),
            root,
            host,
        }
    }

    /// What [`asked`] states, over this host's table.
    pub(super) fn asked(&self) -> Asked<'_> {
        Asked {
            seats: Some(Seats {
                host: &self.host,
                locks: &self.locks,
                controller: None,
            }),
            ..asked()
        }
    }
}

impl Drop for Tabled {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Plan {
    /// The plan of a case, at what [`asked`] states.
    pub(super) fn new(
        shape: &Shape,
        residents: &[u64],
        fills: u64,
        passes: u32,
    ) -> Result<Self, String> {
        Self::over(shape, residents, fills, passes, &asked())
    }
}

/// The arena of a rig that differs from the one that `plan` asks: each pool of the plan as `change` gives it, on the memory
/// nodes and the huge pages that the plan has. A case cannot give a plan other pools, so it builds the rig that differs.
pub(super) fn repooled(
    plan: &Plan,
    change: impl Fn(PoolSpec) -> PoolSpec,
) -> BufferArena<TestPlatform> {
    let nodes: Vec<usize> = plan.host().arena.nodes().nodes().collect();
    relaid(plan, &nodes, plan.host().arena.hugepage(), change)
}

/// The arena of a rig on the memory nodes `nodes`, on huge pages of the size `hugepage`, and with each pool of `plan` as
/// `change` gives it.
pub(super) fn relaid(
    plan: &Plan,
    nodes: &[usize],
    hugepage: HugepageSize,
    change: impl Fn(PoolSpec) -> PoolSpec,
) -> BufferArena<TestPlatform> {
    let pools = PoolKind::ALL.map(|kind| plan.host().arena.pool(kind));
    let pools = pools.into_iter().filter(|pool| pool.count > 0).map(change);
    let config = BufferConfig {
        hugepage,
        nodes: NodeMask::from_nodes(nodes).unwrap(),
        pools: &pools.collect::<Vec<_>>(),
    };
    let (config, platform) = (config.validate().unwrap(), TestPlatform::heap(4096));
    BufferArena::initialize(&config, platform, &mut EngineBudget::new(usize::MAX)).unwrap()
}

/// `shape` as the host's side of its plan runs it, for a rig that a case builds ahead of its plan.
pub(super) fn hosted(shape: &Shape, residents: &[u64]) -> Shape {
    let plan = Plan::new(shape, residents, shape.keys, 8).unwrap();
    plan.shape().clone()
}

/// The sizes are those the kind's workload states: 64 GiB, 600,000 objects of four classes at equal weights, a
/// concurrency of 8, and 1,000 requests a second over 300 s with a miss share of 0.05. Its misses fill keys beside the
/// population, 15,000 of them in the mean; a drawn tape can hold more. The case states the sizes, since the start tree
/// holds no file of that workload. It plans the misses' fills twice, for a second span.
///
/// The plan holds a journal block for each fill beside the suffix bounds' margins, a checkpoint slot for each of 128
/// passes, and payload for every object, a quarter of the keys in each class. Its storage carries the record's read
/// operations and commands, admits an object of each class, holds a pool slot for
/// each key, for each PUT in flight and for each object that the retired allowance can hold, carries no sequence arena,
/// and runs the maintenance that the owner's turn asks of it. The duties take its policy, which admits a full pool.
/// The one client's shares of the endpoint's places each hold the workload's eight, as large PUTs and as small ones, with a
/// slot beside them for a GET. The shares stand here in figures, since a fill of either class that finds its share full is
/// refused: 11 large places and 116 small ones in this tree, and in the start commit's the eight of the load, with no small
/// place apart.
///
/// The storage maintains under the marks of the host's side of the plan, all of them as they stand there, and the pool
/// holds the slots that those marks ask beside the keys. Which marks a tree's host gives is its form's to show: the start
/// commit's eight PUTs charge a largest object of 59 units each, 472, beside an allowance of as much and the reserve of
/// one, 945, and this tree's form has a case of the host's own marks.
#[test]
fn the_workload_s_population_is_planned_with_no_sequence_arena_under_a_policy_the_duties_admit() {
    const POPULATION: u64 = 600_000;
    const MISSES: u64 = 1_000 * 300 / 20;
    const PASSES: u32 = 128;
    let sized = |metadata, body| Class { metadata, body };
    let shape = Shape {
        bytes: 64 << 30,
        keys: POPULATION + MISSES,
        classes: vec![
            sized(48, 8192),
            sized(48, 15_743),
            sized(48, 241_011),
            sized(0, 8076),
        ],
        concurrency: 8,
        record: Some(Record::parse(RECORD.as_bytes()).unwrap()),
        cpus: None,
    };
    let fills = shape.keys + MISSES;
    let plan = Plan::new(&shape, &[shape.keys / 4; 4], fills, PASSES).unwrap();
    let layout = plan.layout();
    assert_eq!(layout.check_floor(), Ok(()));
    assert_eq!(layout.slots, PASSES);
    // Two reserved steps of 64 blocks with a margin of 32 each, and 64 uncertified blocks.
    assert!(delta_blocks(&layout) >= fills + 256);
    // The classes' mean of 68,291.5 bytes, and two units an object for its header and its last unit's rest.
    let payload = shape.payload(&layout).unwrap() as u64;
    assert!(payload / shape.keys >= 68_292 + 2 * IO_UNIT as u64);
    let config = plan.endpoint();
    let places = plan.host().places;
    let (shares, fixture) = match places.small {
        0 => ((8, 0), Some(945)),
        _ => ((11, 116), None),
    };
    let held = (places.client_large, places.client_small);
    assert_eq!(held, shares, "the client's large and small places");
    assert_eq!((shape.concurrency, plan.flights()), (8, shares.0));
    assert!(config.caps.slots > config.put.peer_puts, "{config:?}");

    let storage = plan.storage().unwrap();
    let marks = storage.floor_terms().unwrap().marks.unwrap();
    assert_eq!(marks, plan.host().marks, "the marks of the host's side");
    if let Some(low) = fixture {
        assert_eq!(marks.low_units, low, "the start commit's low mark");
    }
    let (reads, values) = (
        (storage.read_ops, storage.read_commands),
        plan.shape().values(),
    );
    assert_eq!(reads, (values.read_ops, values.read_commands));
    for class in &shape.classes {
        let decision = storage.decide_admission(Some(class.metadata), Some(class.body));
        assert!(
            matches!(decision, Decision::Admit(_)),
            "{class:?}: {decision:?}"
        );
    }
    // The smallest object charges 2 units, and the pool holds one of them for each 2 units of the retired allowance beside
    // the keys, the PUTs and the free slots that the marks keep.
    let slots = storage.pool().records().len();
    let puts = u64::from(config.put.puts);
    let kept = marks.retired_units / 2 + marks.min_free_slots as u64;
    assert_eq!(slots as u64, shape.keys + puts + kept, "the pool's slots");
    let policy = plan.policy(0).unwrap();
    let admitted = policy.n_max().min(policy.slot_bound());
    let admitted = admitted.min(policy.side_cap().entries);
    assert!(admitted >= slots, "{admitted} of {slots} pool slots");
    assert!(!storage.has_sequence_arena());
    let maintained = storage.maintain(&mut WorkBudget::new(config.maintain_work));
    assert!(maintained.is_ok(), "{maintained:?}");
    let client = Client::open(Shared::new(), MemLog::default()).unwrap();
    let holder = crate::failover::fresh::tests::holder();
    let (_, periods) = timed(limits()).unwrap();
    let (gate, lane) = (HostGate::qualified(), Lane::inline(client, &storage));
    let duties = capturing(&gate, lane, (holder, periods), (&plan, 0), BOUNDS);
    let captures = duties.map(|duties| duties.captures().refused);
    assert_eq!(captures, Ok(Some(0)), "the duties under the plan's policy");
}

/// The bounds of the journal that a turn shows are the ones that the tenure handed over, each under its own name. No two
/// figures here are the same, so a pair of them that changed places fails. The rest is the form's to read, and each form has
/// a case of it.
#[test]
fn the_bounds_that_a_turn_shows_have_each_figure_under_its_own_name() {
    let mut bounds = BOUNDS;
    let limits = &mut bounds.limits;
    (limits.flush_ns, limits.queue_blocks) = (7, 5);
    (limits.oldest_ns, limits.uncertified) = (19, 11);
    (bounds.step, bounds.margin) = (13, 17);
    let shown = Journal {
        from: "case",
        gathers_ns: 7,
        rest_ns: host_form::rest(&bounds),
        oldest_ns: 19,
        queue: 5,
        uncertified: 11,
        step: 13,
        margin: 17,
    };
    assert_eq!(Journal::of(bounds, "case"), shown);
}

/// A shape on 64 MiB at a concurrency of 8, whose classes hold the bytes of `sizes`, each its metadata and its body.
pub(super) fn small(keys: u64, sizes: &[(usize, usize)], record: &str) -> Result<Shape, String> {
    let class = |&(metadata, body): &(usize, usize)| Class { metadata, body };
    Record::parse(record.as_bytes()).map(|record| Shape {
        bytes: 64 << 20,
        keys,
        classes: sizes.iter().map(class).collect(),
        concurrency: 8,
        record: Some(record),
        cpus: None,
    })
}

/// The form's test volume over the thread's own CPUs is the fixture's, member for member, at two sizes. The start
/// commit's form writes the fixture's values out, so this case compares them where that form is laid over that tree.
#[test]
fn the_form_s_test_volume_is_the_fixture_s_volume_on_either_tree() {
    let cpus = CpuSet::current().unwrap();
    for (payload, units, slots) in [(1 << 20, 64, 8), (48 << 20, 896, 721)] {
        let formed = host_form::volume_on(cpus, payload, units, slots, &Values::absent(8));
        assert_eq!(formed, test_volume_with(payload, units, slots));
    }
}

/// A shape that states its CPU pair has its storage built on a thread whose affinity does not read. The pair is made of
/// CPUs 3, 7 and 11 with the owner on 7, so 3 and 11 are left to the storage's recovery and to a thread that the plan sets
/// one apart for. The thread's filter answers each read of an affinity with `EINVAL`. A shape with no pair needs that read,
/// and its plan names it in place of a panic. Where the thread's affinity reads, such a shape has the CPUs of the thread but
/// one, which the thread stood on.
#[test]
fn a_shape_with_a_cpu_pair_has_its_storage_where_the_thread_s_affinity_does_not_read() {
    let statement = |code: u32, jt: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).unwrap(),
        jt,
        jf: 0,
        k,
    };
    let read = u32::try_from(libc::SYS_sched_getaffinity).unwrap();
    let invalid = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EINVAL).unwrap();
    // The system call's number is the first word that a filter reads. A match jumps over the statement that admits.
    let filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
        statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 1, read),
        statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, 0, invalid),
    ];
    let pair = cpus_of(Ok(CpuSet::from_cpus(&[3, 7, 11]).unwrap()), Ok(7)).unwrap();
    // The pair's three CPUs stand on node 0 of the case's own host, whatever the machine holds.
    let tabled = Tabled::on(&[(0, &[3, 7, 11])]);
    let recovery = |cpus: Option<_>| {
        let shape = small(24, &[(48, 241_011)], RECORD)?;
        let asked = match cpus {
            Some(_) => tabled.asked(),
            None => asked(),
        };
        let plan = Plan::over(&Shape { cpus, ..shape }, &[24], 24, 8, &asked)?;
        let mut beside = plan.storage()?.recovery.cpus;
        for &cpu in &plan.host().checks {
            assert!(!beside.contains(cpu), "a helper on the CPU of the checks");
            beside.insert(cpu);
        }
        Ok::<_, String>(beside)
    };
    let filtered = std::thread::scope(|scope| {
        let filtered = scope.spawn(|| {
            filtered(&filter);
            let read = CpuSet::current().map_err(|error| error.raw_os_error());
            (read, recovery(Some(pair)), recovery(None))
        });
        filtered.join().unwrap()
    });
    let (read, paired, unpaired) = filtered;
    assert_eq!(read, Err(Some(libc::EINVAL)), "premise: the filter answers");
    assert_eq!(paired, Ok(CpuSet::from_cpus(&[3, 11]).unwrap()));
    let why = unpaired.expect_err("a shape with no pair needs the affinity");
    assert!(why.starts_with("cpus: the affinity: "), "{why}");
    let (own, beside) = (CpuSet::current().unwrap(), recovery(None).unwrap());
    assert!(
        beside.cpus().all(|cpu| own.contains(cpu)),
        "{beside:?} of {own:?}"
    );
    assert_eq!(beside.len(), (own.len() - 1).max(1));
}

/// A plan names each count that its layout cannot hold, on a volume of 64 MiB, 16,384 units.
///
/// The case states a volume of 6,000 operations and 1,500 MiB a second, for which the host plans 8 PUTs, 4 of them the
/// client's. The start commit's form plans as many as the load has. So the case takes a load of 4 on the one tree and of 8
/// on the other.
///
/// - One extent takes 253,952 bytes of an object, metadata and body together, and one byte more is refused.
/// - Resident counts that do not sum to the shape's keys, or are not one for each class, are refused.
/// - An object of 241,059 bytes charges 59 units: 58 full ones hold 237,568 bytes, and the rest and the header take one
///   more. 260 of them charge 15,340 of the volume's 16,384 units, and what the prefix leaves beside them holds no low mark
///   of either tree.
/// - The prefix of the largest pass count passes the volume.
/// - Two classes take 59 units and 2 an object. Over 475 keys the layout is one for every mix of the two, so the payload is
///   one figure, and each key that moves to the large class charges 57 units more. The free units count in whole charges of
///   59. A plan takes a mix where they reach the low mark that its storage maintains under, which is the mark of the host's
///   side, and refuses the next mix with both figures. The case works the last mix out itself from the payload and that
///   mark, so a plan that held its population to another mark than its storage's, or counted the free units otherwise,
///   has another last mix and fails here.
#[test]
fn a_plan_refuses_what_it_cannot_hold() {
    let asked = Asked {
        rates: (6_000, 1_500 << 20),
        ..asked()
    };
    let shaped = |load, keys, sizes: &[(usize, usize)]| {
        let shape = small(keys, sizes, RECORD)?;
        Ok::<_, String>(Shape {
            concurrency: load,
            ..shape
        })
    };
    let puts = |load| {
        let shape = shaped(load, 24, &[(64, 253_888)])?;
        Plan::over(&shape, &[24], 24, 8, &asked).map(|plan| plan.endpoint().put.puts)
    };
    let load = [4, 8].into_iter().find(|&load| puts(load) == Ok(8));
    let load = load.expect("premise: 8 PUTs");
    let planned = |keys, class, passes| {
        let shape = shaped(load, keys, &[class])?;
        Plan::over(&shape, &[keys], keys, passes, &asked).map(drop)
    };
    for (refused, named) in [
        (planned(24, (64, 253_889), 8), "classes: "),
        (planned(260, (48, 241_011), 8), "keys: "),
        (planned(24, (48, 241_011), u32::MAX), "bytes: "),
    ] {
        let why = refused.expect_err(named);
        assert!(why.contains(named), "{why}");
    }
    let mixed = |residents: &[u64]| {
        let shape = shaped(load, 475, &[(48, 241_011), (0, 8076)])?;
        Plan::over(&shape, residents, 475, 8, &asked)
    };
    let small_alone = mixed(&[0, 475]).expect("premise: 475 small objects fit");
    let marks = small_alone.storage().unwrap().floor_terms().unwrap();
    let low = marks.marks.unwrap().low_units;
    let layout = small_alone.layout();
    let payload = (small_alone.shape().payload(&layout).unwrap() / IO_UNIT) as u64;
    let resident = |large: u64| 59 * large + 2 * (475 - large);
    let placeable = |large: u64| {
        let free = payload.saturating_sub(resident(large));
        free - free % 59
    };
    let last = (0..475).rev().find(|&large| placeable(large) >= low);
    let last = last.expect("premise: a mix fits");
    assert!(placeable(last + 1) < low, "premise: the next mix does not");
    assert_eq!(mixed(&[last, 475 - last]).map(drop), Ok(()), "{last} large");
    let why = format!(
        "keys: beside the population's {} units the payload's {payload} leave {} placeable, under the low mark's {low}",
        resident(last + 1),
        placeable(last + 1)
    );
    assert_eq!(mixed(&[last + 1, 474 - last]).map(drop), Err(why));
    for residents in [&[475][..], &[237, 237]] {
        let why = mixed(residents).map(drop);
        let why = why.expect_err("counts that are not the shape's");
        assert!(why.starts_with("residents: "), "{why}");
    }
}

/// A plan refuses a shape over which no front plays a row, ahead of any storage: one with a load of no request, and one with
/// a class that the client starts no flight over. That is a class of no body or of 7 bytes in all, where 8 name a version.
/// Such a class refuses the plan where no resident is of it too, since a front's objects name each class of the shape and
/// the client looks at all of them.
#[test]
fn a_plan_refuses_a_shape_over_which_no_front_plays_a_row() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let idle = Shape {
        concurrency: 0,
        ..shape
    };
    let why = Plan::new(&idle, &[24], 24, 8).expect_err("a load of no request");
    assert_eq!(why, "concurrency: a load of no request plays no row");
    let beside = |class| {
        let shape = small(24, &[(48, 241_011), class], RECORD)?;
        Plan::new(&shape, &[24, 0], 24, 8).map(drop)
    };
    assert_eq!(beside((0, 8)), Ok(()));
    for class in [(48, 0), (0, 7)] {
        let why = beside(class).expect_err("a class with no flight");
        assert!(why.starts_with("classes: no front plays "), "{why}");
    }
}

/// A plan's storage takes the members of its record that the fixture's volume and the rows above hold at one value, the
/// read-ahead and the metadata commands. The record is the one that the plan runs: the host's, where the tree's host plans
/// an owner, and the shape's own otherwise, which the case gives one read-ahead buffer and two metadata commands. A plan of
/// zero passes holds the least three checkpoint slots.
#[test]
fn a_plan_s_storage_takes_its_record_s_members_and_its_layout_the_least_slots() {
    let record = RECORD.replace(r#""read_ahead":0"#, r#""read_ahead":1"#);
    let record = record.replace(r#""metadata_commands":1"#, r#""metadata_commands":2"#);
    let shape = small(24, &[(48, 241_011)], &record).unwrap();
    assert_eq!(shape.values().read_ahead, 1, "premise: the case's record");
    let plan = Plan::new(&shape, &[24], 24, 0).unwrap();
    assert_eq!(plan.layout().slots, 3);
    let (storage, values) = (plan.storage().unwrap(), plan.shape().values());
    let taken = (storage.read_ahead, storage.metadata_commands);
    assert_eq!(taken, (values.read_ahead, values.metadata_commands));
    if plan.host().rates.is_none() {
        assert_eq!(taken, (1, 2), "the shape's own record");
    }
}

/// A rig is held to the plan in each figure by itself, ahead of any store or driver: a command table of another depth than
/// the record's, response buffers of half the length, and a driver whose Report passes the reservation buffer. A Report of
/// 63 registrants takes 64 bytes and 64 for each, 4,160, past the buffer's 4,096. A case cannot give a plan another record
/// or other pools, so each arm builds the rig that differs.
///
/// Buffers that another holder has refuse the rig where a step of the open needs them. One response buffer or one packet
/// refuses it at the plan's own check: the owner's start asks for every response buffer, and the owner would receive into
/// fewer packets than the plan states, and would hear no client where all of them are lent. All of the maintenance or of the
/// reservation buffers refuse it at the dry attach, which asks for one free buffer a command. One lent receive buffer comes
/// back to its pool and refuses nothing. With all of them lent the fencer has none for its activation block, and the plan's
/// own check refuses the rig.
#[test]
fn a_rig_is_carried_at_its_record_s_figures_and_with_the_buffers_its_open_needs() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let planner = Sim::shaped(&arena, plan.shape()).planner();
    let carried =
        |planner: &Planner, arena, limits| plan.carried((shape.bytes, planner), arena, limits);
    assert_eq!(carried(&planner, &arena, limits()), Ok(()));
    let shallow = Planner {
        table_depth: planner.table_depth - 1,
        ..Sim::shaped(&arena, plan.shape()).planner()
    };
    let halved = |pool: PoolSpec| PoolSpec {
        buffer_len: pool.buffer_len / 2,
        ..pool
    };
    let halves = repooled(&plan, |pool| match pool.kind {
        PoolKind::ReadResponse => halved(pool),
        _ => pool,
    });
    let half = halved(plan.host().arena.pool(PoolKind::ReadResponse));
    let crowd = ReservationLimits::new(63, 2, WINDOW_US / 2, WINDOW_US / 2).unwrap();
    let depth = plan.shape().values().table_depth;
    for (refused, named) in [
        (
            carried(&shallow, &arena, limits()),
            format!("table depth: {} ", depth - 1),
        ),
        (
            carried(&planner, &halves, limits()),
            format!("the rig holds {half:?}"),
        ),
        (
            carried(&planner, &arena, crowd),
            "a Report of 4160 bytes".to_owned(),
        ),
    ] {
        let why = refused.expect_err(&named);
        assert!(why.contains(&named), "{why}");
    }
    let storage = plan.storage().unwrap();
    let taken = || {
        carried(&planner, &arena, limits())?;
        plan.attachable(&storage, &arena, (&planner, limits()))
    };
    let count = |kind| plan.host().arena.pool(kind).count as usize;
    let responses = count(PoolKind::ReadResponse);
    let short = format!("arena: {} of {responses} response ", responses - 1);
    let packets = count(PoolKind::PacketReceive);
    let missed = format!("arena: {} of {packets} packets are free", packets - 1);
    let deaf = format!("arena: 0 of {packets} packets are free");
    for (kind, lent, named) in [
        (PoolKind::ReadResponse, 1, Some(short.as_str())),
        (PoolKind::PacketReceive, 1, Some(missed.as_str())),
        (PoolKind::PacketReceive, packets, Some(deaf.as_str())),
        (
            PoolKind::Maintenance,
            count(PoolKind::Maintenance),
            Some("attach: "),
        ),
        (
            PoolKind::Reservation,
            count(PoolKind::Reservation),
            Some("attach: "),
        ),
        (PoolKind::ReceiveWrite, 1, None),
        (
            PoolKind::ReceiveWrite,
            count(PoolKind::ReceiveWrite),
            Some("arena: no receive buffer is free"),
        ),
    ] {
        let held: Vec<_> = (0..lent)
            .map(|_| arena.pools().acquire(kind).unwrap())
            .collect();
        match (taken(), named) {
            (Err(why), Some(named)) => assert!(why.starts_with(named), "{kind:?}: {why}"),
            (taken, named) => assert_eq!((taken, named), (Ok(()), None), "{kind:?}"),
        }
        drop(held);
        assert_eq!(taken(), Ok(()), "{kind:?} back");
    }
}

/// A rig whose storage poll is another than the plan's is refused with both polls, in each of the three figures by itself:
/// one submission, one end or half the checked bytes fewer in a poll. The attach takes each of these polls, so an owner
/// would run at it beside a record that states the plan's.
#[test]
fn a_rig_that_polls_otherwise_than_the_plan_states_is_refused() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let (storage, planned) = (plan.storage().unwrap(), plan.host().poll);
    let changes: [fn(&mut TickConfig); 3] = [
        |poll| poll.submit_burst -= 1,
        |poll| poll.terminal_burst -= 1,
        |poll| poll.validate_bytes /= 2,
    ];
    for change in changes {
        let mut planner = Sim::shaped(&arena, plan.shape()).planner();
        assert_eq!(planner.tick, planned);
        change(&mut planner.tick);
        let why = format!(
            "storage poll: {:?} where the plan has {planned:?}",
            planner.tick
        );
        let taken = plan.attachable(&storage, &arena, (&planner, limits()));
        assert_eq!(taken, Ok(()), "premise: the attach takes the poll");
        let carried = plan.carried((shape.bytes, &planner), &arena, limits());
        assert_eq!(carried, Err(why));
    }
}

/// A rig whose arena holds one buffer more than the plan in a pool is refused with both pools, for each pool of the plan,
/// the packets that the owner receives into among them. A larger pool takes no part in any refusal of the attach, and the
/// owner would run with packets that the plan's figures do not name.
#[test]
fn a_rig_with_one_buffer_more_than_the_plan_in_a_pool_is_refused() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let pools = PoolKind::ALL.map(|kind| plan.host().arena.pool(kind));
    let packets = plan.host().arena.pool(PoolKind::PacketReceive).count;
    assert!(packets > 0, "premise: the plan states its packets");
    for asked in pools.into_iter().filter(|pool| pool.count > 0) {
        let held = PoolSpec {
            count: asked.count + 1,
            ..asked
        };
        let arena = repooled(&plan, |pool| if pool == asked { held } else { pool });
        let planner = Sim::shaped(&arena, plan.shape()).planner();
        let carried = plan.carried((shape.bytes, &planner), &arena, limits());
        let why = format!("arena: the plan asks {asked:?}, and the rig holds {held:?}");
        assert_eq!(carried, Err(why));
    }
}

/// A rig whose arena lies on other memory nodes than the plan's is refused with both sets of nodes, and so is one on huge
/// pages of another size, where every pool of the arena is the plan's in count and length. The owner takes its buffers from
/// the rig's arena, so on other nodes it would run at another distance from its memory than the plan's owner does, and no
/// member of a record would show it. Each arena here is a heap, which takes the nodes and the page size as they are asked
/// and places nothing by them, so the case is of the configuration alone.
#[test]
fn a_rig_whose_arena_lies_elsewhere_or_on_other_pages_than_the_plan_s_is_refused() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let pages = plan.host().arena.hugepage();
    let others = match pages {
        HugepageSize::TwoMiB => HugepageSize::OneGiB,
        HugepageSize::OneGiB => HugepageSize::TwoMiB,
    };
    let own = plan.arena(TestPlatform::heap(4096)).unwrap();
    let apart = relaid(&plan, &[0, 1], pages, |pool| pool);
    let resized = relaid(&plan, &[0], others, |pool| pool);
    let planner = Sim::shaped(&own, plan.shape()).planner();
    for (arena, held) in [(&apart, (vec![0, 1], pages)), (&resized, (vec![0], others))] {
        for kind in PoolKind::ALL {
            let pools = (arena.config().pool(kind), plan.host().arena.pool(kind));
            assert_eq!(pools.0, pools.1, "premise: one set of pools");
        }
        let carried = plan.carried((shape.bytes, &planner), arena, limits());
        let asked = (vec![0], pages);
        let why = format!(
            "arena: the plan asks nodes and pages of {asked:?}, and the rig holds {held:?}"
        );
        assert_eq!(carried, Err(why));
    }
}

/// Figures that every other check of the plan takes and that no attach does: a tick with a zero field and a budget of one
/// byte. A driver whose Report has another deadline than the plan was asked at is refused too: the host's table was planned
/// for the other one. A record that no attach takes, one with no read command or with eight buffers of read-ahead, is no
/// plan's any more: the record is the host's side's, and no case gives a plan another.
#[test]
fn a_plan_s_dry_attach_refuses_what_no_attach_takes() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let storage = plan.storage().unwrap();
    let dry = |change: fn(&mut Planner), limits| {
        let mut planner = Sim::shaped(&arena, plan.shape()).planner();
        plan.carried((shape.bytes, &planner), &arena, limits)
            .map_err(|why| format!("premise: {why}"))?;
        change(&mut planner);
        plan.attachable(&storage, &arena, (&planner, limits))
    };
    assert_eq!(dry(|_| {}, limits()), Ok(()));
    let other = ReservationLimits::new(8, 2, WINDOW_US / 4, WINDOW_US / 2).unwrap();
    for (refused, named) in [
        (dry(|_| {}, other), "the plan was asked at "),
        (
            dry(|planner| planner.tick.validate_bytes = 0, limits()),
            "ZeroTickField",
        ),
        (dry(|planner| planner.budget = 1, limits()), "attach: "),
    ] {
        let why = refused.expect_err(named);
        assert!(why.starts_with("attach: ") && why.contains(named), "{why}");
    }
}

/// No record of a run states a plan that a case gave a member of its own. `Plan::stated` is the one call that gives what a
/// record states, and it answers the plan that `over` made and refuses that plan behind each of the five members that a
/// case can give it. A door that marked nothing, or a call that stated a marked plan, would let a record name an owner or
/// a layout that no host plans as the host's.
#[test]
fn a_plan_that_a_case_gave_a_member_is_stated_by_no_record() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let objects = Objects {
        seed: SEED,
        classes: &[],
    };
    let stated = |plan: &Plan| plan.stated(&Front::load(&[], objects, plan)).map(drop);
    assert_eq!(stated(&plan), Ok(()));
    for member in [
        Cased::WaitOfSevenSeconds,
        Cased::WaitOfNineMillis,
        Cased::GetWindowOfSixteen,
        Cased::BatchOfNone,
        Cased::PrefixOfThirtyTwo,
    ] {
        let why = stated(&plan.cased(member)).expect_err("a case's plan");
        let named = "plan: a case made a member of this plan, and no record of a run states it";
        assert_eq!(why, named, "{member:?}");
    }
}
