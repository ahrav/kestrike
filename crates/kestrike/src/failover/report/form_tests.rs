use super::tests::{bare, known, unavailable_headroom, writer_for};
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
        instance: None,
        entries_refused: None,
        other_version_frames: None,
        other_version_statuses: None,
        unstarted_owners: None,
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

pub(crate) fn sealed_as<const N: usize>(
    schema: u16,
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
    let mut bytes = writer.encode_as::<N>(schema, state, entries, slot);
    let tag = sha256::tag(&ReportKey::derive(host_key).0, DOMAIN, &bytes);
    bytes.extend_from_slice(&tag);
    bytes
}

#[test]
fn a_reader_accepts_schemas_9_to_11_and_refuses_the_versions_beside_them() {
    let plain = bare("vol-0a", RecordedRole::Owner);
    let carrying = VolumeEntry {
        ended: Some(Ended::Takeover),
        ended_exit: Some(ended(ExitStatus::Exited)),
        ..plain
    };
    let account = kept(Some(1), Some(0), Some(6)).retention.unwrap();
    let disputed = VolumeEntry {
        retention: Some(Retention {
            first_damage: Some(Damage::Unread),
            unread_units: 4,
            disputed_units: Some(3),
            disputed_blocks: Some(0),
            ..account
        }),
        ..carrying
    };
    let counted = HostState {
        other_version_frames: Some(7),
        other_version_statuses: Some(0x0304),
        ..state()
    };
    let id = (host(1), &KEY, [9; 16]);
    let counting = VolumeEntry {
        missed: Some(3),
        evicted: Some(0x0102),
        reports_late: Some(5),
        ..disputed
    };
    let eleven = sealed_as::<ENTRY_11>(11, id, &counted, &[disputed], (1, 0));
    let nine = sealed_as::<ENTRY_9>(9, id, &counted, &[plain], (2, 0));
    let ten = sealed_as::<ENTRY_10>(10, id, &counted, &[carrying], (3, 0));
    let twelve = sealed_as::<ENTRY_12>(12, id, &counted, &[counting], (1, 0));
    let thirteen = sealed_as::<ENTRY_13>(13, id, &counted, &[counting], (1, 0));
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    let seventeen = writer.seal(&counted, &[counting], 0, 0).unwrap();
    let fourteen = sealed_as::<ENTRY_13>(14, id, &counted, &[counting], (1, 0));
    let fifteen = sealed_as::<ENTRY_15>(15, id, &counted, &[counting], (1, 0));
    let sixteen = sealed_as::<ENTRY_16>(16, id, &counted, &[counting], (1, 0));
    assert_eq!(
        (
            nine.len(),
            ten.len(),
            eleven.len(),
            twelve.len(),
            thirteen.len(),
            fourteen.len(),
            fifteen.len(),
            sixteen.len(),
            seventeen.len()
        ),
        (
            336 + 518,
            336 + 544,
            345 + 548,
            354 + 573,
            354 + 611,
            354 + 611,
            363 + 697,
            363 + 725,
            380 + 725
        )
    );
    let sixth = Reader::default().accept(&fourteen, key).unwrap();
    assert_eq!((sixth.schema, sixth.entries), (14, vec![counting]));
    let seventh = Reader::default().accept(&fifteen, key).unwrap();
    assert_eq!((seventh.schema, seventh.host), (15, counted));
    assert_eq!(seventh.entries, vec![counting]);
    let eighth = Reader::default().accept(&sixteen, key).unwrap();
    assert_eq!((eighth.schema, eighth.host), (16, counted));
    assert_eq!(eighth.entries, vec![counting]);
    let ninth = Reader::default().accept(&seventeen, key).unwrap();
    assert_eq!((ninth.schema, ninth.host), (17, counted));
    assert_eq!(ninth.entries, vec![counting]);
    let whole = 6..fifteen.len() - TAG_LEN;
    assert_eq!(sixteen[whole.clone()], fifteen[whole]);
    let behind = 48 + 274;
    assert_eq!(fifteen[6..behind], fourteen[6..behind]);
    assert_eq!(fifteen[behind..behind + 9], [0; 9]);
    assert_eq!(
        fifteen[behind + 9..behind + 9 + 611],
        fourteen[behind..fourteen.len() - TAG_LEN]
    );
    // A schema-13 report has the bytes of a schema-14 one between its schema field and its tag.
    let body = 6..thirteen.len() - TAG_LEN;
    assert_eq!(thirteen[body.clone()], fourteen[body]);
    // The tag covers the schema field: each report under the other's number, with its own tag, is refused.
    for (sealed, other) in [(&fourteen, 13_u16), (&thirteen, 14)] {
        let mut renumbered = sealed.clone();
        renumbered[4..6].copy_from_slice(&other.to_be_bytes());
        let refused = Reader::default().accept(&renumbered, key);
        assert_eq!(refused, Err(ReportError::Tag), "schema {other}");
    }
    let fifth = Reader::default().accept(&thirteen, key).unwrap();
    assert_eq!((fifth.schema, fifth.entries), (13, vec![counting]));
    let mut reader = Reader::default();
    let third = reader.accept(&eleven, key).unwrap();
    let first = reader.accept(&nine, key).unwrap();
    let second = reader.accept(&ten, key).unwrap();
    let frames = [&first, &second, &third].map(|report| report.host.other_version_frames);
    assert_eq!(frames, [None, None, Some(7)]);
    assert_eq!((first.schema, first.entries), (9, vec![plain]));
    assert_eq!((second.schema, second.entries), (10, vec![carrying]));
    assert_eq!((third.schema, third.entries), (11, vec![disputed]));
    let fourth = Reader::default().accept(&twelve, key).unwrap();
    let hosts = [first.host, second.host, third.host, fourth.host];
    let statuses = hosts.map(|host| host.other_version_statuses);
    assert_eq!(statuses, [None, None, None, Some(0x0304)]);
    assert_eq!(fourth.host, counted);
    assert_eq!((fourth.schema, fourth.entries), (12, vec![counting]));
    let mut tail = vec![1, 0, 0, 0, 0, 0, 0, 0, 7];
    tail.extend([1, 0, 0, 0, 0, 0, 0, 3, 4]);
    assert_eq!(twelve[48 + 256..48 + 274], tail);
    assert_eq!(twelve[48..48 + 265], eleven[48..48 + 265]);
    for (flag, low) in [(2, 4), (0, 4)] {
        let mut body = twelve[..twelve.len() - TAG_LEN].to_vec();
        (body[48 + 265], body[48 + 273]) = (flag, low);
        let tag = sha256::tag(&ReportKey::derive(&KEY).0, DOMAIN, &body);
        body.extend_from_slice(&tag);
        let refused = Reader::default().accept(&body, key);
        assert_eq!(refused, Err(ReportError::Flag), "flag {flag}");
    }
    let unstated = HostState {
        other_version_statuses: None,
        ..counted
    };
    let none = sealed_as::<ENTRY_12>(12, id, &unstated, &[counting], (1, 0));
    assert_eq!(none[48 + 265..48 + 274], [0; 9]);
    assert_eq!(Reader::default().accept(&none, key).unwrap().host, unstated);
    let mut counts = vec![1, 0, 0, 0, 0, 0, 0, 0, 3];
    counts.extend([1, 0, 0, 0, 0, 0, 0, 1, 2]);
    counts.extend([1, 0, 0, 0, 5]);
    counts.extend([255, 255]);
    assert_eq!(
        twelve[twelve.len() - TAG_LEN - 25..twelve.len() - TAG_LEN],
        counts
    );
    assert_eq!(
        twelve[..twelve.len() - TAG_LEN - 25][354..],
        eleven[345..eleven.len() - TAG_LEN]
    );
    let mut expected = vec![5];
    expected.extend([7; 16]);
    expected.extend([0, 0, 0, 3, 0, 0, 0, 8, 12]);
    let part = &ten[ten.len() - TAG_LEN - 26..ten.len() - TAG_LEN];
    assert_eq!(part, expected);
    expected.extend([0, 3, 0, 0]);
    let part = &eleven[eleven.len() - TAG_LEN - 30..eleven.len() - TAG_LEN];
    assert_eq!(part, expected);
    assert_eq!(eleven[48 + 256..48 + 265], [1, 0, 0, 0, 0, 0, 0, 0, 7]);
    for found in [8_u16, 18] {
        let mut other = eleven.clone();
        other[4..6].copy_from_slice(&found.to_be_bytes());
        let refused = Reader::default().accept(&other, key);
        assert_eq!(refused, Err(ReportError::Schema { found }));
    }
    for found in [9_u16, 10, 12, 13, 14, 15, 16, 17] {
        let mut other = eleven.clone();
        other[4..6].copy_from_slice(&found.to_be_bytes());
        let refused = Reader::default().accept(&other, key);
        assert_eq!(refused, Err(ReportError::Length), "schema {found}");
    }
}

