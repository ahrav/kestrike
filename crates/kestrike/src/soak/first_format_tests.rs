use std::rc::Rc;

use super::{SMOKE, Soak, SoakConfig, SoakFailure, content};
use crate::storage::device::sim::{Media, media, sim_attached};
use crate::storage::owner_fixture::{
    DEPTH, SimControl, TICK, TestPlatform, arena_on, heap_storage_on,
};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::volume_fixture::{BUFFER, MEDIA, config_for, facts};
use crate::storage::{
    EngineBudget, MetadataOutcome, Operation, ServingAuthority, Session, Volume, session_at,
};

const CONFIG: SoakConfig = SoakConfig {
    seed: 0x5EED,
    keys: std::num::NonZeroU8::new(16).unwrap(),
    body_cap: 40_000,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    ..SMOKE
};

const STEPS: usize = 400;

const REFUSED: Option<SoakFailure> = Some(SoakFailure::Metadata {
    outcome: MetadataOutcome::Unformatted,
});

const SPAN: usize = 262_144;

type Image = (&'static str, Vec<(usize, Vec<u8>)>);

fn ext4(compat: u8, first_data_block: u8) -> Vec<(usize, Vec<u8>)> {
    vec![
        (1024, vec![0, 0x20, 0, 0, 0, 0x80, 0, 0]),
        (1024 + 20, vec![first_data_block]),
        (1024 + 56, vec![0x53, 0xEF, 1, 0]),
        (1024 + 92, vec![compat]),
    ]
}

fn occupied() -> Vec<Image> {
    vec![
        ("ext4 with a journal", ext4(0x3C, 0)),
        ("ext4 without a journal", ext4(0x38, 0)),
        ("ext4 with 1024-byte blocks", ext4(0x3C, 1)),
        ("XFS", vec![(0, b"XFSB\x00\x00\x10\x00".to_vec())]),
        (
            "a GPT",
            vec![
                (450, vec![0xEE]),
                (510, vec![0x55, 0xAA]),
                (512, b"EFI PART\x00\x00\x01\x00\x5C\x00\x00\x00".to_vec()),
            ],
        ),
        (
            "an MBR partition table",
            vec![
                (450, vec![0x83]),
                (454, vec![0, 8, 0, 0]),
                (510, vec![0x55, 0xAA]),
            ],
        ),
        (
            "a swap area",
            vec![
                (1024, vec![1, 0, 0, 0, 0xFF, 0x03, 0, 0]),
                (1036, content(3, 1, 16)),
                (4086, b"SWAPSPACE2".to_vec()),
            ],
        ),
        (
            "a LUKS2 header",
            vec![(0, b"LUKS\xBA\xBE\x00\x02".to_vec())],
        ),
        (
            "FAT32",
            vec![
                (0, b"\xEB\x58\x90mkfs.fat\x00\x02".to_vec()),
                (82, b"FAT32   ".to_vec()),
                (510, vec![0x55, 0xAA]),
            ],
        ),
        (
            "a tar archive",
            vec![
                (0, b"payload/file".to_vec()),
                (257, b"ustar\x0000".to_vec()),
            ],
        ),
        ("random bytes", vec![(0, content(7, 1, 8192))]),
        ("Btrfs", vec![(65_536 + 64, b"_BHRfS_M".to_vec())]),
        (
            "a ZFS label's name-value list",
            vec![(16_384, vec![1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1])],
        ),
        (
            "a ZFS uberblock",
            vec![(131_072 + 4 * 1024, vec![0x0C, 0xB1, 0xBA, 0, 0, 0, 0, 0])],
        ),
    ]
}

fn planted(parts: &[(usize, Vec<u8>)]) -> Media {
    let store = media(MEDIA);
    for (at, bytes) in parts {
        store.borrow_mut()[*at..*at + bytes.len()].copy_from_slice(bytes);
    }
    store
}

struct Run {
    failure: Option<SoakFailure>,
    writes: usize,
    line: String,
}

fn soaked_with(store: &Media, session: Session, mut each: impl FnMut(&SimControl)) -> Run {
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let (disk, control) = sim_attached(config_for(7), Rc::clone(store), facts(BUFFER));
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture_under(session),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control.clone());
    for _ in 0..STEPS {
        each(&control);
        let _ = soak.step();
        if soak.failure().is_some() {
            break;
        }
    }
    let ended = soak.close();
    let text = String::from_utf8(ended.receipt).unwrap();
    Run {
        failure: ended.failure,
        writes: control.accepted(Operation::Write),
        line: text.lines().last().unwrap_or_default().to_owned(),
    }
}

