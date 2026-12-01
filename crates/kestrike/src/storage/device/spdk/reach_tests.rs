use super::super::acceptance::{DeviceAcceptance, Mechanism, SupplyVerdict, assume_supplies};
use super::attach_tests::{CONFIG, bind_driver};
use super::disk::{SpdkAttachError, SpdkDisk, attached};
use super::disk_tests::{Call, SCRIPT, Scripted, calls, ready_masks};
use crate::bind::authority_tests::Setup;
use crate::bind::{DEVICE_LOCKS, DeviceKind, DeviceLock, OwnerLock};
use crate::native::{ArenaRegistration, Environment, registration_tests};
use crate::storage::device::disk::{CommandToken, CompletionSink, DmaRange, RefusalReason};
use crate::storage::device::{Live, recorded_attach};
use crate::storage::{DeviceRange, Disk, Fenced, OpenReason, PoolKind, ReservationLimits};

const LEN: u32 = 4096;

const FACTS: &str = "attach_facts=identity,vfio-pci,device-lock,connect statement_facts=ready";

const LOCAL: [(usize, DeviceKind); 3] = [
    (1, DeviceKind::Nvme),
    (2, DeviceKind::Hdd),
    (3, DeviceKind::Hdd),
];

fn limits() -> ReservationLimits {
    ReservationLimits::new(2, 2, 10, 10).unwrap()
}

fn ready_reads(count: usize) {
    SCRIPT.with_borrow_mut(|script| {
        script.registers.clear();
        script
            .registers
            .extend(std::iter::repeat_n(ready_masks(), count));
    });
}

fn attach<'l>(
    setup: &Setup,
    lock: &'l OwnerLock,
    registration: &mut ArenaRegistration<'_>,
) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    SpdkDisk::<Scripted>::attach_restart(
        setup.host(),
        lock,
        registration,
        CONFIG,
        crate::failover::assignment_tests::record(),
        limits(),
    )
}

/// `device_commands` counts read, write and reservation submissions in the native call log.
fn device_commands(log: &[Call]) -> usize {
    let commands = [Call::Submit, Call::Register, Call::Report, Call::Acquire];
    log.iter().filter(|call| commands.contains(call)).count()
}

fn read(disk: &mut SpdkDisk<'_, Scripted>, memory: DmaRange) -> Result<(), RefusalReason> {
    let device = DeviceRange::new(0, LEN).unwrap();
    // SAFETY: a refused read leaves `memory` with the caller; an accepted one holds it until the caller picks its
    // terminal, and each caller's buffer outlives the driver.
    unsafe { disk.submit_read(CommandToken::from_raw(7), device, memory) }
        .map_err(|refusal| refusal.reason)
}

fn finish(mut disk: SpdkDisk<'_, Scripted>, mut registration: ArenaRegistration<'_>) {
    SCRIPT.with_borrow_mut(|script| script.registers.clear());
    let stopped = (0..4).any(|_| disk.quiesce() == crate::storage::QuiesceStatus::Stopped);
    assert!(stopped, "the driver stops");
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    assert!(disk.detach(&registration_tests::undone(registration)));
}

#[test]
fn a_single_reach_attach_accepts_s3_on_its_five_facts_with_no_host_identifier_or_get_features() {
    for (row, kind) in LOCAL {
        let bdf = format!("0000:5d:1a.{row}");
        let setup = recorded_attach(row, Live::Recorded, &bdf);
        let _assumed = assume_supplies(kind);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let disk = attach(&setup, &setup.lock, &mut registration).unwrap();
        let record = disk.acceptance();
        assert!(record.accepted(), "row {row}: {record}");
        assert_eq!(
            record.ownership().verdict(),
            SupplyVerdict::Accepted(Mechanism::SingleReach)
        );
        let text = record.to_string();
        let s3 = text.lines().find(|line| line.starts_with("S3 ")).unwrap();
        assert!(
            s3.starts_with("S3 Mechanism::SingleReach ") && s3.ends_with(FACTS),
            "row {row}: {s3}"
        );
        let log = calls();
        assert!(
            log.contains(&Call::AllocQpair) && !log.contains(&Call::GetFeature),
            "row {row}: {log:?}"
        );
        let host_id = SCRIPT.with_borrow(|script| script.connected.as_ref().map(|(id, _)| *id));
        assert_eq!(host_id, Some([0; 16]), "row {row}");
        assert_eq!(disk.reservation_limits(), None, "row {row}");
        assert!(disk.medium_withheld(), "row {row}");
        ready_reads(1);
        assert!(disk.single_reach().is_some(), "row {row}");
        assert_eq!(device_commands(&calls()), 0, "row {row}");
        finish(disk, registration);
    }
}

