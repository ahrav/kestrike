//! The plan of a duties' tenure: at the workload's sizes, at the bounds of what it takes, and against a rig.

use super::super::TICK;
use super::super::cell::binding::filtered;
use super::super::cell::ops::Class;
use super::super::cell::owner::{CellRig, Shape, cpus_of};
use super::super::cell::shape::{Planner, Record, Values};
use super::super::cell::sim::Sim;
use super::super::gated::owner::{BOUNDS, WINDOW_US};
use super::host_form;
use super::sizing::{Asked, Journal, Places, Plan, RECORD};
use super::tenure::{capturing, timed};
use super::tenure_tests::limits;
use crate::failover::records::delta_blocks;
use crate::host::{HostGate, Lane};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::{
    BufferConfig, CpuSet, Decision, HugepageSize, IO_UNIT, NodeMask, PoolKind, PoolSpec,
    ReservationLimits, TickConfig, WorkBudget, test_volume_with,
};

/// What the module's cases state of their volume and driver: the two rates that a volume of the kind is provisioned at,
/// 16,000 operations and 4,000 MiB a second, and the double's limits.
pub(super) fn asked() -> Asked {
    Asked {
        rates: (16_000, 4_000 << 20),
        limits: limits(),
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

    /// This plan with `member` of its shape's record at `value`, whatever the host's side of it states there. A rig of the
    /// shape then polls as the cell does for a record that no host planned, and the plan states that poll.
    pub(super) fn restated(&self, member: &str, value: u32) -> Self {
        let mut record = self.shape().record.as_ref().unwrap().json();
        record[member] = value.into();
        // The record's own digest and the pools' counts, which the arena states, are no members of the form that is read.
        let members = record.as_object_mut().unwrap();
        members.retain(|name, _| name != "sha256" && !name.ends_with("_buffers"));
        let mut plan = self.clone();
        plan.host.shape.record = Some(Record::parse(record.to_string().as_bytes()).unwrap());
        plan.host.poll = TICK;
        plan
    }

    /// This plan with each pool of its arena as `change` gives it.
    pub(super) fn repooled(&self, change: impl Fn(PoolSpec) -> PoolSpec) -> Self {
        self.relaid(&[0], self.host.arena.hugepage(), change)
    }

    /// This plan with its arena on the memory nodes `nodes`, on huge pages of the size `hugepage`, and with each pool as
    /// `change` gives it.
    pub(super) fn relaid(
        &self,
        nodes: &[usize],
        hugepage: HugepageSize,
        change: impl Fn(PoolSpec) -> PoolSpec,
    ) -> Self {
        let pools = PoolKind::ALL.map(|kind| self.host.arena.pool(kind));
        let pools = pools.into_iter().filter(|pool| pool.count > 0).map(change);
        let config = BufferConfig {
            hugepage,
            nodes: NodeMask::from_nodes(nodes).unwrap(),
            pools: &pools.collect::<Vec<_>>(),
        };
        let mut plan = self.clone();
        plan.host.arena = config.validate().unwrap();
        plan
    }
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
/// The low watermark is the floor that the owner asks for its places. This tree's 23 large places and 233 small ones charge
/// a largest object of 59 units for each of the first and 4 units for each of the second, 1,357 and 932, beside an allowance
/// of 256 largest objects, 15,104, and the reserve of one: 17,394. The start commit's eight charge 472 and an allowance of
/// as much: 945.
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
    assert_eq!(plan.layout.check_floor(), Ok(()));
    assert_eq!(plan.layout.slots, PASSES);
    // Two reserved steps of 64 blocks with a margin of 32 each, and 64 uncertified blocks.
    assert!(delta_blocks(&plan.layout) >= fills + 256);
    // The classes' mean of 68,291.5 bytes, and two units an object for its header and its last unit's rest.
    let payload = shape.payload(&plan.layout).unwrap() as u64;
    assert!(payload / shape.keys >= 68_292 + 2 * IO_UNIT as u64);
    let config = plan.host.owner;
    let places = plan.host.places;
    let (shares, mark) = match places.small {
        0 => ((8, 0), 945),
        _ => ((11, 116), 17_394),
    };
    let held = (places.client_large, places.client_small);
    assert_eq!(held, shares, "the client's large and small places");
    assert_eq!((shape.concurrency, places.flights()), (8, shares.0));
    assert!(config.caps.slots > config.put.peer_puts, "{config:?}");

    let storage = plan.storage().unwrap();
    let marks = storage.floor_terms().unwrap().marks.unwrap();
    assert_eq!(marks.low_units, mark, "the low watermark");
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
    // The largest object charges 59 units and the smallest 2, and the allowance holds a largest one for each PUT.
    let slots = storage.pool().records().len();
    let puts = u64::from(config.put.puts);
    let retired = puts * 59 / 2;
    assert!(
        slots as u64 > shape.keys + puts + retired,
        "{slots} pool slots"
    );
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
    let recovery = |cpus| {
        let shape = small(24, &[(48, 241_011)], RECORD)?;
        let plan = Plan::new(&Shape { cpus, ..shape }, &[24], 24, 8)?;
        let mut beside = plan.storage()?.recovery.cpus;
        for &cpu in &plan.host.checks {
            assert!(!beside.contains(cpu), "a helper on the CPU of the checks");
            beside.insert(cpu);
        }
        Ok::<_, String>(beside)
    };
    let filtered = std::thread::spawn(move || {
        filtered(&filter);
        let read = CpuSet::current().map_err(|error| error.raw_os_error());
        (read, recovery(Some(pair)), recovery(None))
    });
    let (read, paired, unpaired) = filtered.join().unwrap();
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
/// on the other, and its figures are one set for both.
///
/// - One extent takes 253,952 bytes of an object, metadata and body together, and one byte more is refused.
/// - Resident counts that do not sum to the shape's keys, or are not one for each class, are refused.
/// - An object of 241,059 bytes charges 59 units: 58 full ones hold 237,568 bytes, and the rest and the header take one
///   more. 260 of them charge 15,340, and the journal takes 516: a block for each of the 260 fills and margins of 256.
///   Those fit. The low watermark, one unit and twice the 8 PUTs' 472, takes 945 beside them and passes the volume.
/// - The prefix of the largest pass count passes the volume.
/// - Two classes take 59 units and 2 an object, and the watermark stands at 945 as above. The prefix takes the slots'
///   161 units, a block for each fill and margins of 256, rounded up to four: 892 of the volume's 16,384 at 475 keys,
///   which leave 15,492, and 888 at 470, which leave 15,496. At 475 keys, 237 large and 238 small objects charge 14,459
///   and leave 1,033 free, 17 whole charges of 59, 1,003 units. One key moved to the large class charges 14,516 and
///   leaves 976, which pass the watermark as they stand and hold 16 whole charges, 944 units, one under it. At 470 keys
///   two even halves charge 14,335 and fit, and 260 large objects beside 210 small ones charge 15,760, past the payload.
///   The classes' mean would take both mixes of 475 keys, and both of 470.
///
/// The last shape's largest metadata, 100 bytes, and its largest body, 253,888, come from two classes. An object of both
/// spans two extents: 63 units for the full one, 62 of payload and one of header, and one for the last 36 bytes. Eight PUTs
/// hold 512, so the watermark and the owner's floor stand at 1 + 512 + 512. Counted by its first extent alone, the
/// watermark would be 1,009, under that floor. The class of 148 bytes takes one unit, so the pool holds 512 slots for
/// retired objects beside the 24 keys, the 8 PUTs and the spare.
#[test]
fn a_plan_refuses_what_it_cannot_hold_and_its_watermarks_count_an_object_of_both_caps_whole() {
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
        Plan::over(&shape, &[24], 24, 8, &asked).map(|plan| plan.host.owner.put.puts)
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
    let mixed = |keys, residents: &[u64]| {
        let shape = shaped(load, keys, &[(48, 241_011), (0, 8076)])?;
        Plan::over(&shape, residents, keys, 8, &asked).map(drop)
    };
    let filled = |resident, payload, placeable| {
        Err(format!(
            "keys: beside the population's {resident} units the payload's {payload} leave {placeable} placeable, under the watermark's 945"
        ))
    };
    assert_eq!(mixed(475, &[237, 238]), Ok(()));
    assert_eq!(mixed(475, &[238, 237]), filled(14_516, 15_492, 944));
    assert_eq!(mixed(470, &[235, 235]), Ok(()));
    assert_eq!(mixed(470, &[260, 210]), filled(15_760, 15_496, 0));
    for residents in [&[470][..], &[235, 234]] {
        let why = mixed(470, residents).expect_err("counts that are not the shape's");
        assert!(why.starts_with("residents: "), "{why}");
    }

    let shape = shaped(load, 24, &[(0, 253_888), (100, 48)]).unwrap();
    let plan = Plan::over(&shape, &[12, 12], 24, 8, &asked).unwrap();
    let storage = plan.storage().unwrap();
    assert_eq!(storage.pool().records().len(), 24 + 8 + 512 + 1);
    let terms = storage.floor_terms().unwrap();
    assert_eq!(terms.marks.unwrap().low_units, 1025);
    assert_eq!(terms.floor(8), Ok(1025));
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

/// The requests that the one client keeps in flight are held to the lesser of its two shares, with each figure of the case's
/// own. An owner that sets no small place apart has one share. A small share of none beside small places holds the client to
/// none.
#[test]
fn a_client_s_flights_are_held_to_the_lesser_of_its_two_shares() {
    for (small, client_small, flights) in [(0, 0, 11), (233, 116, 11), (8, 4, 4), (1, 0, 0)] {
        let places = Places {
            large: 23,
            small,
            client_large: 11,
            client_small,
        };
        assert_eq!(places.flights(), flights, "{places:?}");
    }
}

/// A plan's storage takes the members of its record that the fixture's volume and the rows above hold at one value, here
/// one read-ahead buffer and two metadata commands. A plan of zero passes holds the least three checkpoint slots.
#[test]
fn a_plan_s_storage_takes_its_record_s_members_and_its_layout_the_least_slots() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let planned = Plan::new(&shape, &[24], 24, 0).unwrap();
    assert_eq!(planned.layout.slots, 3);
    let plan = planned.restated("read_ahead", 1);
    let plan = plan.restated("metadata_commands", 2);
    let storage = plan.storage().unwrap();
    assert_eq!((storage.read_ahead, storage.metadata_commands), (1, 2));
}

/// A rig is held to the plan in each figure by itself, ahead of any store or driver. A plan of 4 reads and 1 metadata
/// command leaves a write one slot of a table of 8 beside 2 reservation commands, and the burst of a record that no host
/// plans is 8. So a record of that depth is carried by a rig of it, and one that states the plan's own depth is not. A
/// Report of 63 registrants takes 64 bytes and 64 for each, 4,160, past the reservation buffer's 4,096.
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
    let carried = |plan: &Plan, planner: &Planner, arena, limits| {
        plan.carried((shape.bytes, planner), arena, limits)
    };
    assert_eq!(carried(&plan, &planner, &arena, limits()), Ok(()));
    let few = plan.restated("read_commands", 4);
    let eight = few.restated("table_depth", 8);
    let shallow = Sim::shaped(&arena, eight.shape()).planner();
    assert_eq!(carried(&eight, &shallow, &arena, limits()), Ok(()));

    let halved = |pool: PoolSpec| PoolSpec {
        buffer_len: pool.buffer_len / 2,
        ..pool
    };
    let halves = plan.repooled(|pool| match pool.kind {
        PoolKind::ReadResponse => halved(pool),
        _ => pool,
    });
    let halves = halves.arena(TestPlatform::heap(4096)).unwrap();
    let half = halved(plan.host.arena.pool(PoolKind::ReadResponse));
    let cells = plan.repooled(|pool| match pool.kind {
        PoolKind::Maintenance => PoolSpec {
            count: pool.count + 1,
            ..pool
        },
        _ => pool,
    });
    let cell = cells.host.arena.pool(PoolKind::Maintenance);
    let crowd = ReservationLimits::new(63, 2, WINDOW_US / 2, WINDOW_US / 2).unwrap();
    let depth = plan.shape().values().table_depth;
    for (refused, named) in [
        (
            carried(&few, &shallow, &arena, limits()),
            format!("table depth: 8 where the shape's record states {depth}"),
        ),
        (
            carried(&plan, &planner, &halves, limits()),
            format!("the rig holds {half:?}"),
        ),
        (
            carried(&cells, &planner, &arena, limits()),
            format!("the plan asks {cell:?}"),
        ),
        (
            carried(&plan, &planner, &arena, crowd),
            "a Report of 4160 bytes".to_owned(),
        ),
    ] {
        let why = refused.expect_err(&named);
        assert!(why.contains(&named), "{why}");
    }
    let storage = plan.storage().unwrap();
    let taken = || {
        carried(&plan, &planner, &arena, limits())?;
        plan.attachable(&storage, &arena, (&planner, limits()))
    };
    let count = |kind| plan.host.arena.pool(kind).count as usize;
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
    let (storage, planned) = (plan.storage().unwrap(), plan.host.poll);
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
    let pools = PoolKind::ALL.map(|kind| plan.host.arena.pool(kind));
    let packets = plan.host.arena.pool(PoolKind::PacketReceive).count;
    assert!(packets > 0, "premise: the plan states its packets");
    for asked in pools.into_iter().filter(|pool| pool.count > 0) {
        let held = PoolSpec {
            count: asked.count + 1,
            ..asked
        };
        let more = plan.repooled(|pool| if pool == asked { held } else { pool });
        let arena = more.arena(TestPlatform::heap(4096)).unwrap();
        let planner = Sim::shaped(&arena, plan.shape()).planner();
        let carried = plan.carried((shape.bytes, &planner), &arena, limits());
        let why = format!("arena: the plan asks {asked:?}, and the rig holds {held:?}");
        assert_eq!(carried, Err(why));
    }
}

/// A rig whose arena lies on other memory nodes than the plan's is refused with both sets of nodes, and so is one on huge
/// pages of another size, where every pool of the arena is the plan's in count and length. The owner takes its buffers from
/// the rig's arena, so on other nodes it would run at another distance from its memory than the plan's owner does, and no
/// member of a record would show it. For the pages the case gives the plan the other size and keeps the rig's arena, since
/// an arena on pages of 1 GiB takes a whole one. Each arena here is a heap, which takes the nodes and the page size as they
/// are asked and places nothing by them, so the case is of the configuration alone.
#[test]
fn a_rig_whose_arena_lies_elsewhere_or_on_other_pages_than_the_plan_s_is_refused() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let pages = plan.host.arena.hugepage();
    let others = match pages {
        HugepageSize::TwoMiB => HugepageSize::OneGiB,
        HugepageSize::OneGiB => HugepageSize::TwoMiB,
    };
    let apart = plan.relaid(&[0, 1], pages, |pool| pool);
    let resized = plan.relaid(&[0], others, |pool| pool);
    let [own, apart] = [&plan, &apart].map(|plan| plan.arena(TestPlatform::heap(4096)).unwrap());
    let planner = Sim::shaped(&own, plan.shape()).planner();
    for (plan, arena, asked, held) in [
        (&plan, &apart, (vec![0], pages), (vec![0, 1], pages)),
        (&resized, &own, (vec![0], others), (vec![0], pages)),
    ] {
        for kind in PoolKind::ALL {
            let pools = (arena.config().pool(kind), plan.host.arena.pool(kind));
            assert_eq!(pools.0, pools.1, "premise: one set of pools");
        }
        let carried = plan.carried((shape.bytes, &planner), arena, limits());
        let why = format!(
            "arena: the plan asks nodes and pages of {asked:?}, and the rig holds {held:?}"
        );
        assert_eq!(carried, Err(why));
    }
}

