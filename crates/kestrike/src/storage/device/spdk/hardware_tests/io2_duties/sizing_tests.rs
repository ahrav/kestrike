//! The plan of a duties' tenure at the workload's sizes.

use super::super::cell::ops::Class;
use super::super::cell::owner::Shape;
use super::super::cell::shape::Record;
use super::host_form;
use super::sizing::{Plan, RECORD};
use super::tenure::{capturing, timed};
use super::tenure_tests::limits;
use crate::bind::authority_tests::owner_setup;
use crate::failover::attachments::InstanceId;
use crate::failover::poll::Holder;
use crate::failover::records::{VolumeId, delta_blocks};
use crate::host::HostGate;
use crate::storage::{IO_UNIT, WorkBudget};

/// The sizes are those the kind's workload states: 64 GiB, 600,000 objects of four classes at equal weights, a
/// concurrency of 8, and 1,000 requests a second over 300 s with a miss share of 0.05, whose 15,000 misses fill keys
/// beside the population. The case states them, since the start tree holds no file of that workload. It plans the
/// misses' fills twice, for a second span.
///
/// The plan holds a journal block for each fill beside the suffix bounds' margins, a checkpoint slot for each of 128
/// passes, and payload for every object. Its storage holds a pool slot for each key, two for each PUT in flight and a
/// spare, carries no sequence arena, and runs the maintenance that the owner's turn asks of it. The duties run
/// captures under its policy, which admits a full pool. Its endpoint admits eight PUTs or eight GETs of one client at
/// once.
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
    let config = plan.endpoint().unwrap();
    assert_eq!((config.put.puts, config.put.peer_puts), (8, 8));
    assert!(config.peer_requests > 8 && config.peer_get_reserve > 0);

    let storage = plan.storage().unwrap();
    let slots = storage.pool().records().len();
    assert!(slots as u64 > shape.keys + 2 * 8, "{slots} pool slots");
    let policy = plan.policy(0).unwrap();
    let admitted = policy.n_max().min(policy.slot_bound());
    let admitted = admitted.min(policy.side_cap().entries);
    assert!(admitted >= slots, "{admitted} of {slots} pool slots");
    assert!(!storage.has_sequence_arena());
    let maintained = storage.maintain(&mut WorkBudget::new(config.maintain_work));
    assert!(maintained.is_ok(), "{maintained:?}");
    let setup = owner_setup();
    let (client, (_, host, _)) = crate::soak::gated_client(&setup.lock).unwrap();
    let binding = crate::failover::fresh::tests::local_record()
        .binding()
        .clone();
    let holder = Holder {
        volume: VolumeId::new(&binding.volume).unwrap(),
        host,
        instance: InstanceId::new(&binding.instance).unwrap(),
    };
    let (_, periods) = timed(limits()).unwrap();
    let gate = HostGate::qualified();
    std::thread::scope(|threads| {
        let cpus = storage.recovery.cpus;
        let lane = host_form::lane(&gate, threads, client, &storage, cpus).unwrap();
        let duties = capturing(&gate, lane, (holder, periods), (&plan, 0));
        let captures = duties.map(|duties| duties.captures().refused);
        assert_eq!(captures, Ok(Some(0)), "the duties under the plan's policy");
    });
}