#[test]
fn the_statement_s_gate_value_opens_the_medium_for_the_driver_s_own_pair_alone() {
    let bdf = "0000:5d:1b.0";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    disk.enable_reservations(&registration).unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let memory = buffer.range(LEN).unwrap();
    assert_eq!(read(&mut disk, memory), Err(RefusalReason::NotVerified));
    let foreign = crate::storage::gate_fixture::foreign();
    assert_ne!(foreign, disk.own());
    ready_reads(2);
    let minted = disk
        .single_reach()
        .map(|reach| Fenced::single_reach(&reach, foreign));
    disk.admit_medium(&minted.expect("the driver states single reach"));
    assert!(disk.medium_withheld());
    assert_eq!(read(&mut disk, memory), Err(RefusalReason::NotVerified));
    assert_eq!(device_commands(&calls()), 0);
    let own = disk.own();
    let minted = disk
        .single_reach()
        .map(|reach| Fenced::single_reach(&reach, own));
    disk.admit_medium(&minted.expect("the driver states single reach"));
    assert!(!disk.medium_withheld());
    let register = crate::storage::ReservationCommand::Register { new: own.key };
    // SAFETY: the driver refuses the command before any native call can reach `memory`.
    let reserved = unsafe { disk.submit_reservation(CommandToken::from_raw(8), register, memory) };
    assert_eq!(
        reserved.map_err(|refusal| refusal.reason),
        Err(RefusalReason::Unsupported)
    );
    assert_eq!(read(&mut disk, memory), Ok(()));
    assert_eq!(device_commands(&calls()), 1);
    let mut done = Vec::with_capacity(1);
    for _ in 0..16 {
        if !done.is_empty() {
            break;
        }
        disk.pick_completions(&mut CompletionSink::new(&mut done, 1));
    }
    assert_eq!(done.len(), 1, "the read completes");
    finish(disk, registration);
    drop(buffer);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Falsified {
    Nothing,
    Verdict,
    DeviceLock,
    Ready,
    Foreign,
}

struct Ungated;

impl Drop for Ungated {
    fn drop(&mut self) {
        crate::storage::volume::UNGATED.set(true);
    }
}

fn gate_arena() -> crate::storage::BufferArena<crate::storage::test_platform::TestPlatform> {
    let pools = [
        PoolKind::ReadResponse,
        PoolKind::ReceiveWrite,
        PoolKind::Maintenance,
    ]
    .map(|kind| crate::storage::PoolSpec {
        kind,
        count: 8,
        buffer_len: 16384,
    });
    let config = crate::storage::BufferConfig {
        hugepage: crate::storage::HugepageSize::TwoMiB,
        nodes: crate::storage::NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .unwrap();
    crate::storage::BufferArena::initialize(
        &config,
        crate::storage::test_platform::TestPlatform::heap(4096),
        &mut crate::storage::EngineBudget::new(usize::MAX),
    )
    .unwrap()
}

fn gate_over(falsified: Falsified, index: usize) -> (crate::storage::MetadataOutcome, Vec<Call>) {
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::{ServingAuthority, Volume};
    let bdf = format!("0000:5d:1c.{index}");
    let setup = recorded_attach(1, Live::Recorded, &bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let _ungated = Ungated;
    crate::storage::volume::UNGATED.set(false);
    let (env, arena) = (Environment::detached(), gate_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    disk.enable_reservations(&registration).unwrap();
    let geometry = disk.geometry();
    disk.set_facts(crate::storage::volume_fixture::facts_for(
        geometry.capacity,
        geometry.max_transfer,
    ));
    let mut pair = disk.own();
    match falsified {
        Falsified::Nothing => {}
        Falsified::Verdict => {
            let record = disk.acceptance();
            let row = [
                Some(Mechanism::CompletionWithoutVolatileCache),
                Some(Mechanism::IdentifyAtomicUnit),
                None,
                Some(Mechanism::ControlPlaneListing),
            ];
            let (identity, facts) = (record.identity().clone(), disk.attach_facts().cloned());
            let refused = DeviceAcceptance::with_row(
                DeviceKind::Nvme,
                row,
                identity.address,
                identity.model,
                identity.pci,
                &facts.unwrap(),
                true,
            );
            disk.set_acceptance(refused);
        }
        Falsified::DeviceLock => drop(disk.take_device_lock().expect("the attach holds the lock")),
        Falsified::Ready => {}
        Falsified::Foreign => pair = crate::storage::gate_fixture::foreign(),
    }
    if falsified == Falsified::Ready {
        SCRIPT.with_borrow_mut(|script| script.registers.clear());
    } else {
        ready_reads(512);
    }
    let before = calls().len();
    let storage = crate::storage::owner_fixture::hardware_storage_on(512 << 10, 3 * 16384, 64);
    let authority = ServingAuthority::fixture_pair_under(
        crate::storage::gate_fixture::limits(),
        crate::storage::next_session(),
        pair,
    );
    let mut volume = Volume::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        authority,
        8,
        crate::storage::volume_fixture::TICK,
        &mut crate::storage::EngineBudget::new(usize::MAX),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let mut out = Vec::with_capacity(16);
    for _ in 0..32 {
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    let outcome = volume.metadata_outcome();
    (outcome, calls()[before..].to_vec())
}

#[test]
fn the_single_reach_gate_over_the_native_driver_opens_the_medium_for_the_driver_s_own_pair() {
    let (outcome, log) = gate_over(Falsified::Nothing, 0);
    assert!(
        !matches!(outcome, crate::storage::MetadataOutcome::Unfenced(_)),
        "{outcome:?}"
    );
    assert!(
        log.contains(&Call::Submit),
        "the probes follow the gate: {log:?}"
    );
    let commands = [Call::Register, Call::Report, Call::Acquire];
    assert!(!commands.iter().any(|call| log.contains(call)), "{log:?}");
}

#[test]
fn each_of_the_five_facts_made_false_alone_leaves_no_statement_and_no_medium_command() {
    use crate::storage::{GateRefusal, MetadataOutcome};
    let cases = [
        (Falsified::Verdict, GateRefusal::Unsupported),
        (Falsified::DeviceLock, GateRefusal::Unsupported),
        (Falsified::Ready, GateRefusal::Unsupported),
        (Falsified::Foreign, GateRefusal::NotHolder),
    ];
    for (index, (falsified, refusal)) in cases.into_iter().enumerate() {
        let (outcome, log) = gate_over(falsified, index + 1);
        assert_eq!(outcome, MetadataOutcome::Unfenced(refusal), "{falsified:?}");
        assert_eq!(device_commands(&log), 0, "{falsified:?}: {log:?}");
    }
    let bdf = "0000:5d:1c.6";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    ready_reads(2);
    assert!(
        disk.single_reach().is_some(),
        "premise: the driver states single reach"
    );
    assert_eq!(disk.quiesce(), crate::storage::QuiesceStatus::Pending);
    assert!(
        disk.single_reach().is_none(),
        "a quiesce ends the statement"
    );
    assert_eq!(device_commands(&calls()), 0);
    finish(disk, registration);
}

#[test]
fn an_attach_whose_identity_kernel_driver_or_device_lock_fails_leaves_no_driver_and_no_device_command()
 {
    let mut wrong = Vec::new();
    for index in 0..3 {
        let bdf = format!("0000:5d:1d.{index}");
        let live = match index {
            0 => Live::Serial("AWS0000000000000000"),
            _ => Live::Recorded,
        };
        let setup = recorded_attach(1, live, &bdf);
        let _assumed = assume_supplies(DeviceKind::Nvme);
        let host = setup.host();
        let held = match index {
            1 => {
                std::fs::remove_file(host.pci(&bdf).join("driver")).unwrap();
                bind_driver(host, &bdf, "nvme");
                None
            }
            2 => Some(
                DeviceLock::acquire(&host.under_root(std::path::Path::new(DEVICE_LOCKS)), &bdf)
                    .unwrap(),
            ),
            _ => None,
        };
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let refused = attach(&setup, &setup.lock, &mut registration).err();
        let expected = match index {
            0 => matches!(refused, Some(SpdkAttachError::Identity(_))),
            1 => refused == Some(SpdkAttachError::KernelBinding),
            _ => refused == Some(SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock)),
        };
        if !expected || device_commands(&calls()) != 0 || attached().contains(&bdf) {
            wrong.push(format!("{index}: {refused:?} {:?}", calls()));
        }
        drop(held);
    }
    assert_eq!(wrong, Vec::<String>::new());
}

fn second_open(bdf: &str, planted: bool) {
    let owner = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = attach(&owner, &owner.lock, &mut registration).unwrap();
    let before = calls();
    let same = OwnerLock::acquire(&owner.state)
        .map(drop)
        .map_err(|error| error.kind());
    assert_eq!(same, Err(std::io::ErrorKind::WouldBlock));
    let reason = OpenReason::OwnerLock(std::io::ErrorKind::WouldBlock);
    assert_eq!(reason.to_string(), "OpenReason::OwnerLock error=WouldBlock");
    let other = Setup::new();
    std::fs::copy(owner.state.join("mappings"), other.state.join("mappings")).unwrap();
    let host = if planted {
        bind_driver(other.host(), bdf, crate::bind::VFIO);
        other.host()
    } else {
        owner.host()
    };
    let (second_env, second_arena) = (Environment::detached(), registration_tests::new_arena());
    let mut second = registration_tests::ready(&second_env, &second_arena);
    assert!(attached().remove(bdf));
    let refused = SpdkDisk::<Scripted>::attach_restart(
        host,
        &other.lock,
        &mut second,
        CONFIG,
        crate::failover::assignment_tests::record(),
        limits(),
    )
    .err();
    attached().insert(bdf.to_owned());
    let reached_connect = calls()[before.len()..].contains(&Call::Connect);
    assert!(
        !reached_connect,
        "the second open passed the device lock: {refused:?}"
    );
    assert_eq!(
        refused,
        Some(SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock))
    );
    assert_eq!(calls(), before, "neither second open reaches a native call");
    finish(disk, registration);
    let locks = owner.host().under_root(std::path::Path::new(DEVICE_LOCKS));
    DeviceLock::acquire(&locks, bdf).expect("the detach released the device lock");
}

#[test]
fn a_second_open_ends_at_the_owner_lock_or_the_device_lock_with_no_device_command() {
    second_open("0000:5d:1e.0", false);
}

#[test]
#[should_panic(expected = "the second open passed the device lock")]
fn negative_control_a_device_lock_under_another_host_root_lets_the_second_open_through() {
    second_open("0000:5d:1e.1", true);
}

type Run<'l> = (
    Result<(), crate::failover::single_reach::SingleReachCheck>,
    Option<SpdkDisk<'l, Scripted>>,
);

fn restart_over_native<'l>(
    store: &crate::storage::store::sim::Shared,
    connect: impl FnOnce() -> crate::storage::device::connect::Connected<SpdkDisk<'l, Scripted>>,
    arena: &crate::storage::BufferArena<crate::storage::test_platform::TestPlatform>,
) -> Run<'l> {
    use crate::failover::single_reach::tests::{instance, restart_for};
    use crate::host::fencer::{Fencer, Release};
    let gate = crate::host::HostGate::qualified();
    let mut fencer = Fencer::single_reach(
        &gate,
        &crate::bind::NvmeBinding {
            kind: DeviceKind::Nvme,
            ..crate::bind::mappings_tests::sample(None).nvme.unwrap()
        },
        connect,
        arena,
    )
    .expect("nvme is recorded as single-reach");
    let holder = crate::failover::restart::tests::restart().holder;
    let run = restart_for(holder, instance())
        .run(
            &mut crate::storage::store_tests::client(store),
            &crate::failover::restart::tests::sample(),
            &mut fencer,
        )
        .map(drop)
        .map_err(|refused| refused.check);
    let disk = match fencer.release() {
        Release::Driver(disk) => Some(disk),
        Release::Unconnected => None,
        Release::Outstanding(_) => panic!("the single-reach fencer submits no command"),
    };
    (run, disk)
}

