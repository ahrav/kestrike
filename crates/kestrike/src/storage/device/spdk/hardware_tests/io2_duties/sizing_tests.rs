//! The plan of a duties' tenure at the workload's sizes.

use super::super::cell::binding::filtered;
use super::super::cell::ops::Class;
use super::super::cell::owner::{Shape, cpus_of};
use super::super::cell::shape::Record;
use super::sizing::{Plan, RECORD};
use super::tenure::{capturing, timed};
use super::tenure_tests::limits;
use crate::failover::records::delta_blocks;
use crate::host::{HostGate, Lane};
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::{CpuSet, Decision, IO_UNIT, WorkBudget};

/// The sizes are those the kind's workload states: 64 GiB, 600,000 objects of four classes at equal weights, a
/// concurrency of 8, and 1,000 requests a second over 300 s with a miss share of 0.05. Its misses fill keys beside the
/// population, 15,000 of them in the mean; a drawn tape can hold more. The case states the sizes, since the start tree
/// holds no file of that workload. It plans the misses' fills twice, for a second span.
///
/// The plan holds a journal block for each fill beside the suffix bounds' margins, a checkpoint slot for each of 128
/// passes, and payload for every object. Its storage carries the record's 16 read operations over 4 commands, which
/// back the endpoint's slots, admits an object of each class, holds a pool slot for each key, for each PUT in flight and
/// for each object that the retired allowance can hold, carries no sequence arena, and runs the maintenance that the
/// owner's turn asks of it. The duties run captures under its policy, which admits a full pool. Over the 20 response
/// buffers of the shape's arena its endpoint grants a client ten slots: eight PUTs or eight GETs at once.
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
    let plan = Plan::new(&shape, fills, PASSES).unwrap();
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
    assert_eq!((config.peer_requests, config.peer_get_reserve), (10, 2));
    assert_eq!((config.caps.slots, config.serve.slots), (10, 10));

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
fn small(keys: u64, sizes: &[(usize, usize)], record: &str) -> Result<Shape, String> {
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

/// A shape that states its CPU pair has its storage built on a thread whose affinity does not read. The pair is made of
/// CPUs 3, 7 and 11 with the owner on 7, so the storage's recovery takes 3 and 11. The thread's filter answers each
/// read of an affinity with `EINVAL`. A shape with no pair takes the fixture's read, and its storage panics there.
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
        let plan = Plan::new(&Shape { cpus, ..shape }, 24, 8)?;
        plan.storage().map(|storage| storage.recovery.cpus)
    };
    let filtered = std::thread::spawn(move || {
        filtered(&filter);
        let read = CpuSet::current().map_err(|error| error.raw_os_error());
        let unpaired = std::panic::catch_unwind(|| recovery(None));
        (read, recovery(Some(pair)), unpaired.is_err())
    });
    let (read, paired, unpaired) = filtered.join().unwrap();
    assert_eq!(read, Err(Some(libc::EINVAL)), "premise: the filter answers");
    assert_eq!(paired, Ok(CpuSet::from_cpus(&[3, 11]).unwrap()));
    assert!(unpaired, "a shape with no pair read no affinity");
}

/// A plan names each count that its layout or its endpoint cannot hold, on a volume of 64 MiB, 16,384 units.
///
/// - One extent takes 253,952 bytes of an object, and one byte more is refused.
/// - An object of 241,059 bytes charges 59 units: 58 full ones hold 237,568 bytes, and the rest and the header take one
///   more. 260 of them charge 15,340, and the journal takes 516: a block for each of the 260 fills and margins of 256.
///   Those fit. The low watermark, one unit and twice the 8 PUTs' 472, takes 945 beside them and passes the volume.
/// - The prefix of the largest pass count passes the volume.
/// - A record that asks joined writes is refused, since the plan's storage joins none. The start commit's record
///   refuses the member itself.
/// - 16 response buffers back 8 reads at two buffers a read, and the 8 PUTs leave a GET none of those slots. The class
///   of one whole extent comes this far.
/// - Two classes of 59 units and of 2 an object hold 30.5 in the mean, and the watermark stands at 945 as above. The
///   prefix takes 896 units of the volume's 16,384 at 476 keys and at 477: the slots' 161, a block for each fill and
///   margins of 256, rounded up to four. The 15,488 units left hold the 14,518 of 476 keys beside the watermark and not
///   the 14,549 of 477. Counted at the smaller class, 477 keys would take 954.
///
/// The last shape's largest metadata, 48 bytes, and its largest body, 253,952, come from two classes. An object of both
/// spans two extents: 63 units for the full one, 62 of payload and one of header, and one for the 48 bytes. Eight PUTs
/// hold 512, so the watermark and the owner's floor stand at 1 + 512 + 512. Counted by its first extent alone, the
/// watermark would be 1,009, under that floor.
#[test]
fn a_plan_refuses_what_it_cannot_hold_and_its_watermarks_count_an_object_of_both_caps_whole() {
    let planned = |keys, class, passes, record: &str| {
        let shape = small(keys, &[class], record)?;
        Plan::new(&shape, keys, passes)?.endpoint(16).map(drop)
    };
    let joined = RECORD.replace('}', r#","write_join":16384}"#);
    for (refused, named) in [
        (planned(24, (0, 253_953), 8, RECORD), "classes: "),
        (planned(260, (48, 241_011), 8, RECORD), "keys: "),
        (planned(24, (48, 241_011), u32::MAX, RECORD), "bytes: "),
        (planned(24, (48, 241_011), 8, &joined), "write_join"),
        (planned(24, (0, 253_952), 8, RECORD), "read_ops: 8 "),
    ] {
        let why = refused.expect_err(named);
        assert!(why.contains(named), "{why}");
    }
    let mixed = |keys| {
        let shape = small(keys, &[(48, 241_011), (0, 8076)], RECORD)?;
        Plan::new(&shape, keys, 8).map(drop)
    };
    let filled =
        "keys: the population's 14549 units and the watermark's 945 pass the payload's 15488";
    assert_eq!(mixed(476), Ok(()));
    assert_eq!(mixed(477), Err(filled.to_owned()));

    let shape = small(24, &[(48, 100), (0, 253_952)], RECORD).unwrap();
    let storage = Plan::new(&shape, 24, 8).unwrap().storage().unwrap();
    let terms = storage.floor_terms().unwrap();
    assert_eq!(terms.marks.unwrap().low_units, 1025);
    assert_eq!(terms.floor(8), Ok(1025));
}