#[test]
fn a_schema_15_report_states_the_unstarted_owners_in_the_last_9_bytes_of_its_host_part() {
    let entry = bare("vol-0a", RecordedRole::Owner);
    let id = (host(1), &KEY, [9; 16]);
    let count = 48 + 274..48 + 283;
    let read = |bytes: &[u8]| {
        let report = Reader::default().accept(bytes, key)?;
        Ok::<_, ReportError>((report.schema, report.host.unstarted_owners, report.entries))
    };
    for (stated, bytes) in [
        (None, [0; 9]),
        (Some(0), [1, 0, 0, 0, 0, 0, 0, 0, 0]),
        (Some(0x0203), [1, 0, 0, 0, 0, 0, 0, 2, 3]),
        (Some(u64::MAX), [1, 255, 255, 255, 255, 255, 255, 255, 255]),
    ] {
        let state = HostState {
            other_version_statuses: Some(7),
            unstarted_owners: stated,
            ..state()
        };
        let sealed = sealed_as::<ENTRY_15>(15, id, &state, &[entry], (1, 0));
        assert_eq!(sealed[count.clone()], bytes, "{stated:?}");
        let report = Reader::default().accept(&sealed, key).unwrap();
        assert_eq!((report.host, report.entries), (state, vec![entry]));
        for schema in [13, 14] {
            let sealed = sealed_as::<ENTRY_13>(schema, id, &state, &[entry], (1, 0));
            assert_eq!(read(&sealed), Ok((schema, None, vec![entry])));
        }
    }
    let sealed = sealed_as::<ENTRY_15>(15, id, &state(), &[entry], (1, 0));
    for (at, value) in [(0, 2), (8, 1)] {
        let mut body = sealed[..sealed.len() - TAG_LEN].to_vec();
        body[count.start + at] = value;
        let tag = sha256::tag(&ReportKey::derive(&KEY).0, DOMAIN, &body);
        body.extend_from_slice(&tag);
        assert_eq!(read(&body), Err(ReportError::Flag), "byte {at} at {value}");
    }
}

#[test]
fn a_schema_9_entry_refuses_what_schema_10_adds() {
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
        assert_eq!(entry.encode_as::<ENTRY_9>(), Err(refusal), "{entry:?}");
        let bytes = entry.encode_as::<ENTRY_10>().expect("schema 10 carries it");
        assert_eq!(VolumeEntry::decode_as(&bytes), Ok(entry));
        let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
        let sealed = writer.seal(&state(), &[entry], 0, 0).unwrap();
        let accepted = Reader::default().accept(&sealed, key).unwrap();
        assert_eq!((accepted.schema, accepted.entries), (SCHEMA, vec![entry]));
    }
    assert!(plain.encode_as::<ENTRY_9>().is_ok());
}

#[test]
fn a_schema_9_entry_with_the_check_window_reads_whole_and_names_the_label() {
    let plain = bare("vol-0a", RecordedRole::Owner);
    let parked = VolumeEntry {
        recovery: Recovery {
            kind: Some(RecoveryKind::Fresh),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::Window),
            next: Some(RecoveryNext::Stop),
            ..Recovery::UNAVAILABLE
        },
        ..plain
    };
    let bytes = parked.encode_as::<ENTRY_9>().unwrap();
    assert_eq!(bytes[196], 48);
    let read = VolumeEntry::decode_as(&bytes).unwrap();
    assert_eq!(read.recovery.check, Some(RecoveryCheck::Window));
    assert_eq!(read, parked);
    let mut past = bytes;
    past[196] = 49;
    assert_eq!(VolumeEntry::decode_as(&past), Err(ReportError::Flag));
    let other = bare("vol-0b", RecordedRole::Standby);
    let entries = [parked, other];
    let sealed = sealed_as::<ENTRY_9>(9, (host(1), &KEY, [9; 16]), &state(), &entries, (1, 0));
    let accepted = Reader::default().accept(&sealed, key).unwrap();
    assert_eq!((accepted.schema, accepted.entries), (9, entries.to_vec()));
}