#[test]
fn each_single_reach_restart_s_first_native_call_is_the_connect_and_the_ready_read_follows_it() {
    use crate::failover::single_reach::tests::{instance, restart_store, single};
    let bdf = "0000:5d:1f.4";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let store = restart_store(single(
        crate::failover::restart::tests::shard_record(3),
        instance(),
    ));
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    for incarnation in 0..2 {
        let before = calls().len();
        let mut registration = registration_tests::ready(&env, &arena);
        let connect = || {
            ready_reads(3);
            attach(&setup, &setup.lock, &mut registration)
                .map(|disk| {
                    let own = disk.own();
                    (disk, own)
                })
                .map_err(crate::storage::device::connect::ConnectError::Attach)
        };
        let (run, disk) = restart_over_native(&store, connect, &arena);
        assert_eq!(run, Ok(()), "{incarnation}: the restart reaches FB");
        let log = calls()[before..].to_vec();
        let connect = log.iter().position(|call| *call == Call::Connect);
        assert_eq!(
            log.iter().position(|call| *call != Call::ConnectOptions),
            connect,
            "{incarnation}: the first native call on the function is the connect: {log:?}"
        );
        let after = &log[connect.unwrap() + 1..];
        assert!(
            after.contains(&Call::Registers),
            "{incarnation}: the ready read follows: {log:?}"
        );
        assert_eq!(device_commands(&log), 0, "{incarnation}: no device command");
        assert_eq!(
            crate::failover::restart::tests::shard_now(&store).attempts,
            4 + incarnation
        );
        finish(disk.expect("the driver comes back"), registration);
    }
}

