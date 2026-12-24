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

pub(crate) fn sealed_7(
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
    let mut bytes = writer.encode_as::<ENTRY_7>(7, state, entries, slot);
    let tag = sha256::tag(&ReportKey::derive(host_key).0, DOMAIN, &bytes);
    bytes.extend_from_slice(&tag);
    bytes
}

#[test]
fn a_reader_accepts_schema_6_and_schema_7_and_refuses_the_versions_beside_them() {
    let plain = bare("vol-0a", RecordedRole::Owner);
    let carrying = VolumeEntry {
        ended: Some(Ended::Takeover),
        ended_exit: Some(ended(ExitStatus::Exited)),
        ..plain
    };
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    let six = writer.seal(&state(), &[plain], 0, 0).unwrap();
    let seven = sealed_7((host(1), &KEY, [9; 16]), &state(), &[carrying], (2, 0));
    assert_eq!((six.len(), seven.len()), (306 + 509, 306 + 535));
    let mut reader = Reader::default();
    let first = reader.accept(&six, key).unwrap();
    let second = reader.accept(&seven, key).unwrap();
    assert_eq!((first.schema, first.entries), (6, vec![plain]));
    assert_eq!((second.schema, second.entries), (7, vec![carrying]));
    let part = &seven[seven.len() - TAG_LEN - 26..seven.len() - TAG_LEN];
    let mut expected = vec![5];
    expected.extend([7; 16]);
    expected.extend([0, 0, 0, 3, 0, 0, 0, 8, 12]);
    assert_eq!(part, expected);
    for found in [5_u16, 8] {
        let mut other = seven.clone();
        other[4..6].copy_from_slice(&found.to_be_bytes());
        let refused = Reader::default().accept(&other, key);
        assert_eq!(refused, Err(ReportError::Schema { found }));
    }
}

#[test]
fn a_schema_6_entry_refuses_what_schema_7_adds() {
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
        assert_eq!(entry.encode_as::<ENTRY_6>(), Err(refusal), "{entry:?}");
        let bytes = entry.encode_as::<ENTRY_7>().expect("schema 7 carries it");
        assert_eq!(VolumeEntry::decode_as(&bytes), Ok(entry));
        let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
        let sealed = writer.seal(&state(), &[entry], 0, 0);
        assert_eq!(sealed, Err(SealError::Field(refusal)), "{entry:?}");
    }
    assert!(plain.encode_as::<ENTRY_6>().is_ok());
}