#[test]
fn an_ended_exit_decodes_in_one_form_alone() {
    let plain = bare("vol-0a", RecordedRole::Owner);
    let carrying = VolumeEntry {
        ended_exit: Some(ended(ExitStatus::Exited)),
        ..plain
    };
    let bytes = carrying.encode_as::<ENTRY_10>().unwrap();
    let changed = |edit: &dyn Fn(&mut [u8])| {
        let mut bytes = bytes;
        edit(&mut bytes[ENTRY_9..]);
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
    for (schema, withdrawals) in [(10, 18), (11, 19)] {
        let read = |at: usize, code: u8| match schema {
            10 => ended_with::<ENTRY_10>(&carrying, at, code),
            _ => ended_with::<ENTRY_11>(&carrying, at, code),
        };
        for code in 0..=u8::MAX {
            let at = usize::from(code).checked_sub(1);
            let expected = match at.and_then(|at| EXITS[..16].get(at)) {
                Some(_) if [1, 2, 6, 7, 8, 9].contains(&code) => Err(ReportError::Field),
                Some(status) => Ok(Some(ended(*status))),
                None => Err(ReportError::Flag),
            };
            assert_eq!(read(0, code), expected, "schema {schema}: exit {code}");
            let caused = |withdrawal| EndedExit {
                withdrawal,
                ..ended(ExitStatus::Exited)
            };
            let expected = match at.map(|at| WITHDRAWALS[..withdrawals].get(at)) {
                None => Ok(Some(caused(None))),
                Some(Some(cause)) => Ok(Some(caused(Some(*cause)))),
                Some(None) => Err(ReportError::Flag),
            };
            assert_eq!(
                read(25, code),
                expected,
                "schema {schema}: withdrawal {code}"
            );
        }
    }
}

fn ended_with<const N: usize>(
    carrying: &VolumeEntry,
    at: usize,
    code: u8,
) -> Result<Option<EndedExit>, ReportError> {
    let mut bytes = carrying.encode_as::<N>().unwrap();
    bytes[ENTRY_9 + at] = code;
    VolumeEntry::decode_as(&bytes).map(|entry| entry.ended_exit)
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
    let bytes = carrying.encode_as::<ENTRY_10>().unwrap();
    let decoded = VolumeEntry::decode_as(&bytes).unwrap();
    assert_eq!(decoded, carrying);
    assert!(decoded.held_restart());
    let serving = VolumeEntry {
        served: Some(1),
        ..carrying
    };
    assert_eq!(serving.encode_as::<ENTRY_10>(), Err(ReportError::Field));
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
        disputed_units: None,
        disputed_blocks: None,
        suffix_damage: 0,
        suffix_tails: 0,
        suffix_dropped: 0,
        suffix_unread: 0,
        suffix_wide: None,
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
fn a_schema_10_account_counts_in_four_bytes_and_reads_the_largest_value_as_unknown() {
    let most = u64::from(u32::MAX - 1);
    let rows = [
        ([Some(0), Some(0), Some(0)], [0_u32, 0, 0]),
        ([Some(most), Some(most), Some(most)], [u32::MAX - 1; 3]),
        ([Some(7), Some(5), None], [7, 5, u32::MAX]),
        ([None, None, None], [u32::MAX; 3]),
    ];
    for (values, wire) in rows {
        let entry = kept(values[0], values[1], values[2]);
        let bytes = entry.encode_as::<ENTRY_10>().unwrap();
        let mut expected = vec![1, 0];
        expected.extend(wire.iter().flat_map(|count| count.to_be_bytes()));
        expected.extend([0; 4]);
        expected.extend(9_u64.to_be_bytes());
        assert_eq!(bytes[ACCOUNT..ACCOUNT + 26], expected[..], "{values:?}");
        assert_eq!(VolumeEntry::decode_as(&bytes), Ok(entry), "{values:?}");
    }
    for larger in [u64::from(u32::MAX), u64::from(u32::MAX) + 6, u64::MAX] {
        let entry = kept(Some(larger), Some(larger), Some(larger));
        let bytes = entry.encode_as::<ENTRY_10>().unwrap();
        let decoded = VolumeEntry::decode_as(&bytes).unwrap();
        assert_eq!(counts(&decoded), [None; 3], "{larger}");
    }
    let bytes = kept(Some(1), Some(3), Some(2))
        .encode_as::<ENTRY_10>()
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
fn an_unread_first_damage_beside_a_failed_unit_reads_at_schemas_11_and_12_and_refuses_at_9_and_10()
{
    let entry = |failed_units, expired| {
        let plain = kept(Some(5), Some(3), expired);
        VolumeEntry {
            retention: plain.retention.map(|account| Retention {
                first_damage: Some(Damage::Unread),
                failed_units,
                unread_units: 1,
                ..account
            }),
            ..plain
        }
    };
    let (nine, later) = (entry(2, None), entry(2, Some(3)));
    let eleven = later.encode_as::<ENTRY_11>();
    let twelve = later.encode_as::<ENTRY_12>();
    assert_eq!(
        eleven.and_then(|bytes| VolumeEntry::decode_as(&bytes)),
        Ok(later)
    );
    assert_eq!(
        twelve.and_then(|bytes| VolumeEntry::decode_as(&bytes)),
        Ok(later)
    );
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    let sealed = writer.seal(&state(), &[later], 0, 0).unwrap();
    let report = Reader::default().accept(&sealed, key).unwrap();
    assert_eq!((report.schema, report.entries), (17, vec![later]));
    let one = entry(1, Some(3));
    let id = (host(1), &KEY, [9; 16]);
    for (schema, sealed) in [
        (12, sealed_as::<ENTRY_12>(12, id, &state(), &[one], (1, 0))),
        (13, sealed_as::<ENTRY_13>(13, id, &state(), &[one], (1, 0))),
    ] {
        let report = Reader::default().accept(&sealed, key).unwrap();
        assert_eq!((report.schema, report.entries), (schema, vec![one]));
    }
    assert_eq!(nine.encode_as::<ENTRY_9>(), Err(ReportError::Field));
    assert_eq!(later.encode_as::<ENTRY_10>(), Err(ReportError::Field));
    assert!(entry(0, None).encode_as::<ENTRY_9>().is_ok());
    assert!(entry(0, Some(3)).encode_as::<ENTRY_10>().is_ok());
}

#[test]
fn a_known_expired_count_above_a_known_omitted_count_refuses_at_the_encoder_and_the_decoder() {
    let most = u64::from(u32::MAX - 1);
    let consistent = kept(Some(5), Some(3), Some(3))
        .encode_as::<ENTRY_10>()
        .unwrap();
    for (omitted, expired) in [(0_u32, 3_u32), (2, 3), (u32::MAX - 2, u32::MAX - 1)] {
        let entry = kept(Some(5), Some(omitted.into()), Some(expired.into()));
        let encoded = entry.encode_as::<ENTRY_10>();
        assert_eq!(encoded, Err(ReportError::Field), "{omitted} {expired}");
        let mut changed = consistent;
        changed[ACCOUNT + 6..ACCOUNT + 10].copy_from_slice(&omitted.to_be_bytes());
        changed[ACCOUNT + 10..ACCOUNT + 14].copy_from_slice(&expired.to_be_bytes());
        let decoded = VolumeEntry::decode_as(&changed);
        assert_eq!(decoded, Err(ReportError::Field), "{omitted} {expired}");
    }
    let rows = [
        (Some(3), Some(3), [Some(3), Some(3)]),
        (Some(3), Some(2), [Some(3), Some(2)]),
        (Some(most), Some(most), [Some(most), Some(most)]),
        (None, Some(3), [None, Some(3)]),
        (Some(0), None, [Some(0), None]),
        (Some(most + 8), Some(3), [None, Some(3)]),
        (Some(0), Some(most + 1), [Some(0), None]),
    ];
    for (omitted, expired, read) in rows {
        let bytes = kept(Some(5), omitted, expired).encode_as::<ENTRY_10>();
        let bytes = bytes.unwrap_or_else(|e| panic!("{omitted:?} {expired:?}: {e:?}"));
        let decoded = VolumeEntry::decode_as(&bytes).unwrap();
        assert_eq!(counts(&decoded)[1..], read, "{omitted:?} {expired:?}");
    }
    let six = kept(Some(5), Some(0), None).encode_as::<ENTRY_9>().unwrap();
    let decoded = VolumeEntry::decode_as(&six).unwrap();
    assert_eq!(counts(&decoded), [Some(5), Some(0), None]);
}

#[test]
fn a_schema_11_account_counts_its_expired_entries_apart_from_its_omitted_ones() {
    let most = u64::from(u32::MAX - 1);
    for (omitted, expired) in [(0, 3), (2, 3), (most - 1, most), (3, 3), (3, 2)] {
        let entry = kept(Some(5), Some(omitted), Some(expired));
        let bytes = entry.encode_as::<ENTRY_11>().unwrap();
        let mut expected = vec![1, 0, 0, 0, 0, 5];
        for count in [omitted, expired] {
            expected.extend(u32::try_from(count).unwrap().to_be_bytes());
        }
        assert_eq!(bytes[ACCOUNT..ACCOUNT + 14], expected[..]);
        assert_eq!(VolumeEntry::decode_as(&bytes), Ok(entry));
        let former = entry.encode_as::<ENTRY_10>();
        assert_eq!(former.is_err(), expired > omitted, "{omitted} {expired}");
    }
}

#[test]
fn an_account_s_first_byte_admits_the_label_code_0_alone() {
    let present = kept(Some(1), Some(2), None);
    let witnessed = VolumeEntry {
        witness: Some(true),
        ..present
    };
    let present = present.encode_as::<ENTRY_10>().unwrap();
    let witnessed = witnessed.encode_as::<ENTRY_10>().unwrap();
    let absent = bare("vol-0a", RecordedRole::Owner)
        .encode_as::<ENTRY_10>()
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
fn a_witness_is_bit_1_of_the_account_s_first_byte_in_schema_10_and_stands_beside_an_account_alone()
{
    let plain = kept(Some(1), Some(2), None);
    let witnessed = VolumeEntry {
        witness: Some(true),
        ..plain
    };
    let (clear, set) = (
        plain.encode_as::<ENTRY_10>().unwrap(),
        witnessed.encode_as::<ENTRY_10>().unwrap(),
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
    assert_eq!(denied.encode_as::<ENTRY_10>(), Err(ReportError::Field));
    assert_eq!(denied.encode_as::<ENTRY_9>(), Err(ReportError::Field));
    assert_eq!(witnessed.encode_as::<ENTRY_9>(), Err(ReportError::Field));
    let mut six = plain.encode_as::<ENTRY_9>().unwrap();
    six[ACCOUNT] = 3;
    assert_eq!(VolumeEntry::decode_as(&six), Err(ReportError::Flag));
    let unloaded = VolumeEntry {
        witness: Some(true),
        ..bare("vol-0a", RecordedRole::Owner)
    };
    assert_eq!(unloaded.encode_as::<ENTRY_10>(), Err(ReportError::Field));
    let mut alone = bare("vol-0a", RecordedRole::Owner)
        .encode_as::<ENTRY_10>()
        .unwrap();
    alone[ACCOUNT] = 2;
    assert_eq!(VolumeEntry::decode_as(&alone), Err(ReportError::Flag));
}

#[test]
fn a_schema_9_account_counts_in_eight_bytes_with_no_expired_count_and_no_witness() {
    let entry = kept(Some(u64::MAX), Some(u64::from(u32::MAX)), None);
    let bytes = entry.encode_as::<ENTRY_9>().unwrap();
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
        assert_eq!(unsealed.encode_as::<ENTRY_9>(), Err(ReportError::Field));
    }
}

#[test]
fn the_end_labels_of_schema_10_take_the_codes_9_and_10_in_one_byte_of_the_entry() {
    let plain = VolumeEntry {
        ended: Some(Ended::Rerun),
        ..bare("vol-0", RecordedRole::Owner)
    };
    let former = plain.encode_as::<ENTRY_10>().unwrap();
    for (label, code) in [(Ended::RoleChanged, 9_u8), (Ended::Takeover, 10)] {
        let labeled = VolumeEntry {
            ended: Some(label),
            ..plain
        };
        let bytes = labeled.encode_as::<ENTRY_10>().unwrap();
        let moved: Vec<u8> = (bytes.iter().zip(&former))
            .filter(|(now, before)| now != before)
            .map(|(now, _)| *now)
            .collect();
        assert_eq!(moved, [code], "{label:?}");
    }
}

#[test]
fn a_full_schema_12_report_is_max_len_bytes_inside_the_bound_and_accepts_to_its_entries() {
    let entries: Vec<VolumeEntry> = (0..MAX_ENTRIES)
        .map(|at| VolumeEntry {
            ended_exit: Some(ended(ExitStatus::Exited)),
            missed: Some(u64::MAX),
            evicted: Some(u64::MAX),
            reports_late: Some(u32::MAX),
            read_errors: Some(254),
            write_errors: Some(254),
            ..bare(&format!("vol-{at:03x}"), RecordedRole::Owner)
        })
        .collect();
    let id = (host(1), &KEY, [9; 16]);
    let bytes = sealed_as::<ENTRY_12>(12, id, &state(), &entries, (1, 0));
    assert_eq!(
        (bytes.len(), report_len(MAX_ENTRIES, 12)),
        (73_698, Some(73_698))
    );
    assert_eq!(
        bytes.len(),
        48 + 265 + 9 + 128 * (548 + 9 + 9 + 5 + 1 + 1) + 32
    );
    assert_eq!(
        (23 * 4_096 - bytes.len(), 23 * 4_096 - MAX_LEN),
        (20_510, 1_028),
        "REPORT-BOUNDED's 94,208 bytes"
    );
    let report = Reader::default().accept(&bytes, key).unwrap();
    assert_eq!((report.schema, &report.entries), (12, &entries));
    let uncounted: Vec<VolumeEntry> = (entries.iter())
        .map(|entry| VolumeEntry {
            missed: None,
            evicted: None,
            reports_late: None,
            read_errors: None,
            write_errors: None,
            ..*entry
        })
        .collect();
    let eleven = sealed_as::<ENTRY_11>(11, id, &state(), &entries, (1, 0));
    assert_eq!(eleven.len(), 70_489);
    let report = Reader::default().accept(&eleven, key).unwrap();
    assert_eq!((report.schema, &report.entries), (11, &uncounted));
    let former = sealed_as::<ENTRY_10>(10, id, &state(), &entries, (1, 0));
    assert_eq!(former.len(), 69_968);
    let report = Reader::default().accept(&former, key).unwrap();
    assert_eq!((report.schema, report.entries), (10, uncounted));
}

#[test]
fn a_schema_12_entry_carries_five_owner_counts_in_its_last_25_bytes_and_the_earlier_forms_carry_none()
 {
    let plain = bare("vol-0a", RecordedRole::Owner);
    let counted = VolumeEntry {
        missed: Some(0x0102),
        evicted: Some(3),
        reports_late: Some(0x0405),
        read_errors: Some(6),
        write_errors: Some(7),
        ..plain
    };
    let bytes = counted.encode_as::<ENTRY_12>().unwrap();
    assert_eq!(bytes.len(), 573);
    assert_eq!(
        bytes[548..],
        [
            1, 0, 0, 0, 0, 0, 0, 1, 2, 1, 0, 0, 0, 0, 0, 0, 0, 3, 1, 0, 0, 4, 5, 6, 7
        ]
    );
    assert_eq!(VolumeEntry::decode_as(&bytes), Ok(counted));
    let absent = plain.encode_as::<ENTRY_12>().unwrap();
    assert_eq!(absent[548..571], [0; 23]);
    assert_eq!(absent[571..], [255, 255]);
    let most = VolumeEntry {
        read_errors: Some(255),
        write_errors: Some(254),
        ..plain
    };
    let bytes = most.encode_as::<ENTRY_12>().unwrap();
    assert_eq!(bytes[571..], [254, 254]);
    let read = VolumeEntry::decode_as(&bytes).unwrap();
    assert_eq!(
        (read.read_errors, read.write_errors),
        (Some(254), Some(254))
    );
    assert_eq!(VolumeEntry::decode_as(&absent), Ok(plain));
    let eleven = plain.encode_as::<ENTRY_11>().unwrap();
    assert_eq!(eleven[..], absent[..548]);
    assert_eq!(VolumeEntry::decode_as(&eleven), Ok(plain));
    let known = [
        VolumeEntry {
            missed: Some(0),
            ..plain
        },
        VolumeEntry {
            evicted: Some(0),
            ..plain
        },
        VolumeEntry {
            reports_late: Some(0),
            ..plain
        },
        VolumeEntry {
            read_errors: Some(0),
            ..plain
        },
        VolumeEntry {
            write_errors: Some(0),
            ..plain
        },
    ];
    for entry in known {
        assert_eq!(entry.encode_as::<ENTRY_11>(), Err(ReportError::Field));
        assert_eq!(entry.encode_as::<ENTRY_10>(), Err(ReportError::Field));
        assert_eq!(entry.encode_as::<ENTRY_9>(), Err(ReportError::Field));
        let bytes = entry.encode_as::<ENTRY_12>().unwrap();
        assert_eq!(VolumeEntry::decode_as(&bytes), Ok(entry));
    }
    for (at, value) in [(548, 2), (556, 1), (557, 2), (565, 1), (566, 2), (570, 1)] {
        let mut edited = absent;
        edited[at] = value;
        assert_eq!(
            VolumeEntry::decode_as(&edited),
            Err(ReportError::Flag),
            "byte {at} at {value}"
        );
    }
}

#[test]
fn a_schema_13_entry_carries_three_wide_counts_and_the_volume_s_holdings_in_its_last_38_bytes_and_the_earlier_forms_carry_none()
 {
    let plain = kept(Some(5), Some(3), Some(3));
    let narrow = VolumeEntry {
        read_errors: Some(254),
        write_errors: Some(7),
        ..plain
    };
    let held = VolumeEntry {
        read_failed: Some(0x0102_0304),
        write_failed: Some(7),
        holds_refused: Some(0x0506),
        holdings: Holdings {
            members: Some(131_008),
            free_slots: Some(64),
            free_units: Gauge::known(868_978, 1_000_000),
            slots_floor: Some(true),
        },
        retention: narrow.retention.map(|account| Retention {
            suffix_wide: Some(0x0708),
            ..account
        }),
        ..narrow
    };
    let bytes = held.encode_as::<ENTRY_13>().unwrap();
    assert_eq!(bytes.len(), 611);
    let mut tail = vec![
        1, 2, 3, 4, 0, 0, 0, 7, 0, 0, 5, 6, 0, 1, 0xFF, 0xC0, 0, 0, 0, 64,
    ];
    tail.extend([1, 0, 0, 0, 0, 0, 0x0D, 0x42, 0x72]);
    tail.extend([0, 0, 0, 0, 0, 0x0F, 0x42, 0x40, 0x11]);
    assert_eq!(bytes[573..], tail);
    assert_eq!(bytes[571..573], [254, 7]);
    assert_eq!(VolumeEntry::decode_as(&bytes), Ok(held));
    let wide = ACCOUNT + 14;
    let twelve = narrow.encode_as::<ENTRY_12>().unwrap();
    assert_eq!(twelve[wide..wide + 4], [0; 4]);
    assert_eq!(bytes[wide..wide + 4], [0, 0, 7, 8]);
    assert_eq!(bytes[..wide], twelve[..wide]);
    assert_eq!(bytes[wide + 4..573], twelve[wide + 4..]);
    let absent = narrow.encode_as::<ENTRY_13>().unwrap();
    assert_eq!(absent[573..593], [255; 20]);
    assert_eq!(absent[593..], [0; 18]);
    assert_eq!(absent[wide..wide + 4], [255; 4]);
    assert_eq!(VolumeEntry::decode_as(&absent), Ok(narrow));
    let most = VolumeEntry {
        write_errors: Some(254),
        read_failed: Some(u32::MAX),
        write_failed: Some(u32::MAX - 1),
        retention: narrow.retention.map(|account| Retention {
            suffix_wide: Some(u64::MAX),
            ..account
        }),
        ..narrow
    };
    let bytes = most.encode_as::<ENTRY_13>().unwrap();
    assert_eq!(bytes[573..581], [255, 255, 255, 254, 255, 255, 255, 254]);
    assert_eq!(bytes[wide..wide + 4], [255, 255, 255, 254]);
    let read = VolumeEntry::decode_as(&bytes).unwrap();
    let account = read.retention.unwrap();
    assert_eq!(
        (read.read_failed, read.write_failed, account.suffix_wide),
        (Some(u32::MAX - 1), Some(u32::MAX - 1), Some(0xFFFF_FFFE))
    );
    for (byte, wide, read) in [
        (Some(3), Some(3), true),
        (Some(3), Some(4), false),
        (Some(254), Some(253), false),
        (Some(254), Some(254), true),
        (Some(254), Some(300), true),
        (None, Some(300), true),
        (Some(253), None, true),
    ] {
        let reads = VolumeEntry {
            read_errors: byte,
            read_failed: wide,
            ..narrow
        };
        let writes = VolumeEntry {
            write_errors: byte,
            write_failed: wide,
            ..narrow
        };
        for entry in [reads, writes] {
            let encoded = entry.encode_as::<ENTRY_13>();
            let decoded = encoded.and_then(|bytes| VolumeEntry::decode_as(&bytes));
            let stated = if read {
                Ok(entry)
            } else {
                Err(ReportError::Field)
            };
            assert_eq!(decoded, stated, "{byte:?} beside {wide:?}");
        }
    }
    let none = Holdings::UNAVAILABLE;
    let known = [
        VolumeEntry {
            read_failed: Some(0),
            ..plain
        },
        VolumeEntry {
            write_failed: Some(0),
            ..plain
        },
        VolumeEntry {
            holds_refused: Some(0),
            ..narrow
        },
        VolumeEntry {
            holdings: Holdings {
                members: Some(0),
                ..none
            },
            ..narrow
        },
        VolumeEntry {
            holdings: Holdings {
                free_slots: Some(0),
                ..none
            },
            ..narrow
        },
        VolumeEntry {
            holdings: Holdings {
                free_units: Gauge::known(0, 1),
                ..none
            },
            ..narrow
        },
        VolumeEntry {
            holdings: Holdings {
                slots_floor: Some(false),
                ..none
            },
            ..narrow
        },
        VolumeEntry {
            retention: narrow.retention.map(|account| Retention {
                suffix_wide: Some(0),
                ..account
            }),
            ..narrow
        },
    ];
    let valued = VolumeEntry {
        holds_refused: Some(7),
        ..narrow
    };
    let without = |entry: VolumeEntry| VolumeEntry {
        read_failed: None,
        write_failed: None,
        holds_refused: None,
        holdings: none,
        retention: entry.retention.map(|account| Retention {
            suffix_wide: None,
            ..account
        }),
        ..entry
    };
    for entry in known.into_iter().chain([valued]) {
        let stated = without(entry);
        let twelve = entry.encode_as::<ENTRY_12>().unwrap();
        assert_eq!(VolumeEntry::decode_as(&twelve), Ok(stated));
        assert_eq!(
            entry.encode_as::<ENTRY_11>(),
            stated.encode_as::<ENTRY_11>()
        );
        assert_eq!(
            entry.encode_as::<ENTRY_10>(),
            stated.encode_as::<ENTRY_10>()
        );
        let bytes = entry.encode_as::<ENTRY_13>().unwrap();
        assert_eq!(VolumeEntry::decode_as(&bytes), Ok(entry));
    }
    for (at, value, refusal) in [
        (593, 2, ReportError::Flag),
        (601, 1, ReportError::Flag),
        (610, 0x01, ReportError::Flag),
        (610, 0x20, ReportError::Flag),
        (610, 0x12, ReportError::Flag),
    ] {
        let mut edited = absent;
        edited[at] = value;
        let read = VolumeEntry::decode_as(&edited);
        assert_eq!(read, Err(refusal), "byte {at} at {value}");
    }
    let mut over = absent;
    (over[593], over[601], over[609]) = (1, 2, 1);
    assert_eq!(VolumeEntry::decode_as(&over), Err(ReportError::Field));
    let mut floor = absent;
    floor[610] = 0x10;
    let read = VolumeEntry::decode_as(&floor).unwrap();
    assert_eq!(read.holdings.slots_floor, Some(false));
    let mut padded = twelve;
    padded[wide + 3] = 1;
    assert_eq!(VolumeEntry::decode_as(&padded), Err(ReportError::Flag));
    let id = (host(1), &KEY, [9; 16]);
    let sealed = sealed_as::<ENTRY_13>(13, id, &state(), &[held], (1, 0));
    assert_eq!(sealed.len(), 354 + 611);
    let report = Reader::default().accept(&sealed, key).unwrap();
    assert_eq!((report.schema, report.entries), (13, vec![held]));
    let earlier = sealed_as::<ENTRY_12>(12, id, &state(), &[held], (1, 0));
    let report = Reader::default().accept(&earlier, key).unwrap();
    assert_eq!((report.schema, report.entries), (12, vec![without(held)]));
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    let written = writer.seal(&state(), &[held], 0, 0).unwrap();
    let report = Reader::default().accept(&written, key).unwrap();
    assert_eq!((report.schema, report.entries), (17, vec![held]));
    let tag = sealed.len() - TAG_LEN;
    assert_eq!(
        written[48 + 300..tag + 26],
        sealed[48 + 274..tag],
        "the writer seals the entry whole"
    );
}

#[test]
fn an_entry_carries_the_connect_time_in_the_9_bytes_behind_the_611_of_schema_14_and_the_earlier_forms_carry_none()
 {
    let plain = kept(Some(5), Some(3), Some(3));
    let waited = VolumeEntry {
        connect_us: Some(0x0102_0304_0506_0708),
        ..plain
    };
    let bytes = waited.encode_as::<ENTRY_15>().unwrap();
    assert_eq!(bytes[611..620], [1, 1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(VolumeEntry::decode_as(&bytes), Ok(waited));
    let fourteen = waited.encode_as::<ENTRY_13>().unwrap();
    assert_eq!(bytes[..611], fourteen);
    assert_eq!(VolumeEntry::decode_as(&fourteen), Ok(plain));
    let absent = plain.encode_as::<ENTRY_15>().unwrap();
    assert_eq!(absent[611..620], [0; 9]);
    assert_eq!(VolumeEntry::decode_as(&absent), Ok(plain));
    for count in [0, 118_000, 2_000_001, u64::MAX] {
        let entry = VolumeEntry {
            connect_us: Some(count),
            ..plain
        };
        let bytes = entry.encode_as::<ENTRY_15>().unwrap();
        assert_eq!(bytes[611], 1, "{count}");
        assert_eq!(bytes[612..620], count.to_be_bytes(), "{count}");
        assert_eq!(VolumeEntry::decode_as(&bytes), Ok(entry), "{count}");
    }
    for (at, value) in [(611, 2), (612, 1), (619, 1)] {
        let mut edited = absent;
        edited[at] = value;
        let read = VolumeEntry::decode_as(&edited);
        assert_eq!(read, Err(ReportError::Flag), "byte {at} at {value}");
    }
    let id = (host(1), &KEY, [9; 16]);
    let read = |sealed: &[u8]| {
        let report = Reader::default().accept(sealed, key).unwrap();
        (report.schema, report.entries)
    };
    let fifteen = sealed_as::<ENTRY_15>(15, id, &state(), &[waited], (1, 0));
    assert_eq!(read(&fifteen), (15, vec![waited]));
    let thirteen = sealed_as::<ENTRY_13>(13, id, &state(), &[waited], (1, 0));
    assert_eq!(read(&thirteen), (13, vec![plain]));
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    let written = writer.seal(&state(), &[waited], 0, 0).unwrap();
    assert_eq!(read(&written), (17, vec![waited]));
}

pub(crate) fn fourteenth(entry: VolumeEntry) -> VolumeEntry {
    VolumeEntry {
        connect_us: None,
        put_refusals: PutRefusals::UNAVAILABLE,
        fills_waiting: None,
        store_silent: None,
        exceeded: None,
        grown_bytes: None,
        ..fifteenth(entry)
    }
}

pub(crate) fn fifteenth(entry: VolumeEntry) -> VolumeEntry {
    VolumeEntry {
        unanswered: None,
        get_refusals: GetRefusals::UNAVAILABLE,
        ..entry
    }
}

fn behind_an_entry(sealed: &[u8], schema: u16, host: &[u8], members: &[u8]) -> Vec<u8> {
    let (body, end) = (&sealed[..sealed.len() - TAG_LEN], HEADER_LEN + HOST_12);
    let mut bytes = [&body[..end], host, &body[end..], members].concat();
    bytes[4..6].copy_from_slice(&schema.to_be_bytes());
    let tag = sha256::tag(&ReportKey::derive(&KEY).0, DOMAIN, &bytes);
    bytes.extend_from_slice(&tag);
    bytes
}

#[test]
fn nine_counts_of_the_uploads_and_the_store_stand_in_bytes_620_to_656_and_each_reads_zero_its_most_and_unknown()
 {
    let plain = kept(Some(5), Some(3), Some(3));
    let id = (host(1), &KEY, [9; 16]);
    let fourteen = sealed_as::<ENTRY_13>(14, id, &state(), &[plain], (1, 0));
    let read = |counts: &[u8]| {
        let mut members = plain.encode_as::<ENTRY_15>().unwrap()[611..].to_vec();
        members[9..45].copy_from_slice(counts);
        let bytes = behind_an_entry(&fourteen, 15, &[0; 9], &members);
        let report = Reader::default().accept(&bytes, key).unwrap();
        assert_eq!((report.schema, report.entries.len()), (15, 1));
        let again = sealed_as::<ENTRY_15>(15, id, &state(), &report.entries, (1, 0));
        assert_eq!(again, bytes);
        report.entries[0]
    };
    let counted = VolumeEntry {
        put_refusals: PutRefusals {
            journal: Some(0x0101),
            class: Some(0x0102),
            slots: Some(0x0103),
            runs: Some(0x0104),
            retired: Some(0x0105),
            client: Some(0x0106),
            other: Some(0x0107),
        },
        fills_waiting: Some(0x0108),
        store_silent: Some(0x0109),
        ..plain
    };
    let counts: Vec<u8> = (1..=9).flat_map(|at| [0, 0, 1, at]).collect();
    assert_eq!(read(&counts), counted);
    assert_eq!(read(&[255; 36]), plain);
    let members = |entry: VolumeEntry| {
        let p = entry.put_refusals;
        let refused = [
            p.journal, p.class, p.slots, p.runs, p.retired, p.client, p.other,
        ];
        [&refused[..], &[entry.fills_waiting, entry.store_silent]].concat()
    };
    for at in 0..9 {
        for (bytes, value) in [([0; 4], 0), ([255, 255, 255, 254], 4_294_967_294)] {
            let mut one = [255; 36];
            one[4 * at..4 * at + 4].copy_from_slice(&bytes);
            let mut expected = [None; 9];
            expected[at] = Some(value);
            assert_eq!(members(read(&one)), expected, "count {at}");
        }
    }
    let over = VolumeEntry {
        store_silent: Some(u32::MAX),
        ..plain
    };
    let bytes = over.encode_as::<ENTRY_15>().unwrap();
    assert_eq!(bytes[652..656], [255, 255, 255, 254]);
    let earlier =
        |entry: VolumeEntry| (entry.encode_as::<ENTRY_13>(), entry.encode_as::<ENTRY_12>());
    assert_eq!(earlier(counted), earlier(plain));
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    let sixteen = sealed_as::<ENTRY_16>(16, id, &state(), &[counted], (1, 0));
    let written = writer.seal(&state(), &[counted], 0, 0).unwrap();
    assert_eq!(written, seventeenth(&sixteen, &[0; 17]));
}

#[test]
fn an_entry_s_last_41_bytes_are_the_volume_s_four_exceeded_times_its_grown_capacity_and_their_presence()
 {
    let plain = kept(Some(5), Some(3), Some(3));
    let id = (host(1), &KEY, [9; 16]);
    let fourteen = sealed_as::<ENTRY_13>(14, id, &state(), &[plain], (1, 0));
    let read = |last: &[u8]| {
        let mut members = plain.encode_as::<ENTRY_15>().unwrap()[611..].to_vec();
        members[45..].copy_from_slice(last);
        let bytes = behind_an_entry(&fourteen, 15, &[0; 9], &members);
        assert_eq!(bytes.len(), 363 + 697);
        let report = Reader::default().accept(&bytes, key)?;
        let again = sealed_as::<ENTRY_15>(15, id, &state(), &report.entries, (1, 0));
        assert_eq!(again, bytes);
        Ok::<_, ReportError>(report.entries[0])
    };
    let numbers = |first: u8| -> Vec<u8> {
        (first..first + 5)
            .flat_map(|at| [at, 0, 0, 0, 0, 0, 0, 1])
            .collect()
    };
    let last = |numbers: &[u8], present: u8| [numbers, &[present]].concat();
    let exceeded = Exceeded {
        volume_iops_us: 0x1000_0000_0000_0001,
        volume_throughput_us: 0x1100_0000_0000_0001,
        instance_iops_us: 0x1200_0000_0000_0001,
        instance_throughput_us: 0x1300_0000_0000_0001,
    };
    let grown = 0x1400_0000_0000_0001;
    let (mut times, mut capacity) = (numbers(0x10), numbers(0x10));
    times[32..].fill(0);
    capacity[..32].fill(0);
    let none = Exceeded {
        volume_iops_us: 0,
        volume_throughput_us: 0,
        instance_iops_us: 0,
        instance_throughput_us: 0,
    };
    for (bytes, exceeded, grown_bytes) in [
        (last(&numbers(0x10), 3), Some(exceeded), Some(grown)),
        (last(&times, 1), Some(exceeded), None),
        (last(&capacity, 2), None, Some(grown)),
        (last(&[0; 40], 0), None, None),
        (last(&[0; 40], 1), Some(none), None),
        (last(&[0; 40], 2), None, Some(0)),
        (last(&[0; 40], 3), Some(none), Some(0)),
    ] {
        let stated = VolumeEntry {
            exceeded,
            grown_bytes,
            ..plain
        };
        assert_eq!(read(&bytes), Ok(stated), "{bytes:?}");
        let earlier =
            |entry: VolumeEntry| (entry.encode_as::<ENTRY_13>(), entry.encode_as::<ENTRY_12>());
        assert_eq!(earlier(stated), earlier(plain));
        let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
        let sixteen = sealed_as::<ENTRY_16>(16, id, &state(), &[stated], (1, 0));
        let written = writer.seal(&state(), &[stated], 0, 0).unwrap();
        assert_eq!(written, seventeenth(&sixteen, &[0; 17]));
    }
    for bit in 2..8 {
        let bytes = last(&[0; 40], 1 << bit);
        assert_eq!(read(&bytes), Err(ReportError::Flag), "bit {bit}");
    }
    for at in 0..40 {
        for present in [0, 1, 2] {
            let mut bytes = last(&[0; 40], present);
            bytes[at] = 1;
            let marked = present == if at < 32 { 1 } else { 2 };
            let refused = read(&bytes).err();
            assert_eq!(
                refused,
                (!marked).then_some(ReportError::Flag),
                "byte {at} under {present}"
            );
        }
    }
}

#[test]
fn a_schema_16_entry_carries_the_device_s_unanswered_commands_behind_the_697_bytes_of_schema_15() {
    let plain = kept(Some(5), Some(3), Some(3));
    let id = (host(1), &KEY, [9; 16]);
    let fifteen = sealed_as::<ENTRY_15>(15, id, &state(), &[plain], (1, 0));
    let read = |member: [u8; 4]| {
        let bytes = behind_an_entry(&fifteen, 16, &[], &[&member[..], &[255; 24]].concat());
        assert_eq!(bytes.len(), 363 + 725);
        let report = Reader::default().accept(&bytes, key).unwrap();
        assert_eq!((report.schema, report.entries.len()), (16, 1));
        let again = sealed_as::<ENTRY_16>(16, id, &state(), &report.entries, (1, 0));
        assert_eq!(again, bytes);
        report.entries[0]
    };
    for (member, unanswered) in [
        ([255; 4], None),
        ([0; 4], Some(0)),
        ([0, 0, 1, 2], Some(258)),
        ([255, 255, 255, 254], Some(4_294_967_294)),
    ] {
        let stated = VolumeEntry {
            unanswered,
            ..plain
        };
        assert_eq!(read(member), stated, "{member:?}");
        assert_eq!(
            sealed_as::<ENTRY_15>(15, id, &state(), &[stated], (1, 0)),
            fifteen
        );
        let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
        let sixteen = behind_an_entry(&fifteen, 16, &[], &[&member[..], &[255; 24]].concat());
        let written = writer.seal(&state(), &[stated], 0, 0).unwrap();
        assert_eq!(written, seventeenth(&sixteen, &[0; 17]));
    }
    let over = VolumeEntry {
        unanswered: Some(u32::MAX),
        ..plain
    };
    let bytes = over.encode_as::<ENTRY_16>().unwrap();
    assert_eq!(bytes[697..701], [255, 255, 255, 254]);
}

#[test]
fn a_schema_16_entry_s_last_24_bytes_are_the_refused_gets_by_six_causes_and_each_reads_zero_its_most_and_unknown()
 {
    let plain = kept(Some(5), Some(3), Some(3));
    let id = (host(1), &KEY, [9; 16]);
    let fifteen = sealed_as::<ENTRY_15>(15, id, &state(), &[plain], (1, 0));
    let read = |counts: &[u8]| {
        let bytes = behind_an_entry(&fifteen, 16, &[], &[&[255; 4], counts].concat());
        let report = Reader::default().accept(&bytes, key).unwrap();
        assert_eq!((report.schema, report.entries.len()), (16, 1));
        let again = sealed_as::<ENTRY_16>(16, id, &state(), &report.entries, (1, 0));
        assert_eq!(again, bytes);
        report.entries[0]
    };
    let counted = VolumeEntry {
        get_refusals: GetRefusals {
            busy: Some(0x0101),
            peer: Some(0x0102),
            table: Some(0x0103),
            reads: Some(0x0104),
            deadline: Some(0x0105),
            followers: Some(0x0106),
        },
        ..plain
    };
    let counts: Vec<u8> = (1..=6).flat_map(|at| [0, 0, 1, at]).collect();
    assert_eq!(read(&counts), counted);
    assert_eq!(read(&[255; 24]), plain);
    for at in 0..6 {
        for (bytes, value) in [([0; 4], 0), ([255, 255, 255, 254], 4_294_967_294)] {
            let mut one = [255; 24];
            one[4 * at..4 * at + 4].copy_from_slice(&bytes);
            let mut expected = [None; 6];
            expected[at] = Some(value);
            let g = read(&one).get_refusals;
            let stated = [g.busy, g.peer, g.table, g.reads, g.deadline, g.followers];
            assert_eq!(stated, expected, "count {at}");
        }
    }
    let over = VolumeEntry {
        get_refusals: GetRefusals {
            followers: Some(u32::MAX),
            ..GetRefusals::UNAVAILABLE
        },
        ..plain
    };
    let bytes = over.encode_as::<ENTRY_16>().unwrap();
    assert_eq!(bytes[721..], [255, 255, 255, 254]);
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    let sixteen = behind_an_entry(&fifteen, 16, &[], &[&[255; 4], &counts[..]].concat());
    let written = writer.seal(&state(), &[counted], 0, 0).unwrap();
    assert_eq!(written, seventeenth(&sixteen, &[0; 17]));
}

fn beside(entries: &[VolumeEntry], seconds: &[(u8, u8, u8, VolumeEntry)]) -> Vec<u8> {
    let id = (host(1), &KEY, [9; 16]);
    let sealed = sealed_as::<ENTRY_16>(16, id, &state(), entries, (1, 0));
    let mut body = sealed[..sealed.len() - TAG_LEN].to_vec();
    body[47] = seconds.len() as u8;
    for (entry, ranges, index, reading) in seconds {
        body.extend([*entry, *ranges, *index]);
        body.extend(&reading.encode_as::<ENTRY_16>().unwrap()[22..]);
    }
    let tag = sha256::tag(&ReportKey::derive(&KEY).0, DOMAIN, &body);
    body.extend_from_slice(&tag);
    body
}

fn on_volume(at: usize, shard: u32) -> VolumeEntry {
    VolumeEntry {
        shard: Shard::new(shard).unwrap(),
        ..bare(&format!("vol-{at:04x}"), RecordedRole::Owner)
    }
}

#[test]
fn a_schema_16_report_states_each_second_owner_behind_its_entries_beside_the_volume_of_one() {
    let entries = [on_volume(0, 1), on_volume(1, 2), on_volume(2, 3)];
    let reading = |at: usize, shard: u32| VolumeEntry {
        served: Some(u64::from(shard)),
        unanswered: Some(0x0201),
        get_refusals: GetRefusals {
            followers: Some(9),
            ..GetRefusals::UNAVAILABLE
        },
        ..on_volume(at, shard)
    };
    let elsewhere = |shard: u32| reading(9, shard);
    for (seconds, places) in [
        (vec![], vec![]),
        (vec![(1, 2, 1, elsewhere(4))], vec![(1, 4)]),
        (
            vec![(0, 2, 1, elsewhere(5)), (2, 2, 1, elsewhere(4))],
            vec![(0, 5), (2, 4)],
        ),
    ] {
        let bytes = beside(&entries, &seconds);
        assert_eq!(bytes.len(), 363 + 3 * 725 + seconds.len() * 706);
        let report = Reader::default().accept(&bytes, key).unwrap();
        assert_eq!((report.schema, &report.entries[..]), (16, &entries[..]));
        let expected: Vec<SecondOwner> = (places.iter())
            .map(|&(entry, shard)| SecondOwner {
                entry,
                ranges: 2,
                index: 1,
                reading: reading(entry.into(), shard),
            })
            .collect();
        assert_eq!(report.second_owners, expected);
    }
}

#[test]
fn a_reader_refuses_by_name_a_second_owner_that_no_volume_of_two_owners_has() {
    use SecondOwnerRefusal::{Entry, Index, Order, Ranges, Shard as Taken};
    let entries = [on_volume(0, 1), on_volume(1, 2), on_volume(2, 3)];
    let second = |entry: u8, shard: u32| (entry, 2, 1, on_volume(9, shard));
    let named = |ranges: u8, index: u8| (0, ranges, index, on_volume(9, 4));
    let read = |entries: &[VolumeEntry], seconds: &[_]| {
        let accepted = Reader::default().accept(&beside(entries, seconds), key);
        accepted.map(|report| report.second_owners.len())
    };
    assert_eq!(read(&entries, &[second(1, 4), second(2, 5)]), Ok(2));
    for (seconds, refusal) in [
        (vec![second(3, 4)], Entry),
        (vec![second(255, 4)], Entry),
        (vec![second(1, 4), second(1, 5)], Order),
        (vec![second(1, 4), second(0, 5)], Order),
        (vec![named(0, 1)], Ranges),
        (vec![named(1, 1)], Ranges),
        (vec![named(3, 1)], Ranges),
        (vec![named(2, 0)], Index),
        (vec![named(2, 2)], Index),
        (vec![second(0, 1)], Taken),
        (vec![second(0, 3)], Taken),
        (vec![second(0, 4), second(1, 4)], Taken),
    ] {
        let refused = Err(ReportError::SecondOwner(refusal));
        assert_eq!(read(&entries, &seconds), refused, "{seconds:?}");
    }
    assert_eq!(
        read(&[], &[second(0, 4)]),
        Err(ReportError::SecondOwner(Entry))
    );
    let mut labelled = beside(&entries, &[second(1, 4)]);
    let role = labelled.len() - TAG_LEN - 706 + 3 + 4;
    labelled[role] = 200;
    labelled.truncate(labelled.len() - TAG_LEN);
    let tag = sha256::tag(&ReportKey::derive(&KEY).0, DOMAIN, &labelled);
    labelled.extend_from_slice(&tag);
    let refused = Reader::default().accept(&labelled, key);
    assert_eq!(refused, Err(ReportError::Flag), "a label of the reading");
}

#[test]
fn entries_and_second_owners_are_at_most_128_together_and_an_earlier_schema_s_last_header_byte_is_0()
 {
    let entries: Vec<VolumeEntry> = (0..128).map(|at| on_volume(at, 1 + at as u32)).collect();
    let seconds: Vec<_> = (0..65)
        .map(|at| (at, 2, 1, on_volume(999, 200 + u32::from(at))))
        .collect();
    let read = |volumes: usize, second: usize| {
        let bytes = beside(&entries[..volumes], &seconds[..second]);
        let report = Reader::default().accept(&bytes, key);
        let counts = report.map(|report| (report.entries.len(), report.second_owners.len()));
        (bytes.len(), counts)
    };
    assert_eq!(read(128, 0), (93_163, Ok((128, 0))));
    assert_eq!(read(127, 1), (93_144, Ok((127, 1))));
    assert_eq!(read(64, 64), (91_947, Ok((64, 64))));
    assert_eq!(read(128, 1).1, Err(ReportError::Length));
    assert_eq!(read(64, 65).1, Err(ReportError::Length));
    let id = (host(1), &KEY, [9; 16]);
    let marked = |mut sealed: Vec<u8>, count: u8| {
        sealed.truncate(sealed.len() - TAG_LEN);
        assert_eq!(std::mem::replace(&mut sealed[47], count), 0);
        let tag = sha256::tag(&ReportKey::derive(&KEY).0, DOMAIN, &sealed);
        sealed.extend_from_slice(&tag);
        Reader::default().accept(&sealed, key).map(drop)
    };
    let one = &entries[..1];
    let fifteen = sealed_as::<ENTRY_15>(15, id, &state(), one, (1, 0));
    assert_eq!(marked(fifteen, 1), Err(ReportError::Flag));
    let nine = sealed_as::<ENTRY_9>(9, id, &state(), one, (1, 0));
    assert_eq!(marked(nine, 1), Err(ReportError::Flag));
    let sixteen = sealed_as::<ENTRY_16>(16, id, &state(), one, (1, 0));
    assert_eq!(marked(sixteen, 1), Err(ReportError::Length));
}

#[test]
fn a_writer_seals_a_second_owner_that_its_reader_takes_and_refuses_each_other_one_with_its_sequence_kept()
 {
    use SecondOwnerRefusal::{Entry, Index, Order, Ranges, Shard as Taken};
    let entries = [on_volume(0, 1), on_volume(1, 2)];
    let second = |entry: u8, at: usize, shard: u32| SecondOwner {
        entry,
        ranges: 2,
        index: 1,
        reading: on_volume(at, shard),
    };
    let fell_back = VolumeEntry {
        tenure: Some((
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(8).unwrap(),
        )),
        metadata: Some(Metadata::Open),
        load_refusal: Some(LoadRefusal::Limits),
        load_cause: Some(LoadCause::Limit),
        ..on_volume(1, 4)
    };
    let beside_open = SecondOwner {
        reading: fell_back,
        ..second(1, 1, 4)
    };
    let own = second(0, 0, 3);
    let named = |refusal| SealError::Field(ReportError::SecondOwner(refusal));
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    for (seconds, refusal) in [
        (vec![second(2, 1, 3)], named(Entry)),
        (vec![second(0, 1, 3)], named(Entry)),
        (vec![beside_open, own], named(Order)),
        (vec![SecondOwner { ranges: 3, ..own }], named(Ranges)),
        (vec![SecondOwner { index: 0, ..own }], named(Index)),
        (vec![second(0, 0, 2)], named(Taken)),
        (vec![own; 127], SealError::Entries),
        (
            vec![SecondOwner {
                reading: VolumeEntry {
                    witness: Some(true),
                    ..own.reading
                },
                ..own
            }],
            SealError::Field(ReportError::Field),
        ),
    ] {
        let refused = writer.seal_owners(&state(), &entries, &seconds, 0, 0);
        assert_eq!(refused, Err(refusal), "{seconds:?}");
    }
    let seconds = [own, beside_open];
    let sealed = writer.seal_owners(&state(), &entries, &seconds, 0, 0);
    let report = Reader::default().accept(&sealed.unwrap(), key).unwrap();
    assert_eq!((report.sequence, &report.entries[..]), (1, &entries[..]));
    assert_eq!(report.second_owners, seconds);
    let carried: Vec<_> = (writer.carried().iter())
        .map(|record| (record.volume(), record.shard().get()))
        .collect();
    assert_eq!(carried, [(fell_back.volume, 4)]);
}

/// The declared gauge of schema 17 stands in the last 17 bytes of the host part: each frame below is a schema-16
/// frame with those bytes written by hand behind its 283 bytes of host part. A reader gives the two numbers, reads
/// 17 zero bytes as unavailable and 0 of 3 as a known count of none, and leaves every other field as schema 16
/// gives it. The two entries and the second owner behind them are stated here field by field, since a reader that
/// dropped one of them from both schemas would pass the comparison of the two. The second owner states a served
/// count where its entry states none, so a reader that built the second reading from the entry and the shard fails
/// at either schema. Each flag from 2 to 255 refuses over two zero words, so no second code reads as unavailable.
#[test]
fn a_schema_17_report_states_the_declared_gauge_in_the_last_17_bytes_of_its_host_part() {
    let entries = [on_volume(0, 1), on_volume(1, 2)];
    let served = |at: usize| VolumeEntry {
        served: Some(41),
        ..on_volume(at, 3)
    };
    let sixteen = beside(&entries, &[(1, 2, 1, served(999))]);
    let framed = |gauge: &[u8]| seventeenth(&sixteen, gauge);
    let gauge = |flag: u8, used: u64, limit: u64| {
        let mut bytes = vec![flag];
        bytes.extend(used.to_be_bytes());
        bytes.extend(limit.to_be_bytes());
        bytes
    };
    let before = Reader::default().accept(&sixteen, key).unwrap();
    assert_eq!(before.host.detector.declared, Gauge::Unavailable);
    assert_eq!(before.entries, entries);
    let second = SecondOwner {
        entry: 1,
        ranges: 2,
        index: 1,
        reading: served(1),
    };
    assert_eq!(before.second_owners, [second]);
    for (stated, read) in [
        (gauge(0, 0, 0), Gauge::Unavailable),
        (gauge(1, 0, 3), known(0, 3)),
        (gauge(1, 2, 3), known(2, 3)),
        (gauge(1, 3, 3), known(3, 3)),
        (gauge(1, 0x0102, 0x0304), known(0x0102, 0x0304)),
    ] {
        let bytes = framed(&stated);
        assert_eq!(bytes.len(), 48 + 300 + 2 * 725 + 706 + 32);
        let mut expected = before.clone();
        expected.schema = 17;
        expected.host.detector.declared = read;
        let report = Reader::default().accept(&bytes, key);
        assert_eq!(report, Ok(expected), "{stated:?}");
        let second = &report.unwrap().second_owners[0].reading;
        assert_eq!(second.served, Some(41), "{stated:?}");
    }
    for (stated, refusal) in [
        (gauge(2, 3, 3), ReportError::Flag),
        (gauge(0, 3, 3), ReportError::Flag),
        (gauge(0, 0, 3), ReportError::Flag),
        (gauge(0, 1, 0), ReportError::Flag),
        (gauge(1, 4, 3), ReportError::Field),
        (gauge(1, 0, 0), ReportError::Field),
    ] {
        let refused = Reader::default().accept(&framed(&stated), key);
        assert_eq!(refused, Err(refusal), "{stated:?}");
    }
    for reserved in 2..=u8::MAX {
        let refused = Reader::default().accept(&framed(&gauge(reserved, 0, 0)), key);
        assert_eq!(refused, Err(ReportError::Flag), "flag {reserved}");
    }
}

fn tagged(mut body: Vec<u8>) -> Vec<u8> {
    let tag = sha256::tag(&ReportKey::derive(&KEY).0, DOMAIN, &body);
    body.extend_from_slice(&tag);
    body
}

/// The schema-17 frame of the sealed schema-16 report `sixteen`: the bytes `gauge` behind the 283 bytes of its
/// host part, its schema field renumbered and its tag formed again.
fn seventeenth(sixteen: &[u8], gauge: &[u8]) -> Vec<u8> {
    let (body, end) = (&sixteen[..sixteen.len() - TAG_LEN], 48 + 283);
    let mut bytes = [&body[..end], gauge, &body[end..]].concat();
    bytes[4..6].copy_from_slice(&[0, 17]);
    tagged(bytes)
}

/// A frame that names schema 17 at the length of schema 16, one byte short of its own length or one past it
/// refuses with `Length`, and so does the longer frame that names schema 16.
#[test]
fn a_frame_that_names_schema_17_at_another_length_is_refused_by_its_length() {
    let id = (host(1), &KEY, [9; 16]);
    let entry = bare("vol-0a", RecordedRole::Owner);
    let bodies = [16, 17].map(|schema| {
        let mut sealed = sealed_as::<ENTRY_16>(schema, id, &state(), &[entry], (1, 0));
        sealed.truncate(sealed.len() - TAG_LEN);
        sealed
    });
    let [short, long] = &bodies;
    assert_eq!((short.len(), long.len()), (331 + 725, 348 + 725));
    let read = |schema: u8, body: &[u8]| {
        let mut body = body.to_vec();
        body[4..6].copy_from_slice(&[0, schema]);
        let report = Reader::default().accept(&tagged(body), key);
        report.map(|report| report.schema)
    };
    assert_eq!(read(16, short), Ok(16));
    assert_eq!(read(17, long), Ok(17));
    let past = [long, &[0][..]].concat();
    for (schema, body) in [
        (17, &short[..]),
        (17, &long[..long.len() - 1]),
        (17, &past),
        (16, long),
    ] {
        assert_eq!(read(schema, body), Err(ReportError::Length));
    }
}

/// A report of each schema from 9 to 16 reads whole with the declared gauge unavailable and not as a count of 0,
/// whatever the producer of its host part stated. The writer seals the same host part at schema 17 with the gauge
/// it states: the schema-16 frame with the flag and the two counts, written here by hand, behind its host part.
/// The stated gauge is 1 of 3, two unequal words: a writer that laid the limit into both words, or the two in the
/// other order, seals other bytes than the ones written here.
#[test]
fn a_report_of_schemas_9_to_16_reads_whole_with_the_declared_gauge_unavailable() {
    let entry = bare("vol-0a", RecordedRole::Owner);
    let id = (host(1), &KEY, [9; 16]);
    let stated = HostState {
        detector: Detector {
            peers: Members::Known { used: 0, limit: 5 },
            self_suspect_us: Some(0),
            nominations: Some(0),
            clock: Some(ClockTrust::Trusted),
            declared: known(1, 3),
        },
        ..state()
    };
    let read = HostState {
        detector: Detector {
            declared: Gauge::Unavailable,
            ..stated.detector
        },
        ..stated
    };
    let reports = [
        sealed_as::<ENTRY_9>(9, id, &stated, &[entry], (1, 0)),
        sealed_as::<ENTRY_10>(10, id, &stated, &[entry], (1, 0)),
        sealed_as::<ENTRY_11>(11, id, &stated, &[entry], (1, 0)),
        sealed_as::<ENTRY_12>(12, id, &stated, &[entry], (1, 0)),
        sealed_as::<ENTRY_13>(13, id, &stated, &[entry], (1, 0)),
        sealed_as::<ENTRY_13>(14, id, &stated, &[entry], (1, 0)),
        sealed_as::<ENTRY_15>(15, id, &stated, &[entry], (1, 0)),
        sealed_as::<ENTRY_16>(16, id, &stated, &[entry], (1, 0)),
    ];
    for (schema, bytes) in (9..=16).zip(&reports) {
        let report = Reader::default().accept(bytes, key).unwrap();
        assert_eq!((report.schema, report.host), (schema, read));
        assert_eq!(report.entries, [entry], "schema {schema}");
    }
    let sixteen = &reports[7];
    assert_eq!(sixteen.len(), 363 + 725);
    assert_eq!(
        *sixteen,
        sealed_as::<ENTRY_16>(16, id, &read, &[entry], (1, 0))
    );
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    let sealed = writer.seal(&stated, &[entry], 0, 0).unwrap();
    let one_of_three = [1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 3];
    assert_eq!(sealed, seventeenth(sixteen, &one_of_three));
    let report = Reader::default().accept(&sealed, key).unwrap();
    assert_eq!((report.schema, report.host), (17, stated));
    let mut writer = writer_for(host(1), &KEY, [9; 16], PERIOD);
    let unstated = writer.seal(&read, &[entry], 0, 0).unwrap();
    assert_eq!(unstated, seventeenth(sixteen, &[0; 17]));
}

const FORMER: &str = include_str!("../fixtures/report-schema-9-cases.json");
const TENTH: &str = include_str!("../fixtures/report-schema-10-cases.json");
/// The schema 9 and 10 fixture tests use these paths to identify later additions to the entry view.
const VOLUME_MEMBERS: [&str; 8] = [
    ".entries[0].holdings.free_slots",
    ".entries[0].holdings.free_units",
    ".entries[0].holdings.members",
    ".entries[0].holdings.slots_floor",
    ".entries[0].holds_refused",
    ".entries[0].read_failed",
    ".entries[0].write_failed",
    ".entries[0].retention.suffix_wide",
];

const ENTRY_MEMBERS: [&str; 20] = [
    ".second_owners",
    ".entries[0].connect_us",
    ".entries[0].exceeded",
    ".entries[0].fills_waiting",
    ".entries[0].get_refusals.busy",
    ".entries[0].get_refusals.deadline",
    ".entries[0].get_refusals.followers",
    ".entries[0].get_refusals.peer",
    ".entries[0].get_refusals.reads",
    ".entries[0].get_refusals.table",
    ".entries[0].grown_bytes",
    ".entries[0].put_refusals.class",
    ".entries[0].put_refusals.client",
    ".entries[0].put_refusals.journal",
    ".entries[0].put_refusals.other",
    ".entries[0].put_refusals.retired",
    ".entries[0].put_refusals.runs",
    ".entries[0].put_refusals.slots",
    ".entries[0].store_silent",
    ".entries[0].unanswered",
];

fn added(stated: &serde_json::Value, read: &serde_json::Value, path: &str, out: &mut Vec<String>) {
    use serde_json::Value;
    match (stated, read) {
        (Value::Object(stated), Value::Object(read)) => {
            for key in stated.keys() {
                assert!(read.contains_key(key), "{path}.{key} is read no more");
            }
            for (key, value) in read {
                let path = format!("{path}.{key}");
                match stated.get(key) {
                    Some(stated) => added(stated, value, &path, out),
                    None => absent(value, &path, out),
                }
            }
        }
        (Value::Array(stated), Value::Array(read)) => {
            assert_eq!(stated.len(), read.len(), "{path}");
            for (at, (stated, read)) in stated.iter().zip(read).enumerate() {
                added(stated, read, &format!("{path}[{at}]"), out);
            }
        }
        (stated, read) => assert_eq!(stated, read, "{path}"),
    }
}

fn absent(value: &serde_json::Value, path: &str, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(parts) => {
            for (key, part) in parts {
                absent(part, &format!("{path}.{key}"), out);
            }
        }
        leaf => {
            let empty = leaf.as_array().is_some_and(Vec::is_empty);
            assert!(
                leaf.is_null() || leaf == "unavailable" || empty,
                "{path}: {leaf}"
            );
            out.push(path.to_owned());
        }
    }
}

#[test]
fn the_schema_9_writer_s_sealed_reports_read_as_that_writer_stated_them() {
    let cases: serde_json::Value = serde_json::from_str(FORMER).unwrap();
    let (exit, witness) = (".entries[0].ended_exit", ".entries[0].witness");
    let expired = ".entries[0].retention.expired";
    let blocks = ".entries[0].retention.disputed_blocks";
    let units = ".entries[0].retention.disputed_units";
    let frames = ".other_version_frames";
    let statuses = ".other_version_statuses";
    let owners = ".unstarted_owners";
    let (evicted, missed) = (".entries[0].evicted", ".entries[0].missed");
    let late = ".entries[0].reports_late";
    let (reads, writes) = (".entries[0].read_errors", ".entries[0].write_errors");
    let [
        slots,
        free,
        members,
        floor,
        holds,
        read_wide,
        write_wide,
        wide,
    ] = VOLUME_MEMBERS;
    let rows = [
        (
            "owner-serving",
            &[
                exit, evicted, slots, free, members, floor, holds, missed, reads, read_wide, late,
                blocks, units, expired, wide, witness, writes, write_wide, frames, statuses,
                owners,
            ][..],
        ),
        (
            "replacement-restarting",
            &[
                exit, evicted, slots, free, members, floor, holds, missed, reads, read_wide, late,
                witness, writes, write_wide, frames, statuses, owners,
            ][..],
        ),
        (
            "standby-unavailable",
            &[
                exit, evicted, slots, free, members, floor, holds, missed, reads, read_wide, late,
                witness, writes, write_wide, frames, statuses, owners,
            ][..],
        ),
    ];
    assert_eq!(cases.as_object().unwrap().len(), rows.len());
    for (name, added_since_schema_9) in rows {
        let case = &cases[name];
        let bytes = super::tests::unhex(case["bytes"].as_str().unwrap());
        let report = Reader::default().accept(&bytes, key).unwrap();
        assert_eq!(report.schema, 9, "{name}");
        let mut absent = Vec::new();
        added(
            &case["report"],
            &super::tests::view(&report),
            "",
            &mut absent,
        );
        let mut stated = [added_since_schema_9, &ENTRY_MEMBERS].concat();
        stated.sort_unstable();
        absent.sort_unstable();
        assert_eq!(absent, stated, "{name}");
    }
}

#[test]
fn the_schema_10_writer_s_sealed_reports_read_as_that_writer_stated_them() {
    let cases: serde_json::Value = serde_json::from_str(TENTH).unwrap();
    let blocks = ".entries[0].retention.disputed_blocks";
    let units = ".entries[0].retention.disputed_units";
    let frames = ".other_version_frames";
    let statuses = ".other_version_statuses";
    let owners = ".unstarted_owners";
    let (evicted, missed) = (".entries[0].evicted", ".entries[0].missed");
    let late = ".entries[0].reports_late";
    let (reads, writes) = (".entries[0].read_errors", ".entries[0].write_errors");
    let [
        slots,
        free,
        members,
        floor,
        holds,
        read_wide,
        write_wide,
        wide,
    ] = VOLUME_MEMBERS;
    let rows = [
        (
            "owner-serving",
            &[
                evicted, slots, free, members, floor, holds, missed, reads, read_wide, late,
                blocks, units, wide, writes, write_wide, frames, statuses, owners,
            ][..],
        ),
        (
            "replacement-restarting",
            &[
                evicted, slots, free, members, floor, holds, missed, reads, read_wide, late,
                writes, write_wide, frames, statuses, owners,
            ][..],
        ),
        (
            "standby-unavailable",
            &[
                evicted, slots, free, members, floor, holds, missed, reads, read_wide, late,
                writes, write_wide, frames, statuses, owners,
            ][..],
        ),
    ];
    assert_eq!(cases.as_object().unwrap().len(), rows.len());
    for (name, added_since_schema_10) in rows {
        let case = &cases[name];
        let bytes = super::tests::unhex(case["bytes"].as_str().unwrap());
        let report = Reader::default().accept(&bytes, key).unwrap();
        assert_eq!(report.schema, 10, "{name}");
        let mut absent = Vec::new();
        added(
            &case["report"],
            &super::tests::view(&report),
            "",
            &mut absent,
        );
        let mut stated = [added_since_schema_10, &ENTRY_MEMBERS].concat();
        stated.sort_unstable();
        absent.sort_unstable();
        assert_eq!(absent, stated, "{name}");
    }
    let carried = &cases["owner-serving"]["report"]["entries"][0];
    assert_eq!(
        (
            &carried["ended_exit"]["status"],
            &carried["retention"]["expired"]
        ),
        (&"restarting-planned".into(), &1.into()),
        "the writer stated an ended exit and a known expired count"
    );
}
