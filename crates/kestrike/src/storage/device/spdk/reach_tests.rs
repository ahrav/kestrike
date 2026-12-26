use std::sync::Arc;
use std::time::Duration;

use super::super::acceptance::{
    DeviceAcceptance, Mechanism, Observation, SupplyRefusal, SupplyVerdict, assume_supplies,
};
use super::super::identify_tests::SERIAL;
use super::attach_tests::{CONFIG, EARLY_DETACH, bind_driver, configure, script};
use super::connect::connect_single_restart;
use super::disk::{SpdkAttachError, SpdkDisk, attached};
use super::disk_tests::{Call, SCRIPT, Script, Scripted, calls, ready_masks};
use crate::bind::authority_tests::Setup;
use crate::bind::{DEVICE_LOCKS, DeviceKind, DeviceLock, OwnerLock};
use crate::native::{
    ArenaRegistration, Environment, RegistrationStep, Watchdog, registration_tests,
};
use crate::storage::device::disk::{CommandToken, CompletionSink, DmaRange, RefusalReason};
use crate::storage::device::{BlockWrite, Live, ReadShare, recorded_attach};
use crate::storage::{DeviceRange, Disk, Fenced, OpenReason, PoolKind, ReservationLimits};

const LEN: u32 = 4096;

const FACTS: &str = "attach_facts=identity,vfio-pci,device-lock,connect statement_facts=ready";

const LOCAL: [(usize, DeviceKind); 3] = [
    (1, DeviceKind::Nvme),
    (2, DeviceKind::Hdd),
    (3, DeviceKind::Hdd),
];

/// `KINDS` selects one recorded row per `DeviceKind`.
pub(super) const KINDS: [(usize, DeviceKind); 3] = [
    (0, DeviceKind::Ebs),
    (1, DeviceKind::Nvme),
    (2, DeviceKind::Hdd),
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

fn admitted() -> crate::failover::record::LocalRecord {
    crate::failover::assignment_tests::record()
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
        admitted(),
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
    assert!(
        disk.detach(&registration_tests::undone(registration))
            .is_ok()
    );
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
        assert_eq!(
            disk.check_reservation_report(&[]),
            Err(crate::storage::ReportError::Unchecked),
            "row {row}"
        );
        assert!(disk.medium_withheld(), "row {row}");
        ready_reads(1);
        let expected = match row {
            1 | 2 => crate::failover::records::Reach::Instance,
            3 => crate::failover::records::Reach::Attached,
            _ => unreachable!("row {row}"),
        };
        assert_eq!(
            disk.single_reach().map(|statement| statement.reach()),
            Some(expected),
            "row {row}"
        );
        assert_eq!(device_commands(&calls()), 0, "row {row}");
        finish(disk, registration);
    }
}

/// Under the assumed supplies, a `cd01` attach refuses only S3 (`SharedNamespace`) when NMIC bit 0 is set, and
/// detaches after the namespace read. With NMIC `0b00` or `0b10`, the attach succeeds and allocates an I/O queue pair.
#[test]
fn a_set_sharing_bit_in_the_scripted_namespace_page_ends_a_cd01_attach_unsupplied_before_get_features()
 {
    let accepted = [
        SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache),
        SupplyVerdict::Accepted(Mechanism::Sealed),
        SupplyVerdict::Accepted(Mechanism::SingleReach),
        SupplyVerdict::Accepted(Mechanism::LabelAtOpen),
    ];
    let mut refused_verdicts = accepted;
    refused_verdicts[2] = SupplyVerdict::Refused(SupplyRefusal::SharedNamespace);
    for (index, nmic) in [0u8, 0b1, 0b10].into_iter().enumerate() {
        let bdf = format!("0000:5d:16.{index}");
        let setup = recorded_attach(1, Live::Recorded, &bdf);
        SCRIPT.with_borrow_mut(|script| {
            let namespace = script.namespace_data.as_mut().unwrap();
            namespace.nmic._bitfield_1 = spdk_sys::__BindgenBitfieldUnit::new([nmic]);
        });
        let _assumed = assume_supplies(DeviceKind::Nvme);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let result = attach(&setup, &setup.lock, &mut registration);
        let log = calls();
        let shared = nmic & 1 == 1;
        let record = match &result {
            Ok(disk) => disk.acceptance().clone(),
            Err(SpdkAttachError::Unsupplied(record)) => (**record).clone(),
            Err(other) => panic!("nmic {nmic:#04b}: {other:?} {log:?}"),
        };
        let reading = match record.ownership().reading() {
            Observation::Read(reading) => Some(reading.shared_namespace),
            Observation::Undecodable(_) => None,
        };
        assert_eq!(reading, Some(shared), "nmic {nmic:#04b}: {record}");
        let Ok(disk) = result else {
            assert!(shared, "nmic {nmic:#04b}: {record}");
            assert_eq!(record.verdicts(), refused_verdicts, "{record}");
            assert!(record.unsupplied(), "{record}");
            assert_eq!(
                log,
                [&[Call::ConnectOptions, Call::Connect][..], &EARLY_DETACH].concat(),
                "the refusal detaches after the namespace read"
            );
            assert!(!attached().contains(&bdf));
            continue;
        };
        assert!(!shared, "nmic {nmic:#04b}: the attach connects");
        assert_eq!(record.verdicts(), accepted, "nmic {nmic:#04b}: {record}");
        assert!(
            log.contains(&Call::AllocQpair) && !log.contains(&Call::GetFeature),
            "nmic {nmic:#04b}: {log:?}"
        );
        assert_eq!(device_commands(&log), 0, "nmic {nmic:#04b}");
        finish(disk, registration);
    }
}

#[test]
fn nvme_on_1d0f_cd01_attaches_with_all_four_supplies_and_a_device_other_than_the_recorded_one_is_refused()
 {
    use crate::storage::device::{LossReading, LossState};
    let bdf = "0000:5d:1a.7";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = attach(&setup, &setup.lock, &mut registration).expect("the first attach");
    let record = disk.acceptance();
    assert_eq!(
        record.verdicts(),
        [
            SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache),
            SupplyVerdict::Accepted(Mechanism::Sealed),
            SupplyVerdict::Accepted(Mechanism::SingleReach),
            SupplyVerdict::Accepted(Mechanism::LabelAtOpen),
        ],
        "{record}"
    );
    assert!(record.accepted(), "{record}");
    assert_eq!(
        *record.loss().reading(),
        LossReading::LabelAtOpen {
            state: LossState::Instance
        }
    );
    let printed = record.to_string();
    let s4 = printed
        .lines()
        .find(|line| line.starts_with("S4 "))
        .unwrap();
    assert!(
        s4.starts_with("S4 Mechanism::LabelAtOpen reading=label-at-open state=instance limit="),
        "{s4}"
    );
    ready_reads(1);
    assert!(disk.single_reach().is_some());
    assert_eq!(device_commands(&calls()), 0);
    finish(disk, registration);
    let other = "0000:5d:1a.6";
    let setup = recorded_attach(1, Live::Serial("AWS0000000000000000"), other);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let refused = attach(&setup, &setup.lock, &mut registration).err();
    assert!(
        matches!(
            refused,
            Some(SpdkAttachError::Identity(
                super::checks::IdentityPart::Serial { .. }
            ))
        ),
        "{refused:?}"
    );
    assert_eq!(device_commands(&calls()), 0);
}

#[test]
fn a_restart_holds_the_admitted_record_s_pair_over_a_local_record_file_of_another_host_identifier()
{
    let bdf = "0000:5d:1b.1";
    let mut setup = recorded_attach(1, Live::Recorded, bdf);
    let admitted = admitted();
    let filed = crate::failover::record::LocalRecord::fresh(
        admitted.binding().clone(),
        admitted.pair().key,
        || Some([7; 16]),
    )
    .unwrap();
    assert_ne!(filed.pair(), admitted.pair());
    setup.lock.persist_local(&filed).unwrap();
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    disk.enable_reservations(&registration).unwrap();
    assert_eq!(disk.own(), admitted.pair());
    assert_eq!(disk.authority_pair(), Some(admitted.pair()));
    ready_reads(2);
    let refused = disk
        .single_reach()
        .map(|reach| Fenced::single_reach(&reach, filed.pair()));
    assert!(
        matches!(refused, Some(None)),
        "the statement mints no gate value for the filed record's pair"
    );
    disk.admit_medium(&Fenced::assumed_for(filed.pair()));
    assert!(disk.medium_withheld());
    let minted = disk
        .single_reach()
        .and_then(|reach| Fenced::single_reach(&reach, admitted.pair()));
    disk.admit_medium(&minted.expect("the driver states single reach"));
    assert!(!disk.medium_withheld());
    assert_eq!(device_commands(&calls()), 0);
    finish(disk, registration);
}

#[test]
fn each_shared_entry_over_a_mapping_at_a_reserved_namespace_id_refuses_before_the_device_lock_and_the_connect()
 {
    use super::checks::IdentityPart;
    use super::connect_tests::lock_entry_stands;
    let rows = [(u32::MAX, true), (u32::MAX - 1, false), (0, true)];
    for (at, entry) in ["restart", "fresh", "inspection"].into_iter().enumerate() {
        for (index, (nsid, refused)) in rows.into_iter().enumerate() {
            let bdf = format!("0000:5d:{:02x}.{}", 0x16 + at, index + 3);
            let setup = recorded_attach(0, Live::Recorded, &bdf);
            let mut mappings = setup.lock.mappings().unwrap();
            let nvme = mappings.nvme.as_mut().unwrap();
            assert_eq!(
                crate::bind::identity_reach(nvme.kind, nvme.pci),
                crate::failover::records::Reach::Shared,
                "premise: the mapping is of shared reach"
            );
            nvme.nsid = nsid;
            mappings.write(&setup.state.join("mappings")).unwrap();
            SCRIPT.with_borrow_mut(|script| script.list_namespaces(&[1, nsid], u32::MAX));
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let mut registration = registration_tests::ready(&env, &arena);
            let before = calls().len();
            let result = match entry {
                "restart" => attach(&setup, &setup.lock, &mut registration),
                "fresh" => SpdkDisk::<Scripted>::attach(
                    setup.host(),
                    &setup.lock,
                    &crate::bind::authority_tests::Placement,
                    &mut registration,
                    CONFIG,
                    limits(),
                ),
                _ => SpdkDisk::<Scripted>::inspect(
                    setup.host(),
                    &setup.lock,
                    &mut registration,
                    CONFIG,
                    crate::storage::Provenance {
                        instance: &mappings.instance,
                        boot: &mappings.boot,
                    },
                    mappings.nvme.as_ref().unwrap(),
                    limits(),
                )
                .map(super::connect::Inspected::into_disk),
            };
            let log = calls()[before..].to_vec();
            let looked_up = log.contains(&Call::Namespace);
            let connected = log.contains(&Call::Connect);
            let unnamed = SpdkAttachError::Identity(IdentityPart::Namespace);
            let error = result.as_ref().err().cloned();
            if let Ok(disk) = result {
                finish(disk, registration);
            }
            if refused {
                assert!(
                    !connected && !looked_up && !log.contains(&Call::Detach),
                    "{entry} {nsid:#x}: no connect, no namespace lookup and no detach: {log:?}"
                );
                assert_eq!(error, Some(unnamed), "{entry} {nsid:#x}");
                assert!(
                    !lock_entry_stands(&setup, &bdf),
                    "{entry} {nsid:#x}: no device lock was taken"
                );
                assert!(
                    !attached().contains(&bdf),
                    "{entry} {nsid:#x}: the address is free"
                );
            } else {
                assert!(
                    connected && looked_up && error != Some(unnamed),
                    "{entry} {nsid:#x}: control: the listed individual ID connects and is looked up: {error:?} {log:?}"
                );
                assert!(
                    lock_entry_stands(&setup, &bdf),
                    "{entry} {nsid:#x}: control: a connect makes the lock entry the case looks for"
                );
            }
        }
    }
}

#[test]
fn an_attached_nvme_or_hdd_hands_the_volume_the_block_write_verdict_of_its_record_s_s2_slot() {
    for (row, kind) in LOCAL {
        let bdf = format!("0000:5d:13.{row}");
        let setup = recorded_attach(row, Live::Recorded, &bdf);
        let _assumed = assume_supplies(kind);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let disk = attach(&setup, &setup.lock, &mut registration).unwrap();
        let sealed = SupplyVerdict::Accepted(Mechanism::Sealed);
        let verdict = disk.acceptance().block_write();
        let expected = match row {
            1 => BlockWrite::Sealed,
            _ => BlockWrite::Atomic,
        };
        assert_eq!(
            (disk.acceptance().verdicts()[1] == sealed, verdict),
            (row == 1, expected),
            "row {row}: the capture with a one-block unit alone reads Sealed"
        );
        let facts = disk.attach_facts().unwrap();
        assert_eq!(facts.block_write, verdict, "row {row}");
        finish(disk, registration);
    }
}