/// Figures that every other check of the plan takes and that no attach does: a record with no read command, one that
/// reads eight buffers ahead where the product's bound is seven, one whose buffers of 4,096 bytes hold no whole chunk of
/// 8,192, in an arena of the same length, a tick with a zero field, which the plan states as well, and a budget of one byte.
/// A driver whose Report has another deadline than the plan was asked at is refused too: the host's table was planned for
/// the other one.
#[test]
fn a_plan_s_dry_attach_refuses_what_no_attach_takes() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let planned = Plan::new(&shape, &[24], 24, 8).unwrap();
    let dry = |plan: &Plan, change: fn(&mut Planner)| {
        let arena = plan.arena(TestPlatform::heap(4096))?;
        let mut planner = Sim::shaped(&arena, plan.shape()).planner();
        change(&mut planner);
        plan.carried((shape.bytes, &planner), &arena, limits())
            .map_err(|why| format!("premise: {why}"))?;
        plan.attachable(&plan.storage()?, &arena, (&planner, limits()))
    };
    assert_eq!(dry(&planned, |_| {}), Ok(()));
    let short = planned.restated("buffer_bytes", 4096);
    let short = short.repooled(|pool| match PoolKind::STORAGE.contains(&pool.kind) {
        true => PoolSpec {
            buffer_len: 4096,
            ..pool
        },
        false => pool,
    });
    let mut other = planned.clone();
    other.limits = ReservationLimits::new(8, 2, WINDOW_US / 4, WINDOW_US / 2).unwrap();
    let mut idle = planned.clone();
    idle.host.poll.validate_bytes = 0;
    for (refused, named) in [
        (dry(&other, |_| {}), "the plan was asked at "),
        (
            dry(&planned.restated("read_commands", 0), |_| {}),
            "ReadCommands",
        ),
        (dry(&planned.restated("read_ahead", 8), |_| {}), "ReadAhead"),
        (dry(&short, |_| {}), "ChunkLen"),
        (
            dry(&idle, |planner| planner.tick.validate_bytes = 0),
            "ZeroTickField",
        ),
        (dry(&planned, |planner| planner.budget = 1), "attach: "),
    ] {
        let why = refused.expect_err(named);
        assert!(why.starts_with("attach: ") && why.contains(named), "{why}");
    }
}
