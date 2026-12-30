//! The plan of a duties' tenure: at the workload's sizes, at the bounds of what it takes, and against a rig.

use super::super::cell::binding::filtered;
use super::super::cell::ops::Class;
use super::super::cell::owner::{CellRig, Shape, cpus_of};
use super::super::cell::shape::{Planner, Record};
use super::super::cell::sim::Sim;
use super::super::gated::owner::WINDOW_US;
use super::host_form;
use super::sizing::{Plan, RECORD};
use super::tenure::{capturing, timed};
use super::tenure_tests::limits;
use crate::failover::records::delta_blocks;
use crate::host::{HostGate, Lane};
use crate::net::MAX_REQUEST_SLOTS;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::{
    CpuSet, Decision, IO_UNIT, PoolKind, ReservationLimits, WorkBudget, test_volume_with,
};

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
    let reads = (storage.read_ops, storage.read_commands);
    assert_eq!(reads, (16, 4), "the storage's reads and their commands");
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
        let formed = host_form::volume_on(cpus, payload, units, slots);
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
/// - A record that asks joined writes is refused, since the plan's storage joins none. The start commit's record
///   refuses the member itself.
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
/// The last shape's largest metadata, 48 bytes, and its largest body, 253,952, come from two classes. An object of both
/// spans two extents: 63 units for the full one, 62 of payload and one of header, and one for the 48 bytes. Eight PUTs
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
    let joined = RECORD.replace('}', r#","write_join":16384}"#);
    for (refused, named) in [
        (planned(24, (48, 253_905), 8, RECORD), "classes: "),
        (planned(260, (48, 241_011), 8, RECORD), "keys: "),
        (planned(24, (48, 241_011), u32::MAX, RECORD), "bytes: "),
        (planned(24, (48, 241_011), 8, &joined), "write_join"),
        (planned(24, (48, 253_904), 8, RECORD), "read_ops: 8 "),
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

    let shape = small(24, &[(0, 253_952), (48, 100)], RECORD).unwrap();
    let plan = Plan::new(&shape, &[12, 12], 24, 8).unwrap();
    let storage = plan.storage().unwrap();
    assert_eq!(storage.pool().records().len(), 24 + 8 + 512 + 1);
    let terms = storage.floor_terms().unwrap();
    assert_eq!(terms.marks.unwrap().low_units, 1025);
    assert_eq!(terms.floor(8), Ok(1025));
}

/// `RECORD` with `member`, a name and a value, in the place of the one that the record states under that name.
fn restated(name: &str, value: u32) -> String {
    let mut record: serde_json::Value = serde_json::from_str(RECORD).unwrap();
    record[name] = value.into();
    record.to_string()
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
    let mut record: serde_json::Value = serde_json::from_str(RECORD).unwrap();
    (record["read_ahead"], record["metadata_commands"]) = (1.into(), 2.into());
    let shape = small(24, &[(48, 241_011)], &record.to_string()).unwrap();
    let plan = Plan::new(&shape, &[24], 24, 0).unwrap();
    assert_eq!(plan.layout.slots, 3);
    let storage = plan.storage().unwrap();
    assert_eq!((storage.read_ahead, storage.metadata_commands), (1, 2));
    let config = plan.endpoint(36).unwrap();
    assert_eq!((config.request_slots, config.get_reserve), (12, 4));

    let shape = small(24, &[(48, 241_011)], &restated("read_ops", 70_000)).unwrap();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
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

    let shape = small(24, &[(48, 241_011)], &restated("buffer_bytes", 2 << 20)).unwrap();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let why = plan.endpoint(20).expect_err("a write past a turn's bytes");
    let named = "buffer_bytes: a write of 2097152 bytes passes the endpoint's 1048576 a turn";
    assert_eq!(why, named);
}

/// A rig is held to the plan in each figure by itself, ahead of any store or driver. The plan's 4 reads, 1 metadata
/// command and 2 reservation commands leave a write one slot of a table of 8, whose burst is 8, so a record of that depth
/// is carried by a rig of it, and `RECORD`, which states 16, is not. A Report of 63 registrants takes 64 bytes and 64 for
/// each, 4,160, past the reservation buffer's 4,096. The arena of `RECORD` holds one maintenance buffer.
///
/// A buffer that another holder has refuses the rig where a step of the open needs it: a response buffer at the plan's
/// own check, since the owner's start asks for every one, and a maintenance or a reservation buffer at the dry attach,
/// which asks for one free buffer a command. One lent receive buffer comes back to its pool and refuses nothing. With
/// all 40 of them lent the fencer has none for its activation block, and the plan's own check refuses the rig.
#[test]
fn a_rig_is_carried_at_its_record_s_figures_and_with_the_buffers_its_open_needs() {
    let planned = |record: &str| {
        let shape = small(24, &[(48, 241_011)], record).unwrap();
        (Plan::new(&shape, &[24], 24, 8).unwrap(), shape)
    };
    let (plan, shape) = planned(RECORD);
    let arena = shape.arena(TestPlatform::heap(4096));
    let planner = Sim::shaped(&arena, &shape).planner();
    let shallow = Planner {
        table_depth: 8,
        ..planner
    };
    let carried = |plan: &Plan, planner: &Planner, arena, limits| {
        plan.carried((shape.bytes, planner), arena, limits)
    };
    assert_eq!(carried(&plan, &planner, &arena, limits()), Ok(()));
    let (eight, _) = planned(&restated("table_depth", 8));
    assert_eq!(carried(&eight, &shallow, &arena, limits()), Ok(()));

    let long = restated("buffer_bytes", 32_768);
    let long = planned(&long).1.arena(TestPlatform::heap(4096));
    let (cells, _) = planned(&restated("metadata_commands", 2));
    let crowd = ReservationLimits::new(63, 2, WINDOW_US / 2, WINDOW_US / 2).unwrap();
    for (refused, named) in [
        (
            carried(&plan, &shallow, &arena, limits()),
            "table depth: 8 where the shape's record states 16",
        ),
        (
            carried(&plan, &planner, &long, limits()),
            "buffer_len: 32768",
        ),
        (
            carried(&cells, &planner, &arena, limits()),
            "asks PoolSpec { kind: Maintenance, count: 2",
        ),
        (
            carried(&plan, &planner, &arena, crowd),
            "a Report of 4160 bytes",
        ),
    ] {
        let why = refused.expect_err(named);
        assert!(why.contains(named), "{why}");
    }
    let storage = plan.storage().unwrap();
    let taken = || {
        carried(&plan, &planner, &arena, limits())?;
        plan.attachable(&storage, &arena, (&planner, limits()))
    };
    for (kind, named) in [
        (PoolKind::ReadResponse, Some("arena: 19 of 20 response ")),
        (PoolKind::Maintenance, Some("attach: ")),
        (PoolKind::Reservation, Some("attach: ")),
        (PoolKind::ReceiveWrite, None),
    ] {
        let held = arena.pools().acquire(kind).unwrap();
        match (taken(), named) {
            (Err(why), Some(named)) => assert!(why.starts_with(named), "{kind:?}: {why}"),
            (taken, named) => assert_eq!((taken, named), (Ok(()), None), "{kind:?}"),
        }
        drop(held);
        assert_eq!(taken(), Ok(()), "{kind:?} back");
    }
    let lent: Vec<_> =
        std::iter::from_fn(|| arena.pools().acquire(PoolKind::ReceiveWrite).ok()).collect();
    let none = "arena: no receive buffer is free".to_owned();
    assert_eq!((lent.len(), taken()), (40, Err(none)));
}

/// Figures that every other check of the plan takes and that no attach does: a record with no read command, one that
/// reads eight buffers ahead where the product's bound is seven, one whose buffers of 4,096 bytes hold no whole chunk of
/// 8,192, in an arena of the same record, a tick with a zero field, and a budget of one byte.
#[test]
fn a_plan_s_dry_attach_refuses_what_no_attach_takes() {
    let dry = |record: &str, change: fn(&mut Planner)| {
        let shape = small(24, &[(48, 241_011)], record)?;
        let plan = Plan::new(&shape, &[24], 24, 8)?;
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut planner = Sim::shaped(&arena, &shape).planner();
        change(&mut planner);
        plan.carried((shape.bytes, &planner), &arena, limits())
            .map_err(|why| format!("premise: {why}"))?;
        plan.attachable(&plan.storage()?, &arena, (&planner, limits()))
    };
    assert_eq!(dry(RECORD, |_| {}), Ok(()));
    for (refused, named) in [
        (dry(&restated("read_commands", 0), |_| {}), "ReadCommands"),
        (dry(&restated("read_ahead", 8), |_| {}), "ReadAhead"),
        (dry(&restated("buffer_bytes", 4096), |_| {}), "ChunkLen"),
        (
            dry(RECORD, |planner| planner.tick.validate_bytes = 0),
            "ZeroTickField",
        ),
        (dry(RECORD, |planner| planner.budget = 1), "attach: "),
    ] {
        let why = refused.expect_err(named);
        assert!(why.starts_with("attach: ") && why.contains(named), "{why}");
    }
}