#[test]
fn a_second_open_through_the_restart_ends_at_the_device_lock_before_any_bump() {
    use crate::failover::single_reach::tests::{instance, restart_store, single};
    let bdf = "0000:5d:1f.5";
    let owner = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held = attach(&owner, &owner.lock, &mut registration).unwrap();
    let record = single(crate::failover::restart::tests::shard_record(3), instance());
    let store = restart_store(record);
    let shard_key = crate::storage::store::Key::Shard(crate::storage::store_tests::shard());
    let version = store.0.borrow().commit_count(&shard_key);
    let other = Setup::new();
    std::fs::copy(owner.state.join("mappings"), other.state.join("mappings")).unwrap();
    let (second_env, second_arena) = (Environment::detached(), registration_tests::new_arena());
    let mut second = registration_tests::ready(&second_env, &second_arena);
    let before = calls();
    assert!(attached().remove(bdf));
    let connect = || {
        SpdkDisk::<Scripted>::attach_restart(
            owner.host(),
            &other.lock,
            &mut second,
            CONFIG,
            crate::failover::assignment_tests::record(),
            limits(),
        )
        .map(|disk| {
            let own = disk.own();
            (disk, own)
        })
        .map_err(crate::storage::device::connect::ConnectError::Attach)
    };
    let (run, disk) = restart_over_native(&store, connect, &second_arena);
    attached().insert(bdf.to_owned());
    assert_eq!(
        run,
        Err(crate::failover::single_reach::SingleReachCheck::Driver(
            crate::failover::restart::Driver::LiveQueues
        ))
    );
    assert!(disk.is_none());
    assert_eq!(calls(), before, "the second open reaches no native call");
    assert_eq!(
        crate::failover::restart::tests::shard_now(&store),
        record,
        "the record stays: no bump"
    );
    assert_eq!(
        store.0.borrow().commit_count(&shard_key),
        version,
        "the record's version stays: no shard write"
    );
    finish(held, registration);
}

#[test]
fn an_instance_storage_entry_whose_capacity_the_namespace_lacks_refuses_before_any_device_command()
{
    let bdf = "0000:5d:18.0";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let path = setup.state.join("mappings");
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().capacity += 4096;
    mappings.write(&path).unwrap();
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let refused = attach(&setup, &setup.lock, &mut registration).map(drop);
    assert_eq!(refused, Err(SpdkAttachError::Geometry));
    assert_eq!(device_commands(&calls()), 0, "no device command");
    assert!(!attached().contains(bdf));
}
