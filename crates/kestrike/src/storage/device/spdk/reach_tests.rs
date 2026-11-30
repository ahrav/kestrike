use super::super::acceptance::{DeviceAcceptance, Mechanism, SupplyVerdict, assume_supplies};
use super::attach_tests::{CONFIG, bind_driver};
use super::disk::{Established, SpdkAttachError, SpdkDisk, attached};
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
    Identity,
    VfioPci,
    DeviceLock,
    Connect,
    Ready,
    Running,
}

#[test]
fn each_of_the_five_facts_made_false_alone_leaves_no_statement_and_no_medium_command() {
    use Falsified::*;
    let established = Established {
        identity: true,
        vfio_pci: true,
        connect: true,
    };
    let cases = [
        Nothing, Verdict, Identity, VfioPci, DeviceLock, Connect, Ready, Running,
    ];
    for (index, falsified) in cases.into_iter().enumerate() {
        let bdf = format!("0000:5d:1c.{index}");
        let setup = recorded_attach(1, Live::Recorded, &bdf);
        let _assumed = assume_supplies(DeviceKind::Nvme);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let mut disk = attach(&setup, &setup.lock, &mut registration).unwrap();
        disk.enable_reservations(&registration).unwrap();
        match falsified {
            Nothing | Ready | Running => {}
            Verdict => {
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
                    identity,
                    &facts.unwrap(),
                    true,
                );
                disk.set_acceptance(refused);
            }
            Identity => disk.set_established(Established {
                identity: false,
                ..established
            }),
            VfioPci => disk.set_established(Established {
                vfio_pci: false,
                ..established
            }),
            Connect => disk.set_established(Established {
                connect: false,
                ..established
            }),
            DeviceLock => drop(disk.take_device_lock().expect("the attach holds the lock")),
        }
        if falsified == Running {
            assert_eq!(disk.quiesce(), crate::storage::QuiesceStatus::Pending);
        }
        if falsified != Ready {
            ready_reads(1);
        }
        let stated = disk.single_reach().is_some();
        assert_eq!(stated, falsified == Nothing, "{falsified:?}");
        if falsified != Running {
            let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
            let refused = read(&mut disk, buffer.range(LEN).unwrap());
            assert_eq!(refused, Err(RefusalReason::NotVerified), "{falsified:?}");
        }
        assert_eq!(device_commands(&calls()), 0, "{falsified:?}");
        finish(disk, registration);
    }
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
    assert_eq!(
        refused,
        Some(SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock)),
        "the second open ends at the device lock"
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
#[should_panic(expected = "the second open ends at the device lock")]
fn negative_control_a_device_lock_under_another_host_root_lets_the_second_open_through() {
    second_open("0000:5d:1e.1", true);
}
