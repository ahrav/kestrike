//! The tests vary when `guard_first_format` runs during bootstrap and inject look-read failures one read at a time.

use super::*;
use crate::storage::DeviceStatus;
use crate::storage::foreign_images::{Held, Image, images};
use crate::storage::owner_fixture::{Fault, read_tokens};

struct Attached {
    start: Start,
    polls_to_unformatted: Option<usize>,
    /// `looks` counts reads submitted during polls that start or end with `Volume::looking` true.
    looks: usize,
}

fn armed(
    store: &Media,
    authority: ServingAuthority,
    armed_behind_polls: Option<usize>,
    failed_look_read: Option<usize>,
) -> Attached {
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    let arena = arena(16);
    let capacity = store.borrow().len() as u64;
    let config = SimConfig {
        capacity,
        ..config_for(7)
    };
    let (disk, control) = sim_attached(config, Rc::clone(store), facts_of(capacity));
    let mut volume = Volume::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let mut out = Vec::with_capacity(16);
    let (mut held, mut is_armed) = (None, false);
    let (mut polls_to_unformatted, mut looks) = (None, 0);
    for polls in 0..ROUNDS {
        if armed_behind_polls == Some(polls) && !is_armed {
            volume.guard_first_format();
            is_armed = true;
        }
        match volume.metadata_outcome() {
            MetadataOutcome::Bootstrapping => {}
            MetadataOutcome::Unformatted => {
                polls_to_unformatted.get_or_insert(polls);
                if !is_armed {
                    volume.guard_first_format();
                    is_armed = true;
                }
                if volume.metadata_outcome() == MetadataOutcome::Unformatted {
                    match volume.first_format_held() {
                        Some(check) => {
                            held = Some(check);
                            break;
                        }
                        None => volume
                            .format_from(fixture_format)
                            .expect("the format is admitted"),
                    }
                }
            }
            _ => break,
        }
        control.tick(64);
        let (looking, read) = (volume.looking(), read_tokens(&control).len());
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
        if looking || volume.looking() {
            for &token in &read_tokens(&control)[read..] {
                if failed_look_read == Some(looks) {
                    control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                }
                looks += 1;
            }
        }
    }
    let start = Start {
        outcome: volume.metadata_outcome(),
        held,
        writes: control.accepted(Operation::Write),
    };
    Attached {
        start,
        polls_to_unformatted,
        looks,
    }
}

fn seeded() -> Media {
    let _fill = Fill::RANDOM.hold();
    media(MEDIA)
}

fn zeros() -> Media {
    Rc::new(RefCell::new(vec![0; MEDIA as usize]))
}

fn copy(store: &Media) -> Media {
    Rc::new(RefCell::new(store.borrow().clone()))
}

fn named(unit: usize, name: &str) -> Image {
    let found = images(unit)
        .into_iter()
        .find(|image| image.name.contains(name));
    found.unwrap_or_else(|| panic!("the fixture holds no image named {name}"))
}

fn volumes(unit: usize) -> Vec<(String, Held, Media)> {
    let names = [
        "ext4 with 4,096-byte blocks",
        "RAID member",
        "Btrfs",
        "ZFS uberblock",
    ];
    let mut volumes: Vec<_> = names
        .into_iter()
        .map(|name| {
            let (image, store) = (named(unit, name), seeded());
            image.written(&mut store.borrow_mut());
            (image.name.clone(), image.held, store)
        })
        .collect();
    volumes.push(("the seeded fill alone".to_owned(), Held::Formats, seeded()));
    volumes.push(("zeros".to_owned(), Held::Formats, zeros()));
    volumes
}

fn agrees(held: Held, start: &Start) -> bool {
    match (held, start.held) {
        (Held::Formats, None) => *start == OPENED,
        (Held::Signature, Some(HeldBack::Signature)) => start.writes == 0,
        (
            Held::Pattern(slot, block),
            Some(HeldBack::Pattern {
                slot: at,
                block: found,
                ..
            }),
        ) => (slot, block, start.writes) == (at, found, 0),
        _ => false,
    }
}

