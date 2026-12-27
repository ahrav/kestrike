use std::rc::Rc;

use super::{SMOKE, Soak, SoakConfig, SoakFailure, content};
use crate::storage::device::sim::{Fill, Media, media, sim_attached};
use crate::storage::foreign_images::{Held, dense_heads, images, mbr, prose};
use crate::storage::owner_fixture::{
    DEPTH, SimControl, TICK, TestPlatform, arena_on, heap_storage_on,
};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::volume_fixture::{BUFFER, MEDIA, Unit, config_for, facts};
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

const HELD_BACK: &str = "kestrike-soak: the first format was held back: ";

struct Run {
    failure: Option<SoakFailure>,
    writes: usize,
    line: String,
    complained: Vec<String>,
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
    super::bound::COMPLAINED.set(Some(Vec::new()));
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
        complained: super::bound::COMPLAINED.take().unwrap_or_default(),
    }
}

fn soaked(store: &Media) -> Run {
    soaked_with(store, session_at(1, 2), |_| {})
}

fn seeded() -> Media {
    let _fill = Fill::RANDOM.hold();
    media(MEDIA)
}

fn refused_unchanged(store: &Media, name: &str) -> String {
    let before = store.borrow().clone();
    let run = soaked(store);
    assert_eq!(run.failure, REFUSED, "{name}");
    assert_eq!(run.writes, 0, "{name}");
    assert!(*store.borrow() == before, "{name}: a byte changed");
    let code = "\"reason_code\": \"MetadataOutcome::Unformatted\"";
    assert!(run.line.contains(code), "{name}: {}", run.line);
    let [line] = &run.complained[..] else {
        panic!("{name}: one line names the check: {:?}", run.complained);
    };
    line.strip_prefix(HELD_BACK)
        .unwrap_or_else(|| panic!("{name}: {line}"))
        .to_owned()
}

fn formatted(store: &Media, name: &str) {
    let run = soaked(store);
    assert_eq!(run.failure, None, "{name}");
    assert!(run.writes >= 2, "{name}: both RESET roots");
    assert!(run.line.contains("opened fresh"), "{name}: {}", run.line);
    assert_eq!(run.complained, [""; 0], "{name}");
}

#[test]
fn a_first_soak_over_each_image_of_other_data_refuses_names_the_check_and_changes_no_byte() {
    for unit in [4096, 16_384] {
        let _unit = (unit != 4096).then(|| Unit::hold(unit));
        let (mut held, mut passed) = (0, 0);
        for image in images(unit as usize) {
            let name = format!("unit {unit}: {}", image.name);
            let store = seeded();
            image.written(&mut store.borrow_mut());
            match image.held {
                Held::Formats => {
                    formatted(&store, &name);
                    passed += 1;
                }
                Held::Signature => {
                    let check = refused_unchanged(&store, &name);
                    let signature = "a Btrfs or ZFS signature stands at its place in the volume's first 262144 bytes";
                    assert_eq!(check, signature, "{name}");
                }
                Held::Pattern(slot, block) => {
                    let check = refused_unchanged(&store, &name);
                    let place = format!("root slot {slot:?}, its 4096-byte block {block}: ");
                    assert!(check.starts_with(&place), "{name}: {check}");
                    held += 1;
                }
            }
        }
        assert_eq!(
            (held, passed),
            (32, 12),
            "unit {unit}: 27 of the 36 tool images, three more partition tables, the RAID member and 200 \
             bytes of prose are held back by a count; nine compressed or encrypted streams, seeded bytes \
             alone, the ISO image and 100 bytes of prose format"
        );
    }
}

#[test]
fn the_sector_count_alone_holds_four_partitions_and_200_bytes_of_prose_and_every_block_holds_a_raid_member()
 {
    let count = |bytes: &[u8], value: u8| bytes.iter().filter(|&&byte| byte == value).count();
    let over = "one byte value stands more than ";
    let sector = format!(
        "root slot A, its 4096-byte block 0: {over}24 times in the block's 512-byte sector 0"
    );

    let store = seeded();
    mbr(4).written(&mut store.borrow_mut());
    let zeros = (
        count(&store.borrow()[..512], 0),
        count(&store.borrow()[..4096], 0),
    );
    assert!(
        zeros.0 > 24 && zeros.1 <= 64,
        "premise: {zeros:?} zeros in the sector and the block"
    );
    assert_eq!(refused_unchanged(&store, "four partitions"), sector);

    let store = seeded();
    store.borrow_mut()[..200].copy_from_slice(&prose(200));
    let spaces = (
        count(&prose(200), b' '),
        count(&store.borrow()[..4096], b' '),
    );
    assert!(
        spaces.0 > 24 && spaces.1 <= 64,
        "premise: {spaces:?} spaces in the text and the block"
    );
    assert_eq!(refused_unchanged(&store, "200 bytes of prose"), sector);

    let store = seeded();
    store.borrow_mut()[..100].copy_from_slice(&prose(100));
    let spaces = count(&store.borrow()[..512], b' ');
    assert!(spaces <= 24, "premise: {spaces} spaces in the sector");
    formatted(&store, "100 bytes of prose");

    for (unit, place) in [
        (4096, "B, its 4096-byte block 0"),
        (16_384, "A, its 4096-byte block 1"),
    ] {
        let _unit = (unit != 4096).then(|| Unit::hold(unit));
        let store = seeded();
        let raid = images(unit as usize)
            .into_iter()
            .find(|image| image.name.contains("RAID"));
        raid.expect("the RAID member")
            .written(&mut store.borrow_mut());
        assert!(
            store.borrow()[..4096].iter().all(|&byte| byte == 0),
            "premise: a zero block 0"
        );
        let check = refused_unchanged(&store, "a RAID member");
        assert_eq!(
            check,
            format!("root slot {place}: {over}64 times in the block"),
            "unit {unit}"
        );
    }
}

