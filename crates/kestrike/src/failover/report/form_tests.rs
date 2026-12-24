use super::tests::{bare, unavailable_headroom, writer_for};
use super::*;
use crate::failover::retire::Target;
use crate::failover::sim::host;

const KEY: [u8; 32] = [0xA5; 32];
const PERIOD: NonZeroU64 = NonZeroU64::new(1_000).unwrap();

fn key(_: Host) -> Option<ReportKey> {
    Some(ReportKey::derive(&KEY))
}

fn state() -> HostState {
    HostState {
        build: BuildIdentity {
            era: records::ERA,
            digest: None,
        },
        headroom: unavailable_headroom(),
        health: None,
        detector: Detector::UNAVAILABLE,
        producer_missing: Members::Unavailable,
        recovery_io: Gauge::Unavailable,
    }
}

fn ended(status: ExitStatus) -> EndedExit {
    EndedExit {
        exit: Exit {
            operation: ExitOperation::new([7; 16]).unwrap(),
            status,
        },
        tenure: (
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(8).unwrap(),
        ),
        withdrawal: Some(Withdrawal::Planned),
    }
}

pub(crate) fn sealed_6(
    (writer, host_key, boot): (Host, &[u8; 32], [u8; 16]),
    state: &HostState,
    entries: &[VolumeEntry],
    (sequence, sealed_at_us): (u64, u64),
) -> Vec<u8> {
    let writer = writer_for(writer, host_key, boot, PERIOD);
    let slot = Slot {
        sequence,
        sealed_at_us,
        next_due: 0,
    };
    let mut bytes = writer.encode_as::<ENTRY_6>(6, state, entries, slot);
    let tag = sha256::tag(&ReportKey::derive(host_key).0, DOMAIN, &bytes);
    bytes.extend_from_slice(&tag);
    bytes
}

#[test]
fn a_reader_accepts_schema_5_and_schema_6_and_refuses_the_versions_beside_them() {
    let plain = bare("vol-0a", RecordedRole::Owner);
    let carrying = VolumeEntry {
        ended: Some(Ended::Takeover),
        ended_exit: Some(ended(ExitStatus::Exited)),
        ..plain
    };
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    let five = writer.seal(&state(), &[plain], 0, 0).unwrap();
    let six = sealed_6((host(1), &KEY, [9; 16]), &state(), &[carrying], (2, 0));
    assert_eq!((five.len(), six.len()), (306 + 509, 306 + 535));
    let mut reader = Reader::default();
    let first = reader.accept(&five, key).unwrap();
    let second = reader.accept(&six, key).unwrap();
    assert_eq!((first.schema, first.entries), (5, vec![plain]));
    assert_eq!((second.schema, second.entries), (6, vec![carrying]));
    let part = &six[six.len() - TAG_LEN - 26..six.len() - TAG_LEN];
    let mut expected = vec![5];
    expected.extend([7; 16]);
    expected.extend([0, 0, 0, 3, 0, 0, 0, 8, 12]);
    assert_eq!(part, expected);
    for found in [4_u16, 7] {
        let mut other = six.clone();
        other[4..6].copy_from_slice(&found.to_be_bytes());
        let refused = Reader::default().accept(&other, key);
        assert_eq!(refused, Err(ReportError::Schema { found }));
    }
}

#[test]
fn a_schema_5_entry_refuses_what_schema_6_adds() {
    let plain = bare("vol-0a", RecordedRole::Owner);
    let exit = |status| Exit {
        operation: ExitOperation::new([7; 16]).unwrap(),
        status,
    };
    let rows = [
        (
            VolumeEntry {
                exit: Some(exit(ExitStatus::Overtaken)),
                ..plain
            },
            ReportError::Flag,
        ),
        (
            VolumeEntry {
                ended: Some(Ended::RoleChanged),
                ..plain
            },
            ReportError::Flag,
        ),
        (
            VolumeEntry {
                ended: Some(Ended::Takeover),
                ..plain
            },
            ReportError::Flag,
        ),
        (
            VolumeEntry {
                ended_exit: Some(ended(ExitStatus::Exited)),
                ..plain
            },
            ReportError::Field,
        ),
    ];
    for (entry, refusal) in rows {
        assert_eq!(entry.encode_as::<ENTRY_5>(), Err(refusal), "{entry:?}");
        let bytes = entry.encode_as::<ENTRY_6>().expect("schema 6 carries it");
        assert_eq!(VolumeEntry::decode_as(&bytes), Ok(entry));
        let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
        let sealed = writer.seal(&state(), &[entry], 0, 0);
        assert_eq!(sealed, Err(SealError::Field(refusal)), "{entry:?}");
    }
    assert!(plain.encode_as::<ENTRY_5>().is_ok());
}