/// Row 3 of `RECORDED` records `HDD_8061`, an EBS volume, as `hdd` at PCI ID `1d0f:8061`, the controller identity
/// of `RECORDED[0]` (`DeviceKind::Ebs`).
#[test]
fn an_attached_nvme_or_hdd_hands_the_volume_the_kept_read_share_of_its_recorded_kind() {
    for (row, kind) in LOCAL {
        let bdf = format!("0000:5d:14.{row}");
        let setup = recorded_attach(row, Live::Recorded, &bdf);
        let _assumed = assume_supplies(kind);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let disk = attach(&setup, &setup.lock, &mut registration).unwrap();
        let facts = disk.attach_facts().unwrap();
        assert_eq!(
            (disk.acceptance().read_share(), facts.read_share),
            (ReadShare::Kept, ReadShare::Kept),
            "row {row}"
        );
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
    let own = admitted().pair();
    assert_eq!(
        disk.own(),
        own,
        "the driver holds the admitted record's pair"
    );
    assert_ne!(foreign, own);
    ready_reads(3);
    let refused = disk
        .single_reach()
        .map(|reach| Fenced::single_reach(&reach, foreign));
    assert!(
        matches!(refused, Some(None)),
        "the statement mints no gate value for another pair"
    );
    disk.admit_medium(&Fenced::assumed_for(foreign));
    assert!(disk.medium_withheld());
    assert_eq!(read(&mut disk, memory), Err(RefusalReason::NotVerified));
    assert_eq!(device_commands(&calls()), 0);
    let near = [
        crate::failover::evidence::Pair {
            key: foreign.key,
            ..own
        },
        crate::failover::evidence::Pair {
            exhid: foreign.exhid,
            ..own
        },
    ];
    for pair in near {
        disk.admit_medium(&Fenced::assumed_for(pair));
        assert!(disk.medium_withheld(), "{pair:?}");
        assert_eq!(
            read(&mut disk, memory),
            Err(RefusalReason::NotVerified),
            "{pair:?}"
        );
        assert_eq!(device_commands(&calls()), 0, "{pair:?}");
    }
    let minted = disk
        .single_reach()
        .and_then(|reach| Fenced::single_reach(&reach, own));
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
enum ConnectEnd {
    Attached,
    Unsupplied,
    Identity,
}

#[test]
fn the_connect_carries_a_zero_host_identifier_on_nvme_and_hdd_and_the_persisted_one_on_ebs() {
    let persisted = super::attach_tests::own();
    assert_ne!(persisted.exhid.bytes(), [0; 16]);
    let rows = [
        (0, DeviceKind::Ebs, "vol0fedcba9876543210"),
        (1, DeviceKind::Nvme, "AWS0000000000000000"),
        (2, DeviceKind::Hdd, "AWS0000000000000000"),
        (3, DeviceKind::Hdd, "vol0fedcba9876543210"),
    ];
    let ends = [
        ConnectEnd::Attached,
        ConnectEnd::Unsupplied,
        ConnectEnd::Identity,
    ];
    let mut wrong = Vec::new();
    let mut connects = 0;
    for (row, kind, other_serial) in rows {
        for (index, end) in ends.into_iter().enumerate() {
            let local = kind != DeviceKind::Ebs;
            if kind != DeviceKind::Hdd && end == ConnectEnd::Unsupplied {
                continue;
            }
            let bdf = format!("0000:5e:0{row}.{index}");
            let live = match end {
                ConnectEnd::Identity => Live::Serial(other_serial),
                ConnectEnd::Attached | ConnectEnd::Unsupplied => Live::Recorded,
            };
            let setup = recorded_attach(row, live, &bdf);
            let _assumed = match (local, end) {
                (true, ConnectEnd::Attached) => Some(assume_supplies(kind)),
                (true, ConnectEnd::Identity) => Some(super::super::acceptance::assume_label(kind)),
                _ => None,
            };
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let mut registration = registration_tests::ready(&env, &arena);
            let result = if local && end != ConnectEnd::Unsupplied {
                attach(&setup, &setup.lock, &mut registration)
            } else {
                SpdkDisk::<Scripted>::attach_without_authority(
                    setup.host(),
                    &setup.lock,
                    &mut registration,
                    CONFIG,
                    persisted,
                    limits(),
                )
            };
            let ended = match &result {
                Ok(_) => ConnectEnd::Attached,
                Err(SpdkAttachError::Unsupplied(_)) => ConnectEnd::Unsupplied,
                Err(_) => ConnectEnd::Identity,
            };
            let identity = matches!(result, Err(SpdkAttachError::Identity(_)));
            let host_id = SCRIPT.with_borrow(|script| {
                let extended = script.connected.as_ref().map(|(id, _)| *id);
                (script.connected_host_id, extended)
            });
            let expected = if local {
                (Some([0; 8]), Some([0; 16]))
            } else {
                (Some([0xa5; 8]), Some(persisted.exhid.bytes()))
            };
            connects += calls()
                .iter()
                .filter(|call| **call == Call::Connect)
                .count();
            if ended != end || identity != (end == ConnectEnd::Identity) || host_id != expected {
                wrong.push(format!(
                    "{kind} row {row} {end:?}: ended {:?} with host identifiers {host_id:?}",
                    result.as_ref().err()
                ));
            }
            if let Ok(disk) = result {
                finish(disk, registration);
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(connects, 10, "every case reached its connect");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Falsified {
    Nothing,
    Verdict,
    DeviceLock,
    Ready,
    Fatal,
    Failed,
    Foreign,
}

const CSTS_CFS: u32 = 1 << 1;

struct Gated {
    outcome: crate::storage::MetadataOutcome,
    unread: Vec<Call>,
    log: Vec<Call>,
    withheld: bool,
    fenced: bool,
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

fn gate_over(falsified: Falsified, index: usize) -> Gated {
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::{ServingAuthority, Volume};
    let bdf = format!("0000:5d:1c.{index}");
    let setup = recorded_attach(1, Live::Recorded, &bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let _gated = crate::storage::volume::gated();
    let (env, arena) = (Environment::detached(), gate_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    disk.enable_reservations(&registration).unwrap();
    let geometry = disk.geometry();
    disk.set_facts(crate::storage::volume_fixture::facts_for(
        geometry.capacity,
        geometry.max_transfer,
    ));
    let mut pair = admitted().pair();
    assert_eq!(
        disk.own(),
        pair,
        "the driver holds the admitted record's pair"
    );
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
        Falsified::Ready | Falsified::Fatal | Falsified::Failed => {}
        Falsified::Foreign => pair = crate::storage::gate_fixture::foreign(),
    }
    match falsified {
        Falsified::Ready => SCRIPT.with_borrow_mut(|script| script.registers.clear()),
        Falsified::Fatal => {
            let (en, rdy) = ready_masks();
            SCRIPT.with_borrow_mut(|script| {
                script.registers.clear();
                let fatal = std::iter::repeat_n((en, rdy | CSTS_CFS), 512);
                script.registers.extend(fatal);
            });
        }
        Falsified::Failed => {
            ready_reads(512);
            SCRIPT.with_borrow_mut(|script| script.failed.extend(std::iter::repeat_n(true, 512)));
        }
        _ => ready_reads(512),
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
    let unread = calls()[before..].to_vec();
    // The first naming read must precede probe submission.
    crate::host::renewal::read_naming(&mut volume);
    for _ in 0..32 {
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    Gated {
        outcome: volume.metadata_outcome(),
        unread,
        log: calls()[before..].to_vec(),
        withheld: volume.table_mut().driver().medium_withheld(),
        fenced: volume.fenced(),
    }
}

#[test]
fn the_single_reach_gate_over_the_native_driver_opens_the_medium_for_the_driver_s_own_pair() {
    let Gated {
        outcome,
        unread,
        log,
        withheld,
        fenced,
    } = gate_over(Falsified::Nothing, 0);
    assert!(
        !matches!(outcome, crate::storage::MetadataOutcome::Unfenced(_)),
        "{outcome:?}"
    );
    assert!(fenced, "the gate pass stored its fence value");
    assert!(!withheld, "the gate pass admitted the medium");
    assert!(
        !unread.contains(&Call::Submit),
        "no probe precedes the first naming read: {unread:?}"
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
        let gate = gate_over(falsified, index + 1);
        assert_eq!(
            gate.outcome,
            MetadataOutcome::Unfenced(refusal),
            "{falsified:?}"
        );
        assert_eq!(
            device_commands(&gate.log),
            0,
            "{falsified:?}: {:?}",
            gate.log
        );
        assert!(gate.withheld, "{falsified:?}: the medium stays withheld");
        assert!(!gate.fenced, "{falsified:?}: no fence value is stored");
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
fn a_fatal_status_or_a_set_failure_flag_beside_enable_and_ready_leaves_no_statement_no_fence_and_no_admission()
 {
    use crate::storage::{GateRefusal, MetadataOutcome};
    let mut wrong = Vec::new();
    for (index, falsified) in [(5, Falsified::Fatal), (7, Falsified::Failed)] {
        let gate = gate_over(falsified, index);
        if gate.outcome != MetadataOutcome::Unfenced(GateRefusal::Unsupported)
            || device_commands(&gate.log) != 0
            || !gate.withheld
            || gate.fenced
        {
            wrong.push(format!(
                "{falsified:?} under the matching held token: {:?}, medium withheld {}, fenced {}, {:?}",
                gate.outcome, gate.withheld, gate.fenced, gate.log
            ));
        }
    }
    let bdf = "0000:5d:1e.3";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    let (en, rdy) = ready_masks();
    SCRIPT.with_borrow_mut(|script| {
        script.registers.clear();
        script.registers.push_back((en, rdy | CSTS_CFS));
    });
    if disk.single_reach().is_some() {
        wrong.push("a statement with enable, ready and the fatal status read set".to_owned());
    }
    ready_reads(1);
    SCRIPT.with_borrow_mut(|script| script.failed.push_back(true));
    if disk.single_reach().is_some() {
        wrong.push(
            "a statement with the native failure flag set beside enable and ready".to_owned(),
        );
    }
    SCRIPT.with_borrow_mut(|script| script.failed.clear());
    ready_reads(1);
    assert!(
        disk.single_reach().is_some(),
        "enable and ready read set with no fatal status and no failure flag"
    );
    assert_eq!(wrong, Vec::<String>::new());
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
            2 => Some(super::connect_tests::held_device_lock(&setup, &bdf)),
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
    let mappings = crate::bind::Mappings::read(&owner.state.join("mappings")).unwrap();
    mappings.write(&other.state.join("mappings")).unwrap();
    let host = if planted {
        bind_driver(other.host(), bdf, crate::bind::VFIO);
        let pair = mappings.nvme.as_ref().expect("a device entry").pci;
        super::attach_tests::stamp_pci(other.host(), bdf, pair);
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
    connect: impl FnOnce(
        &crate::bind::NvmeBinding,
    )
        -> crate::storage::device::connect::SingleConnected<SpdkDisk<'l, Scripted>>,
    arena: &crate::storage::BufferArena<crate::storage::test_platform::TestPlatform>,
    entry: crate::bind::NvmeBinding,
) -> Run<'l> {
    use crate::failover::single_reach::tests::restart_for;
    use crate::host::fencer::{Admitted, Fencer, Kept, Release};
    let gate = crate::host::HostGate::qualified();
    let (kind, pci) = (entry.kind, entry.pci);
    let _assumed = assume_supplies(kind);
    let admitted = entry.clone();
    let connect = Admitted(move |kept| match kept {
        Kept::Built(built) => connect(&built),
        Kept::Admission(_) => panic!("a restart runs no admission"),
    });
    let mut fencer = Fencer::single_reach(
        &gate,
        &entry,
        (
            connect,
            Box::new(move |_| {
                let authority = crate::bind::AttachAuthority::of(
                    crate::failover::assignment_tests::record(),
                    admitted.clone(),
                );
                Ok(super::connect::FreshAdmission::of(authority, CONFIG))
            }),
        ),
        arena,
    )
    .expect("the kind and identity are recorded as single-reach");
    let holder = crate::failover::restart::tests::restart().holder;
    let run = restart_for(holder, crate::bind::identity_reach(kind, pci))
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
    let bdf = "0000:5d:17.0";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let store = restart_store(single(
        crate::failover::restart::tests::shard_record(3),
        instance(),
    ));
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    for incarnation in 0..2 {
        let before = calls().len();
        let mut registration = registration_tests::registered(&env, &arena);
        let connect = |built: &crate::bind::NvmeBinding| {
            ready_reads(4);
            let held = (
                crate::failover::assignment_tests::record(),
                instance(),
                built,
            );
            connect_single_restart::<Scripted>(
                setup.host(),
                &setup.lock,
                &mut registration,
                CONFIG,
                held,
                limits(),
            )
        };
        let entry = setup.lock.mappings().unwrap().nvme.unwrap();
        let (run, disk) = restart_over_native(&store, connect, &arena, entry);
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
    let bdf = "0000:5d:17.1";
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
    let mut second = registration_tests::registered(&second_env, &second_arena);
    let before = calls();
    assert!(attached().remove(bdf));
    let connect = |built: &crate::bind::NvmeBinding| {
        let held = (
            crate::failover::assignment_tests::record(),
            instance(),
            built,
        );
        connect_single_restart::<Scripted>(
            owner.host(),
            &other.lock,
            &mut second,
            CONFIG,
            held,
            limits(),
        )
    };
    let entry = other.lock.mappings().unwrap().nvme.unwrap();
    let (run, disk) = restart_over_native(&store, connect, &second_arena, entry);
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
    let before = calls();
    let refused = attach(&setup, &setup.lock, &mut registration).map(drop);
    assert_eq!(refused, Err(SpdkAttachError::Geometry));
    assert_eq!(
        calls()[before.len()..],
        [
            Call::ConnectOptions,
            Call::Connect,
            Call::ControllerData,
            Call::Pci,
            Call::ActiveNamespace,
            Call::Namespace,
            Call::NamespaceData,
            Call::NamespaceFacts,
            Call::Disconnect,
            Call::Admin,
            Call::Registers,
            Call::Detach
        ],
        "the refusal follows the connect, the identity and geometry reads and the rollback's stop alone"
    );
    assert!(!attached().contains(bdf));
}

fn lock_try(locks: &std::path::Path, bdf: &str) -> Result<(), std::io::ErrorKind> {
    DeviceLock::acquire(locks, bdf)
        .map(drop)
        .map_err(|error| error.kind())
}

/// `relocked` takes `bdf`'s device lock under `setup`'s host root again and returns the error kind of a refusal.
pub(super) fn relocked(setup: &Setup, bdf: &str) -> Result<(), std::io::ErrorKind> {
    let locks = setup.host().under_root(std::path::Path::new(DEVICE_LOCKS));
    lock_try(&locks, bdf)
}

type Seen<T> = std::rc::Rc<std::cell::Cell<Option<T>>>;

type Probe = Seen<Result<(), std::io::ErrorKind>>;

fn at_the_next_detach<T: 'static>(
    setup: &Setup,
    bdf: &str,
    read: impl FnOnce(Result<(), std::io::ErrorKind>) -> T + 'static,
) -> Seen<T> {
    let locks = setup.host().under_root(std::path::Path::new(DEVICE_LOCKS));
    let (bdf, kept) = (bdf.to_owned(), Seen::<T>::default());
    let seen = std::rc::Rc::clone(&kept);
    super::attach_tests::on_detach(Box::new(move || {
        seen.set(Some(read(lock_try(&locks, &bdf))));
    }));
    kept
}

fn probe_at_the_next_detach(setup: &Setup, bdf: &str) -> Probe {
    at_the_next_detach(setup, bdf, |tried| tried)
}

#[test]
fn a_stopping_and_a_stopped_driver_keep_the_device_lock_until_the_detach() {
    let bdf = "0000:5d:1f.3";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    SCRIPT.with_borrow_mut(|script| script.registers.clear());
    assert_eq!(disk.quiesce(), crate::storage::QuiesceStatus::Pending);
    assert_eq!(
        relocked(&setup, bdf),
        Err(std::io::ErrorKind::WouldBlock),
        "a stopping driver keeps its device lock"
    );
    let stopped = (0..4).any(|_| disk.quiesce() == crate::storage::QuiesceStatus::Stopped);
    assert!(stopped, "the driver stops");
    assert_eq!(
        relocked(&setup, bdf),
        Err(std::io::ErrorKind::WouldBlock),
        "a stopped driver keeps its device lock until its detach"
    );
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
    let undone = registration_tests::undone(registration);
    let during = probe_at_the_next_detach(&setup, bdf);
    let disk = disk
        .detach(&undone)
        .expect_err("the scripted detach is refused");
    assert_eq!(
        during.take(),
        Some(Err(std::io::ErrorKind::WouldBlock)),
        "the lock is held while the refused native detach runs"
    );
    assert_eq!(
        relocked(&setup, bdf),
        Err(std::io::ErrorKind::WouldBlock),
        "a refused detach keeps the device lock"
    );
    let during = probe_at_the_next_detach(&setup, bdf);
    assert!(disk.detach(&undone).is_ok());
    assert_eq!(
        during.take(),
        Some(Err(std::io::ErrorKind::WouldBlock)),
        "the lock is held while the native detach runs"
    );
    assert_eq!(
        relocked(&setup, bdf),
        Ok(()),
        "the detach released the lock"
    );

    let bdf = "0000:5d:1f.6";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    SCRIPT.with_borrow_mut(|script| script.registers.clear());
    let stopped = (0..4).any(|_| disk.quiesce() == crate::storage::QuiesceStatus::Stopped);
    assert!(stopped, "the driver stops");
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
    let disk = disk
        .detach(&registration_tests::undone(registration))
        .unwrap_err();
    let freed = super::disk::FREED.get();
    drop(disk);
    assert_eq!(
        super::disk::FREED.get(),
        freed,
        "a dropped stopped driver whose detach was refused keeps the staging the controller still holds"
    );
    assert!(attached().contains(bdf));
    assert_eq!(
        relocked(&setup, bdf),
        Err(std::io::ErrorKind::WouldBlock),
        "a dropped stopped driver whose detach was refused keeps the device lock"
    );
}

/// A naming read opens the serving window for `WINDOW` microseconds.
const WINDOW: u64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sighting {
    relock: Result<(), std::io::ErrorKind>,
    readiness: crate::storage::Readiness,
    now: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepB {
    /// `release_driver` returns a closed volume that refuses the read at 30 as `ReadRefusal::Closed`.
    Releases,
    /// The open volume admits the read at 30: the negative control.
    SkipsRelease,
}

fn relock(bdf: &str, step_b: StepB) {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::volume::RawRead;
    use crate::storage::volume_fixture::{ServingTime, TICK, facts_for, open_polled};
    use crate::storage::{
        Admission, EngineBudget, ExtentLocator, QuiesceProgress, Quiesced, ReadRefusal, Readiness,
        ServingAuthority, Volume, gate_fixture,
    };
    let blocked = Err(std::io::ErrorKind::WouldBlock);
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let _gated = crate::storage::volume::gated();
    let (env, arena) = (Environment::detached(), gate_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    disk.enable_reservations(&registration).unwrap();
    let geometry = disk.geometry();
    disk.set_facts(facts_for(geometry.capacity, geometry.max_transfer));
    ready_reads(512);
    let storage = Rc::new(crate::storage::owner_fixture::hardware_storage_on(
        512 << 10,
        3 * 16384,
        64,
    ));
    let now = Rc::new(Cell::new(0));
    let bounds = gate_fixture::bounds_with(gate_fixture::limits(), WINDOW, 0);
    let session = crate::storage::next_session();
    let machine = crate::failover::serving::Machine::issued(bounds, &session, admitted().pair());
    let clock = Box::new(ServingTime(Rc::clone(&now)));
    let mut volume = Volume::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::new(bounds, machine, clock, session),
        8,
        TICK,
        &mut EngineBudget::new(usize::MAX),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let mut out = Vec::with_capacity(16);
    for _ in 0..32 {
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    now.set(10);
    crate::host::renewal::read_naming(&mut volume);
    open_polled(&mut volume, 128);
    let (opened, ends, _) = volume.serving_window();
    assert_eq!(
        (opened, ends, volume.window_basis()),
        (
            Some(10),
            Some(10 + WINDOW),
            Some(crate::storage::Basis::Record)
        ),
        "the naming read at 10 opens the record-basis window"
    );
    let sight_at_the_next_detach = || {
        let (storage, now) = (Rc::clone(&storage), Rc::clone(&now));
        at_the_next_detach(&setup, bdf, move |relock| Sighting {
            relock,
            readiness: storage.readiness.state(),
            now: now.get(),
        })
    };

    now.set(20);
    let request = RawRead {
        locator: ExtentLocator::new(0, 1).expect("a one-unit extent"),
        key: [7; 32],
        allocation: 1,
        session: volume.session(),
        version: 0,
    };
    let ahead = volume.table_report();
    assert_eq!(
        (ahead.admission, ahead.pending, ahead.abandoned),
        (Admission::Open, 0, 0),
        "step a: ahead of the read the open table holds no command"
    );
    assert!(
        volume.disk_mut().is_none(),
        "step a: ahead of the read the open volume lends no driver"
    );
    SCRIPT.with_borrow_mut(|script| script.finished.extend(std::iter::repeat_n(0, 8)));
    volume
        .read_raw(&request, u64::MAX)
        .expect("step a: the open volume admits the read at 20");
    let _ = volume.poll_storage(0, &mut out);
    out.clear();
    assert_eq!(
        volume.table_report().pending,
        1,
        "step a: the read's command stays outstanding across the table's poll"
    );
    assert!(
        volume.disk_mut().is_none(),
        "step a: the open volume lends no driver"
    );
    assert_eq!(
        relocked(&setup, bdf),
        blocked,
        "step a: the serving volume's driver holds the device lock"
    );

    if step_b == StepB::Releases {
        let Err(returned) = volume.release_driver() else {
            panic!("step b: a release whose stop is unproven returns the volume")
        };
        let (kept, progress) = *returned;
        assert_eq!(progress, QuiesceProgress::Draining { outstanding: 1 });
        volume = kept;
    }
    now.set(30);
    assert!(!volume.is_lost(), "step b: the volume is not lost");
    let behind_release = volume.read_raw(&request, u64::MAX).map(drop);
    if step_b == StepB::SkipsRelease {
        assert_eq!(
            behind_release,
            Ok(()),
            "control: the volume that skipped its release admits the read at 30"
        );
    }
    assert_eq!(
        behind_release,
        Err(ReadRefusal::Closed),
        "step b: behind the first release the volume refuses a read as closed"
    );
    let operation = crate::failover::serving::Operation::Read;
    let granted = volume.admit_authority(operation, volume.serving_token());
    assert!(
        granted.is_ok(),
        "step b: the serving authority admits a read at 30, so the close refused it: {granted:?}"
    );
    crate::host::renewal::read_naming(&mut volume);
    let (start, end) = (30, 30 + WINDOW);
    assert_eq!(
        volume.serving_window(),
        (Some(start), Some(end), None),
        "step b: the further naming read at 30 renews the window"
    );
    let renewed = volume.admit_authority(operation, volume.serving_token());
    assert!(
        renewed.is_ok(),
        "step b: the serving authority admits a read behind the further naming read: {renewed:?}"
    );
    let behind_renewal = volume.read_raw(&request, u64::MAX).map(drop);
    assert_eq!(
        behind_renewal,
        Err(ReadRefusal::Closed),
        "step b: a further naming read reopens no admission"
    );
    let behind = volume.table_report();
    assert_eq!(
        (behind.admission, behind.pending, behind.abandoned),
        (Admission::Closed, 1, 0),
        "step b: behind the second refused read the closed table holds the command of step a alone"
    );
    assert_eq!(
        volume.readiness(),
        Readiness::Closed,
        "step b: the storage's readiness reads closed"
    );
    assert_eq!(
        relocked(&setup, bdf),
        blocked,
        "step b: the closed volume's driver holds the device lock"
    );
    assert!(
        volume.disk_mut().is_none(),
        "step b: the closed volume lends no driver while its command is outstanding"
    );
    let inside = |at: u64| (start..end).contains(&at);

    SCRIPT.with_borrow_mut(|script| {
        script.registers.clear();
        script.registers.push_back(ready_masks());
    });
    let Err(returned) = volume.release_driver() else {
        panic!("step c: a release ahead of the proven stop returns the volume")
    };
    let (kept, progress) = *returned;
    assert_eq!(
        progress,
        QuiesceProgress::Draining { outstanding: 1 },
        "step c: the release ahead of the table's poll finds the command of step a outstanding"
    );
    volume = kept;
    let _ = volume.poll_storage(0, &mut out);
    out.clear();
    let (proof, mut disk) = match volume.release_driver() {
        Ok(handed) => handed,
        Err(returned) => panic!("step c: the stop stays unproven: {:?}", returned.1),
    };
    assert_eq!(
        proof,
        Quiesced::DeviceStopped,
        "step c: the release after the proven stop hands the driver back"
    );
    assert_eq!(
        relocked(&setup, bdf),
        blocked,
        "step c: the released driver holds the device lock"
    );

    let stopped = disk.stop_proof().expect("the stopped driver's proof");
    registration.device_stopped(stopped).unwrap();
    let undone = registration_tests::undone(registration);
    SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
    now.set(40);
    let during = sight_at_the_next_detach();
    let disk = disk
        .detach(&undone)
        .expect_err("step d: the scripted detach is refused");
    let closed_inside = |during: &Seen<Sighting>, at: u64, detach: &str| {
        let Some(sighting) = during.take() else {
            panic!("step d: the {detach} ran no hook")
        };
        let closed = Sighting {
            relock: blocked,
            readiness: Readiness::Closed,
            now: at,
        };
        assert_eq!(
            sighting, closed,
            "step d: inside the {detach} the lock refuses and the readiness reads closed"
        );
        assert!(
            inside(sighting.now),
            "step d: the {detach} runs inside the window"
        );
    };
    closed_inside(&during, 40, "refused native detach");
    assert_eq!(
        (relocked(&setup, bdf), attached().contains(bdf)),
        (blocked, true),
        "step d: the refused driver keeps the device lock and its address"
    );
    now.set(50);
    let during = sight_at_the_next_detach();
    let freed = super::disk::FREED.get();
    assert!(
        disk.detach(&undone).is_ok(),
        "step d: the second detach succeeds"
    );
    closed_inside(&during, 50, "native detach");
    assert_eq!(
        (super::disk::FREED.get(), attached().contains(bdf)),
        (freed + 1, false),
        "step d: the detach dropped the driver, which freed its staging, and removed its address"
    );
    assert_eq!(
        relocked(&setup, bdf),
        Ok(()),
        "step d: the detach released the device lock"
    );
}

#[test]
fn a_single_reach_volume_admits_no_read_behind_its_release_and_its_detach_frees_the_device_lock() {
    relock("0000:5d:1b.4", StepB::Releases);
}

#[test]
#[should_panic(expected = "step b: behind the first release the volume refuses a read as closed")]
fn negative_control_a_volume_that_skips_its_release_admits_the_read_of_step_b() {
    relock("0000:5d:1b.5", StepB::SkipsRelease);
}

#[test]
fn the_statement_follows_each_ready_read_of_a_running_driver() {
    let bdf = "0000:5d:1f.7";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    ready_reads(1);
    assert!(disk.single_reach().is_some(), "ready at this call");
    assert!(
        disk.single_reach().is_none(),
        "the controller left ready while the driver runs"
    );
    ready_reads(1);
    assert!(disk.single_reach().is_some(), "ready again at this call");
    assert_eq!(device_commands(&calls()), 0);
    finish(disk, registration);
}

#[test]
fn an_inspection_s_driver_states_no_single_reach_under_an_accepted_single_reach_record() {
    let bdf = "0000:5d:1e.2";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let mappings = setup.lock.mappings().unwrap();
    let provenance = crate::storage::Provenance {
        instance: &mappings.instance,
        boot: &mappings.boot,
    };
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk = SpdkDisk::<Scripted>::inspect(
        setup.host(),
        &setup.lock,
        &mut registration,
        CONFIG,
        provenance,
        mappings.nvme.as_ref().unwrap(),
        limits(),
    )
    .unwrap()
    .into_disk();
    assert!(disk.acceptance().accepted(), "{}", disk.acceptance());
    assert_eq!(
        disk.acceptance().ownership().verdict(),
        SupplyVerdict::Accepted(Mechanism::SingleReach)
    );
    ready_reads(1);
    assert!(
        disk.single_reach().is_none(),
        "a driver connected without a pair states no single reach"
    );
    disk.set_own(super::attach_tests::own());
    assert!(
        disk.single_reach().is_some(),
        "the record, the device lock and the ready read hold, so the missing pair alone withheld the statement"
    );
    assert_eq!(device_commands(&calls()), 0);
    finish(disk, registration);
}

#[test]
fn an_unwind_between_the_connect_and_the_hold_keeps_the_device_lock() {
    let arms = KINDS
        .into_iter()
        .flat_map(|row| [(row, false), (row, true)]);
    for (index, ((row, kind), rollback)) in arms.enumerate() {
        let bdf = format!("0000:5d:19.{index}");
        let setup = recorded_attach(row, Live::Recorded, &bdf);
        let recorded = setup.lock.mappings().unwrap().nvme.map(|nvme| nvme.kind);
        assert_eq!(recorded, Some(kind), "row {row}");
        let _selected =
            (kind != DeviceKind::Ebs).then(|| super::super::acceptance::assume_label(kind));
        SCRIPT.with_borrow_mut(|script| {
            if rollback {
                script.namespace_data = None;
                script.detaching = Some(Box::new(|| panic!("planted in the rollback's detach")));
            } else {
                script.facts = None;
            }
        });
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let before = registration.devices();
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            attach(&setup, &setup.lock, &mut registration).map(drop)
        }));
        assert!(
            unwound.is_err(),
            "the panic reaches the caller: {unwound:?}"
        );
        let log = calls();
        assert!(log.contains(&Call::Connect), "{log:?}");
        assert_eq!(log.contains(&Call::Detach), rollback, "{log:?}");
        assert!(attached().contains(&bdf));
        assert_eq!(
            relocked(&setup, &bdf),
            Err(std::io::ErrorKind::WouldBlock),
            "an unwind with the controller attached keeps the device lock, rollback {rollback}"
        );
        assert_eq!(
            registration.devices(),
            before + 1,
            "an unwind with the controller attached keeps its device counted, {kind:?}, rollback {rollback}"
        );
        let watchdog = Watchdog::arm(
            Duration::from_secs(60),
            Arc::new(registration_tests::Recorder::new()),
        )
        .unwrap();
        assert_eq!(
            registration
                .unregister(&watchdog)
                .err()
                .map(|retained| (retained.error.step, retained.error.retained)),
            Some((RegistrationStep::DeviceStop, true)),
            "the registration undid under the controller the unwind left attached, {kind:?}, rollback {rollback}"
        );
    }
}

#[test]
fn the_device_lock_stays_held_while_the_process_keeps_the_controller_attached() {
    let bdf = "0000:5d:1f.0";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let before = registration.devices();
    let disk = attach(&setup, &setup.lock, &mut registration).unwrap();
    let freed = super::disk::FREED.get();
    drop(disk);
    assert_eq!(
        super::disk::FREED.get(),
        freed,
        "a dropped running driver keeps the staging the controller still holds"
    );
    assert_eq!(
        registration.devices(),
        before + 1,
        "a dropped running driver keeps its device counted"
    );
    assert!(attached().contains(bdf));
    assert_eq!(
        relocked(&setup, bdf),
        Err(std::io::ErrorKind::WouldBlock),
        "a dropped running driver keeps its device lock"
    );

    let bdf = "0000:5d:1f.1";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    SCRIPT.with_borrow_mut(|script| {
        script.namespace_data = None;
        script.detach.push_back(-libc::ENOMEM);
    });
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let seed = registration.device_attached();
    let before = registration.devices();
    let refused = attach(&setup, &setup.lock, &mut registration).err();
    assert_eq!(refused, Some(SpdkAttachError::Capture));
    assert_eq!(
        registration.devices(),
        before + 1,
        "a refused rollback detach keeps its device counted"
    );
    assert!(attached().contains(bdf));
    assert_eq!(
        relocked(&setup, bdf),
        Err(std::io::ErrorKind::WouldBlock),
        "a refused rollback detach keeps the device lock"
    );
    drop(seed);

    let bdf = "0000:5d:1f.2";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    SCRIPT.with_borrow_mut(|script| script.namespace_data = None);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let seed = registration.device_attached();
    let before = registration.devices();
    let refused = attach(&setup, &setup.lock, &mut registration).err();
    assert_eq!(refused, Some(SpdkAttachError::Capture));
    assert_eq!(
        registration.devices(),
        before,
        "a rollback that detaches gives its device back"
    );
    assert!(!attached().contains(bdf));
    assert_eq!(
        relocked(&setup, bdf),
        Ok(()),
        "a rollback that detaches releases the device lock"
    );
    drop(seed);
}

#[test]
fn a_refused_configure_keeps_its_device_counted_only_behind_a_detach_that_failed() {
    type Refusal = (&'static str, fn(&mut Script), &'static str);
    let refusals: [Refusal; 3] = [
        (
            "namespace",
            |script| script.no_namespace = true,
            "SpdkAttachError::Identity part=namespace",
        ),
        (
            "host-id",
            |script| script.feature_host_id = *b"another-host-id!",
            "SpdkAttachError::HostIdMismatch",
        ),
        (
            "qpair",
            |script| script.no_qpair = true,
            "SpdkAttachError::Qpair",
        ),
    ];
    for (name, refuse, code) in refusals {
        for detach in [0, -libc::EBUSY] {
            let kept = detach != 0;
            let bdf = format!("scripted:count-{name}-{kept}");
            SCRIPT.take();
            script(&bdf, SERIAL, 9);
            SCRIPT.with_borrow_mut(|script| {
                refuse(script);
                script.detach.push_back(detach);
            });
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let mut registration = registration_tests::ready(&env, &arena);
            let seed = registration.device_attached();
            let before = registration.devices();
            let refused = configure(&bdf, &mut registration).err();
            assert_eq!(
                refused.map(|refusal| refusal.to_string()).as_deref(),
                Some(code),
                "{bdf}"
            );
            assert_eq!(
                (registration.devices(), attached().contains(&bdf)),
                (before + u32::from(kept), kept),
                "{bdf}: the count and the address stay only behind a detach that failed"
            );
            drop(seed);
        }
    }
}

/// A restart whose shard record holds `Instance` over the hdd identity row of `Attached` reach the mappings file
/// now records, through the attach that takes the record's reach when `single` holds and the plain one otherwise,
/// while the test holds the device's lock, so a refusal behind the lock reads `DeviceLock`. It returns the run's
/// result, the native calls from the connect on, and a later try of the device lock.
fn remapped_restart(
    single: bool,
) -> (
    Result<(), crate::failover::single_reach::SingleReachCheck>,
    Vec<Call>,
    Result<(), std::io::ErrorKind>,
) {
    use crate::failover::single_reach::tests::{instance, restart_store};
    let bdf = if single {
        "0000:5e:13.0"
    } else {
        "0000:5e:13.1"
    };
    let setup = recorded_attach(3, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Hdd);
    let mapped = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(
        crate::bind::identity_reach(mapped.kind, mapped.pci),
        crate::failover::records::Reach::Attached,
        "premise: the mappings record a device of another reach than the record's"
    );
    assert_ne!(instance(), crate::failover::records::Reach::Attached);
    let record = crate::failover::single_reach::tests::single(
        crate::failover::restart::tests::shard_record(3),
        instance(),
    );
    let store = restart_store(record);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held_lock = super::connect_tests::held_device_lock(&setup, bdf);
    let before = calls().len();
    let connect = |built: &crate::bind::NvmeBinding| {
        ready_reads(3);
        let held = (
            crate::failover::assignment_tests::record(),
            instance(),
            built,
        );
        let (host, lock) = (setup.host(), &setup.lock);
        match single {
            true => connect_single_restart::<Scripted>(
                host,
                lock,
                &mut registration,
                CONFIG,
                held,
                limits(),
            ),
            false => {
                let _mapped = assume_supplies(DeviceKind::Hdd);
                SpdkDisk::<Scripted>::attach_restart(
                    host,
                    lock,
                    &mut registration,
                    CONFIG,
                    held.0,
                    limits(),
                )
                .map(|disk| {
                    let own = disk.own();
                    (disk, own, super::connect::Compared::assumed())
                })
                .map_err(crate::storage::device::connect::ConnectError::Attach)
            }
        }
    };
    let built = crate::bind::NvmeBinding {
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        ..crate::bind::mappings_tests::sample(None).nvme.unwrap()
    };
    let (run, disk) = restart_over_native(&store, connect, &arena, built);
    let log = calls()[before..].to_vec();
    if let Some(disk) = disk {
        finish(disk, registration);
    }
    assert_eq!(
        crate::failover::restart::tests::shard_now(&store),
        record,
        "the record stays: no bump"
    );
    drop(held_lock);
    let relock = if single {
        relocked(&setup, bdf)
    } else {
        Ok(())
    };
    (run, log, relock)
}

fn refused_before_the_device_lock(
    (run, log, relock): (
        Result<(), crate::failover::single_reach::SingleReachCheck>,
        Vec<Call>,
        Result<(), std::io::ErrorKind>,
    ),
) {
    assert_eq!(
        run,
        Err(crate::failover::single_reach::SingleReachCheck::Attach(
            SpdkAttachError::Authority(crate::failover::admission::AdmissionError::Binding)
        )),
        "the refusal comes before the device lock"
    );
    assert_eq!(log, Vec::<Call>::new(), "no native call");
    assert_eq!(relock, Ok(()), "no device lock was taken");
}

#[test]
fn a_single_reach_restart_over_a_device_remapped_between_runs_refuses_before_the_device_lock() {
    refused_before_the_device_lock(remapped_restart(true));
}

#[test]
#[should_panic(expected = "the refusal comes before the device lock")]
fn negative_control_a_restart_attach_that_takes_no_record_reach_reaches_the_device_lock() {
    let planted = remapped_restart(false);
    assert_eq!(
        planted.0,
        Err(crate::failover::single_reach::SingleReachCheck::Driver(
            crate::failover::restart::Driver::LiveQueues
        )),
        "premise: the plain attach ends at the device lock the test holds"
    );
    refused_before_the_device_lock(planted);
}

#[test]
fn a_single_reach_restart_over_an_attached_device_reaches_fb_under_the_driver_s_attached_statement()
{
    use crate::failover::records::Reach;
    use crate::failover::single_reach::tests::{restart_store, single};
    let bdf = "0000:5e:13.2";
    let setup = recorded_attach(3, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Hdd);
    let record = single(
        crate::failover::restart::tests::shard_record(3),
        Reach::Attached,
    );
    let store = restart_store(record);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::registered(&env, &arena);
    let connect = |built: &crate::bind::NvmeBinding| {
        ready_reads(4);
        let held = (
            crate::failover::assignment_tests::record(),
            Reach::Attached,
            built,
        );
        connect_single_restart::<Scripted>(
            setup.host(),
            &setup.lock,
            &mut registration,
            CONFIG,
            held,
            limits(),
        )
    };
    let hdd = setup.lock.mappings().unwrap().nvme.unwrap();
    let (run, disk) = restart_over_native(&store, connect, &arena, hdd);
    assert_eq!(
        run,
        Ok(()),
        "the driver states the Attached reach of its hdd device, which the record holds"
    );
    assert_eq!(
        crate::failover::restart::tests::shard_now(&store).attempts,
        4
    );
    finish(disk.expect("the driver comes back"), registration);
}

#[test]
fn a_single_reach_fresh_sequence_over_an_attached_device_reaches_fb_through_its_native_connect_and_ready_step()
 {
    use super::connect::{admit_fresh, connect_single_fresh};
    use crate::bind::authority_tests::Placement;
    use crate::failover::records::Reach;
    use crate::failover::single_reach::tests::{fresh_for, fresh_store, single};
    use crate::host::fencer::{Admitted, Fencer, Kept, Release};
    use crate::storage::store_tests::client;
    let bdf = "0000:5e:12.7";
    let setup = super::attach_tests::recorded_owner_attach(3, bdf);
    let _assumed = assume_supplies(DeviceKind::Hdd);
    let store = fresh_store(single(
        crate::failover::fresh::tests::shard_record(0),
        Reach::Attached,
    ));
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::registered(&env, &arena);
    let entry = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(
        crate::bind::identity_reach(entry.kind, entry.pci),
        Reach::Attached
    );
    let gate = crate::host::HostGate::qualified();
    let before = calls().len();
    let holds = || crate::bind::authority_tests::hold_files(&setup);
    let connect = Admitted(|kept: Kept| {
        let Kept::Admission(admitted) = kept else {
            panic!("the fresh sequence runs its admission");
        };
        assert_eq!(holds(), 1, "the attach runs under the hold");
        ready_reads(4);
        connect_single_fresh::<Scripted>(
            setup.host(),
            &setup.lock,
            &Placement,
            &mut registration,
            admitted,
            Reach::Attached,
            limits(),
        )
    });
    let mut fencer = Fencer::single_reach(
        &gate,
        &entry,
        (
            connect,
            Box::new(|reach| {
                assert_eq!(holds(), 1, "the admission runs under the hold");
                admit_fresh(setup.host(), &setup.lock, &Placement, CONFIG, reach)
            }),
        ),
        &arena,
    )
    .expect("hdd on 1d0f:8061 is recorded as single-reach");
    let mut records = crate::bind::authority_tests::owner_records(&setup);
    let run = fresh_for(Reach::Attached)
        .run(&mut client(&store), &mut records, &mut fencer)
        .map(drop)
        .map_err(|refused| refused.check);
    assert_eq!(
        holds(),
        0,
        "the hold is released behind the confirming write"
    );
    let Release::Driver(disk) = fencer.release() else {
        panic!("the fresh connect attached the driver: {run:?}");
    };
    assert_eq!(
        run,
        Ok(()),
        "the driver states the attached reach and the sequence reaches the fencing boundary"
    );
    let log = calls()[before..].to_vec();
    let connected = log
        .iter()
        .position(|call| *call == Call::Connect)
        .expect("the native connect");
    assert!(
        log[connected..].contains(&Call::Registers),
        "the ready read follows the connect: {log:?}"
    );
    assert_eq!(device_commands(&log), 0, "no device command");
    assert_eq!(crate::failover::fresh::tests::shard_now(&store).attempts, 1);
    finish(disk, registration);
}

#[test]
fn a_fresh_sequence_over_a_function_its_connect_refuses_ends_at_its_admission_with_no_bump_and_no_connect()
 {
    use super::connect::{admit_fresh, connect_single_fresh};
    use crate::bind::authority_tests::Placement;
    use crate::failover::records::Reach;
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{fresh_for, fresh_store, single};
    use crate::host::fencer::{Admitted, Fencer, Kept, Release};
    use crate::storage::store_tests::client;
    let cases = [
        (
            "the kernel driver",
            (true, false),
            Some(SpdkAttachError::KernelBinding),
        ),
        (
            "a held address",
            (false, true),
            Some(SpdkAttachError::AlreadyAttached),
        ),
        (
            "a held address under the kernel driver",
            (true, true),
            Some(SpdkAttachError::AlreadyAttached),
        ),
        ("control", (false, false), None),
    ];
    for (index, (case, (kernel, held), refusal)) in cases.into_iter().enumerate() {
        let bdf = format!("0000:5d:15.{index}");
        let setup = super::attach_tests::recorded_owner_attach(3, &bdf);
        if kernel {
            std::fs::remove_file(setup.host().pci(&bdf).join("driver")).unwrap();
            bind_driver(setup.host(), &bdf, "nvme");
        }
        if held {
            assert!(attached().insert(bdf.clone()), "{case}: premise");
        }
        let _assumed = assume_supplies(DeviceKind::Hdd);
        let store = fresh_store(single(
            crate::failover::fresh::tests::shard_record(0),
            Reach::Attached,
        ));
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::registered(&env, &arena);
        let entry = setup.lock.mappings().unwrap().nvme.unwrap();
        let gate = crate::host::HostGate::qualified();
        let before = calls().len();
        let key = crate::storage::store::Key::Shard(crate::storage::store_tests::shard());
        let stored = || {
            use crate::failover::records::{Record, ShardRecord};
            let store = store.0.borrow();
            let item = store.current(&key).expect("the shard record");
            let record = ShardRecord::decode(&item.value).expect("a shard record");
            (item.version, record.attempts)
        };
        let (version, epoch) = stored();
        assert_eq!(epoch, 0, "{case}: premise");
        let entered = std::cell::Cell::new(0);
        let connect = Admitted(|kept: Kept| {
            entered.set(entered.get() + 1);
            let Kept::Admission(admitted) = kept else {
                panic!("the fresh sequence runs its admission");
            };
            ready_reads(4);
            connect_single_fresh::<Scripted>(
                setup.host(),
                &setup.lock,
                &Placement,
                &mut registration,
                admitted,
                Reach::Attached,
                limits(),
            )
        });
        let admit =
            Box::new(|reach| admit_fresh(setup.host(), &setup.lock, &Placement, CONFIG, reach));
        let mut fencer = Fencer::single_reach(&gate, &entry, (connect, admit), &arena)
            .expect("hdd on 1d0f:8061 is recorded as single-reach");
        let mut records = crate::bind::authority_tests::owner_records(&setup);
        let run = fresh_for(Reach::Attached)
            .run(&mut client(&store), &mut records, &mut fencer)
            .map(drop)
            .map_err(|refused| refused.check);
        let connected = calls()[before..].contains(&Call::Connect);
        let released = fencer.release();
        match refusal {
            Some(refusal) => {
                assert_eq!(
                    (run, stored(), entered.get(), connected),
                    (
                        Err(SingleReachCheck::Attach(refusal)),
                        (version, epoch),
                        0,
                        false
                    ),
                    "{case}: the admission refuses ahead of the bump, the connector and the connect"
                );
                assert!(
                    !matches!(released, Release::Driver(_)),
                    "{case}: no driver was attached"
                );
                assert_eq!(
                    attached().remove(&bdf),
                    held,
                    "{case}: the refused admission left the registry's entry for the address as it stood"
                );
            }
            None => {
                let (bumped, attempts) = stored();
                assert_eq!(
                    (run, attempts, entered.get(), connected),
                    (Ok(()), 1, 1, true),
                    "{case}: a VFIO-bound function at a free address is admitted, bumped and connected"
                );
                assert!(version < bumped, "{case}: the bump commits a later version");
                let Release::Driver(disk) = released else {
                    panic!("{case}: the fresh connect attached the driver");
                };
                finish(disk, registration);
            }
        }
    }
}

type FieldChange = (&'static str, fn(&mut crate::bind::NvmeBinding));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rewrite {
    Nothing,
    Reach,
    Kind,
    Device,
    Attached,
    Record,
}

struct FreshRun {
    check: Option<crate::failover::single_reach::SingleReachCheck>,
    attempts: u32,
    commits: usize,
    native: Vec<Call>,
    connected: bool,
    relock: Result<(), std::io::ErrorKind>,
}

fn fresh_over_native(
    rewrite: Rewrite,
    config: super::disk::SpdkConfig,
    bdfs: [&str; 2],
) -> FreshRun {
    use super::connect::{admit_fresh, connect_single_fresh};
    use crate::bind::authority_tests::{Placement, owner_setup};
    use crate::failover::records::Reach;
    use crate::failover::single_reach::tests::{Locals, fresh_for, fresh_store, single};
    use crate::host::fencer::{Admitted, Fencer, Release};
    use crate::storage::store_tests::{client, shard};
    SCRIPT.take();
    let attached_reach = (DeviceKind::Hdd, (0x1d0f, 0x8061));
    let setup = owner_setup();
    let write = |kind: DeviceKind, pci: (u16, u16), bdf: &str| {
        let mut mappings = setup.lock.mappings().unwrap();
        let nvme = mappings.nvme.as_mut().unwrap();
        (nvme.kind, nvme.pci, nvme.bdf) = (kind, pci, bdf.into());
        mappings.write(&setup.state.join("mappings")).unwrap();
    };
    write(attached_reach.0, attached_reach.1, bdfs[0]);
    for bdf in bdfs {
        bind_driver(setup.host(), bdf, crate::bind::VFIO);
    }
    let _assumed = assume_supplies(DeviceKind::Hdd);
    let record = single(
        crate::failover::fresh::tests::shard_record(0),
        Reach::Attached,
    );
    let store = fresh_store(record);
    let key = crate::storage::store::Key::Shard(shard());
    let committed =
        |store: &crate::storage::store::sim::Shared| store.0.borrow().commit_count(&key);
    let before = committed(&store);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held = bdfs.map(|bdf| super::connect_tests::held_device_lock(&setup, bdf));
    let native = calls().len();
    let connected = std::cell::Cell::new(false);
    let entry = setup.lock.mappings().unwrap().nvme.unwrap();
    let gate = crate::host::HostGate::qualified();
    let connect = Admitted(|kept: crate::host::fencer::Kept| {
        let crate::host::fencer::Kept::Admission(admitted) = kept else {
            panic!("the fresh sequence runs its admission");
        };
        connected.set(true);
        match rewrite {
            Rewrite::Nothing => {}
            Rewrite::Reach => write(DeviceKind::Hdd, (0x1d0f, 0xcd02), bdfs[0]),
            Rewrite::Kind => write(DeviceKind::Ebs, attached_reach.1, bdfs[0]),
            Rewrite::Device => write(attached_reach.0, attached_reach.1, bdfs[1]),
            Rewrite::Attached => {
                write(attached_reach.0, attached_reach.1, bdfs[1]);
                assert!(attached().insert(bdfs[1].to_owned()));
            }
            Rewrite::Record => {
                let held = crate::failover::restart::LocalSource::local(&setup.lock).unwrap();
                let swapped = crate::failover::record::LocalRecord::fresh(
                    held.binding().clone(),
                    held.pair().key,
                    || Some([0x5a; 16]),
                )
                .unwrap();
                assert_ne!(swapped.pair().exhid, held.pair().exhid);
                std::fs::write(setup.state.join("authority"), swapped.encode().unwrap()).unwrap();
            }
        }
        connect_single_fresh::<Scripted>(
            setup.host(),
            &setup.lock,
            &Placement,
            &mut registration,
            admitted,
            Reach::Attached,
            limits(),
        )
    });
    let mut fencer = Fencer::single_reach(
        &gate,
        &entry,
        (
            connect,
            Box::new(|reach| admit_fresh(setup.host(), &setup.lock, &Placement, config, reach)),
        ),
        &arena,
    )
    .expect("hdd on 1d0f:8061 is recorded as single-reach");
    let check = fresh_for(Reach::Attached)
        .run(&mut client(&store), &mut Locals::default(), &mut fencer)
        .map(drop)
        .err()
        .map(|refused| refused.check);
    assert!(
        matches!(fencer.release(), Release::Unconnected),
        "{rewrite:?}: no driver attached"
    );
    drop(held);
    FreshRun {
        check,
        attempts: crate::failover::restart::tests::shard_now(&store).attempts,
        commits: committed(&store) - before,
        native: calls()[native..].to_vec(),
        connected: connected.get(),
        relock: relocked(&setup, bdfs[0]).and(relocked(&setup, bdfs[1])),
    }
}

#[test]
fn a_mapping_rewritten_between_the_single_reach_fresh_admission_and_its_attach_refuses_before_the_device_lock()
 {
    use crate::failover::admission::AdmissionError;
    use crate::failover::single_reach::SingleReachCheck;
    let premise = fresh_over_native(Rewrite::Nothing, CONFIG, ["0000:5e:10.0", "0000:5e:10.1"]);
    assert_eq!(
        premise.check,
        Some(SingleReachCheck::Driver(
            crate::failover::restart::Driver::LiveQueues
        )),
        "premise: the attach over the admitted entry reaches the device lock the test holds"
    );
    assert!(premise.connected);
    let rows = [
        (Rewrite::Reach, ["0000:5e:10.2", "0000:5e:10.3"]),
        (Rewrite::Kind, ["0000:5e:14.3", "0000:5e:14.4"]),
        (Rewrite::Device, ["0000:5e:10.4", "0000:5e:10.5"]),
        (Rewrite::Attached, ["0000:5e:10.6", "0000:5e:10.7"]),
        (Rewrite::Record, ["0000:5e:11.4", "0000:5e:11.5"]),
    ];
    for (rewrite, bdfs) in rows {
        let run = fresh_over_native(rewrite, CONFIG, bdfs);
        assert_eq!(
            run.check,
            Some(SingleReachCheck::Attach(SpdkAttachError::Authority(
                AdmissionError::Binding
            ))),
            "{rewrite:?}"
        );
        assert!(run.connected, "{rewrite:?}: the connect closure ran");
        assert_eq!(
            (run.attempts, run.commits),
            (1, 1),
            "{rewrite:?}: the rewrite falls behind the bump by the sequence's order, so E = 1 and the bump is the one shard write"
        );
        assert_eq!(
            run.native,
            Vec::<Call>::new(),
            "{rewrite:?}: no native call"
        );
        assert_eq!(run.relock, Ok(()), "{rewrite:?}: no device lock was taken");
        if rewrite == Rewrite::Attached {
            assert!(attached().remove(bdfs[1]));
        }
    }
}

#[test]
fn an_invalid_configuration_refuses_the_single_reach_fresh_admission_before_the_bump() {
    use crate::failover::single_reach::SingleReachCheck;
    let invalid = super::disk::SpdkConfig {
        queue_depth: 0,
        ..CONFIG
    };
    let run = fresh_over_native(Rewrite::Nothing, invalid, ["0000:5e:11.0", "0000:5e:11.1"]);
    assert_eq!(
        run.check,
        Some(SingleReachCheck::Attach(SpdkAttachError::Config))
    );
    assert_eq!(
        (run.attempts, run.commits),
        (0, 0),
        "E and the shard's version stay"
    );
    assert!(!run.connected, "no connect");
    assert_eq!(run.native, Vec::<Call>::new(), "no native call");
    assert_eq!(run.relock, Ok(()));
}

#[test]
fn each_single_reach_entry_point_refuses_a_record_of_shared_reach_before_the_device_lock() {
    use super::connect::admit_fresh;
    use crate::bind::authority_tests::{Placement, owner_setup};
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let binding = SpdkAttachError::Authority(AdmissionError::Binding);
    let ebs = (DeviceKind::Ebs, (0x1d0f, 0x8061));
    assert_eq!(crate::bind::identity_reach(ebs.0, ebs.1), Reach::Shared);

    let bdf = "0000:5e:11.2";
    let setup = recorded_attach(0, Live::Recorded, bdf);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    let before = calls().len();
    let restart = SpdkDisk::<Scripted>::attach_single_restart(
        setup.host(),
        &setup.lock,
        &mut registration,
        CONFIG,
        (
            crate::failover::assignment_tests::record(),
            Reach::Shared,
            &setup.lock.mappings().unwrap().nvme.unwrap(),
        ),
        limits(),
    )
    .map(drop);
    assert_eq!(restart, Err(binding.clone()), "the restart's attach");
    assert_eq!(
        calls()[before..].to_vec(),
        Vec::<Call>::new(),
        "no native call"
    );
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");

    let bdf = "0000:5e:11.3";
    SCRIPT.take();
    let setup = owner_setup();
    let mut mappings = setup.lock.mappings().unwrap();
    let nvme = mappings.nvme.as_mut().unwrap();
    (nvme.kind, nvme.pci, nvme.bdf) = (ebs.0, ebs.1, bdf.into());
    mappings.write(&setup.state.join("mappings")).unwrap();
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    let entry = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(
        admit_fresh(setup.host(), &setup.lock, &Placement, CONFIG, Reach::Shared).map(drop),
        Err(binding.clone()),
        "the fresh admission"
    );
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    let before = calls().len();
    let fresh = SpdkDisk::<Scripted>::attach_single_fresh(
        setup.host(),
        &setup.lock,
        &Placement,
        &mut registration,
        CONFIG,
        (
            crate::bind::AttachAuthority::of(crate::failover::fresh::tests::local_record(), entry),
            Reach::Shared,
        ),
        limits(),
    )
    .map(drop);
    assert_eq!(fresh, Err(binding), "the fresh attach");
    assert_eq!(
        calls()[before..].to_vec(),
        Vec::<Call>::new(),
        "no native call"
    );
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");
}

#[test]
fn a_restart_over_a_mapping_rewritten_to_a_kind_the_build_does_not_attach_refuses_before_the_device_lock()
 {
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let bdf = "0000:5e:12.0";
    let setup = recorded_attach(2, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let entry = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(
        (
            entry.kind,
            crate::bind::identity_reach(entry.kind, entry.pci)
        ),
        (DeviceKind::Hdd, Reach::Instance),
        "premise: the mappings name another kind of the record's reach than the build attaches"
    );
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    let before = calls().len();
    let restart = SpdkDisk::<Scripted>::attach_single_restart(
        setup.host(),
        &setup.lock,
        &mut registration,
        CONFIG,
        (
            crate::failover::assignment_tests::record(),
            Reach::Instance,
            &setup.lock.mappings().unwrap().nvme.unwrap(),
        ),
        limits(),
    )
    .map(drop);
    assert_eq!(
        restart,
        Err(SpdkAttachError::Authority(AdmissionError::Binding))
    );
    assert_eq!(
        calls()[before..].to_vec(),
        Vec::<Call>::new(),
        "no native call"
    );
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");
    let gate = crate::host::HostGate::qualified();
    let connect = crate::host::fencer::Admitted(
        |_| -> crate::storage::device::connect::SingleConnected<SpdkDisk<'_, Scripted>> {
            panic!("no sequence runs over a fencer that was not built")
        },
    );
    let rebuilt = crate::host::fencer::Fencer::single_reach(
        &gate,
        &entry,
        (connect, Box::new(|_| Err(SpdkAttachError::Config))),
        &arena,
    );
    assert_eq!(
        rebuilt.err(),
        Some(crate::failover::single_reach::SingleReachCheck::Unsupplied),
        "the next start builds its fencer from the rewritten mapping and parks"
    );
}

#[test]
fn a_single_reach_restart_refuses_the_accepted_nvme_mapping_outside_its_selection_before_the_device_lock()
 {
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let bdf = "0000:5e:14.7";
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let mapped = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(
        (
            mapped.kind,
            crate::bind::identity_reach(mapped.kind, mapped.pci),
            crate::storage::device::attaches_kind(mapped.kind, mapped.pci)
        ),
        (DeviceKind::Nvme, Reach::Instance, true),
        "premise: the table accepts the mapped nvme row with no selection"
    );
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    let mut attach = || {
        let before = calls().len();
        let restart = SpdkDisk::<Scripted>::attach_single_restart(
            setup.host(),
            &setup.lock,
            &mut registration,
            CONFIG,
            (
                crate::failover::assignment_tests::record(),
                Reach::Instance,
                &mapped,
            ),
            limits(),
        )
        .map(drop);
        assert_eq!(
            calls()[before..].to_vec(),
            Vec::<Call>::new(),
            "no native call"
        );
        restart
    };
    assert_eq!(
        attach(),
        Err(SpdkAttachError::Authority(AdmissionError::Binding)),
        "a restart that admits each pair the table attaches goes on to the device lock"
    );
    let selected = assume_supplies(DeviceKind::Nvme);
    assert_eq!(
        attach(),
        Err(SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock)),
        "under the kind's selection the same attach reaches the device lock the test holds"
    );
    drop(selected);
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");
}

#[test]
fn the_single_reach_fresh_admission_and_attach_refuse_the_accepted_nvme_mapping_outside_its_selection()
 {
    use super::connect::admit_fresh;
    use crate::bind::authority_tests::{Placement, owner_setup};
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let bdf = "0000:5e:14.6";
    SCRIPT.take();
    let setup = owner_setup();
    let mut mappings = setup.lock.mappings().unwrap();
    let nvme = mappings.nvme.as_mut().unwrap();
    (nvme.kind, nvme.pci, nvme.bdf) = (DeviceKind::Nvme, (0x1d0f, 0xcd01), bdf.into());
    nvme.serial = "AWS1F2E3D4C5B6A7980".into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    assert!(
        crate::storage::device::attaches_kind(DeviceKind::Nvme, (0x1d0f, 0xcd01)),
        "premise: the table accepts the mapped nvme row with no selection"
    );
    let admit = || {
        admit_fresh(
            setup.host(),
            &setup.lock,
            &Placement,
            CONFIG,
            Reach::Instance,
        )
    };
    let binding = SpdkAttachError::Authority(AdmissionError::Binding);
    assert_eq!(
        admit().map(drop),
        Err(binding.clone()),
        "an admission that admits each pair the table attaches passes, and the fresh sequence bumps behind it"
    );
    let selected = assume_supplies(DeviceKind::Nvme);
    let mapped = admit()
        .expect("premise: under the kind's selection the admission passes")
        .entry()
        .clone();
    drop(selected);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    let mut attach = || {
        let record = crate::failover::restart::LocalSource::local(&setup.lock).unwrap();
        let before = calls().len();
        let fresh = SpdkDisk::<Scripted>::attach_single_fresh(
            setup.host(),
            &setup.lock,
            &Placement,
            &mut registration,
            CONFIG,
            (
                crate::bind::AttachAuthority::of(record, mapped.clone()),
                Reach::Instance,
            ),
            limits(),
        )
        .map(drop);
        assert_eq!(
            calls()[before..].to_vec(),
            Vec::<Call>::new(),
            "no native call"
        );
        fresh
    };
    assert_eq!(
        attach(),
        Err(binding),
        "a fresh attach that admits each pair the table attaches goes on to the device lock"
    );
    let selected = assume_supplies(DeviceKind::Nvme);
    assert_eq!(
        attach(),
        Err(SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock)),
        "under the kind's selection the same attach reaches the device lock the test holds"
    );
    drop(selected);
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");
}

#[test]
fn a_restart_over_a_mapping_that_differs_from_the_entry_its_fencer_was_built_from_refuses_before_the_device_lock()
 {
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let bdf = "0000:5e:12.3";
    let setup = recorded_attach(3, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Hdd);
    let mapped = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(
        crate::bind::identity_reach(mapped.kind, mapped.pci),
        Reach::Attached
    );
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    let mut attach = |built: &crate::bind::NvmeBinding| {
        let before = calls().len();
        let restart = SpdkDisk::<Scripted>::attach_single_restart(
            setup.host(),
            &setup.lock,
            &mut registration,
            CONFIG,
            (
                crate::failover::assignment_tests::record(),
                Reach::Attached,
                built,
            ),
            limits(),
        )
        .map(drop);
        assert_eq!(
            calls()[before..].to_vec(),
            Vec::<Call>::new(),
            "no native call"
        );
        restart
    };
    assert_eq!(
        attach(&mapped),
        Err(SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock)),
        "premise: under the mapped entry the attach reaches the device lock the test holds"
    );
    let rows: [FieldChange; 9] = [
        ("volume", |entry| entry.volume.push('x')),
        ("bdf", |entry| entry.bdf = "0000:5e:12.4".into()),
        ("nsid", |entry| entry.nsid += 1),
        ("sector_size", |entry| entry.sector_size *= 2),
        ("capacity", |entry| entry.capacity += 1),
        ("original_driver", |entry| entry.original_driver.push('x')),
        ("original_override", |entry| {
            entry.original_override = Some("other".into())
        }),
        ("serial", |entry| entry.serial.push('x')),
        ("pci", |entry| entry.pci = (0x1d0f, 0x8062)),
    ];
    for (field, change) in rows {
        let mut built = mapped.clone();
        change(&mut built);
        assert_ne!(built, mapped, "{field}");
        assert_eq!(
            attach(&built),
            Err(SpdkAttachError::Authority(AdmissionError::Binding)),
            "{field}: the mappings hold another entry than the fencer was built from"
        );
    }
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");
}

fn fresh_crosses(
    kind: DeviceKind,
    pci: (u16, u16),
    bdf: &str,
    (own, other): (
        crate::failover::records::Reach,
        crate::failover::records::Reach,
    ),
) {
    use super::connect::admit_fresh;
    use crate::bind::authority_tests::{Placement, owner_setup};
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    SCRIPT.take();
    let setup = owner_setup();
    let mut mappings = setup.lock.mappings().unwrap();
    let nvme = mappings.nvme.as_mut().unwrap();
    (nvme.kind, nvme.pci, nvme.bdf) = (kind, pci, bdf.into());
    mappings.write(&setup.state.join("mappings")).unwrap();
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    let _assumed = assume_supplies(kind);
    assert_eq!(crate::bind::identity_reach(kind, pci), own, "premise");
    assert!(
        other != Reach::Shared && other != own,
        "premise: {other:?} is the single reach other than {own:?}"
    );
    let admit = |reach: Reach| admit_fresh(setup.host(), &setup.lock, &Placement, CONFIG, reach);
    let binding = Err(SpdkAttachError::Authority(AdmissionError::Binding));
    assert_eq!(
        admit(other).map(drop),
        binding,
        "the fresh admission under {other:?} over a mapped entry of {own:?} reach"
    );
    let admission = admit(own).expect("the admission passes under the mapped entry's reach");
    let mapped = admission.entry().clone();
    assert_eq!((mapped.kind, mapped.pci), (kind, pci), "premise");
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut attach = |reach: Reach| {
        let record = crate::failover::restart::LocalSource::local(&setup.lock).unwrap();
        let before = calls().len();
        let admitted = crate::bind::AttachAuthority::of(record, mapped.clone());
        let fresh = super::connect::connect_single_fresh::<Scripted>(
            setup.host(),
            &setup.lock,
            &Placement,
            &mut registration,
            super::connect::FreshAdmission::of(admitted, CONFIG),
            reach,
            limits(),
        )
        .map(drop)
        .map_err(|refused| match refused {
            super::connect::ConnectError::Attach(refusal) => refusal,
            _ => panic!("{reach:?}: the connect attached a driver"),
        });
        assert_eq!(
            calls()[before..].to_vec(),
            Vec::<Call>::new(),
            "{reach:?}: no native call"
        );
        fresh
    };
    let lock_entry = || super::connect_tests::lock_entry_stands(&setup, bdf);
    assert!(!lock_entry(), "premise: {bdf} has no lock entry");
    assert_eq!(
        attach(other),
        binding,
        "the fresh attach under {other:?} over the admitted entry of {own:?} reach, with the device lock free"
    );
    assert!(
        !lock_entry(),
        "the fresh attach under {other:?} made no lock entry"
    );
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    assert!(
        lock_entry(),
        "premise: the device lock makes the entry the probe reads"
    );
    assert_eq!(
        attach(own),
        Err(SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock)),
        "premise: under the mapped entry's reach {own:?} the fresh attach reaches the device lock the test holds"
    );
    assert_eq!(
        attach(other),
        binding,
        "the fresh attach under {other:?} over the admitted entry of {own:?} reach"
    );
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");
}

#[test]
fn the_fresh_attach_refuses_another_reach_and_each_changed_field_of_the_admitted_entry_apart() {
    use super::connect::admit_fresh;
    use crate::bind::authority_tests::{Placement, owner_setup};
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let bdf = "0000:5e:12.5";
    SCRIPT.take();
    let setup = owner_setup();
    let mut mappings = setup.lock.mappings().unwrap();
    let nvme = mappings.nvme.as_mut().unwrap();
    (nvme.kind, nvme.pci, nvme.bdf) = (DeviceKind::Hdd, (0x1d0f, 0x8061), bdf.into());
    mappings.write(&setup.state.join("mappings")).unwrap();
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    let _assumed = assume_supplies(DeviceKind::Hdd);
    let admission = admit_fresh(
        setup.host(),
        &setup.lock,
        &Placement,
        CONFIG,
        Reach::Attached,
    )
    .expect("the admission passes over the mapped entry");
    let mapped = admission.entry().clone();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    let mut attach = |entry: crate::bind::NvmeBinding| {
        let record = crate::failover::restart::LocalSource::local(&setup.lock).unwrap();
        let before = calls().len();
        let fresh = SpdkDisk::<Scripted>::attach_single_fresh(
            setup.host(),
            &setup.lock,
            &Placement,
            &mut registration,
            CONFIG,
            (
                crate::bind::AttachAuthority::of(record, entry),
                Reach::Attached,
            ),
            limits(),
        )
        .map(drop);
        assert_eq!(
            calls()[before..].to_vec(),
            Vec::<Call>::new(),
            "no native call"
        );
        fresh
    };
    let binding = Err(SpdkAttachError::Authority(AdmissionError::Binding));
    assert_eq!(
        attach(mapped.clone()),
        Err(SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock)),
        "premise: the admitted entry under its own reach reaches the device lock the test holds"
    );
    let rows: [FieldChange; 8] = [
        ("volume", |entry| entry.volume.push('x')),
        ("bdf", |entry| entry.bdf = "0000:5e:12.6".into()),
        ("nsid", |entry| entry.nsid += 1),
        ("sector_size", |entry| entry.sector_size *= 2),
        ("capacity", |entry| entry.capacity += 1),
        ("original_driver", |entry| entry.original_driver.push('x')),
        ("original_override", |entry| {
            entry.original_override = Some("other".into())
        }),
        ("serial", |entry| entry.serial.push('x')),
    ];
    for (field, change) in rows {
        let mut admitted = mapped.clone();
        change(&mut admitted);
        assert_eq!(
            crate::bind::identity_reach(admitted.kind, admitted.pci),
            Reach::Attached,
            "{field}: the reach stays"
        );
        assert_eq!(
            attach(admitted),
            binding,
            "{field}: the mappings hold another entry than the admitted one"
        );
    }
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");
    fresh_crosses(
        DeviceKind::Nvme,
        (0x1d0f, 0xcd01),
        "0000:5e:14.0",
        (Reach::Instance, Reach::Attached),
    );
    fresh_crosses(
        DeviceKind::Hdd,
        (0x1d0f, 0xcd02),
        "0000:5e:14.1",
        (Reach::Instance, Reach::Attached),
    );
    fresh_crosses(
        DeviceKind::Hdd,
        (0x1d0f, 0x8061),
        "0000:5e:14.2",
        (Reach::Attached, Reach::Instance),
    );
}

#[test]
fn each_single_reach_entry_point_refuses_a_namespace_id_of_zero_or_the_all_namespaces_id_before_the_device_lock()
 {
    for supplied in [false, true] {
        entry_points_refuse_namespace(0, supplied, ["0000:5e:12.1", "0000:5e:12.2"]);
        entry_points_refuse_namespace(u32::MAX, supplied, ["0000:5e:13.6", "0000:5e:13.7"]);
    }
}

fn entry_points_refuse_namespace(nsid: u32, supplied: bool, [restart_bdf, fresh_bdf]: [&str; 2]) {
    use super::checks::IdentityPart;
    use super::connect::admit_fresh;
    use crate::bind::authority_tests::{Placement, owner_setup};
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let unnamed = match supplied {
        true => SpdkAttachError::Identity(IdentityPart::Namespace),
        false => SpdkAttachError::Authority(AdmissionError::Binding),
    };
    let zeroed = |setup: &Setup, kind: DeviceKind, pci: (u16, u16), bdf: &str| {
        let mut mappings = setup.lock.mappings().unwrap();
        let nvme = mappings.nvme.as_mut().unwrap();
        (nvme.kind, nvme.pci, nvme.bdf, nvme.nsid) = (kind, pci, bdf.into(), nsid);
        mappings.write(&setup.state.join("mappings")).unwrap();
    };
    let _assumed = supplied.then(|| assume_supplies(DeviceKind::Hdd));
    let attached = (DeviceKind::Hdd, (0x1d0f, 0x8061));

    let bdf = restart_bdf;
    let setup = recorded_attach(3, Live::Recorded, bdf);
    zeroed(&setup, attached.0, attached.1, bdf);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    let before = calls().len();
    let restart = SpdkDisk::<Scripted>::attach_single_restart(
        setup.host(),
        &setup.lock,
        &mut registration,
        CONFIG,
        (
            crate::failover::assignment_tests::record(),
            Reach::Attached,
            &setup.lock.mappings().unwrap().nvme.unwrap(),
        ),
        limits(),
    )
    .map(drop);
    assert_eq!(
        restart,
        Err(unnamed.clone()),
        "the restart's attach at namespace ID {nsid:#x}, supplies {supplied}"
    );
    assert_eq!(
        calls()[before..].to_vec(),
        Vec::<Call>::new(),
        "no native call"
    );
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");

    let bdf = fresh_bdf;
    SCRIPT.take();
    let setup = owner_setup();
    zeroed(&setup, attached.0, attached.1, bdf);
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    let entry = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(
        admit_fresh(
            setup.host(),
            &setup.lock,
            &Placement,
            CONFIG,
            Reach::Attached
        )
        .map(drop),
        Err(unnamed.clone()),
        "the fresh admission at namespace ID {nsid:#x}, supplies {supplied}"
    );
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    let before = calls().len();
    let fresh = SpdkDisk::<Scripted>::attach_single_fresh(
        setup.host(),
        &setup.lock,
        &Placement,
        &mut registration,
        CONFIG,
        (
            crate::bind::AttachAuthority::of(crate::failover::fresh::tests::local_record(), entry),
            Reach::Attached,
        ),
        limits(),
    )
    .map(drop);
    assert_eq!(
        fresh,
        Err(unnamed),
        "the fresh attach at namespace ID {nsid:#x}, supplies {supplied}"
    );
    assert_eq!(
        calls()[before..].to_vec(),
        Vec::<Call>::new(),
        "no native call"
    );
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");
}

#[test]
fn the_fresh_admission_refuses_a_shared_reach_before_it_reads_the_assignment_s_admission() {
    use super::connect::admit_fresh;
    use crate::bind::authority_tests::owner_setup;
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    struct Unread;
    impl crate::bind::Metadata for Unread {
        fn get(&self, path: &str) -> std::io::Result<String> {
            panic!("a refused admission reached the instance metadata at {path}")
        }
    }
    let setup = owner_setup();
    let _assumed = assume_supplies(DeviceKind::Hdd);
    assert_eq!(
        admit_fresh(setup.host(), &setup.lock, &Unread, CONFIG, Reach::Shared).map(drop),
        Err(SpdkAttachError::Authority(AdmissionError::Binding)),
        "a shared reach is refused ahead of the admission's metadata reads"
    );
}

#[test]
fn the_fresh_admission_refuses_a_mapping_its_connect_refuses_on_the_build_or_the_recorded_serial() {
    use super::checks::IdentityPart;
    use super::connect::admit_fresh;
    use crate::bind::authority_tests::{Placement, owner_setup};
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let bdf = "0000:5e:13.4";
    let setup = owner_setup();
    let remap = |serial: Option<&str>| {
        let mut mappings = setup.lock.mappings().unwrap();
        let nvme = mappings.nvme.as_mut().unwrap();
        (nvme.kind, nvme.pci, nvme.bdf) = (DeviceKind::Hdd, (0x1d0f, 0x8061), bdf.into());
        if let Some(serial) = serial {
            nvme.serial = serial.into();
        }
        mappings.write(&setup.state.join("mappings")).unwrap();
    };
    remap(None);
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    let admit = || {
        admit_fresh(
            setup.host(),
            &setup.lock,
            &Placement,
            CONFIG,
            Reach::Attached,
        )
        .map(drop)
    };
    assert_eq!(
        admit(),
        Err(SpdkAttachError::Authority(AdmissionError::Binding)),
        "outside the assumed supplies the build attaches no hdd, and the admission refuses as the attach does"
    );
    let _assumed = assume_supplies(DeviceKind::Hdd);
    assert_eq!(
        admit(),
        Ok(()),
        "control: under the supplies the mapping's own serial is admitted"
    );
    remap(Some("vol0fedcba9876543210"));
    let entry = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(
        super::checks::recorded_identity(&entry).map(drop),
        Err(IdentityPart::SerialRule),
        "premise: the connect refuses the serial of another volume"
    );
    assert_eq!(
        admit(),
        Err(SpdkAttachError::Identity(IdentityPart::SerialRule)),
        "the admission refuses the recorded serial ahead of its token"
    );
}

#[test]
fn the_fresh_admission_refuses_a_recorded_geometry_that_no_attach_accepts_ahead_of_its_token() {
    use super::connect::admit_fresh;
    use crate::bind::authority_tests::{Placement, owner_setup};
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let bdf = "0000:5e:1f.0";
    let setup = owner_setup();
    let remap = |geometry: Option<(u32, u64)>| {
        let mut mappings = setup.lock.mappings().unwrap();
        let nvme = mappings.nvme.as_mut().unwrap();
        (nvme.kind, nvme.pci, nvme.bdf) = (DeviceKind::Hdd, (0x1d0f, 0x8061), bdf.into());
        if let Some((sector_size, capacity)) = geometry {
            (nvme.sector_size, nvme.capacity) = (sector_size, capacity);
        }
        mappings.write(&setup.state.join("mappings")).unwrap();
    };
    remap(None);
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    let _assumed = assume_supplies(DeviceKind::Hdd);
    let admit = || {
        admit_fresh(
            setup.host(),
            &setup.lock,
            &Placement,
            CONFIG,
            Reach::Attached,
        )
        .map(drop)
    };
    assert_eq!(
        admit(),
        Ok(()),
        "control: the mapping's own geometry is admitted"
    );
    let own = setup.lock.mappings().unwrap().nvme.unwrap();
    let (sector, capacity) = (own.sector_size, own.capacity);
    let refused = [
        ("a sector below 512 bytes", (256, capacity)),
        (
            "a sector that does not divide the I/O unit",
            (1536, 1536 * 4096),
        ),
        ("a capacity below one I/O unit", (512, 2048)),
        (
            "a capacity that is no multiple of the sector",
            (sector, capacity + 1),
        ),
    ];
    for (case, geometry) in refused {
        remap(Some(geometry));
        let entry = setup.lock.mappings().unwrap().nvme.unwrap();
        assert!(
            !super::checks::recorded_geometry(&entry),
            "premise: {case} is a geometry no attach accepts: {geometry:?}"
        );
        assert_eq!(
            super::checks::recorded_identity(&entry).map(drop),
            Ok(()),
            "premise: {case}: the entry passes the admission's other checks"
        );
        assert_eq!(
            admit(),
            Err(SpdkAttachError::Authority(AdmissionError::Unattached)),
            "{case}: the admission refuses as the persist's check does and issues no token"
        );
    }
    remap(Some((sector, capacity)));
    assert_eq!(admit(), Ok(()), "the own geometry is admitted again");
}

fn restart_crosses(
    row: usize,
    kind: DeviceKind,
    bdf: &str,
    (own, other): (
        crate::failover::records::Reach,
        crate::failover::records::Reach,
    ),
) {
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let setup = recorded_attach(row, Live::Recorded, bdf);
    let _assumed = assume_supplies(kind);
    let mapped = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(crate::bind::identity_reach(mapped.kind, mapped.pci), own);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let held = super::connect_tests::held_device_lock(&setup, bdf);
    let mut attach = |config: crate::storage::SpdkConfig, reach: Reach| {
        let before = calls().len();
        let restart = SpdkDisk::<Scripted>::attach_single_restart(
            setup.host(),
            &setup.lock,
            &mut registration,
            config,
            (crate::failover::assignment_tests::record(), reach, &mapped),
            limits(),
        )
        .map(drop);
        assert_eq!(
            calls()[before..].to_vec(),
            Vec::<Call>::new(),
            "{reach:?}: no native call"
        );
        restart
    };
    let binding = Err(SpdkAttachError::Authority(AdmissionError::Binding));
    assert_eq!(
        attach(CONFIG, own),
        Err(SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock)),
        "premise: under the mapped entry's reach {own:?} the restart reaches the device lock the test holds"
    );
    assert_eq!(
        attach(CONFIG, other),
        binding,
        "a record of {other:?} reach over the built entry of {own:?} reach"
    );
    let invalid = crate::storage::SpdkConfig {
        queue_depth: 0,
        ..CONFIG
    };
    assert!(
        !invalid.is_valid(),
        "premise: a zero queue depth is invalid"
    );
    assert_eq!(
        attach(invalid, own),
        Err(SpdkAttachError::Config),
        "an invalid configuration under the mapped entry's reach {own:?}"
    );
    assert_eq!(
        attach(invalid, other),
        Err(SpdkAttachError::Config),
        "an invalid configuration under the other single reach {other:?}: the configuration check comes first"
    );
    assert_eq!(
        attach(invalid, Reach::Shared),
        binding,
        "a shared reach under an invalid configuration, over an entry of {own:?} reach"
    );
    drop(held);
    assert_eq!(relocked(&setup, bdf), Ok(()), "no device lock was taken");
}

#[test]
fn a_restart_over_the_built_entry_refuses_another_reach_and_a_shared_reach_ahead_of_the_configuration()
 {
    use crate::failover::records::Reach;
    let (attached, instance) = (Reach::Attached, Reach::Instance);
    restart_crosses(3, DeviceKind::Hdd, "0000:5e:13.3", (attached, instance));
    restart_crosses(1, DeviceKind::Nvme, "0000:5e:13.5", (instance, attached));
}

#[test]
fn a_fresh_admission_refuses_an_invalid_configuration_ahead_of_a_shared_reach() {
    use super::connect::admit_fresh;
    use crate::bind::authority_tests::Placement;
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::Reach;
    let setup = Setup::new();
    let mapped = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(
        crate::bind::identity_reach(mapped.kind, mapped.pci),
        Reach::Shared,
        "premise: the mapping is of shared reach, so the reach comparison passes a shared reach"
    );
    assert!(
        (setup.lock.prepare_authority(setup.host(), &Placement)).is_ok(),
        "premise: the admission passes, so the shared guard alone refuses a valid configuration"
    );
    let invalid = crate::storage::SpdkConfig {
        queue_depth: 0,
        ..CONFIG
    };
    assert!(
        !invalid.is_valid(),
        "premise: a zero queue depth is invalid"
    );
    let admit =
        |config, reach| admit_fresh(setup.host(), &setup.lock, &Placement, config, reach).map(drop);
    assert_eq!(
        admit(CONFIG, Reach::Shared),
        Err(SpdkAttachError::Authority(AdmissionError::Binding)),
        "premise: a valid configuration under a shared reach meets the shared guard"
    );
    assert_eq!(
        admit(invalid, Reach::Shared),
        Err(SpdkAttachError::Config),
        "an invalid configuration under a shared reach: the configuration check comes first"
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Picked {
    limit: usize,
    tokens: Vec<u64>,
    staged: usize,
    certified: usize,
    accepted: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Recorded {
    Pick(Picked),
    Word(bool),
}

thread_local! {
    /// `RECORDED` preserves the call order of picks and `drained` results within each thread.
    static RECORDED: std::cell::RefCell<Vec<Recorded>> = const { std::cell::RefCell::new(Vec::new()) };
    static READS: std::cell::RefCell<Vec<(u64, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct Recording<'l>(SpdkDisk<'l, Scripted>);

// SAFETY: `Recording` forwards the caller's arguments unchanged to `self.0.submit_read`, `self.0.submit_write` and `self.0.submit_reservation`, preserving their submission preconditions.
unsafe impl Disk for Recording<'_> {
    fn geometry(&self) -> crate::storage::DeviceGeometry {
        self.0.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), crate::storage::SubmitRefusal> {
        // SAFETY: the caller satisfies `submit_read`'s preconditions for the unchanged `token`, `device` and `memory`.
        let accepted = unsafe { self.0.submit_read(token, device, memory) };
        if accepted.is_ok() {
            READS.with_borrow_mut(|reads| reads.push((token.raw(), device.start())));
        }
        accepted
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), crate::storage::SubmitRefusal> {
        // SAFETY: the caller satisfies `submit_write`'s preconditions for the unchanged `token`, `device` and `memory`.
        unsafe { self.0.submit_write(token, device, memory) }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.0.reservation_limits()
    }

    fn single_reach(&self) -> Option<crate::storage::device::SingleReach<'_>> {
        self.0.single_reach()
    }

    fn check_reservation_report(
        &self,
        bytes: &[u8],
    ) -> Result<(), crate::storage::device::reservation::ReportError> {
        self.0.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: crate::storage::ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), crate::storage::SubmitRefusal> {
        // SAFETY: the caller satisfies `submit_reservation`'s preconditions for the unchanged `token`, `command` and `memory`.
        unsafe { self.0.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        let limit = sink.remaining();
        let mut picked = Vec::with_capacity(limit);
        self.0
            .pick_completions(&mut CompletionSink::new(&mut picked, limit));
        for completion in &picked {
            sink.push(*completion)
                .expect("the recording pick stayed inside the sink's room");
        }
        let witness = self.0.witness();
        crate::instrument::unmeasured(|| {
            RECORDED.with_borrow_mut(|all| {
                all.push(Recorded::Pick(Picked {
                    limit,
                    tokens: picked
                        .iter()
                        .map(|completion| completion.token.raw())
                        .collect(),
                    staged: witness.staged,
                    certified: witness.certified,
                    accepted: witness.accepted,
                }));
            });
        });
    }

    fn drained(&self) -> bool {
        let word = self.0.drained();
        crate::instrument::unmeasured(|| {
            RECORDED.with_borrow_mut(|all| all.push(Recorded::Word(word)));
        });
        word
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.0.admit_medium(gate);
    }

    fn quiesce(&mut self) -> crate::storage::QuiesceStatus {
        self.0.quiesce()
    }

    fn service(&mut self) {
        self.0.service();
    }

    fn lost(&self) -> bool {
        self.0.lost()
    }

    fn loss_word(&self) -> Option<crate::storage::LossWord> {
        self.0.loss_word()
    }

    fn attach_facts(&self) -> Option<&crate::storage::AttachFacts> {
        self.0.attach_facts()
    }
}

#[test]
fn the_recording_wrapper_forwards_its_scripted_driver_s_loss_and_word() {
    let mut made = 0;
    crate::storage::device::loss_pairing::reports::<Recording<'_>>(|| {
        SCRIPT.take();
        made += 1;
        let address = format!("scripted:recording-loss-pairing-{made}");
        let disk = SpdkDisk::<Scripted>::scripted(&address, super::disk_tests::limits(4));
        crate::storage::device::loss_pairing::Subject::new(
            Recording(disk),
            |disk| super::disk_tests::refuse_submit_as_gone(&mut disk.0),
            |disk| disk.quiesce(),
        )
    });
}

type NativeVolume<'s, 'a, 'l> =
    crate::storage::Volume<'s, 'a, crate::storage::test_platform::TestPlatform, Recording<'l>>;

#[derive(Debug, Clone, Copy)]
struct Overdue {
    token: u64,
    cap: u32,
    metadata_done: u64,
}

const T0: u64 = 7_000_000_000;
const BOUND: u64 = crate::storage::gate_fixture::BOOTSTRAP_COMMAND_BOUND_NS;
const ROOT_BYTES: u64 = crate::failover::records::ROOT_UNITS * crate::storage::IO_UNIT as u64;

fn native_driver<'l>(
    setup: &'l Setup,
    registration: &mut ArenaRegistration<'_>,
) -> (SpdkDisk<'l, Scripted>, u32) {
    let mut disk = attach(setup, &setup.lock, registration).unwrap();
    disk.enable_reservations(registration).unwrap();
    let entries = SCRIPT.with_borrow(|script| {
        script
            .allocated
            .expect("premise: the attach allocated the qpair")
            .0
    });
    (disk, super::limits::completion_cap(entries))
}

fn overdue_probe(
    bdf: &str,
    body: impl FnOnce(
        &crate::storage::Storage<crate::storage::test_platform::TestPlatform>,
        &mut NativeVolume<'_, '_, '_>,
        Overdue,
    ),
) {
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::{MetadataOutcome, ServingAuthority, Volume};
    let setup = recorded_attach(1, Live::Recorded, bdf);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let _gated = crate::storage::volume::gated();
    let (env, arena) = (Environment::detached(), gate_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let (mut disk, cap) = native_driver(&setup, &mut registration);
    let geometry = disk.geometry();
    disk.set_facts(crate::storage::volume_fixture::facts_for(
        geometry.capacity,
        geometry.max_transfer,
    ));
    ready_reads(512);
    let storage = crate::storage::owner_fixture::hardware_storage_on(512 << 10, 3 * 16384, 64);
    let authority = ServingAuthority::fixture_pair_under(
        crate::storage::gate_fixture::limits(),
        crate::storage::next_session(),
        admitted().pair(),
    );
    let mut volume = Volume::attach(
        &storage,
        &arena,
        Recording(disk),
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
    crate::host::renewal::read_naming(&mut volume);
    storage.platform.ticks(&[Some(T0)]);
    SCRIPT.with_borrow_mut(|script| script.poll.extend(std::iter::repeat_n((0, false), 64)));
    READS.with_borrow_mut(Vec::clear);
    for _ in 0..32 {
        if READS.with_borrow(|reads| !reads.is_empty()) {
            break;
        }
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    let (token, start) = READS
        .with_borrow(|reads| reads.first().copied())
        .expect("premise: a probe read is accepted");
    assert_eq!(start, 0, "premise: the probe reads slot A's root block");
    let _ = volume.poll_storage(0, &mut out);
    out.clear();
    SCRIPT.with_borrow_mut(|script| script.poll.clear());
    assert_eq!(
        (volume.metadata_outcome(), volume.readiness().initializing()),
        (MetadataOutcome::Bootstrapping, true),
        "premise: the bootstrap waits on its probe read"
    );
    assert_eq!(
        SCRIPT.with_borrow(|script| script.queued.len()),
        1,
        "premise: the native layer owes the probe read's callback alone"
    );
    let metadata_done = volume.report().metadata_done;
    storage.platform.ticks(&[Some(T0 + BOUND + 1)]);
    drop(out);
    body(
        &storage,
        &mut volume,
        Overdue {
            token,
            cap,
            metadata_done,
        },
    );
    finish(released_driver(volume), registration);
}

#[derive(Debug)]
struct Ticked {
    native: (u32, i32),
    pick: Picked,
    word: bool,
    delivered: usize,
    stale: usize,
    flag: bool,
    /// For the pick after an overdue reading, `again` records the native (limit, return) pair, the number of completions pushed, and the driver word read after the pick.
    again: Option<((u32, i32), usize, bool)>,
}

fn ticked(volume: &mut NativeVolume<'_, '_, '_>) -> Ticked {
    let polls =
        || SCRIPT.with_borrow(|script| (script.poll_limits.len(), script.poll_returns.len()));
    let (limits, returns) = polls();
    let stale = volume.report().stale;
    RECORDED.with_borrow_mut(Vec::clear);
    let mut out = Vec::with_capacity(16);
    let _ = volume.poll_storage(0, &mut out);
    drop(out);
    let native = |at: usize| {
        SCRIPT.with_borrow(|script| {
            (
                script.poll_limits[limits + at],
                script.poll_returns[returns + at],
            )
        })
    };
    let recorded = RECORDED.with_borrow_mut(std::mem::take);
    let (pick, word, again) = match &recorded[..] {
        [Recorded::Pick(pick), Recorded::Word(word)] => (pick, word, None),
        [
            Recorded::Pick(pick),
            Recorded::Word(word),
            Recorded::Pick(behind),
            Recorded::Word(proved),
        ] => (pick, word, Some((native(1), behind.tokens.len(), *proved))),
        _ => panic!(
            "the tick makes one pick and reads the driver's word once behind it, and once more behind an overdue reading: {recorded:?}"
        ),
    };
    let picks = 1 + usize::from(again.is_some());
    assert_eq!(
        polls(),
        (limits + picks, returns + picks),
        "each pick of the tick adds exactly one native limit and one native return to the trace"
    );
    let native = native(0);
    let stale = usize::try_from(volume.report().stale - stale).unwrap();
    let delivered = (pick.tokens.len())
        .checked_sub(stale)
        .expect("a stale completion is one the pick pushed");
    let flag = crate::storage::gate_fixture::pick_drained(volume);
    assert_eq!(
        flag,
        pick.limit > 0 && delivered + stale == 0 && *word,
        "the tick's flag is the conjunction over the report it consumed: {pick:?}, {delivered} delivered, {stale} stale, word {word}"
    );
    assert!(
        again.is_none() || flag,
        "a tick picks once more only behind an empty, drained pick: {recorded:?}"
    );
    Ticked {
        native,
        pick: pick.clone(),
        word: *word,
        delivered,
        stale,
        flag,
        again,
    }
}

#[test]
fn an_overdue_bootstrap_read_behind_a_native_poll_that_spends_its_budget_stays_outstanding_and_applies_next()
 {
    use crate::storage::MetadataOutcome;
    overdue_probe("0000:6a:00.0", |storage, volume, probe| {
        SCRIPT.with_borrow_mut(|script| script.spend.push_back(probe.cap));
        let spent = ticked(volume);
        let (native, returned) = spent.native;
        assert!(
            native > 0,
            "premise: the native poll ran with a positive limit"
        );
        assert_eq!(
            returned,
            i32::try_from(native.min(probe.cap)).unwrap(),
            "premise: the native poll returned its effective budget min({native}, {})",
            probe.cap
        );
        assert_eq!(
            (
                spent.pick.limit > 0,
                spent.delivered,
                spent.stale,
                spent.word
            ),
            (true, 0, 0, false),
            "the tick's poll report: a positive limit, nothing delivered, nothing stale, the word false: {spent:?}"
        );
        assert!(
            !spent.flag,
            "the tick behind the spent poll reads its flag false: {spent:?}"
        );
        assert_eq!(
            (spent.pick.staged, spent.pick.certified, spent.pick.accepted),
            (0, 0, 1),
            "no terminal is staged and the probe read is outstanding"
        );
        assert_eq!(
            (
                volume.metadata_outcome(),
                volume.readiness().initializing(),
                storage.is_closed()
            ),
            (MetadataOutcome::Bootstrapping, true, false),
            "the overdue read behind the spent poll does not end the open held"
        );
        let applied = ticked(volume);
        assert_eq!(
            (applied.pick.tokens.clone(), applied.flag),
            (vec![probe.token], false),
            "the next pick delivers the probe read's own token: {applied:?}"
        );
        assert_eq!(
            volume.report().metadata_done,
            probe.metadata_done + 1,
            "the owner applies the probe read's terminal"
        );
        let mut out = Vec::with_capacity(16);
        for _ in 0..8 {
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
        }
        let reads = READS.with_borrow(Clone::clone);
        assert_eq!(
            (
                reads.iter().map(|read| read.1).collect::<Vec<_>>(),
                volume.metadata_outcome(),
                volume.report().metadata_submitted
            ),
            (
                vec![0, crate::storage::IO_UNIT as u64],
                MetadataOutcome::Unformatted,
                2
            ),
            "behind the applied probe of slot A the bootstrap reads slot B's root block and ends its two probes unformatted"
        );
        assert!(!storage.is_closed(), "the open is not held");
    });
}

/// The native fake returns zeros for unmapped sectors.
fn copy_into_fake(media: &crate::storage::device::sim::Media) {
    SCRIPT.with_borrow_mut(|script| {
        let sector = script
            .facts
            .as_ref()
            .expect("premise: the attach read its namespace facts")
            .sector_size as usize;
        script.medium = true;
        script.media.clear();
        let media = media.borrow();
        assert_eq!(
            media.len() % sector,
            0,
            "premise: the medium is whole sectors"
        );
        let sectors = media.chunks_exact(sector).enumerate();
        for (lba, bytes) in sectors.filter(|(_, bytes)| bytes.iter().any(|byte| *byte != 0)) {
            let lba = u64::try_from(lba).expect("a sector index fits u64");
            script.media.insert(lba, bytes.to_vec());
        }
        let zeros = vec![0; sector];
        let sectors = u64::try_from(media.len() / sector).expect("a sector count fits u64");
        let same = media
            .chunks_exact(sector)
            .zip(0..sectors)
            .all(|(bytes, lba)| script.media.get(&lba).map_or(&zeros[..], Vec::as_slice) == bytes);
        assert!(
            same && script.media.keys().all(|lba| *lba < sectors),
            "premise: the fake's sector map reads back as the medium, each absent sector as zeros"
        );
    });
}

fn root_reads() -> Vec<u64> {
    READS.with_borrow(|reads| {
        (reads.iter())
            .map(|read| read.1)
            .filter(|start| *start < ROOT_BYTES)
            .collect()
    })
}

fn released_driver<'l>(mut volume: NativeVolume<'_, '_, 'l>) -> SpdkDisk<'l, Scripted> {
    SCRIPT.with_borrow_mut(|script| script.registers.clear());
    let mut attempts = 0;
    loop {
        match volume.release_driver() {
            Ok((_, Recording(disk))) => return disk,
            Err(back) if attempts < 8 => {
                attempts += 1;
                volume = back.0;
                let mut out = Vec::with_capacity(16);
                let _ = volume.poll_storage(0, &mut out);
            }
            Err(back) => panic!("the closed volume proves no stop: {:?}", back.1),
        }
    }
}

/// `body` runs with a sealed warm attempt on the native fake. The attempt submitted its slot read at `T0`, the native
/// layer owes that read's success, and elapsed time since `T0` exceeds the bound. `body` receives a snapshot of the
/// fake's sector map after `copy_into_fake` copies tenure A's medium.
fn warm_overdue(
    bdf: &str,
    entries: u32,
    body: impl FnOnce(
        &crate::storage::Storage<crate::storage::test_platform::TestPlatform>,
        &mut NativeVolume<'_, '_, '_>,
        Overdue,
        std::collections::BTreeMap<u64, Vec<u8>>,
    ),
) {
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::warm_sim::{block_unit, carrying, inline, layout, storage};
    use crate::storage::{IO_UNIT, MetadataOutcome, Readiness, ServingAuthority, Volume};
    let (media, records) =
        crate::storage::volume::removal_tenure(BlockWrite::Sealed, BlockWrite::Sealed);
    let record = crate::failover::restart::tests::shard_now(&records);
    READS.with_borrow_mut(Vec::clear);
    let setup = recorded_attach(1, Live::Recorded, bdf);
    SCRIPT.with_borrow_mut(|script| {
        let facts = script.facts.as_mut();
        let facts = facts.expect("premise: the recorded attach scripts its namespace facts");
        facts.max_queue_size = entries;
    });
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let _gated = crate::storage::volume::gated();
    let env = Environment::detached();
    let arena = crate::storage::volume_fixture::pools_maintained(
        crate::storage::test_platform::TestPlatform::heap(4096),
        (4, crate::storage::volume_fixture::BUFFER),
        (9, crate::storage::volume_fixture::BUFFER),
        (1, 4096),
        2,
    );
    let mut registration = registration_tests::ready(&env, &arena);
    let (disk, cap) = native_driver(&setup, &mut registration);
    assert_eq!(
        SCRIPT.with_borrow(|script| script.allocated.map(|allocated| allocated.0)),
        Some(entries),
        "{entries} entries: premise: the attach allocated a qpair of {entries} entries"
    );
    ready_reads(512);
    assert_eq!(
        (
            disk.acceptance().verdicts()[1],
            disk.attach_facts().map(|facts| facts.block_write)
        ),
        (
            SupplyVerdict::Accepted(Mechanism::Sealed),
            Some(BlockWrite::Sealed)
        ),
        "{entries} entries: premise: the nvme record's attach hands the volume the sealed verdict"
    );
    copy_into_fake(&media);
    let copied = SCRIPT.with_borrow(|script| script.media.clone());
    let storage = storage(1);
    let mut format = [0; 16];
    crate::storage::volume_fixture::fixture_format(&mut format)
        .expect("premise: the writer's fixture draws its format ID");
    let label =
        crate::storage::recovery::Labeled::Committed(crate::storage::recovery::FormatId(format));
    let authority = ServingAuthority::fixture_pair_under(
        crate::storage::gate_fixture::limits(),
        crate::storage::session_at(3, 4),
        admitted().pair(),
    )
    .labeled(label);
    let source = crate::storage::volume::WarmSource::new(
        &record,
        layout(),
        authority.session(),
        &crate::storage::volume_fixture::fenced(&[]),
    )
    .expect("premise: the record names the checkpoint");
    let mut volume = Volume::attach(
        &storage,
        &arena,
        Recording(disk),
        ScriptedClock::trusted(),
        carrying(authority, source),
        8,
        crate::storage::volume_fixture::TICK,
        &mut crate::storage::EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .unwrap_or_else(|error| panic!("{entries} entries: attach: {error:?}"));
    assert_eq!(
        volume.label(),
        label,
        "{entries} entries: premise: the attempt decides its root pair under the committed label"
    );
    inline(|| {
        let mut out = Vec::with_capacity(16);
        for _ in 0..32 {
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
        }
        crate::host::renewal::read_naming(&mut volume);
        storage.platform.ticks(&[Some(T0)]);
        assert_eq!(
            READS.with_borrow(Vec::len),
            0,
            "{entries} entries: premise: the attempt reads nothing ahead of its naming read"
        );
        let slot =
            |start: u64| start >= ROOT_BYTES && start < u64::from(block_unit(0)) * IO_UNIT as u64;
        let mut held = None;
        for _ in 0..512 {
            held = READS
                .with_borrow(|reads| reads.last().copied())
                .filter(|read| slot(read.1));
            if held.is_some() {
                break;
            }
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
        }
        let (token, _) = held.unwrap_or_else(|| {
            panic!("{entries} entries: premise: the warm attempt submits its slot read")
        });
        SCRIPT.with_borrow_mut(|script| script.poll.push_back((0, false)));
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
        assert!(
            crate::storage::gate_fixture::pick_drained(&volume),
            "{entries} entries: premise: the first tick behind the slot read's submit made an empty, drained pick at T0"
        );
        assert_eq!(
            root_reads(),
            [0, IO_UNIT as u64],
            "{entries} entries: premise: the gate's two root probes precede the slot read"
        );
        assert_eq!(
            (
                SCRIPT.with_borrow(|script| script.queued.len()),
                volume.metadata_outcome(),
                volume.readiness()
            ),
            (1, MetadataOutcome::Bootstrapping, Readiness::Loading),
            "{entries} entries: premise: the native layer owes the slot read's callback alone and the attempt loads"
        );
        let metadata_done = volume.report().metadata_done;
        storage.platform.ticks(&[Some(T0 + BOUND + 1)]);
        drop(out);
        body(
            &storage,
            &mut volume,
            Overdue {
                token,
                cap,
                metadata_done,
            },
            copied,
        );
    });
    finish(released_driver(volume), registration);
}

fn account(volume: &NativeVolume<'_, '_, '_>) -> impl PartialEq + std::fmt::Debug + use<> {
    (
        volume.recovery_report().warm,
        volume.report().metadata_failed,
        volume.warm_decided(),
    )
}

fn custody(
    volume: &NativeVolume<'_, '_, '_>,
) -> (Vec<u64>, u32, u32, crate::storage::device::Admission) {
    let held = (volume.table_tokens().into_iter())
        .filter(|(_, held)| *held)
        .map(|(token, _)| token.raw())
        .collect();
    let table = volume.table_report();
    (held, table.pending, table.abandoned, table.admission)
}

#[derive(Debug, Clone, Copy)]
struct Qpair {
    entries: u32,
    cap: u32,
    limit_to_cap: std::cmp::Ordering,
}

const WIDE: Qpair = Qpair {
    entries: 256,
    cap: 64,
    limit_to_cap: std::cmp::Ordering::Less,
};

const NARROW: Qpair = Qpair {
    entries: 16,
    cap: 4,
    limit_to_cap: std::cmp::Ordering::Greater,
};

fn spent_tick(volume: &mut NativeVolume<'_, '_, '_>, overdue: Overdue, qpair: Qpair) -> Ticked {
    let Qpair {
        entries,
        cap,
        limit_to_cap,
    } = qpair;
    assert_eq!(
        overdue.cap, cap,
        "{entries} entries: premise: a qpair of {entries} entries caps a native poll at {cap} completions"
    );
    SCRIPT.with_borrow_mut(|script| script.spend.push_back(cap));
    let spent = ticked(volume);
    let (native, returned) = spent.native;
    let limit = u32::try_from(spent.pick.limit).expect("a pick's limit fits u32");
    assert!(
        limit > 0,
        "{entries} entries: premise: the pick ran with room: {spent:?}"
    );
    assert_eq!(
        native, limit,
        "{entries} entries: premise: the pick certifies nothing ahead of its poll and the driver's depth holds the pick's limit, so the native poll runs with that limit: {spent:?}"
    );
    assert_eq!(
        limit.cmp(&cap),
        limit_to_cap,
        "{entries} entries: premise: the pick's limit {limit} compares {limit_to_cap:?} to the completion cap {cap}"
    );
    assert_eq!(
        returned,
        i32::try_from(limit.min(cap)).unwrap(),
        "{entries} entries: premise: the native poll returned its effective budget min({limit}, {cap})"
    );
    assert_eq!(
        (spent.delivered, spent.stale, spent.word, spent.flag),
        (0, 0, false, false),
        "{entries} entries: the tick's poll report: nothing delivered, nothing stale, the word false, and the tick's flag false: {spent:?}"
    );
    assert_eq!(
        (spent.pick.staged, spent.pick.certified, spent.pick.accepted),
        (0, 0, 1),
        "{entries} entries: no terminal is staged and the slot read is outstanding"
    );
    spent
}

fn opens_warm_behind_a_spent_poll(bdf: &str, qpair: Qpair) {
    use crate::storage::{IO_UNIT, MetadataOutcome, Readiness};
    let entries = qpair.entries;
    warm_overdue(bdf, entries, |storage, volume, overdue, copied| {
        assert!(
            !volume.warm_decided(),
            "{entries} entries: premise: with its slot read outstanding the attempt has decided no warm load"
        );
        let before = account(volume);
        spent_tick(volume, overdue, qpair);
        assert_eq!(
            (
                volume.metadata_outcome(),
                volume.readiness(),
                storage.is_closed()
            ),
            (MetadataOutcome::Bootstrapping, Readiness::Loading, false),
            "{entries} entries: the overdue slot read behind the spent poll does not end the open held"
        );
        assert_eq!(
            account(volume),
            before,
            "{entries} entries: the deferral leaves the warm report, the failed count and the warm decision as they stood"
        );
        let applied = ticked(volume);
        assert_eq!(
            (applied.pick.tokens.clone(), applied.delivered, applied.flag),
            (vec![overdue.token], 1, false),
            "{entries} entries: the next pick delivers the slot read's own token: {applied:?}"
        );
        assert_eq!(
            volume.report().metadata_done,
            overdue.metadata_done + 1,
            "{entries} entries: the owner applies the slot read's terminal"
        );
        let mut out = Vec::with_capacity(16);
        for _ in 0..512 {
            if !volume.readiness().initializing() {
                break;
            }
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
        }
        assert_eq!(
            (volume.metadata_outcome(), storage.is_closed()),
            (MetadataOutcome::Open, false),
            "{entries} entries: the sealed warm attempt opens"
        );
        assert!(
            volume.warm_decided(),
            "{entries} entries: the opened attempt's warm load reached its deciding result"
        );
        assert_eq!(
            volume
                .format_id()
                .map(crate::storage::recovery::Labeled::Committed),
            Some(volume.label()),
            "{entries} entries: the root gate opens on roots that carry the committed label's format ID"
        );
        let warm = volume.recovery_report().warm;
        assert_eq!(
            (
                warm.cold_root,
                warm.failed_units,
                warm.unread_units,
                warm.suffix_missed,
                warm.suffix_unread
            ),
            (false, 0, 0, 0, 0),
            "{entries} entries: the attempt verifies the slot and the suffix whole: {warm:?}"
        );
        assert_eq!(
            warm.installed,
            u64::from(crate::storage::volume::REMOVAL_TENURE_OBJECTS - 1),
            "{entries} entries: the load installs the checkpoint's objects but the one the suffix removes: {warm:?}"
        );
        assert_eq!(
            root_reads(),
            [0, IO_UNIT as u64],
            "{entries} entries: the attempt reads the root area with the gate's two probes alone"
        );
        let written = SCRIPT.with_borrow(|script| {
            let writes = script.submits.iter().filter(|submitted| submitted.write);
            (writes.count(), script.media == copied)
        });
        assert_eq!(
            written,
            (0, true),
            "{entries} entries: the warm attempt writes nothing to the medium, so the checkpoint and its roots stand as the tenure left them"
        );
        let live = match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay(),
            began => began,
        };
        assert_eq!(
            live,
            Ok(Readiness::Live),
            "{entries} entries: premise: the opened volume goes live"
        );
        let mut reader = storage.register().expect("a registration");
        let found: Vec<_> = (1..=crate::storage::volume::REMOVAL_TENURE_OBJECTS)
            .map(|n| {
                let key = crate::storage::warm_sim::object_key(n);
                crate::storage::lookup_tests::lookup(&mut reader, &key, 4).map(drop)
            })
            .collect();
        let expected: Vec<_> = (1..=crate::storage::volume::REMOVAL_TENURE_OBJECTS)
            .map(
                |n| match n == crate::storage::volume::REMOVAL_TENURE_REMOVED {
                    true => Err(crate::storage::LookupError::Missing),
                    false => Ok(()),
                },
            )
            .collect();
        assert_eq!(
            found, expected,
            "{entries} entries: the restored index finds each checkpoint object but the one the suffix removes"
        );
    });
}

fn ends_held_behind_a_proved_empty_poll(bdf: &str, qpair: Qpair) {
    use crate::storage::{MetadataOutcome, Readiness};
    let entries = qpair.entries;
    warm_overdue(bdf, entries, |storage, volume, overdue, _| {
        assert!(
            !volume.warm_decided(),
            "{entries} entries: premise: with its slot read outstanding the control's attempt has decided no warm load"
        );
        let before = account(volume);
        spent_tick(volume, overdue, qpair);
        assert_eq!(
            (
                volume.metadata_outcome(),
                volume.readiness(),
                storage.is_closed()
            ),
            (MetadataOutcome::Bootstrapping, Readiness::Loading, false),
            "{entries} entries: premise: the control's read waits behind the same spent poll"
        );
        assert_eq!(
            account(volume),
            before,
            "{entries} entries: premise: the control's deferral leaves the warm report, the failed count and the warm decision as they stood"
        );
        SCRIPT.with_borrow_mut(|script| script.finished.extend([0, 0]));
        let proved = ticked(volume);
        assert!(
            proved.native.0 > 0 && proved.native.1 == 0,
            "{entries} entries: premise: the native poll ran with a positive limit and returned nothing: {proved:?}"
        );
        assert!(
            matches!(proved.again, Some(((limit, 0), 0, true)) if limit > 0),
            "{entries} entries: behind the overdue reading the tick makes one more native poll, which returns nothing below its budget and reads the word true: {proved:?}"
        );
        assert_eq!(
            (
                proved.pick.limit > 0,
                proved.delivered,
                proved.stale,
                proved.word,
                proved.flag
            ),
            (true, 0, 0, true, true),
            "{entries} entries: premise: the poll below its budget proves the queue empty and the tick's flag holds: {proved:?}"
        );
        assert_eq!(
            (
                proved.pick.staged,
                proved.pick.certified,
                proved.pick.accepted,
                SCRIPT.with_borrow(|script| script.queued.len())
            ),
            (0, 0, 1, 1),
            "{entries} entries: premise: the slot read stays with the driver and the native layer still owes it: {proved:?}"
        );
        assert_eq!(
            volume.report().metadata_done,
            overdue.metadata_done,
            "{entries} entries: premise: no terminal applies"
        );
        assert_eq!(
            account(volume),
            before,
            "{entries} entries: the expiry ends the open held and leaves the warm report, the failed count and the warm decision as they stood ahead of both overdue ticks"
        );
        assert_eq!(
            custody(volume),
            (
                vec![overdue.token],
                1,
                0,
                crate::storage::device::Admission::Open
            ),
            "{entries} entries: behind the expiry the command table, its admission open, holds the slot read's token as its one pending command and abandoned none"
        );
        assert_eq!(
            (
                volume.metadata_outcome(),
                volume.readiness(),
                storage.is_closed()
            ),
            (MetadataOutcome::Bootstrapping, Readiness::Withheld, true),
            "{entries} entries: premise: the arrangement stamps its slot read at T0 and the spent poll gives it no later stamp, so a proved empty poll at the same clock reading ends the open held"
        );
        assert!(
            !volume.is_lost(),
            "{entries} entries: the expiry behind a healthy native poll leaves the volume with no device loss"
        );
    });
}

#[test]
fn an_overdue_slot_read_behind_a_native_poll_that_spends_its_budget_waits_and_the_sealed_attempt_opens_warm()
 {
    opens_warm_behind_a_spent_poll("0000:6a:00.2", WIDE);
    opens_warm_behind_a_spent_poll("0000:6a:00.4", NARROW);
    ends_held_behind_a_proved_empty_poll("0000:6a:00.3", WIDE);
    ends_held_behind_a_proved_empty_poll("0000:6a:00.5", NARROW);
}

#[test]
fn an_overdue_bootstrap_read_the_native_layer_never_completes_ends_the_open_held_at_a_poll_below_its_budget()
 {
    use crate::storage::{MetadataOutcome, Readiness};
    overdue_probe("0000:6a:00.1", |storage, volume, probe| {
        assert!(
            !volume.warm_decided(),
            "premise: the cold bootstrap, which carries no warm source, records no warm decision"
        );
        let before = account(volume);
        SCRIPT.with_borrow_mut(|script| script.spend.push_back(probe.cap));
        let spent = ticked(volume);
        assert_eq!(
            (
                spent.native.0 > 0,
                spent.native.1,
                spent.delivered,
                spent.stale,
                spent.word,
                spent.flag
            ),
            (
                true,
                i32::try_from(spent.native.0.min(probe.cap)).unwrap(),
                0,
                0,
                false,
                false
            ),
            "premise: the first native poll runs with a positive limit, spends its effective budget, moves nothing and leaves the tick's flag false: {spent:?}"
        );
        assert_eq!(
            (spent.pick.staged, spent.pick.certified, spent.pick.accepted),
            (0, 0, 1),
            "premise: no terminal is staged and the probe read is outstanding behind the spent poll"
        );
        assert_eq!(
            (
                volume.metadata_outcome(),
                volume.readiness(),
                storage.is_closed()
            ),
            (MetadataOutcome::Bootstrapping, Readiness::Loading, false),
            "premise: the overdue read stays loading behind the spent poll"
        );
        assert_eq!(
            account(volume),
            before,
            "premise: the deferral leaves the warm report, the failed count and the warm decision as they stood"
        );
        SCRIPT.with_borrow_mut(|script| script.finished.extend([0, 0]));
        let proved = ticked(volume);
        let (native, returned) = proved.native;
        assert!(
            native > 0 && returned == 0 && native.min(probe.cap) > 0,
            "premise: the native poll ran with a positive limit {native} and returned nothing, below its effective budget min({native}, {})",
            probe.cap
        );
        assert!(
            matches!(proved.again, Some(((limit, 0), 0, true)) if limit > 0),
            "behind the overdue reading the tick makes one more native poll, which returns nothing below its budget and reads the word true: {proved:?}"
        );
        assert_eq!(
            SCRIPT.with_borrow(|script| script.queued.len()),
            1,
            "premise: the native layer still owes the probe read's callback"
        );
        assert_eq!(
            (
                proved.pick.limit > 0,
                proved.delivered,
                proved.stale,
                proved.word
            ),
            (true, 0, 0, true),
            "the tick's poll report: a positive limit, nothing delivered, nothing stale, the word true: {proved:?}"
        );
        assert!(
            proved.flag,
            "the tick behind the proved empty poll reads its flag true: {proved:?}"
        );
        assert_eq!(
            (
                proved.pick.staged,
                proved.pick.certified,
                proved.pick.accepted
            ),
            (0, 0, 1),
            "the probe read stays outstanding with the driver"
        );
        assert_eq!(
            (
                volume.metadata_outcome(),
                volume.readiness(),
                storage.is_closed()
            ),
            (MetadataOutcome::Bootstrapping, Readiness::Withheld, true),
            "the probe read is stamped and overdue at this clock reading and the spent poll gave it no later stamp: the first proved empty poll at the same reading ends the open held"
        );
        assert_eq!(
            volume.report().metadata_done,
            probe.metadata_done,
            "no terminal was applied"
        );
        assert_eq!(
            account(volume),
            before,
            "the expiry leaves the warm report, the failed count and the warm decision as they stood ahead of both overdue ticks"
        );
        assert_eq!(
            custody(volume),
            (
                vec![probe.token],
                1,
                0,
                crate::storage::device::Admission::Open
            ),
            "behind the expiry the command table, its admission open, holds the probe read's token as its one pending command and abandoned none"
        );
        assert!(
            !volume.is_lost(),
            "the expiry behind a healthy native poll leaves the volume with no device loss"
        );
    });
}