#[test]
fn an_ended_exit_decodes_in_one_form_alone() {
    let plain = bare("vol-0a", RecordedRole::Owner);
    let carrying = VolumeEntry {
        ended_exit: Some(ended(ExitStatus::Exited)),
        ..plain
    };
    let bytes = carrying.encode_as::<ENTRY_7>().unwrap();
    let changed = |edit: &dyn Fn(&mut [u8])| {
        let mut bytes = bytes;
        edit(&mut bytes[ENTRY_6..]);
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
    let bytes = carrying.encode_as::<ENTRY_7>().unwrap();
    let decoded = VolumeEntry::decode_as(&bytes).unwrap();
    assert_eq!(decoded, carrying);
    assert!(decoded.held_restart());
    let serving = VolumeEntry {
        served: Some(1),
        ..carrying
    };
    assert_eq!(serving.encode_as::<ENTRY_7>(), Err(ReportError::Field));
}

const FLAGS: usize = 37;
const ACCOUNT: usize = 261;

fn kept(installed: Option<u64>, omitted: Option<u64>, expired: Option<u64>) -> VolumeEntry {
    let account = Retention {
        first_damage: None,
        installed,
        omitted,
        expired,
        held_units: 9,
        failed_units: 0,
        unread_units: 0,
        suffix_damage: 0,
        suffix_tails: 0,
        suffix_dropped: 0,
        suffix_unread: 0,
        slot_superseded: 0,
        slot_withheld: 0,
    };
    VolumeEntry {
        retention: Some(account),
        ..bare("vol-0a", RecordedRole::Owner)
    }
}

fn counts(entry: &VolumeEntry) -> [Option<u64>; 3] {
    let account = entry.retention.expect("an account");
    [account.installed, account.omitted, account.expired]
}

#[test]
fn a_schema_7_account_counts_in_four_bytes_and_reads_the_largest_value_as_unknown() {
    let most = u64::from(u32::MAX - 1);
    let rows = [
        ([Some(0), Some(0), Some(0)], [0_u32, 0, 0]),
        ([Some(most), Some(most), Some(most)], [u32::MAX - 1; 3]),
        ([Some(7), Some(5), None], [7, 5, u32::MAX]),
        ([None, None, None], [u32::MAX; 3]),
    ];
    for (values, wire) in rows {
        let entry = kept(values[0], values[1], values[2]);
        let bytes = entry.encode_as::<ENTRY_7>().unwrap();
        let mut expected = vec![1, 0];
        expected.extend(wire.iter().flat_map(|count| count.to_be_bytes()));
        expected.extend([0; 4]);
        expected.extend(9_u64.to_be_bytes());
        assert_eq!(bytes[ACCOUNT..ACCOUNT + 26], expected[..], "{values:?}");
        assert_eq!(VolumeEntry::decode_as(&bytes), Ok(entry), "{values:?}");
    }
    for larger in [u64::from(u32::MAX), u64::from(u32::MAX) + 6, u64::MAX] {
        let entry = kept(Some(larger), Some(larger), Some(larger));
        let bytes = entry.encode_as::<ENTRY_7>().unwrap();
        let decoded = VolumeEntry::decode_as(&bytes).unwrap();
        assert_eq!(counts(&decoded), [None; 3], "{larger}");
    }
    let bytes = kept(Some(1), Some(2), Some(3))
        .encode_as::<ENTRY_7>()
        .unwrap();
    for free in 0..4 {
        let mut changed = bytes;
        changed[ACCOUNT + 14 + free] = 1;
        assert_eq!(
            VolumeEntry::decode_as(&changed),
            Err(ReportError::Flag),
            "{free}"
        );
    }
}

#[test]
fn an_account_s_first_byte_admits_the_label_code_0_alone() {
    let present = kept(Some(1), Some(2), None);
    let witnessed = VolumeEntry {
        witness: Some(true),
        ..present
    };
    let present = present.encode_as::<ENTRY_7>().unwrap();
    let witnessed = witnessed.encode_as::<ENTRY_7>().unwrap();
    let absent = bare("vol-0a", RecordedRole::Owner)
        .encode_as::<ENTRY_7>()
        .unwrap();
    let firsts = (present[ACCOUNT], witnessed[ACCOUNT], absent[ACCOUNT]);
    assert_eq!(firsts, (1, 3, 0));
    for code in 1..=63_u8 {
        for bytes in [present, witnessed, absent] {
            let mut labelled = bytes;
            labelled[ACCOUNT] |= code << 2;
            let refused = VolumeEntry::decode_as(&labelled);
            assert_eq!(refused, Err(ReportError::Flag), "code {code}");
        }
    }
}

#[test]
fn a_witness_is_bit_1_of_the_account_s_first_byte_in_schema_7_and_stands_beside_an_account_alone() {
    let plain = kept(Some(1), Some(2), None);
    let witnessed = VolumeEntry {
        witness: Some(true),
        ..plain
    };
    let (clear, set) = (
        plain.encode_as::<ENTRY_7>().unwrap(),
        witnessed.encode_as::<ENTRY_7>().unwrap(),
    );
    assert_eq!((clear[ACCOUNT], set[ACCOUNT]), (1, 3));
    assert_eq!(clear[FLAGS], set[FLAGS]);
    assert_eq!(
        VolumeEntry::decode_as(&clear).map(|entry| entry.witness),
        Ok(None)
    );
    assert_eq!(VolumeEntry::decode_as(&set), Ok(witnessed));
    let denied = VolumeEntry {
        witness: Some(false),
        ..plain
    };
    assert_eq!(denied.encode_as::<ENTRY_7>(), Err(ReportError::Field));
    assert_eq!(denied.encode_as::<ENTRY_6>(), Err(ReportError::Field));
    assert_eq!(witnessed.encode_as::<ENTRY_6>(), Err(ReportError::Field));
    let mut six = plain.encode_as::<ENTRY_6>().unwrap();
    six[ACCOUNT] = 3;
    assert_eq!(VolumeEntry::decode_as(&six), Err(ReportError::Flag));
    let unloaded = VolumeEntry {
        witness: Some(true),
        ..bare("vol-0a", RecordedRole::Owner)
    };
    assert_eq!(unloaded.encode_as::<ENTRY_7>(), Err(ReportError::Field));
    let mut alone = bare("vol-0a", RecordedRole::Owner)
        .encode_as::<ENTRY_7>()
        .unwrap();
    alone[ACCOUNT] = 2;
    assert_eq!(VolumeEntry::decode_as(&alone), Err(ReportError::Flag));
}

#[test]
fn a_schema_6_account_counts_in_eight_bytes_with_no_expired_count_and_no_witness() {
    let entry = kept(Some(u64::MAX), Some(u64::from(u32::MAX)), None);
    let bytes = entry.encode_as::<ENTRY_6>().unwrap();
    let mut expected = vec![1, 0];
    expected.extend(u64::MAX.to_be_bytes());
    expected.extend(u64::from(u32::MAX).to_be_bytes());
    expected.extend(9_u64.to_be_bytes());
    assert_eq!(bytes[ACCOUNT..ACCOUNT + 26], expected[..]);
    let decoded = VolumeEntry::decode_as(&bytes).unwrap();
    assert_eq!((decoded, decoded.witness), (entry, None));
    for unsealed in [
        kept(None, Some(1), None),
        kept(Some(1), None, None),
        kept(Some(1), Some(1), Some(0)),
    ] {
        assert_eq!(unsealed.encode_as::<ENTRY_6>(), Err(ReportError::Field));
        let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
        let sealed = writer.seal(&state(), &[unsealed], 0, 0);
        assert_eq!(sealed, Err(SealError::Field(ReportError::Field)));
    }
}

#[test]
fn the_end_labels_of_schema_7_take_the_codes_9_and_10_in_one_byte_of_the_entry() {
    let plain = VolumeEntry {
        ended: Some(Ended::Rerun),
        ..bare("vol-0", RecordedRole::Owner)
    };
    let former = plain.encode_as::<ENTRY_7>().unwrap();
    for (label, code) in [(Ended::RoleChanged, 9_u8), (Ended::Takeover, 10)] {
        let labeled = VolumeEntry {
            ended: Some(label),
            ..plain
        };
        let bytes = labeled.encode_as::<ENTRY_7>().unwrap();
        let moved: Vec<u8> = (bytes.iter().zip(&former))
            .filter(|(now, before)| now != before)
            .map(|(now, _)| *now)
            .collect();
        assert_eq!(moved, [code], "{label:?}");
    }
}

#[test]
fn a_full_schema_7_report_is_max_len_bytes_and_accepts_to_its_entries() {
    let entries: Vec<VolumeEntry> = (0..MAX_ENTRIES)
        .map(|at| VolumeEntry {
            ended_exit: Some(ended(ExitStatus::Exited)),
            ..bare(&format!("vol-{at:03x}"), RecordedRole::Owner)
        })
        .collect();
    let bytes = sealed_7((host(1), &KEY, [9; 16]), &state(), &entries, (2, 0));
    assert_eq!((bytes.len(), MAX_LEN), (68_786, 68_786));
    let report = Reader::default().accept(&bytes, key).unwrap();
    assert_eq!((report.schema, report.entries), (7, entries));
}

#[test]
fn a_writer_of_schema_6_seals_an_overtaken_exit_as_exited() {
    let exit = |status| Exit {
        operation: ExitOperation::new([7; 16]).unwrap(),
        status,
    };
    let overtaken = VolumeEntry {
        exit: Some(exit(ExitStatus::Overtaken)),
        ..bare("vol-0a", RecordedRole::Owner)
    };
    let folded = overtaken.folded();
    let expected = match SCHEMA {
        6 => ExitStatus::Exited,
        _ => ExitStatus::Overtaken,
    };
    assert_eq!(folded.exit, Some(exit(expected)));
    assert_eq!(folded.encode().map(|_| ()), Ok(()));
    let waiting = VolumeEntry {
        exit: Some(exit(ExitStatus::Waiting)),
        ..overtaken
    };
    assert_eq!(waiting.folded(), waiting);
}