#[test]
fn a_first_soak_formats_over_whole_sectors_of_seeded_words_that_zeros_follow_and_holds_a_boot_sector_and_a_raid_member()
 {
    let over = "one byte value stands more than ";
    for unit in [4096_usize, 16_384] {
        let _unit = (unit != 4096).then(|| Unit::hold(unit as u32));
        let (mut held, mut passed) = (Vec::new(), 0);
        for image in dense_heads(unit) {
            let name = format!("unit {unit}: {}", image.name);
            let store = seeded();
            image.written(&mut store.borrow_mut());
            match image.held {
                Held::Formats => {
                    formatted(&store, &name);
                    passed += 1;
                }
                Held::Pattern(slot, block) => {
                    let check = refused_unchanged(&store, &name);
                    let place = format!("root slot {slot:?}, its 4096-byte block {block}: ");
                    let count = check.strip_prefix(&place);
                    let count = count.unwrap_or_else(|| panic!("{name}: {check}"));
                    held.push((image.name.clone(), count.to_owned()));
                }
                Held::Signature => unreachable!("{name}"),
            }
        }
        let sector = format!("{over}24 times in the block's 512-byte sector 0");
        let block = format!("{over}64 times in the block");
        let text = |sectors: usize, slot: char| {
            format!("{sectors} sectors of base64 text at slot {slot}, then zeros")
        };
        let expected = [
            (text(6, 'A'), block.clone()),
            (text(7, 'A'), block.clone()),
            (text(6, 'B'), block.clone()),
            (text(7, 'B'), block.clone()),
            (
                "seeded boot code with four partitions, then zeros".to_owned(),
                sector,
            ),
        ];
        assert_eq!(held, expected, "unit {unit}");
        assert_eq!(
            passed, 24,
            "unit {unit}: one to seven sectors of seeded words and one to five of base64 text, in either slot"
        );
    }

    let _unit = Unit::hold(16_384);
    let store = seeded();
    let raid = images(16_384)
        .into_iter()
        .find(|image| image.name.contains("RAID"));
    raid.expect("the RAID member")
        .moved(12_288)
        .written(&mut store.borrow_mut());
    assert!(
        store.borrow()[12_288..16_384].iter().all(|&byte| byte == 0),
        "premise: a zero block ahead of slot B"
    );
    assert_eq!(
        refused_unchanged(&store, "a RAID member at the head of slot B"),
        format!("root slot B, its 4096-byte block 0: {over}64 times in the block")
    );
}

#[test]
fn a_first_soak_formats_a_new_volume_under_each_fill_and_one_whose_data_starts_past_the_look_s_span()
 {
    for unit in [4096_usize, 16_384] {
        let _unit = (unit != 4096).then(|| Unit::hold(unit as u32));
        for fill in Fill::ALL {
            let _fill = fill.hold();
            for head in [0, 512, 1024, 2048] {
                let store = media(MEDIA);
                store.borrow_mut()[unit..][..head].fill(0);
                let case = format!("unit {unit} {fill:?}, {head} zero bytes at slot B");
                formatted(&store, &case);
            }
            let late = media(MEDIA);
            late.borrow_mut()[1 << 20..][..4096].fill(0);
            formatted(
                &late,
                &format!("unit {unit} {fill:?}: zeros from byte 1048576"),
            );
        }
    }
}

#[test]
fn a_refused_volume_formats_once_its_root_area_and_the_look_s_span_are_zeroed() {
    let store = seeded();
    let ext4 = images(4096)
        .into_iter()
        .find(|image| image.name.starts_with("ext4"));
    ext4.expect("an ext4 image")
        .written(&mut store.borrow_mut());
    store.borrow_mut()[131_072 + 4 * 1024..][..8]
        .copy_from_slice(&[0x0C, 0xB1, 0xBA, 0, 0, 0, 0, 0]);
    assert!(refused_unchanged(&store, "ext4").starts_with("root slot A"));
    store.borrow_mut()[..32_768].fill(0);
    assert!(refused_unchanged(&store, "the uberblock stands").starts_with("a Btrfs or ZFS"));
    store.borrow_mut()[..SPAN].fill(0);
    formatted(&store, "zeroed");
}

#[test]
fn a_failed_read_of_the_look_refuses_the_first_format_and_writes_nothing() {
    use crate::storage::owner_fixture::{Fault, read_tokens};
    for fill in Fill::ALL {
        let _fill = fill.hold();
        let store = media(MEDIA);
        let before = store.borrow().clone();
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
        assert_eq!(run.failure, REFUSED, "{fill:?}");
        assert_eq!(run.writes, 0, "{fill:?}");
        assert!(*store.borrow() == before, "{fill:?}: a byte changed");
        let unread = format!("{HELD_BACK}a read of a signature place did not complete");
        assert_eq!(run.complained, [unread], "{fill:?}");
    }
}

#[test]
fn a_soak_under_a_session_below_the_volume_s_roots_ends_stale_session_with_no_write() {
    let store = seeded();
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

#[path = "outside_gate_writes_tests.rs"]
mod gate_writes;