#[test]
fn an_ended_exit_decodes_in_one_form_alone() {
    let plain = bare("vol-0a", RecordedRole::Owner);
    let carrying = VolumeEntry {
        ended_exit: Some(ended(ExitStatus::Exited)),
        ..plain
    };
    let bytes = carrying.encode_as::<ENTRY_6>().unwrap();
    let changed = |edit: &dyn Fn(&mut [u8])| {
        let mut bytes = bytes;
        edit(&mut bytes[ENTRY_5..]);
        VolumeEntry::decode_as(&bytes).map(|entry| entry.ended_exit)
    };
    let (flag, field) = (Err(ReportError::Flag), Err(ReportError::Field));
    assert_eq!(changed(&|part| part.fill(0)), Ok(None));
    assert_eq!(changed(&|part| part[0] = 0), flag);
    assert_eq!(changed(&|part| part[1..17].fill(0)), field);
    assert_eq!(changed(&|part| part[17..25].fill(0)), field);
    assert_eq!(changed(&|part| part[17..21].fill(0)), field);
    assert_eq!(changed(&|part| part[24] = 9), field);
    assert_eq!(changed(&|part| part[25] = 19), flag);
    assert_eq!(changed(&|part| part[0] = 17), flag);
    for (code, status) in [
        (3, ExitStatus::Withdrawn),
        (4, ExitStatus::Waiting),
        (13, ExitStatus::Restarting(Restart::Planned)),
        (14, ExitStatus::Restarting(Restart::TransferRefused)),
        (16, ExitStatus::Overtaken),
    ] {
        assert_eq!(changed(&|part| part[0] = code), Ok(Some(ended(status))));
    }
    for code in [1, 2, 6, 7, 8, 9] {
        assert_eq!(changed(&|part| part[0] = code), field, "code {code}");
    }
    let uncaused = changed(&|part| part[25] = 0).unwrap().unwrap();
    assert_eq!(uncaused.withdrawal, None);
}

#[test]
fn a_held_restart_s_entry_keeps_its_kind_beside_an_ended_exit() {
    let read = Target {
        generation: ShardGeneration::new(3).unwrap(),
        owner: host(1),
        attempts: 4,
    };
    let plain = bare("vol-0a", RecordedRole::Owner);
    let held = VolumeEntry {
        role: Some(RecordedRole::Owner),
        tenure: held_tenure(read),
        phase: Some(Phase::Held),
        ended: Some(Ended::Held),
        recovery: Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::Bump),
            next: Some(RecoveryNext::Hold),
            store: Some(StoreClass::Unknown),
            ..Recovery::UNAVAILABLE
        },
        ..VolumeEntry::unobserved(plain.volume, plain.shard)
    };
    assert!(held.held_restart());
    let carrying = VolumeEntry {
        ended_exit: Some(ended(ExitStatus::Restarting(Restart::TransferUnknown))),
        ..held
    };
    let bytes = carrying.encode_as::<ENTRY_6>().unwrap();
    let decoded = VolumeEntry::decode_as(&bytes).unwrap();
    assert_eq!(decoded, carrying);
    assert!(decoded.held_restart());
    let serving = VolumeEntry {
        served: Some(1),
        ..carrying
    };
    assert_eq!(serving.encode_as::<ENTRY_6>(), Err(ReportError::Field));
}