#[test]
fn the_guard_s_verdict_is_the_same_at_whichever_poll_of_the_bootstrap_it_is_armed() {
    for stand_in in [StandIn::Atomic(4096), StandIn::Atomic(16_384)] {
        let _held = stand_in.hold();
        for (name, held, store) in volumes(unit() as usize) {
            let case = format!("{stand_in:?} {name}");
            let late = armed(&copy(&store), under(2), None, None);
            assert!(agrees(held, &late.start), "{case}: {:?}", late.start);
            let last = late
                .polls_to_unformatted
                .expect("the bootstrap reads unformatted");
            assert!(last >= 2, "{case}: the two probes take a poll each");
            for polls in 0..=last {
                let before = store.borrow().clone();
                let (early, kept) = (copy(&store), held != Held::Formats);
                let attached = armed(&early, under(2), Some(polls), None);
                assert_eq!(
                    attached.start, late.start,
                    "{case}: armed behind {polls} polls"
                );
                assert!(
                    !kept || *early.borrow() == before,
                    "{case}: a held start armed behind {polls} polls changed a byte"
                );
            }
        }
    }
}

#[test]
fn a_held_format_answers_first_format_held_alike_at_each_call_and_refuses_a_format_asked_behind_it()
{
    let store = seeded();
    named(4096, "ext4 with 4,096-byte blocks").written(&mut store.borrow_mut());
    let before = store.borrow().clone();
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    let arena = arena(16);
    let config = SimConfig {
        capacity: MEDIA,
        ..config_for(7)
    };
    let (disk, control) = sim_attached(config, Rc::clone(&store), facts_of(MEDIA));
    let mut volume = Volume::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        under(2),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    volume.guard_first_format();
    let mut out = Vec::with_capacity(16);
    for _ in 0..ROUNDS {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Unformatted);
    let first = volume.first_format_held();
    let slot_a = HeldBack::Pattern {
        slot: Slot::A,
        block: 0,
        pattern: Pattern::Block,
    };
    assert_eq!(first, Some(slot_a));
    assert_eq!(volume.first_format_held(), first, "the second call");
    volume.guard_first_format();
    assert_eq!(
        volume.format_from(fixture_format),
        Err(MetadataOutcome::Unformatted),
        "a format asked behind the hold"
    );
    for _ in 0..16 {
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    assert_eq!(
        volume.first_format_held(),
        first,
        "the call behind 16 polls"
    );
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Unformatted);
    assert_eq!(control.accepted(Operation::Write), 0);
    assert!(*store.borrow() == before, "a byte changed");
}

#[test]
fn each_failed_read_of_a_look_holds_the_format_unread_and_the_next_attach_formats() {
    let _held = StandIn::Atomic(4096).hold();
    let whole = armed(&zeros(), under(2), Some(0), None);
    assert_eq!(whole.start, OPENED);
    assert_eq!(
        whole.looks, 34,
        "a blank volume's look under a maintenance buffer of one unit: block 4 for the place at 16,384, \
         block 16 for the place at 65,600 and blocks 32 to 63 for the 128 places from 131,072, each \
         block in a command of its own"
    );
    for failing in 0..whole.looks {
        let store = zeros();
        let attached = armed(&store, under(2), Some(0), Some(failing));
        assert_eq!(
            attached.start,
            held(HeldBack::Unread),
            "look read {failing} failed"
        );
        assert_eq!(
            attached.looks,
            failing + 1,
            "the look ends at its failed read"
        );
        assert!(
            store.borrow().iter().all(|&byte| byte == 0),
            "look read {failing}: a byte changed"
        );
        let next = armed(&store, under(3), Some(0), None);
        assert_eq!(next.start, OPENED, "the attach behind look read {failing}");
    }
}

#[test]
fn a_damaged_root_of_a_sequence_above_zero_is_held_back_on_an_atomic_area() {
    let _held = StandIn::Atomic(4096).hold();
    let store = formatted();
    let unit = unit() as usize;
    for slot in [Slot::A, Slot::B] {
        let sequence = slot.block() as usize * unit + 48;
        store.borrow_mut()[sequence..sequence + 8].copy_from_slice(&1_u64.to_le_bytes());
    }
    held_unchanged(
        &store,
        under(2),
        pattern(Slot::A, 0, Pattern::Block),
        "each root block holds a header of sequence 1, whose crc no longer checks, over zeros: the first \
         sector is no reset root's and holds more than 64 zero bytes",
    );
}

#[test]
fn a_sector_of_eight_leading_bytes_over_zeros_is_counted_on_an_atomic_area() {
    let _held = StandIn::Atomic(4096).hold();
    let store = zeros();
    store.borrow_mut()[SECTOR..SECTOR + 8].fill(0xA5);
    held_unchanged(
        &store,
        under(2),
        pattern(Slot::A, 0, Pattern::Block),
        "slot A's second sector holds eight bytes of one value and 504 zero bytes, which a sealed root's \
         later sector may hold and an atomic root's may not",
    );
}