fn soaked(store: &Media) -> Run {
    soaked_with(store, session_at(1, 2), |_| {})
}

#[test]
fn a_first_soak_over_a_volume_that_holds_other_data_refuses_and_changes_no_byte() {
    for (name, parts) in occupied() {
        let store = planted(&parts);
        let before = store.borrow().clone();
        let run = soaked(&store);
        assert_eq!(run.failure, REFUSED, "{name}");
        assert_eq!(run.writes, 0, "{name}");
        assert!(*store.borrow() == before, "{name}: a byte changed");
        let code = "\"reason_code\": \"MetadataOutcome::Unformatted\"";
        assert!(run.line.contains(code), "{name}: {}", run.line);
    }
}

#[test]
fn a_first_soak_formats_a_blank_volume_and_one_whose_data_starts_past_the_look_s_span() {
    let late = vec![(1 << 20, content(9, 1, 4096))];
    for (name, parts) in [("a blank volume", vec![]), ("data from byte 1048576", late)] {
        let run = soaked(&planted(&parts));
        assert_eq!(run.failure, None, "{name}");
        assert!(run.writes >= 2, "{name}: both RESET roots");
        assert!(run.line.contains("opened fresh"), "{name}: {}", run.line);
    }
}

#[test]
fn a_refused_volume_formats_once_its_root_area_and_the_look_s_span_are_zeroed() {
    let mut parts = ext4(0x3C, 0);
    parts.push((131_072 + 4 * 1024, vec![0x0C, 0xB1, 0xBA, 0, 0, 0, 0, 0]));
    let store = planted(&parts);
    assert_eq!(soaked(&store).failure, REFUSED);
    store.borrow_mut()[..32_768].fill(0);
    assert_eq!(soaked(&store).failure, REFUSED, "the uberblock stands");
    store.borrow_mut()[..SPAN].fill(0);
    let run = soaked(&store);
    assert_eq!(run.failure, None);
    assert!(run.line.contains("opened fresh"), "{}", run.line);
}

#[test]
fn a_failed_read_of_the_look_refuses_the_first_format_and_writes_nothing() {
    use crate::storage::owner_fixture::{Fault, read_tokens};
    let store = media(MEDIA);
    let mut faulted = false;
    let run = soaked_with(&store, session_at(1, 2), |control| {
        if let (false, Some(token)) = (faulted, read_tokens(control).get(2).copied()) {
            control.fault(
                token,
                Fault::Status(crate::storage::DeviceStatus::Kernel(-5)),
            );
            faulted = true;
        }
    });
    assert!(faulted, "the look's first read follows the two root probes");
    assert_eq!(run.failure, REFUSED);
    assert_eq!(run.writes, 0);
    assert!(store.borrow().iter().all(|&byte| byte == 0));
}

#[test]
fn a_soak_under_a_session_below_the_volume_s_roots_ends_stale_session_with_no_write() {
    let store = media(MEDIA);
    assert_eq!(soaked(&store).failure, None);
    let before = store.borrow().clone();
    let run = soaked_with(&store, session_at(1, 1), |_| {});
    let stale = SoakFailure::Metadata {
        outcome: MetadataOutcome::StaleSession,
    };
    assert_eq!(run.failure, Some(stale));
    assert_eq!(run.writes, 0);
    assert!(*store.borrow() == before);
}
