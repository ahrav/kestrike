//! The plan of a duties' tenure: at the workload's sizes, at the bounds of what it takes, and against a rig.

use super::super::cell::binding::filtered;
use super::super::cell::ops::Class;
use super::super::cell::owner::{CellRig, Shape, cpus_of};
use super::super::cell::shape::{Planner, Record, Values};
use super::super::cell::sim::Sim;
use super::super::gated::owner::WINDOW_US;
use super::host_form;
use super::sizing::{Asked, Plan, RECORD};
use super::tenure::{capturing, timed};
use super::tenure_tests::limits;
use crate::failover::records::delta_blocks;
use crate::host::{HostGate, Lane};
use crate::net::MAX_REQUEST_SLOTS;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::{
    BufferConfig, CpuSet, Decision, IO_UNIT, NodeMask, PoolKind, PoolSpec, ReservationLimits,
    WorkBudget, test_volume_with,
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

    /// This plan with `member` of its shape's record at `value`, whatever the host's side of it states there.
    pub(super) fn restated(&self, member: &str, value: u32) -> Self {
        let mut record = self.shape().record.as_ref().unwrap().json();
        record[member] = value.into();
        // The record's own digest and the pools' counts, which the arena states, are no members of the form that is read.
        let members = record.as_object_mut().unwrap();
        members.retain(|name, _| name != "sha256" && !name.ends_with("_buffers"));
        let mut plan = self.clone();
        plan.host.shape.record = Some(Record::parse(record.to_string().as_bytes()).unwrap());
        plan
    }

    /// This plan with each pool of its arena as `change` gives it.
    pub(super) fn repooled(&self, change: impl Fn(PoolSpec) -> PoolSpec) -> Self {
        let pools = PoolKind::ALL.map(|kind| self.host.arena.pool(kind));
        let pools = pools.into_iter().filter(|pool| pool.count > 0).map(change);
        let config = BufferConfig {
            hugepage: self.host.arena.hugepage(),
            nodes: NodeMask::from_nodes(&[0]).unwrap(),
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
/// passes, and payload for every object, a quarter of the keys in each class. Its storage carries the record's 16 read
/// operations over 4 commands, which back the endpoint's slots, admits an object of each class, holds a pool slot for
/// each key, for each PUT in flight and for each object that the retired allowance can hold, carries no sequence arena,
/// and runs the maintenance that the owner's turn asks of it. The duties take its policy, which admits a full pool.
/// Over the 20 response buffers of the shape's arena its endpoint grants a client ten slots: eight PUTs or eight GETs
/// at once, over a reply ring of ten entries, one for each slot, where the wire fixture's ring holds eight.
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
    let config = plan.endpoint(20).unwrap();
    assert_eq!((config.put.puts, config.put.peer_puts), (8, 8));
    assert_eq!(config.put.run_waiters, 8);
    assert_eq!((config.request_slots, config.peer_requests), (10, 10));
    assert_eq!((config.get_reserve, config.peer_get_reserve), (2, 2));
    assert_eq!((config.caps.slots, config.serve.slots), (10, 10));
    assert_eq!(config.serve.replies, 10, "one reply for each slot");

    let storage = plan.storage().unwrap();
    // The fixture's volume has 2 read operations over 2 commands, which would back 2 of the endpoint's 10 slots.
    let (reads, values) = (
        (storage.read_ops, storage.read_commands),
        plan.shape().values(),
    );
    assert_eq!(reads, (values.read_ops, values.read_commands));
    assert!(values.read_ops >= 10, "{values:?}");
    for class in &shape.classes {
        let decision = storage.decide_admission(Some(class.metadata), Some(class.body));
        assert!(
            matches!(decision, Decision::Admit(_)),
            "{class:?}: {decision:?}"
        );
    }
    // The largest object charges 59 units and the smallest 2, and the allowance holds a largest one for each PUT.
    let slots = storage.pool().records().len();
    let retired = 8 * 59 / 2;
    assert!(
        slots as u64 > shape.keys + 8 + retired,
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
    let duties = capturing(&gate, lane, (holder, periods), (&plan, 0));
    let captures = duties.map(|duties| duties.captures().refused);
    assert_eq!(captures, Ok(Some(0)), "the duties under the plan's policy");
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
/// CPUs 3, 7 and 11 with the owner on 7, so the storage's recovery takes 3 and 11. The thread's filter answers each
/// read of an affinity with `EINVAL`. A shape with no pair needs that read, and its plan names it in place of a panic.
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
        plan.storage().map(|storage| storage.recovery.cpus)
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
    assert_eq!(recovery(None), Ok(CpuSet::current().unwrap()));
}

/// A plan names each count that its layout or its endpoint cannot hold, on a volume of 64 MiB, 16,384 units.
///
/// - One extent takes 253,952 bytes of an object, metadata and body together, and one byte more is refused.
/// - Resident counts that do not sum to the shape's keys, or are not one for each class, are refused.
/// - An object of 241,059 bytes charges 59 units: 58 full ones hold 237,568 bytes, and the rest and the header take one
///   more. 260 of them charge 15,340, and the journal takes 516: a block for each of the 260 fills and margins of 256.
///   Those fit. The low watermark, one unit and twice the 8 PUTs' 472, takes 945 beside them and passes the volume.
/// - The prefix of the largest pass count passes the volume.
/// - 16 response buffers back 8 reads at two buffers a read, and the 8 PUTs leave a GET none of those slots. The class
///   of one whole extent comes this far.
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
    let planned = |keys, class, passes, record: &str| {
        let shape = small(keys, &[class], record)?;
        let plan = Plan::new(&shape, &[keys], keys, passes)?;
        plan.endpoint(16).map(drop)
    };
    for (refused, named) in [
        (planned(24, (64, 253_889), 8, RECORD), "classes: "),
        (planned(260, (48, 241_011), 8, RECORD), "keys: "),
        (planned(24, (48, 241_011), u32::MAX, RECORD), "bytes: "),
        (planned(24, (64, 253_888), 8, RECORD), "read_ops: 8 "),
    ] {
        let why = refused.expect_err(named);
        assert!(why.contains(named), "{why}");
    }
    let mixed = |keys, residents: &[u64]| {
        let shape = small(keys, &[(48, 241_011), (0, 8076)], RECORD)?;
        Plan::new(&shape, residents, keys, 8).map(drop)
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

    let shape = small(24, &[(0, 253_888), (100, 48)], RECORD).unwrap();
    let plan = Plan::new(&shape, &[12, 12], 24, 8).unwrap();
    let storage = plan.storage().unwrap();
    assert_eq!(storage.pool().records().len(), 24 + 8 + 512 + 1);
    let terms = storage.floor_terms().unwrap();
    assert_eq!(terms.marks.unwrap().low_units, 1025);
    assert_eq!(terms.floor(8), Ok(1025));
}

/// A plan takes the members of its record that the fixture's volume and the rows above hold at one value:
///
/// - A record of one read-ahead buffer and two metadata commands, over zero passes. The storage holds both, a read takes
///   three buffers, so 36 back 12 slots, 4 of them for GETs beside 8 PUTs, and the layout holds the least three slots.
/// - A record of 70,000 reads over as many buffers as its plan asks for backs more slots than the request table and the
///   wire take. The endpoint holds the table's 65,536 in each of its slot counts and 65,528 of them for GETs.
/// - A record of 2 MiB buffers would write twice the 1 MiB that the endpoint submits in a turn, and is refused.
#[test]
fn a_plan_takes_its_record_s_members_and_holds_its_endpoint_to_the_request_table() {
    let shape = small(24, &[(48, 241_011)], RECORD).unwrap();
    let planned = Plan::new(&shape, &[24], 24, 0).unwrap();
    assert_eq!(planned.layout.slots, 3);
    let plan = planned.restated("read_ahead", 1);
    let plan = plan.restated("metadata_commands", 2);
    let storage = plan.storage().unwrap();
    assert_eq!((storage.read_ahead, storage.metadata_commands), (1, 2));
    let config = plan.endpoint(36).unwrap();
    assert_eq!((config.request_slots, config.get_reserve), (12, 4));

    let plan = planned.restated("read_ops", 70_000);
    let config = plan.endpoint(u32::MAX).unwrap();
    assert_eq!(MAX_REQUEST_SLOTS, 65_536);
    let slots = [
        config.request_slots,
        config.peer_requests,
        config.caps.slots,
        config.serve.slots,
    ];
    assert_eq!(slots, [65_536; 4]);
    let reserves = (config.get_reserve, config.peer_get_reserve);
    assert_eq!(reserves, (65_528, 65_528));

    let plan = planned.restated("buffer_bytes", 2 << 20);
    let why = plan.endpoint(20).expect_err("a write past a turn's bytes");
    let named = "buffer_bytes: a write of 2097152 bytes passes the endpoint's 1048576 a turn";
    assert_eq!(why, named);
}

/// A rig is held to the plan in each figure by itself, ahead of any store or driver. A plan of 4 reads and 1 metadata
/// command leaves a write one slot of a table of 8 beside 2 reservation commands, and the burst of a record that no host
/// plans is 8. So a record of that depth is carried by a rig of it, and one that states the plan's own depth is not. A
/// Report of 63 registrants takes 64 bytes and 64 for each, 4,160, past the reservation buffer's 4,096.
///
/// Buffers that another holder has refuse the rig where a step of the open needs them: one response buffer at the plan's
/// own check, since the owner's start asks for every one, and all of the maintenance or of the reservation buffers at the
/// dry attach, which asks for one free buffer a command. One lent receive buffer comes back to its pool and refuses
/// nothing. With all of them lent the fencer has none for its activation block, and the plan's own check refuses the rig.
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
    for (kind, lent, named) in [
        (PoolKind::ReadResponse, 1, Some(short.as_str())),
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

/// Figures that every other check of the plan takes and that no attach does: a record with no read command, one that
/// reads eight buffers ahead where the product's bound is seven, one whose buffers of 4,096 bytes hold no whole chunk of
/// 8,192, in an arena of the same length, a tick with a zero field, and a budget of one byte.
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
    for (refused, named) in [
        (
            dry(&planned.restated("read_commands", 0), |_| {}),
            "ReadCommands",
        ),
        (dry(&planned.restated("read_ahead", 8), |_| {}), "ReadAhead"),
        (dry(&short, |_| {}), "ChunkLen"),
        (
            dry(&planned, |planner| planner.tick.validate_bytes = 0),
            "ZeroTickField",
        ),
        (dry(&planned, |planner| planner.budget = 1), "attach: "),
    ] {
        let why = refused.expect_err(named);
        assert!(why.starts_with("attach: ") && why.contains(named), "{why}");
    }
}
