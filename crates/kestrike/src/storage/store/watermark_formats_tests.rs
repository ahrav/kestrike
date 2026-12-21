//! The watermark file's two formats in the build that reads both and writes format 3: the decoder's refusals of a
//! format 3 file, the presence each tag holds through the encoder and the decoder, the marks both formats load, and
//! the reload that records a format 2 file whole in format 3 with each presence not observed.
//!
//! The cases build format 3 files with [`format3`] and format 2 files with [`format2`], which state the formats'
//! layouts apart from the codec's constants; the committed file `fixtures/watermark-v3.marks` holds [`format3`]
//! and the encoder to bytes that stand in the tree.

use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::LazyLock;

use sha2::{Digest, Sha256};

use super::{ENTRY, Entry, FREE, FileLog, LOAD_LIMIT, Mark, Presence, Seen, Watermark, slot};
use crate::failover::records::{CodecError, NamedCheckpoint};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::store::{Key, Version, WatermarkLog};

/// The bytes of format 2's header and of each of its slots.
const SLOT: usize = 64;
/// The bytes of format 3's header and of each of its slots.
const WIDE: usize = 128;
/// A format 3 slot's bytes ahead of its 12-byte digest.
const BODY: usize = 116;
/// The offsets in a format 3 slot, behind format 2's 52 entry bytes: the tag, the observation's generation, its
/// attempts, the checkpoint, and the first byte no tag uses.
const TAG: usize = 52;
const GENERATION: usize = 53;
const ATTEMPTS: usize = 57;
const CHECKPOINT: usize = 61;
const UNUSED: usize = 81;
/// The most slots a file of either format holds: the table of a format 2 file of 64 MiB.
const MOST: usize = (64 << 20) / 64 - 1;

/// The checkpoint presence a format 3 slot holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Observed {
    No,
    Unnamed(u32, u32),
    Named(u32, NamedCheckpoint),
}

/// The bytes a format 3 slot holds ahead of its digest: format 2's entry of `mark`, then `observed` as its tag,
/// its generation, and its attempts or its checkpoint's slot, session, capture and units.
fn body(entry: Entry, mark: &Mark, observed: Observed) -> [u8; BODY] {
    let mut out = [0; BODY];
    out[..ENTRY].copy_from_slice(&entry_of(entry, mark));
    match observed {
        Observed::No => {}
        Observed::Unnamed(generation, attempts) => {
            out[TAG] = 1;
            out[GENERATION..ATTEMPTS].copy_from_slice(&generation.to_be_bytes());
            out[ATTEMPTS..CHECKPOINT].copy_from_slice(&attempts.to_be_bytes());
        }
        Observed::Named(generation, named) => {
            out[TAG] = 2;
            out[GENERATION..ATTEMPTS].copy_from_slice(&generation.to_be_bytes());
            let fields = [
                &named.slot.to_be_bytes()[..],
                &named.session.to_be_bytes(),
                &named.capture.to_be_bytes(),
                &named.units.to_be_bytes(),
            ];
            out[CHECKPOINT..UNUSED].copy_from_slice(&fields.concat());
        }
    }
    out
}

/// The format 3 slot at `index` holding `body`: the body, then the leading 12 bytes of the SHA-256 of the index
/// and the body.
fn wide(index: usize, body: &[u8; BODY]) -> [u8; WIDE] {
    let mut out = [0; WIDE];
    out[..BODY].copy_from_slice(body);
    let digest = Sha256::new()
        .chain_update((index as u32).to_be_bytes())
        .chain_update(body)
        .finalize();
    out[BODY..].copy_from_slice(&digest[..WIDE - BODY]);
    out
}

/// The header of a file of format `version` that states `slots` slots: format 2's 64 bytes, and for format 3 the
/// 64 zero bytes behind them.
fn header(version: u16, slots: usize) -> Vec<u8> {
    let mut out = b"WMRK".to_vec();
    out.extend(version.to_be_bytes());
    out.extend((slots as u32).to_be_bytes());
    out.resize(32, 0);
    let digest = Sha256::digest(&out);
    out.extend(digest);
    out.resize(if version == 3 { WIDE } else { SLOT }, 0);
    out
}

/// A format 3 file of `slots` slots: the header, `bodies` in slot order, then free slots.
fn format3(bodies: impl IntoIterator<Item = [u8; BODY]>, slots: usize) -> Vec<u8> {
    let mut out = header(3, slots);
    out.reserve(WIDE * slots);
    let mut bodies = bodies.into_iter();
    for index in 0..slots {
        out.extend(wide(index, &bodies.next().unwrap_or(body_of_free())));
    }
    assert!(bodies.next().is_none(), "the slots hold every body");
    out
}

/// The format 2 slot at `index` holding `entry`, at most an entry's 52 bytes, zero-padded to them: the entry, then
/// the leading 12 bytes of the SHA-256 of the index and the entry.
fn narrow(index: usize, entry: &[u8]) -> [u8; SLOT] {
    let mut out = [0; SLOT];
    out[..entry.len()].copy_from_slice(entry);
    let digest = Sha256::new()
        .chain_update((index as u32).to_be_bytes())
        .chain_update(&out[..ENTRY])
        .finalize();
    out[ENTRY..].copy_from_slice(&digest[..SLOT - ENTRY]);
    out
}

/// A format 2 file of `slots` slots: the header, `entries` in slot order, then free slots.
fn format2(entries: impl IntoIterator<Item = [u8; ENTRY]>, slots: usize) -> Vec<u8> {
    let mut out = header(2, slots);
    out.reserve(SLOT * slots);
    let mut entries = entries.into_iter();
    for index in 0..slots {
        match entries.next() {
            Some(entry) => out.extend(narrow(index, &entry)),
            None => out.extend(narrow(index, &[FREE])),
        }
    }
    assert!(entries.next().is_none(), "the slots hold every entry");
    out
}

/// The 52 entry bytes of `mark` under `entry`, which a slot of either format opens with.
fn entry_of(entry: Entry, mark: &Mark) -> [u8; ENTRY] {
    slot(0, entry, mark)[..ENTRY].try_into().unwrap()
}

/// The format 2 file of `marks` in a table of `slots` slots. Format 2 has no place for a presence, so the file
/// holds none of `marks`' third members.
fn encoded2(marks: &[(Entry, Mark, Observed)], slots: usize) -> Vec<u8> {
    let entries = marks.iter().map(|(entry, mark, _)| entry_of(*entry, mark));
    format2(entries, slots)
}

fn shard(number: u32) -> Shard {
    Shard::new(number).unwrap()
}

fn mark(version: u64, value: (u64, u32), adopted: Option<(u64, NamedCheckpoint)>) -> Mark {
    Mark {
        version: Version::new(version).unwrap(),
        value,
        adopted: adopted.map(|(at, named)| (ShardGeneration::new(at).unwrap(), named)),
        seen: Presence::default(),
    }
}

/// The presence `observed` as a mark holds it.
fn seen(observed: Observed) -> Presence {
    let at = |generation: u32| ShardGeneration::new(generation.into()).unwrap();
    Presence(match observed {
        Observed::No => None,
        Observed::Unnamed(generation, attempts) => Some(Seen::Unnamed(at(generation), attempts)),
        Observed::Named(generation, named) => Some(Seen::Named(at(generation), named)),
    })
}

/// The watermark that holds `marks`, each with its presence: what a format 3 file of them loads.
fn watermark(marks: &[(Entry, Mark, Observed)]) -> Watermark {
    let mut out = Watermark::default();
    let held = marks.iter().map(|(entry, mark, observed)| {
        let seen = seen(*observed);
        (
            *entry,
            Mark {
                seen,
                ..mark.clone()
            },
        )
    });
    out.marks.extend(held);
    out
}

/// `marks`, each not observed.
fn bare(marks: &[(Entry, Mark, Observed)]) -> Vec<(Entry, Mark, Observed)> {
    let unobserved =
        |(entry, mark, _): &(Entry, Mark, Observed)| (*entry, mark.clone(), Observed::No);
    marks.iter().map(unobserved).collect()
}

/// The watermark that holds `marks` with no presence: what a format 2 file of them loads, and what a reload
/// records from it.
fn unobserved(marks: &[(Entry, Mark, Observed)]) -> Watermark {
    watermark(&bare(marks))
}

/// The marks of the two committed files in key order, each with the presence the format 3 file holds for it: a
/// shard record observed to name another checkpoint than the one it adopted, one observed unnamed at another
/// generation and attempt count than its value, one not observed, and a page. No presence repeats a field of its
/// mark: the format takes no part of the presence from the mark's value.
fn committed() -> Vec<(Entry, Mark, Observed)> {
    let adopted = NamedCheckpoint {
        slot: 1,
        session: (5 << 32) | 2,
        capture: 1,
        units: 4,
    };
    let seen = NamedCheckpoint {
        slot: 2,
        session: (5 << 32) | 4,
        capture: 3,
        units: 8,
    };
    vec![
        (
            Entry::Shard(shard(1)),
            mark(7, (5, 2), Some((5, adopted))),
            Observed::Named(6, seen),
        ),
        (
            Entry::Shard(shard(2)),
            mark(3, (4, 6), None),
            Observed::Unnamed(3, 5),
        ),
        (Entry::Shard(shard(3)), mark(4, (2, 0), None), Observed::No),
        (
            Entry::Page(shard(1), 4),
            mark(9, (6, 0), None),
            Observed::No,
        ),
    ]
}

/// The format 3 file of `marks` in a table of `slots` slots.
fn encoded3(marks: &[(Entry, Mark, Observed)], slots: usize) -> Vec<u8> {
    let bodies = marks
        .iter()
        .map(|(entry, mark, seen)| body(*entry, mark, *seen));
    format3(bodies, slots)
}

/// The committed files: the format 2 file of [`committed`], which holds no presence, and the format 3 file of the
/// same marks with their presences in a table of 64 slots, whose bytes this build's encoder gives.
const V2: &[u8] = include_bytes!("fixtures/watermark-v2.marks");
const V3: &[u8] = include_bytes!("fixtures/watermark-v3.marks");

/// The format 3 file a reload records from the committed format 2 file: its marks in the source's 64 slots, each
/// presence not observed.
fn converted() -> &'static [u8] {
    static CONVERTED: LazyLock<Vec<u8>> = LazyLock::new(|| encoded3(&bare(&committed()), 64));
    &CONVERTED
}

/// The committed format 2 file holds format 2's bytes of the marks of [`committed`] and decodes to them with no
/// presence. This build writes no byte of it: the cases' own layout of format 2 gives its bytes.
#[test]
fn the_committed_format_2_file_decodes_to_its_marks_with_no_presence() {
    let marks = committed();
    assert_eq!(Watermark::decode(V2).as_ref(), Ok(&unobserved(&marks)));
    assert_eq!(encoded2(&marks, 64), V2, "the cases' format 2 files");
}

/// The encoder gives the committed format 3 file's bytes for the marks of [`committed`] with their presences, and
/// the file decodes to them. The committed format 2 file decodes to the same marks with no presence. The file's
/// bytes are the format's: version 3 in format 2's header, 64 zero
/// bytes behind it, and in each slot format 2's 52 entry bytes, the tag, the generation, the attempts or the
/// checkpoint, and zeros.
#[test]
fn the_encoder_gives_the_committed_format_3_file_s_bytes() {
    let marks = committed();
    let expected = watermark(&marks);
    assert_eq!(expected.encode().as_deref(), Ok(V3), "the encoder");
    assert_eq!(Watermark::decode(V3).as_ref(), Ok(&expected), "format 3");
    let kept = expected.marks.values().filter(|mark| mark.seen.0.is_some());
    assert_eq!(kept.count(), 2, "the file's two observed marks");
    let unobserved = unobserved(&marks);
    assert_ne!(unobserved, expected, "a presence is part of a watermark");
    assert_eq!(Watermark::decode(V2).as_ref(), Ok(&unobserved), "format 2");
    assert_eq!(encoded3(&marks, 64), V3, "the cases' format 3 files");
    assert_eq!((V2.len(), V3.len()), (64 * 65, 128 * 65));
    assert_eq!((&V2[..4], V2[4..6].to_vec()), (&V3[..4], vec![0, 2]));
    assert_eq!((&V3[4..6], &V3[6..32]), (&[0, 3][..], &V2[6..32]));
    assert_eq!(V3[64..128], [0; 64], "the header's second half");
    let slots = |file: &'static [u8], width: usize| file[width..].chunks(width);
    for (index, (narrow, wide)) in slots(V2, 64).zip(slots(V3, 128)).enumerate() {
        assert_eq!(narrow[..ENTRY], wide[..ENTRY], "slot {index}: the entry");
    }
    let presence = |index: usize| &V3[128 * (1 + index) + TAG..128 * (1 + index) + BODY];
    // The tag, the generation, no attempts, then the checkpoint's slot, session, capture and units.
    let named = [
        &[2][..],
        &[0, 0, 0, 6],
        &[0; 4],
        &[0, 0, 0, 2],
        &[0, 0, 0, 5, 0, 0, 0, 4],
        &[0, 0, 0, 3],
        &[0, 0, 0, 8],
        &[0; 35],
    ];
    assert_eq!(presence(0), named.concat(), "observed and named");
    let unnamed = [&[1][..], &[0, 0, 0, 3], &[0, 0, 0, 5], &[0; 55]].concat();
    assert_eq!(presence(1), unnamed, "observed and unnamed");
    for index in 2..64 {
        assert_eq!(presence(index), [0; 64], "slot {index}: not observed");
    }
}

/// Each tag round-trips. For marks that hold an unnamed presence, a named one and none in turn, the encoder gives
/// the bytes of the cases' own layout of format 3, and the file decodes to those marks with their presences. The
/// log keeps them through a record, and a raise of two held marks whose presence alone changed, one from none to
/// named and one from unnamed to named, writes those two slots in place and nothing else.
#[test]
fn each_tag_round_trips_through_a_slot() {
    let marks: Vec<_> = (1..=9).map(numbered).collect();
    let held = watermark(&marks);
    let encoded = held.encode().unwrap();
    assert_eq!(encoded, encoded3(&marks, 64), "the encoder's bytes");
    assert_eq!(Watermark::decode(&encoded).as_ref(), Ok(&held));
    let tags = |file: &[u8]| -> Vec<u8> {
        let slots = file[WIDE..].chunks(WIDE).take(9);
        slots.map(|slot| slot[TAG]).collect()
    };
    assert_eq!(
        tags(&encoded),
        [1, 2, 0, 1, 2, 0, 1, 2, 0],
        "each mark's tag"
    );

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-tags", 0o700);
    let path = directory.join("mark");
    let kind = |error: std::io::Error| error.kind();
    let mut log = FileLog::new(path.clone()).unwrap();
    assert_eq!(log.record(&held).map_err(kind), Ok(()), "a record");
    assert!(
        std::fs::read(&path).unwrap() == encoded,
        "the recorded file"
    );
    assert_eq!(log.load().map_err(kind).as_ref(), Ok(&held), "a load");
    let written = inode(&path);

    // Shard 3 was not observed and shard 1 was observed unnamed: each is now observed to name a checkpoint, at its
    // version and value as they stood.
    let named = NamedCheckpoint {
        slot: 7,
        session: (9 << 32) | 6,
        capture: 5,
        units: 3,
    };
    let mut changed = marks.clone();
    for index in [0, 2] {
        changed[index].2 = Observed::Named(9, named);
    }
    let raised = watermark(&changed);
    let keys = [Key::Shard(shard(1)), Key::Shard(shard(3))];
    assert_eq!(log.raise(&raised, &keys).map_err(kind), Ok(()), "a raise");
    let file = std::fs::read(&path).unwrap();
    assert!(file == encoded3(&changed, 64), "the raised file's bytes");
    assert_eq!(tags(&file), [2, 2, 2, 1, 2, 0, 1, 2, 0], "the raised tags");
    assert_eq!(inode(&path), written, "the raise wrote in place");
    assert_eq!(log.load().map_err(kind).as_ref(), Ok(&raised), "a load");
    let reloaded = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
    assert_eq!(
        reloaded.as_ref(),
        Ok(&raised),
        "a reload keeps each presence"
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

/// `file` with its format 3 slot at `index` holding `body` under a digest of that index and those bytes.
fn with_body(mut file: Vec<u8>, index: usize, body: &[u8; BODY]) -> Vec<u8> {
    file[WIDE * (1 + index)..][..WIDE].copy_from_slice(&wide(index, body));
    file
}

/// The decode of the committed format 3 file with the bytes ahead of the digest of its slot at `index` changed
/// by `change` and the slot's digest recomputed. The file's slots: 0 a shard record observed and named, 1 one
/// observed and unnamed, 2 one not observed, 3 a page, and from 4 on free slots.
fn changed(index: usize, change: impl FnOnce(&mut [u8; BODY])) -> Result<Watermark, CodecError> {
    let mut body: [u8; BODY] = V3[WIDE * (1 + index)..][..BODY].try_into().unwrap();
    change(&mut body);
    Watermark::decode(&with_body(V3.to_vec(), index, &body))
}

/// A tag byte other than 0, 1 or 2 is refused with `Flag` in a shard record's slot and in a page's; the slot
/// resealed unchanged decodes.
#[test]
fn a_tag_outside_its_values_is_refused_with_flag() {
    let expected = watermark(&committed());
    for index in 0..4 {
        assert_eq!(
            changed(index, |_| ()).as_ref(),
            Ok(&expected),
            "slot {index}"
        );
        for tag in [3, 4, 0x7F, 0x80, 0xFF] {
            let refused = changed(index, |body| body[TAG] = tag);
            assert_eq!(refused, Err(CodecError::Flag), "slot {index} tag {tag:#x}");
        }
    }
}

/// Each byte between the checkpoint's place and the digest, set nonzero under a resealed digest, is refused with
/// `Flag`, whatever the slot's tag.
#[test]
fn a_nonzero_byte_behind_the_presence_is_refused_with_flag() {
    for index in 0..4 {
        for at in UNUSED..BODY {
            for value in [1, 0x80, 0xFF] {
                let refused = changed(index, |body| body[at] = value);
                assert_eq!(refused, Err(CodecError::Flag), "slot {index} byte {at}");
            }
        }
    }
}

/// A field the slot's tag does not use is refused with `Flag` at each of its bytes: the generation, the attempts
/// and the checkpoint where nothing was observed, the checkpoint where the record was unnamed, and the attempts
/// where it was named. A change of a field the tag uses decodes to the presence the changed bytes state.
#[test]
fn a_field_its_tag_does_not_use_is_refused_with_flag() {
    let unused = [
        (2, GENERATION..UNUSED),
        (3, GENERATION..UNUSED),
        (1, CHECKPOINT..UNUSED),
        (0, ATTEMPTS..CHECKPOINT),
    ];
    for (index, field) in unused {
        for at in field {
            let refused = changed(index, |body| body[at] = 1);
            assert_eq!(refused, Err(CodecError::Flag), "slot {index} byte {at}");
        }
    }
    // The committed presences: slot 0 named at generation 6, slot 1 unnamed at generation 3 and 5 attempts.
    let Observed::Named(_, named) = committed()[0].2 else {
        panic!("the committed file's first mark is observed and named");
    };
    let presence = |index: usize, observed| {
        let mut marks = committed();
        marks[index].2 = observed;
        watermark(&marks)
    };
    // A flipped bit `0x40` in the first byte of the attempts and of the checkpoint's slot, and in the last byte
    // of its units.
    let slotted = NamedCheckpoint {
        slot: 0x4000_0002,
        ..named
    };
    let united = NamedCheckpoint {
        units: 0x48,
        ..named
    };
    for (index, used, observed) in [
        (1, ATTEMPTS, Observed::Unnamed(3, 0x4000_0005)),
        (0, CHECKPOINT, Observed::Named(6, slotted)),
        (0, UNUSED - 1, Observed::Named(6, united)),
    ] {
        let decoded = changed(index, |body| body[used] ^= 0x40);
        let expected = presence(index, observed);
        assert_eq!(decoded.as_ref(), Ok(&expected), "slot {index} byte {used}");
    }
    // A field its tag uses decodes at zero as well: no attempts under an unnamed observation, as a shard created
    // at no attempt is observed, and an all-zero checkpoint under a named one. The generation alone must be set.
    for (index, used, observed) in [
        (1, ATTEMPTS..CHECKPOINT, Observed::Unnamed(3, 0)),
        (
            0,
            CHECKPOINT..UNUSED,
            Observed::Named(6, NamedCheckpoint::default()),
        ),
    ] {
        let decoded = changed(index, |body| body[used].fill(0));
        let expected = presence(index, observed);
        assert_eq!(decoded.as_ref(), Ok(&expected), "slot {index} at zero");
    }
}

/// The refusals format 2 makes of an entry and of a table hold in a format 3 file, each under a slot digest of its
/// own so that the decoder reaches the field: a kind byte outside its values, a shard entry with a page and a
/// generation with no adopted checkpoint (`Flag`); a zero shard, a zero version and an adopted checkpoint at
/// generation zero (`Field`); a mark behind a free slot (`Flag`); and two slots of one key (`Field`).
#[test]
fn format_2_s_refusals_of_an_entry_hold_in_a_format_3_slot() {
    use CodecError::{Field, Flag};

    // The places of an entry's fields behind its kind byte: the shard, the page, the version, and the adopted
    // checkpoint's generation behind the value, the flag and the checkpoint.
    const SHARD: usize = 1;
    const PAGE: usize = 5;
    const VERSION: usize = 7;
    const ADOPTED_AT: usize = ENTRY - 4;
    type Change = fn(&mut [u8; BODY]);
    // Each case: the slot of the committed file it changes, the change, and the refusal.
    let cases: [(&str, usize, Change, CodecError); 8] = [
        ("a kind outside its values", 2, |body| body[0] = 2, Flag),
        (
            "a shard entry with a page",
            2,
            |body| body[PAGE + 1] = 1,
            Flag,
        ),
        (
            "a generation with no adopted checkpoint",
            1,
            |body| body[ADOPTED_AT + 3] = 1,
            Flag,
        ),
        ("a zero shard", 2, |body| body[SHARD..PAGE].fill(0), Field),
        (
            "a zero version",
            2,
            |body| body[VERSION..VERSION + 8].fill(0),
            Field,
        ),
        (
            "an adopted checkpoint at generation zero",
            0,
            |body| body[ADOPTED_AT..ENTRY].fill(0),
            Field,
        ),
        (
            "a mark behind a free slot",
            2,
            |body| *body = body_of_free(),
            Flag,
        ),
        (
            "two slots of one key",
            2,
            |body| body[..ENTRY].copy_from_slice(&V3[WIDE * 2..][..ENTRY]),
            Field,
        ),
    ];
    for (case, index, change, refusal) in cases {
        assert_eq!(changed(index, change), Err(refusal), "{case}");
    }
}
/// An observation, named or unnamed, is refused with `Flag` in a page's slot and in a free slot, and so is each
/// single nonzero byte behind a free slot's marker; the same observations decode in the slot of the shard record
/// that was not observed, as that record's presence.
#[test]
fn an_observation_in_a_page_s_or_a_free_slot_is_refused_with_flag() {
    let expected = watermark(&committed());
    for from in [0, 1] {
        let seen = &V3[WIDE * (1 + from) + TAG..WIDE * (1 + from) + BODY];
        let placed = |index| changed(index, |body| body[TAG..].copy_from_slice(seen));
        let mut marks = committed();
        marks[2].2 = marks[from].2;
        assert_eq!(
            placed(2).as_ref(),
            Ok(&watermark(&marks)),
            "in the shard record's slot"
        );
        assert_eq!(placed(3), Err(CodecError::Flag), "in the page's slot");
        assert_eq!(placed(4), Err(CodecError::Flag), "in a free slot");
    }
    assert_eq!(changed(4, |_| ()).as_ref(), Ok(&expected), "the free slot");
    for at in 1..BODY {
        let refused = changed(4, |body| body[at] = 1);
        assert_eq!(refused, Err(CodecError::Flag), "the free slot's byte {at}");
    }
}

/// An observed presence, named or unnamed, at generation zero is refused with `Field`; at another generation than
/// the file's it decodes to a presence of that generation.
#[test]
fn an_observed_presence_at_generation_zero_is_refused_with_field() {
    for index in [0, 1] {
        let zero = changed(index, |body| body[GENERATION..ATTEMPTS].fill(0));
        assert_eq!(zero, Err(CodecError::Field), "slot {index}");
        let other = changed(index, |body| body[GENERATION] = 1);
        let mut marks = committed();
        marks[index].2 = match marks[index].2 {
            Observed::Named(generation, named) => Observed::Named(generation | 1 << 24, named),
            Observed::Unnamed(generation, attempts) => {
                Observed::Unnamed(generation | 1 << 24, attempts)
            }
            Observed::No => panic!("the committed file's first two marks are observed"),
        };
        assert_eq!(other.as_ref(), Ok(&watermark(&marks)), "slot {index}");
    }
}

/// A format 3 slot's digest holds its index and all 116 bytes ahead of it, and the slot is held by all 12 bytes of
/// that digest: each byte of the slot changed with the others left as they were, a byte of the digest among them,
/// and a slot's bytes at another index, are refused with `Checksum`.
#[test]
fn a_format_3_slot_is_held_whole_by_its_digest() {
    for index in 0..5 {
        for at in 0..WIDE {
            let mut file = V3.to_vec();
            file[WIDE * (1 + index) + at] ^= 1;
            let refused = Watermark::decode(&file);
            assert_eq!(refused, Err(CodecError::Checksum), "slot {index} byte {at}");
        }
    }
    let mut moved = V3.to_vec();
    moved.copy_within(WIDE * 6..WIDE * 7, WIDE * 5);
    assert_eq!(Watermark::decode(&moved), Err(CodecError::Checksum));
}

/// The header of a format 3 file is refused with `Flag` for each nonzero byte of its second 64 bytes, which no
/// digest holds, and with `Length` for a file cut inside the header or a slot or longer than its stated slots:
/// a header that states no slot is refused whole, as one that states fewer slots than the fewest a file holds,
/// and cut inside its second half as well. A header of another magic is refused with `Magic`, in either format.
/// A header of format 2's bytes with any version outside 2 and 3 is refused with `Version`, with the slots of
/// either format behind it.
#[test]
fn a_format_3_header_is_refused_for_its_second_half_its_length_and_an_unread_version() {
    for at in SLOT..WIDE {
        for value in [1, 0x80] {
            let mut file = V3.to_vec();
            file[at] = value;
            assert_eq!(Watermark::decode(&file), Err(CodecError::Flag), "byte {at}");
        }
    }
    let empty = header(3, 0);
    assert_eq!(Watermark::decode(&empty), Err(CodecError::Length));
    for length in [SLOT, SLOT + 1, WIDE - 1] {
        let cut = Watermark::decode(&empty[..length]);
        assert_eq!(cut, Err(CodecError::Length), "no slot, {length} bytes");
    }
    for length in [V3.len() - WIDE, V3.len() - 1] {
        let cut = Watermark::decode(&V3[..length]);
        assert_eq!(cut, Err(CodecError::Length), "{length} bytes");
    }
    let longer = [V3, &wide(64, &body_of_free())[..]].concat();
    assert_eq!(Watermark::decode(&longer), Err(CodecError::Length));
    let odd = [V3, &[0][..]].concat();
    assert_eq!(Watermark::decode(&odd), Err(CodecError::Length));
    // Another magic under a header digest of its own is refused with `Magic`, over the slots of each format and
    // ahead of a version this build does not read; under the digest of the file's own header it fails the digest.
    for (file, version) in [(V2, 2), (V3, 3), (V3, 4)] {
        let mut renamed = header(version, 64)[..SLOT].to_vec();
        renamed[..4].copy_from_slice(b"WMRX");
        let stale = [&renamed[..], &file[SLOT..]].concat();
        assert_eq!(Watermark::decode(&stale), Err(CodecError::Checksum));
        let digest = Sha256::digest(&renamed[..32]);
        renamed[32..].copy_from_slice(&digest);
        let other = [&renamed[..], &file[SLOT..]].concat();
        let refused = Watermark::decode(&other);
        assert_eq!(refused, Err(CodecError::Magic), "version {version}");
    }
    // Every version but 2 and 3, over the slots of each format.
    for (file, width) in [(V2, SLOT), (V3, WIDE)] {
        let mut unread = file.to_vec();
        for version in (0..=u16::MAX).filter(|version| !(2..=3).contains(version)) {
            unread[..SLOT].copy_from_slice(&header(version, 64)[..SLOT]);
            let refused = Watermark::decode(&unread);
            assert_eq!(refused, Err(CodecError::Version), "{version} over {width}");
        }
    }
}

/// The bytes ahead of the digest in a free format 3 slot: the marker and zeros.
fn body_of_free() -> [u8; BODY] {
    let mut free = [0; BODY];
    free[0] = FREE;
    free
}

/// Writes `bytes` to a new file at `path` with mode 0600, the mode of a log file, whatever the umask of the
/// process that runs the case took from the mode its create asked for.
fn put(path: &Path, bytes: &[u8]) {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    file.set_permissions(PermissionsExt::from_mode(0o600))
        .unwrap();
    file.write_all(bytes).unwrap();
}

fn inode(path: &Path) -> u64 {
    std::fs::metadata(path).unwrap().ino()
}

/// A scratch directory of a case that writes files of a table's whole length: it is removed where the case ends,
/// also by an assertion's failure.
struct Removed(std::path::PathBuf);

impl Drop for Removed {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The mark of shard `n` with the presence a format 3 file holds for it: none, unnamed and named in turn, and an
/// adopted checkpoint on every fourth.
fn numbered(n: u32) -> (Entry, Mark, Observed) {
    let named = NamedCheckpoint {
        slot: n,
        session: u64::from(n) << 32,
        capture: n,
        units: 1,
    };
    let seen = [
        Observed::No,
        Observed::Unnamed(n, n % 2),
        Observed::Named(n, named),
    ];
    let adopted = n.is_multiple_of(4).then_some((u64::from(n), named));
    let held = mark(u64::from(n), (u64::from(n % 7) + 1, n % 5), adopted);
    (Entry::Shard(shard(n)), held, seen[n as usize % 3])
}

/// A load reads a format 2 file and writes nothing. A reload records its marks whole in format 3, each presence
/// not observed, in a table of the source's slot count, and keeps the written file with the slot of each mark for
/// in-place raises. The source holds forty marks in seventy slots, against key order: a table an in-place raise
/// filled past half, which a whole record of forty marks would spread over eighty slots.
#[test]
fn the_reload_of_a_format_2_file_leaves_a_whole_format_3_file_of_the_source_s_slot_count_with_no_presence()
 {
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-writer", 0o700);
    let path = directory.join("mark");
    let marks: Vec<_> = (1..=40).rev().map(numbered).collect();
    let expected = unobserved(&marks);
    let source = encoded2(&marks, 70);
    let source_bytes = source.len() as u64;
    put(&path, &source);
    let past = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(past).unwrap();
    let read = inode(&path);
    let mut log = FileLog::new(path.clone()).unwrap();
    let kind = |error: std::io::Error| error.kind();
    assert_eq!(log.load().map_err(kind).as_ref(), Ok(&expected), "a load");
    let unwritten = file.metadata().unwrap().modified().unwrap() == past;
    let loaded = (
        std::fs::read(&path).unwrap() == source,
        inode(&path) == read,
    );
    assert_eq!(
        (loaded, unwritten),
        ((true, true), true),
        "a load writes nothing"
    );

    let reloaded = log.reload().map_err(kind);
    assert_eq!(reloaded.as_ref(), Ok(&expected), "a reload");
    let held = reloaded.iter().flat_map(|mark| mark.marks.values());
    let kept = held.filter(|mark| mark.seen.0.is_some()).count();
    assert_eq!(
        kept, 0,
        "the reload observes no presence in a format 2 file"
    );
    // The handle opened ahead of the reload still holds the format 2 file, which the record's rename left with
    // no name: the reload wrote nothing into it.
    let held = file.metadata().unwrap();
    let untouched = (held.modified().unwrap() == past, held.len());
    assert_eq!(
        untouched,
        (true, source_bytes),
        "the reload writes no byte of format 2"
    );
    let converted = std::fs::read(&path).unwrap();
    assert_eq!(converted.len(), WIDE * (1 + 70), "the source's slot count");
    assert_eq!(converted[..WIDE], header(3, 70)[..], "a format 3 header");
    for (index, wrote) in converted[WIDE..].chunks(WIDE).enumerate() {
        // The record lays the marks out in key order, the reverse of the source's slots, each entry as the
        // source held it and behind it the tag of no observation and zeros.
        let mut body = body_of_free();
        if index < 40 {
            body.fill(0);
            body[..ENTRY].copy_from_slice(&source[SLOT * (40 - index)..][..ENTRY]);
        }
        assert_eq!(wrote, wide(index, &body), "slot {index}");
    }
    let written = inode(&path);
    let staged = directory.join("mark.tmp").exists();
    assert_eq!((written != read, staged), (true, false), "a whole record");

    // A raise of a held mark and a new one: the held mark's slot is the record's, the first, where the source
    // held it in its fortieth.
    let keys = [Key::Shard(shard(1)), Key::Shard(shard(41))];
    let mut raised = expected.clone();
    for key in keys {
        let higher = (Version::new(50).unwrap(), (9, 9));
        assert_eq!(raised.observe(key, higher), Ok(true));
    }
    assert_eq!(log.raise(&raised, &keys).map_err(kind), Ok(()));
    assert_eq!(inode(&path), written, "a raise in place, in the kept file");
    let raise = std::fs::read(&path).unwrap();
    let changed: Vec<usize> = (0..70)
        .filter(|index| {
            raise[WIDE * (1 + index)..][..WIDE] != converted[WIDE * (1 + index)..][..WIDE]
        })
        .collect();
    assert_eq!(
        changed,
        [0, 40],
        "the raise's two slots, each at its own offset"
    );
    assert_eq!(raise[..WIDE], converted[..WIDE], "the header stands");
    assert_eq!(log.load().map_err(kind).as_ref(), Ok(&raised));
    let again = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
    assert_eq!(again.as_ref(), Ok(&raised), "a reload of the format 3 file");
    let lengths = (std::fs::read(&path).unwrap().len(), inode(&path) == written);
    assert_eq!(lengths, (WIDE * 71, true), "written back in place");
    std::fs::remove_dir_all(&directory).unwrap();
}

/// The file a reload records over a format 2 file reads mode 0600 under a umask that takes the owner's write bit
/// from the mode a create asks for, so the next load and reload admit it, and so does the file of a whole record.
/// Each record's staging file reads that mode where the record's rename finds it, so a stop behind the rename
/// leaves a file at the path that the next load admits.
/// The case runs in a child of its own, since a umask is the whole process's.
#[test]
fn the_reload_of_a_format_2_file_leaves_a_private_file_under_a_umask_that_narrows_a_create() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    crate::exact_child::run(
        "storage::store::watermark::formats_tests::\
         the_reload_of_a_format_2_file_leaves_a_private_file_under_a_umask_that_narrows_a_create",
        std::time::Duration::from_secs(120),
        || {
            let directory =
                crate::scratch::own_dir(&std::env::temp_dir(), "watermark-umask", 0o700);
            let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
            put(&path, V2);
            let source = std::fs::metadata(&path).unwrap().mode() & 0o7777;
            assert_eq!(source, 0o600, "the format 2 file's mode");
            // SAFETY: `umask` reads no memory, and the child runs this one test, so no other sees the changed mask.
            unsafe { libc::umask(0o200) };
            // The staging file's mode as each rename of a record finds it.
            let renamed = Rc::new(RefCell::new(Vec::new()));
            let seen = Rc::clone(&renamed);
            SCRIPT.set(Some(Script {
                outcomes: Vec::new(),
                reached: Vec::new(),
                observe: Box::new(move |step| {
                    if step == RecordStep::Rename {
                        let mode = std::fs::metadata(&staged).map(|meta| meta.mode() & 0o7777);
                        seen.borrow_mut().push(mode.ok());
                    }
                }),
            }));
            let expected = unobserved(&committed());
            let kind = |error: std::io::Error| error.kind();
            let mode = || std::fs::metadata(&path).unwrap().mode() & 0o7777;
            let reloaded = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
            assert_eq!(reloaded.as_ref(), Ok(&expected), "the reload");
            assert_eq!(mode(), 0o600, "the converted file's mode");
            assert_eq!(
                std::fs::read(&path).unwrap(),
                converted(),
                "the converted file"
            );
            let mut next = FileLog::new(path.clone()).unwrap();
            assert_eq!(next.load().map_err(kind).as_ref(), Ok(&expected), "a load");
            assert_eq!(
                next.reload().map_err(kind).as_ref(),
                Ok(&expected),
                "the next reload"
            );
            assert_eq!(next.record(&expected).map_err(kind), Ok(()), "a record");
            assert_eq!(mode(), 0o600, "the recorded file's mode");
            assert_eq!(next.load().map_err(kind).as_ref(), Ok(&expected));
            SCRIPT.set(None);
            // The reload of the format 3 file writes in place and renames nothing.
            assert_eq!(
                *renamed.borrow(),
                [Some(0o600), Some(0o600)],
                "the staged file's mode at the conversion's rename and at the whole record's"
            );
            std::fs::remove_dir_all(&directory).unwrap();
        },
    );
}

/// The record of a converting reload reads its staging file's mode back on the unnamed descriptor, ahead of the
/// link. Under a umask that takes the owner's write bit from the mode a create asks for, with the record's
/// change of mode returning success and changing nothing, the reload returns `PermissionDenied` with no cause of
/// the writer's: the format 2 file stands with its bytes and its inode, and nothing is staged. The next reload,
/// whose change of mode takes, converts the file. The control under the same umask and without the seam is
/// `the_reload_of_a_format_2_file_leaves_a_private_file_under_a_umask_that_narrows_a_create`.
/// The case runs in a child of its own, since a umask is the whole process's.
#[test]
fn a_converting_reload_whose_record_s_change_of_mode_does_not_take_is_refused_with_the_format_2_file_in_place()
 {
    crate::exact_child::run(
        "storage::store::watermark::formats_tests::\
         a_converting_reload_whose_record_s_change_of_mode_does_not_take_is_refused_with_the_format_2_file_in_place",
        std::time::Duration::from_secs(120),
        || {
            use crate::bind::{MODE_KEPT, Unconfirmed};

            let directory =
                crate::scratch::own_dir(&std::env::temp_dir(), "watermark-mode-kept", 0o700);
            let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
            put(&path, V2);
            let read = inode(&path);
            // SAFETY: `umask` reads no memory, and the child runs this one test, so no other sees the changed mask.
            unsafe { libc::umask(0o200) };
            let mut log = FileLog::new(path.clone()).unwrap();
            MODE_KEPT.set(true);
            let refused = log.reload();
            assert!(!MODE_KEPT.take(), "the record reached its change of mode");
            let refused = refused
                .map(drop)
                .map_err(|error| (error.kind(), Unconfirmed::of(&error)));
            let denied = (std::io::ErrorKind::PermissionDenied, None);
            assert_eq!(refused, Err(denied), "the reload");
            let left = (
                std::fs::read(&path).unwrap() == V2,
                inode(&path) == read,
                staged.exists(),
            );
            assert_eq!(
                left,
                (true, true, false),
                "the format 2 file's bytes, its inode, and whether a staged sibling stands"
            );
            let expected = unobserved(&committed());
            let next = log.reload().map_err(|error| error.kind());
            assert_eq!(next.as_ref(), Ok(&expected), "the next reload");
            let mode = std::fs::metadata(&path).unwrap().mode() & 0o7777;
            let converted = (std::fs::read(&path).unwrap() == converted(), mode);
            assert_eq!(converted, (true, 0o600), "the converted file");
            std::fs::remove_dir_all(&directory).unwrap();
        },
    );
}

/// A record and a converting reload read the file their writer returns once, ahead of keeping it: its mode and
/// its own link count, behind its publication. A staged file that gains a second name, and one whose mode
/// changes, between the writer's link of the staging name and its rename is published by the rename, and the
/// call returns `PermissionDenied` with no cause of the writer's. The new file stands at the path as the change
/// left it, a file the log's own reload refuses. The next record replaces it and succeeds. The count read is
/// the new file's: a record over a file that has a second name succeeds and leaves that name its file.
#[test]
fn a_recorded_file_with_a_second_name_or_another_mode_at_written_s_look_is_refused_and_the_next_record_replaces_it()
 {
    use std::io::ErrorKind::{InvalidData, PermissionDenied};

    use crate::bind::{LINKED, Unconfirmed};

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-looked", 0o700);
    let [path, staged, aside] = ["mark", "mark.tmp", "aside"].map(|name| directory.join(name));
    let expected = unobserved(&committed());
    let kind = |error: std::io::Error| error.kind();
    // What the path names: its bytes against the format 3 file's, its link count and its mode.
    let named = || {
        let meta = std::fs::metadata(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap() == converted();
        (bytes, meta.nlink(), meta.mode() & 0o7777)
    };
    for call in ["record", "reload"] {
        for change in ["a second name", "another mode"] {
            if call == "reload" {
                put(&path, V2);
            }
            let (sibling, second) = (staged.clone(), aside.clone());
            LINKED.set(Some(Box::new(move || match change {
                "a second name" => std::fs::hard_link(&sibling, &second).unwrap(),
                _ => std::fs::set_permissions(&sibling, PermissionsExt::from_mode(0o640)).unwrap(),
            })));
            let mut log = FileLog::new(path.clone()).unwrap();
            let refused = match call {
                "record" => log.record(&expected),
                _ => log.reload().map(drop),
            };
            assert!(
                LINKED.take().is_none(),
                "{call}, {change}: the record linked its file"
            );
            let refused = refused.map_err(|error| (error.kind(), Unconfirmed::of(&error)));
            assert_eq!(refused, Err((PermissionDenied, None)), "{call}, {change}");
            let left = match change {
                "a second name" => (true, 2, 0o600),
                _ => (true, 1, 0o640),
            };
            assert_eq!(named(), left, "{call}, {change}: the new file at the path");
            assert!(!staged.exists(), "{call}, {change}: nothing staged");
            let (published, again) = (inode(&path), FileLog::new(path.clone()).unwrap().reload());
            assert_eq!(
                again.map_err(kind),
                Err(InvalidData),
                "{call}, {change}: the log's reload of the published file"
            );
            assert_eq!(
                log.record(&expected).map_err(kind),
                Ok(()),
                "{call}, {change}: the next record"
            );
            assert_ne!(inode(&path), published, "{call}, {change}: a new file");
            assert_eq!(
                named(),
                (true, 1, 0o600),
                "{call}, {change}: the recorded file"
            );
            let loaded = log.load().map_err(kind);
            assert_eq!(loaded.as_ref(), Ok(&expected), "{call}, {change}: a load");
            for name in [&path, &aside] {
                std::fs::remove_file(name).ok();
            }
        }
    }
    put(&path, V2);
    std::fs::hard_link(&path, &aside).unwrap();
    let mut log = FileLog::new(path.clone()).unwrap();
    assert_eq!(
        log.record(&expected).map_err(kind),
        Ok(()),
        "a record over a file that has a second name"
    );
    assert_eq!(named(), (true, 1, 0o600), "the recorded file");
    let other = std::fs::metadata(&aside).unwrap();
    let kept = (std::fs::read(&aside).unwrap() == V2, other.nlink());
    assert_eq!(kept, (true, 1), "the replaced file under its second name");
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A converting reload whose record is displaced tells a confirmed cleanup from one that failed. A path that
/// stops naming the file the reload read while the record stages its file, renamed aside or replaced by another
/// log's file, refuses the reload `NotFound`. With the writer's look at its staging name failing, and with its
/// unlink failing, the error carries `DisplacedUncleared` with the kind of that failure. The record's name
/// stands as it stood: still naming nothing, with the file read under its new name, or naming the other log's
/// file with its bytes and its inode. The staged file stands whole with the marks the reload read. The sweep of
/// the log's next open keeps that marked stage beside the absent log, the entry over which an open of the log
/// is refused, and removes it beside the other log's file, which loads.
#[test]
fn a_converting_reload_displaced_behind_a_failed_cleanup_names_it_and_the_opener_keeps_the_marked_stage()
 {
    use std::io::ErrorKind::NotFound;
    use std::os::fd::AsFd;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    use crate::bind::{CLEANUP_LOOK_ERRNO, CLEANUP_UNLINK_ERRNO, Unconfirmed};

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-uncleared", 0o700);
    let [path, aside, other, staged] =
        ["mark", "aside", "other", "mark.tmp"].map(|name| directory.join(name));
    let mut theirs = Watermark::default();
    let page = Key::Page(shard(9), 0);
    assert_eq!(
        theirs.observe(page, (Version::new(5).unwrap(), (7, 0))),
        Ok(true)
    );
    // Each case: the rename another writer makes at the record's create, and the call of the cleanup that fails.
    for (case, seam) in [
        ("renamed aside", "look"),
        ("renamed aside", "unlink"),
        ("replaced", "look"),
        ("replaced", "unlink"),
    ] {
        put(&path, V2);
        let (from, to) = match case {
            "renamed aside" => (path.clone(), aside.clone()),
            _ => {
                FileLog::new(other.clone())
                    .unwrap()
                    .record(&theirs)
                    .unwrap();
                (other.clone(), path.clone())
            }
        };
        let stood = (case == "replaced").then(|| inode(&other));
        let mut done = false;
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Create && !done {
                    std::fs::rename(&from, &to).unwrap();
                    done = true;
                }
            }),
        }));
        let errno = match seam {
            "look" => libc::EACCES,
            _ => libc::EROFS,
        };
        match seam {
            "look" => CLEANUP_LOOK_ERRNO.set(Some(errno)),
            _ => CLEANUP_UNLINK_ERRNO.set(Some(errno)),
        }
        let refused = FileLog::new(path.clone()).unwrap().reload();
        SCRIPT.set(None);
        let unreached = (CLEANUP_LOOK_ERRNO.take(), CLEANUP_UNLINK_ERRNO.take());
        assert_eq!(
            unreached,
            (None, None),
            "{case}, {seam}: the cleanup reached the call"
        );
        let refused = refused
            .map(drop)
            .map_err(|error| (error.kind(), Unconfirmed::of(&error)));
        let failed = std::io::Error::from_raw_os_error(errno).kind();
        let uncleared = Some(Unconfirmed::DisplacedUncleared(failed));
        assert_eq!(refused, Err((NotFound, uncleared)), "{case}, {seam}");
        let named = std::fs::read(&path).ok();
        match case {
            "renamed aside" => {
                let read = std::fs::read(&aside).unwrap() == V2;
                assert_eq!((named, read), (None, true), "{case}, {seam}: the path");
            }
            _ => {
                let bytes = named == theirs.encode().ok();
                let same = Some(inode(&path)) == stood;
                assert_eq!((bytes, same), (true, true), "{case}, {seam}: the path");
            }
        }
        assert!(
            std::fs::read(&staged).unwrap() == converted(),
            "{case}, {seam}: the staged file"
        );
        let held = std::fs::File::open(&directory).unwrap();
        let next = FileLog::new(path.clone()).unwrap();
        let kept: Vec<String> = next
            .swept(held.as_fd())
            .iter()
            .map(ToString::to_string)
            .collect();
        match case {
            "renamed aside" => {
                assert!(
                    matches!(&kept[..], [line] if line.starts_with("kept the staging entry \"mark.tmp\": ")
                        && line.contains("does not load")),
                    "{case}, {seam}: {kept:?}"
                );
                assert!(
                    std::fs::read(&staged).unwrap() == converted(),
                    "{case}, {seam}: the kept stage"
                );
            }
            _ => {
                assert_eq!(kept, Vec::<String>::new(), "{case}, {seam}: the sweep");
                assert!(!staged.exists(), "{case}, {seam}: the swept stage");
            }
        }
        for name in [&path, &aside, &other, &staged] {
            std::fs::remove_file(name).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// The largest format 2 file that loads, 64 MiB, holds the most slots a file of either format holds. Its reload
/// keeps every mark in a format 3 file of that slot count, 128 MiB, the largest file that loads, and frees the
/// source's bytes ahead of the record's encoding. The table here is filled past half, with 524,288 marks, the
/// fewest whose record, at two slots a mark, passes the most slots: a conversion that laid the marks out as a
/// record does would refuse this file. A record of those marks is refused before it writes and leaves the file.
/// The next reload reads the 128 MiB file whole and writes it back in place. The encoding of those marks, and of
/// as many marks as a file has slots, holds a table of the most slots and decodes to them; one mark more is
/// refused with `Length`.
#[test]
fn the_reload_of_the_largest_format_2_file_that_loads_keeps_every_mark_in_a_table_of_its_slots() {
    const MARKS: u32 = 524_288;
    let scratch = Removed(crate::scratch::own_dir(
        &std::env::temp_dir(),
        "watermark-largest",
        0o700,
    ));
    let path = scratch.0.join("mark");
    let entries = (1..=MARKS).map(|n| {
        let (entry, mark, _) = numbered(n);
        entry_of(entry, &mark)
    });
    let source = format2(entries, MOST);
    let source_bytes = source.len();
    assert_eq!((source.len(), LOAD_LIMIT), (64 << 20, 128 << 20));
    put(&path, &source);
    drop(source);
    let mut expected = Watermark::default();
    let marks = (1..=MARKS)
        .map(numbered)
        .map(|(entry, mark, _)| (entry, mark));
    expected.marks.extend(marks);

    let mut log = FileLog::new(path.clone()).unwrap();
    // A load reads the 64 MiB file whole. The bytes this thread holds at their most during it are the file, the
    // marks and the decoder's slot map.
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    let loaded = log.load().map_err(|error| error.kind());
    let load_most = crate::instrument::peak_bytes().wrapping_sub(live);
    // A failed comparison prints the result's kind alone, not half a million marks.
    assert!(loaded.as_ref() == Ok(&expected), "{:?}", loaded.err());
    drop(loaded);
    assert!(
        load_most > source_bytes,
        "a load holds the file: {load_most}"
    );

    // The reload decodes the same file and then lays out the 128 MiB it records. It holds the source's bytes no
    // longer than the decode, so its most stands one source's length above the load's, the encoding in the
    // source's place, and not two.
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    let reloaded = log.reload().map_err(|error| error.kind());
    let reload_most = crate::instrument::peak_bytes().wrapping_sub(live);
    assert!(reloaded.as_ref() == Ok(&expected), "{:?}", reloaded.err());
    assert!(
        reload_most < load_most + source_bytes + (16 << 20),
        "a load held {load_most} bytes at its most and the reload {reload_most}"
    );
    let converted = std::fs::read(&path).unwrap();
    assert_eq!(converted.len(), 128 << 20, "the source's slot count");
    assert_eq!(converted[..WIDE], header(3, MOST)[..]);
    assert!(Watermark::decode(&converted).as_ref() == Ok(&expected));
    drop(converted);
    // The converted file is the largest that loads: a load reads it whole, and the next reload writes it back in
    // place.
    assert!(log.load().ok().as_ref() == Some(&expected));
    let standing = || (inode(&path), std::fs::metadata(&path).unwrap().len());
    let stood = standing();
    let again = FileLog::new(path.clone()).unwrap().reload();
    assert!(again.ok().as_ref() == Some(&expected));
    assert_eq!(standing(), stood, "written back in place");

    // A refused record writes nothing, and a record that ran would put a new file at the path.
    let recorded = log.record(&expected).map_err(|error| error.kind());
    assert_eq!(recorded, Err(std::io::ErrorKind::InvalidInput));
    assert_eq!((standing(), stood.1), (stood, 128 << 20), "the file stands");
    drop(scratch);

    // The marks a file holds decode from their encoding, which holds its table to the most slots: the marks of
    // the table filled past half, and then those of a table with no free slot. One mark more has no encoding.
    for full in [false, true] {
        if full {
            let rest = (MARKS + 1..=MOST as u32).map(numbered);
            let rest = rest.map(|(entry, mark, _)| (entry, mark));
            expected.marks.extend(rest);
        }
        let encoded = expected.encode().unwrap();
        assert_eq!(encoded.len(), 128 << 20, "a table of the most slots");
        assert!(Watermark::decode(&encoded).as_ref() == Ok(&expected));
    }
    let (entry, over, _) = numbered(MOST as u32 + 1);
    expected.marks.insert(entry, over);
    assert!(expected.encode() == Err(CodecError::Length));
}

/// A converted table holds the source's slot count and no more: over a format 2 file filled to its last slot the
/// reload keeps the sixty-four slots, the fewest a file holds, so a raise of a new mark finds no free slot and
/// replaces the file whole.
#[test]
fn a_new_mark_behind_the_reload_of_a_full_format_2_table_replaces_the_file_whole() {
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-full", 0o700);
    let path = directory.join("mark");
    let marks: Vec<_> = (1..=64).map(numbered).collect();
    put(&path, &encoded2(&marks, 64));
    let kind = |error: std::io::Error| error.kind();
    let mut log = FileLog::new(path.clone()).unwrap();
    let mut raised = unobserved(&marks);
    assert_eq!(log.reload().map_err(kind).as_ref(), Ok(&raised));
    let converted = (inode(&path), std::fs::read(&path).unwrap().len());
    assert_eq!(converted.1, WIDE * 65, "the source's sixty-four slots");
    let key = Key::Shard(shard(65));
    let first = (Version::new(1).unwrap(), (1, 1));
    assert_eq!(raised.observe(key, first), Ok(true));
    assert_eq!(log.raise(&raised, &[key]).map_err(kind), Ok(()));
    let replaced = (
        inode(&path) != converted.0,
        std::fs::read(&path).unwrap().len(),
    );
    assert_eq!(
        replaced,
        (true, WIDE * 131),
        "a whole record of sixty-five marks"
    );
    assert_eq!(log.load().map_err(kind).as_ref(), Ok(&raised));
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A table of one slot more than the most is refused in either format. The decoder refuses it with `Length`
/// ahead of its first slot, where a table of the most slots is read to that slot's digest. The log's load and
/// reload refuse a format 2 file of that many sealed free slots, which the count alone refuses, where the file of
/// the most slots loads no mark; and they refuse a format 3 file of that table, which is also longer than any
/// file the log reads, by its size and ahead of its read.
#[test]
fn a_table_of_one_slot_past_the_most_is_refused_in_either_format() {
    for (version, width) in [(2, SLOT), (3, WIDE)] {
        let over = [(MOST, CodecError::Checksum), (MOST + 1, CodecError::Length)];
        for (slots, refusal) in over {
            let mut file = header(version, slots);
            file.resize(width * (1 + slots), 0);
            let decoded = Watermark::decode(&file);
            assert_eq!(decoded, Err(refusal), "format {version}, {slots} slots");
        }
    }
    let scratch = Removed(crate::scratch::own_dir(
        &std::env::temp_dir(),
        "watermark-over",
        0o700,
    ));
    let path = scratch.0.join("mark");
    let invalid = Err(std::io::ErrorKind::InvalidData);
    let free: Vec<u8> = (0..=MOST)
        .flat_map(|index| narrow(index, &[FREE]))
        .collect();
    for (what, slots, expected) in [
        ("the most", MOST, Ok(true)),
        ("one more", MOST + 1, invalid),
    ] {
        // The header and the sealed free slots go to the file from the one buffer of them.
        put(&path, &header(2, slots));
        let mut file = std::fs::File::options().append(true).open(&path).unwrap();
        file.write_all(&free[..SLOT * slots]).unwrap();
        drop(file);
        let mut log = FileLog::new(path.clone()).unwrap();
        let empty = |mark: Watermark| mark == Watermark::default();
        let read = |error: std::io::Error| error.kind();
        let before = crate::instrument::allocated_bytes();
        let loaded = [log.load(), log.reload()].map(|mark| mark.map(empty).map_err(read));
        let taken = crate::instrument::allocated_bytes().wrapping_sub(before);
        assert_eq!(loaded, [expected, expected], "format 2, {what} slots");
        // Each call reads the file whole: its count of slots refuses the longer one, behind the read.
        let whole = 2 * SLOT * (1 + slots);
        assert!(taken >= whole, "format 2, {what} slots: {taken} bytes");
        std::fs::remove_file(&path).unwrap();
    }
    drop(free);
    put(&path, &header(3, MOST + 1));
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_len((WIDE * (2 + MOST)) as u64).unwrap();
    let mut log = FileLog::new(path.clone()).unwrap();
    // The file's size refuses it ahead of the read: neither call takes a buffer of the file's length, where each
    // call over the files above took one.
    let before = crate::instrument::allocated_bytes();
    let sized = [log.load(), log.reload()].map(|mark| mark.map(|_| true).map_err(|e| e.kind()));
    let taken = crate::instrument::allocated_bytes().wrapping_sub(before);
    assert_eq!(sized, [invalid, invalid], "format 3");
    assert!(taken < 1 << 20, "format 3: {taken} bytes");
}

/// A crash inside the reload's record leaves one whole file under the path: before the writer's rename the
/// format 2 file the reload read, with the staged format 3 file beside it, and behind the rename the format 3
/// file. Each loads the marks, and behind the sweep of an open a reload over each leaves the format 3 file and no
/// staged sibling. Beside a staged file that is empty or another log's, the sweep of an open takes the staged
/// file away and the reload then leaves the format 3 file and no staged sibling. Beside a staged file that does
/// not decode, the sweep keeps it, the reload is refused `AlreadyExists` with both files as they stand, and the
/// format 2 file still loads the marks. Both openers of a log, the soak store's and the reconciler's state
/// directory's, sweep ahead of any reload and refuse the open on an entry the sweep keeps, so neither reaches
/// that refused reload. A record that fails at a step ahead of its rename returns that step's error with the
/// format 2 file in place; one whose directory sync fails behind the rename returns the unconfirmed sync with
/// the format 3 file in place, and the next reload returns the marks. No failed step puts an empty log in the
/// file's place: behind each the path names one of the two files, whole, with every mark.
///
/// The images are what a running process reads under the two names at the record's rename and at its directory
/// open, and each failure is an error given to a step ahead of its call: the case kills no process, cuts no
/// power and replays no block. Until the directory sync returns, a power loss can still leave the first image,
/// the format 2 file with a staged sibling, which the case loads as well; and both images hold the marks the
/// reload read only where the format 2 file was durable ahead of the reload.
#[test]
fn a_crash_or_a_failure_inside_the_reload_s_record_leaves_a_whole_file_that_loads_the_marks() {
    use std::cell::RefCell;
    use std::os::fd::AsFd;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-crash", 0o700);
    let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
    let expected = unobserved(&committed());
    let kind = |error: std::io::Error| error.kind();
    put(&path, V2);
    let images = Rc::new(RefCell::new(Vec::new()));
    let (seen, named, sibling) = (Rc::clone(&images), path.clone(), staged.clone());
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if matches!(step, RecordStep::Rename | RecordStep::DirectoryOpen) {
                let image = (std::fs::read(&named).ok(), std::fs::read(&sibling).ok());
                seen.borrow_mut().push((step, image));
            }
        }),
    }));
    let reloaded = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
    SCRIPT.set(None);
    assert_eq!(reloaded.as_ref(), Ok(&expected), "the reload");
    let before = (
        RecordStep::Rename,
        (Some(V2.to_vec()), Some(converted().to_vec())),
    );
    let behind = (
        RecordStep::DirectoryOpen,
        (Some(converted().to_vec()), None),
    );
    assert_eq!(
        *images.borrow(),
        [before, behind],
        "the path's file and its sibling"
    );

    // The images a stop inside the record leaves under the two names, and beside the whole staged file three
    // staged files that no stop of this writer leaves, since it writes and syncs an unnamed file and links its
    // staging name to it only then: one cut inside its first slot and one still empty, as a stop inside the
    // write leaves them in a build whose record writer creates its staging file by name, and a whole file of
    // other marks, which no load may take for the log's. Each with whether the sweep of an open takes the
    // staged file away: it keeps a file that is not empty and does not decode.
    let foreign = Watermark::default().encode().unwrap();
    let held = std::fs::File::open(&directory).unwrap();
    for (what, file, sibling, removed) in [
        ("before", V2, Some(converted()), true),
        ("a cut sibling", V2, Some(&converted()[..WIDE + 1]), false),
        ("an empty sibling", V2, Some(&converted()[..0]), true),
        ("another log's sibling", V2, Some(&foreign[..]), true),
        ("behind", converted(), None, true),
    ] {
        std::fs::remove_file(&path).unwrap();
        put(&path, file);
        if let Some(sibling) = sibling {
            put(&staged, sibling);
        }
        let mut log = FileLog::new(path.clone()).unwrap();
        assert_eq!(
            log.load().map_err(kind).as_ref(),
            Ok(&expected),
            "{what}: a load"
        );
        // A load reads the path's file alone and changes neither file.
        let stands = || {
            (
                std::fs::read(&path).unwrap() == file,
                std::fs::read(&staged).ok().as_deref() == sibling,
            )
        };
        assert_eq!(stands(), (true, true), "{what}: the files behind a load");
        // The sweep of an open runs ahead of the reload.
        let kept = log.swept(held.as_fd()).len();
        if removed {
            assert_eq!(kept, 0, "{what}: the entries the sweep kept");
            assert_eq!(log.reload().map_err(kind).as_ref(), Ok(&expected), "{what}");
            let left = (
                std::fs::read(&path).unwrap() == converted(),
                staged.exists(),
            );
            assert_eq!(left, (true, false), "{what}: the file behind the reload");
            continue;
        }
        // The sweep keeps the staged file byte for byte, and the reload's record takes away no entry at the
        // staging name that it did not write: it is refused, both files stand, and the format 2 file still
        // loads the marks.
        assert_eq!(kept, 1, "{what}: the entries the sweep kept");
        assert_eq!(stands(), (true, true), "{what}: the files behind the sweep");
        let taken = Err(std::io::ErrorKind::AlreadyExists);
        assert_eq!(log.reload().map_err(kind), taken, "{what}: the reload");
        assert_eq!(
            stands(),
            (true, true),
            "{what}: the files behind the reload"
        );
        assert_eq!(
            log.load().map_err(kind).as_ref(),
            Ok(&expected),
            "{what}: a load behind the refused reload"
        );
        std::fs::remove_file(&staged).unwrap();
    }

    // Each step with whether the record's rename ran ahead of it.
    let steps = [
        (RecordStep::Create, false),
        (RecordStep::Write, false),
        (RecordStep::FileSync, false),
        (RecordStep::Link, false),
        (RecordStep::Rename, false),
        (RecordStep::DirectoryOpen, true),
        (RecordStep::DirectorySync, true),
    ];
    for (step, renamed) in steps {
        std::fs::remove_file(&path).unwrap();
        put(&path, V2);
        SCRIPT.set(Some(Script {
            outcomes: vec![(step, Scripted::Errno(libc::EIO))],
            reached: Vec::new(),
            observe: Box::new(|_| ()),
        }));
        let failed = FileLog::new(path.clone()).unwrap().reload();
        SCRIPT.set(None);
        // A step ahead of the rename fails with its own error, and the directory's with the unconfirmed sync.
        let failed = failed.map_err(|error| {
            let unsynced = crate::bind::Unsynced::of(&error);
            (unsynced, error.raw_os_error())
        });
        let error = (renamed, (!renamed).then_some(libc::EIO));
        assert_eq!(failed, Err(error), "{step:?}");
        let file = if renamed { converted() } else { V2 };
        let left = (std::fs::read(&path).unwrap() == file, staged.exists());
        assert_eq!(left, (true, false), "{step:?}: one whole file stands");
        let next = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
        assert_eq!(next.as_ref(), Ok(&expected), "{step:?}: the next reload");
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A refusal of the reload's record over its own staging entry is told from a refusal of the log. With the
/// staging entry replaced or removed behind the writer's link of its file at the staging name, ahead of the
/// writer's look at that name, the record makes no rename: the reload returns an error of kind `Other` that
/// keeps the writer's cause, or, where the writer attached none, the operating system's error of the refused
/// call as its cause; the format 2 file stands, and behind the opener's sweep of the staging name the next
/// reload returns the marks. A file that takes the staging name between the writer's look at it and the rename
/// is installed by the rename; the writer's look behind the rename finds it, and the reload returns `NotFound`,
/// as it does where its own look at the path finds another file.
#[test]
fn a_refusal_of_the_reload_s_record_over_its_staging_entry_is_told_from_a_refusal_of_the_log() {
    use std::io::ErrorKind::{NotFound, Other};
    use std::os::fd::AsFd;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    use crate::bind::{LINKED, Unconfirmed};

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-staging", 0o700);
    let [path, staged, other] = ["mark", "mark.tmp", "other"].map(|name| directory.join(name));
    let expected = unobserved(&committed());
    let mut theirs = Watermark::default();
    let page = Key::Page(shard(9), 0);
    assert_eq!(
        theirs.observe(page, (Version::new(5).unwrap(), (7, 0))),
        Ok(true)
    );
    let theirs = theirs.encode().unwrap();
    // Each case: where the staging entry changes, behind the writer's link of it (`None`) or at a step of the
    // record; the reload's error with the writer's cause and the errno of an operating system's error that
    // stands as its cause; and the file the path names behind the reload.
    let cases = [
        (
            "replaced",
            None,
            (Other, Some(Unconfirmed::Staging), None),
            V2,
        ),
        ("removed", None, (Other, None, Some(libc::ENOENT)), V2),
        (
            "swapped",
            Some(RecordStep::Rename),
            (NotFound, Some(Unconfirmed::Installed), None),
            &theirs[..],
        ),
    ];
    for (case, at, error, named) in cases {
        put(&path, V2);
        put(&other, &theirs);
        let (sibling, foreign) = (staged.clone(), other.clone());
        let change = move || match case {
            "removed" => std::fs::remove_file(&sibling).unwrap(),
            _ => std::fs::rename(&foreign, &sibling).unwrap(),
        };
        match at {
            None => LINKED.set(Some(Box::new(change))),
            Some(at) => {
                let mut change = Some(change);
                SCRIPT.set(Some(Script {
                    outcomes: Vec::new(),
                    reached: Vec::new(),
                    observe: Box::new(move |step| {
                        if step == at
                            && let Some(change) = change.take()
                        {
                            change();
                        }
                    }),
                }));
            }
        }
        let failed = FileLog::new(path.clone()).unwrap().reload();
        SCRIPT.set(None);
        assert!(
            LINKED.take().is_none(),
            "{case}: the record linked its file"
        );
        let failed = failed.map(|_| ()).map_err(|error| {
            let cause = error.get_ref();
            let system = cause.and_then(|cause| cause.downcast_ref::<std::io::Error>());
            let errno = system.and_then(std::io::Error::raw_os_error);
            (error.kind(), Unconfirmed::of(&error), errno)
        });
        assert_eq!(failed, Err(error), "{case}");
        assert!(std::fs::read(&path).unwrap() == named, "{case}: the path");
        // The writer unlinks a staging entry that is its own file alone.
        let left = std::fs::read(&staged).ok();
        let foreign = (case == "replaced").then_some(&theirs);
        assert!(left.as_ref() == foreign, "{case}: the staging name");
        if named == V2 {
            // The writer leaves an entry at the staging name that is not its file; the opener's sweep takes it
            // away ahead of the reload, as at each open of the log.
            let held = std::fs::File::open(&directory).unwrap();
            let mut next = FileLog::new(path.clone()).unwrap();
            let kept = next.swept(held.as_fd()).len();
            assert_eq!(kept, 0, "{case}: the entries the sweep kept");
            let next = next.reload();
            let next = next.map_err(|error| error.kind());
            assert_eq!(next.as_ref(), Ok(&expected), "{case}: the next reload");
            let converted = (
                std::fs::read(&path).unwrap() == converted(),
                staged.exists(),
            );
            assert_eq!(converted, (true, false), "{case}: the converted file");
        }
        for name in [&path, &other] {
            std::fs::remove_file(name).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A log file is private where its mode is 0600 and its owner is the user the log runs as: the file the user's
/// own log admits is refused for another user, at the same mode.
#[test]
fn a_log_file_of_another_user_is_not_private() {
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-owner", 0o700);
    let path = directory.join("mark");
    put(&path, V3);
    let meta = std::fs::metadata(&path).unwrap();
    assert_eq!(meta.mode() & 0o7777, 0o600, "the file's mode");
    assert!(super::private(&meta, meta.uid()), "its owner's log");
    let other = meta.uid().wrapping_add(1);
    assert!(!super::private(&meta, other), "another user's log");
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A load and a reload look up the user the log runs as ahead of the log's open. A lookup that fails with `ENOENT`
/// over an intact format 3 file returns as kind `Other` with the lookup's error as its cause; the file keeps its
/// bytes and its inode, and loads its marks once the lookup passes. A load of a path that names no file returns
/// `NotFound`, the kind that states a lost log.
#[test]
fn a_failed_lookup_of_the_log_s_user_is_told_from_a_lost_log_and_leaves_the_file() {
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-lookup", 0o700);
    let path = directory.join("mark");
    let expected = watermark(&committed());
    put(&path, V3);
    let file = inode(&path);
    let outcomes = ["load", "reload"].map(|call| {
        let mut log = FileLog::new(path.clone()).unwrap();
        super::OWNER_ERRNO.set(Some(libc::ENOENT));
        let failed = match call {
            "load" => log.load(),
            _ => log.reload(),
        };
        assert_eq!(super::OWNER_ERRNO.take(), None, "{call}: the lookup ran");
        let failed = failed.map(|_| ()).map_err(|error| {
            let cause = error.get_ref();
            let system = cause.and_then(|cause| cause.downcast_ref::<std::io::Error>());
            let errno = system.and_then(std::io::Error::raw_os_error);
            (error.kind(), errno)
        });
        let stands = std::fs::read(&path).unwrap() == V3 && inode(&path) == file;
        let loaded = log.load().map_err(|error| error.kind());
        (call, failed, stands, loaded.as_ref() == Ok(&expected))
    });
    // Each call: its error's kind with the errno of its cause, whether the file keeps its bytes and its inode, and
    // whether the next load returns the marks.
    let lookup = Err((std::io::ErrorKind::Other, Some(libc::ENOENT)));
    let held = [("load", lookup, true, true), ("reload", lookup, true, true)];
    assert_eq!(outcomes, held);
    std::fs::remove_file(&path).unwrap();
    let lost = FileLog::new(path).unwrap().load();
    let lost = lost.map_err(|error| error.kind());
    assert_eq!(lost, Err(std::io::ErrorKind::NotFound), "a lost log");
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A whole record replaces whatever file its path names at its rename: the look at the record's name that a
/// converting reload asks of the writer is that reload's alone. A record over a path that another writer's file
/// took while the record staged its own, and one over a path renamed aside in the same window, return `Ok` and
/// leave the recorded marks at the path, where the reload of a format 2 file refuses both.
#[test]
fn a_record_replaces_whatever_file_its_path_names_at_its_rename() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-record", 0o700);
    let [path, aside, other] = ["mark", "aside", "other"].map(|name| directory.join(name));
    let marks = unobserved(&committed());
    for case in ["replaced", "aside"] {
        let mut log = FileLog::new(path.clone()).unwrap();
        log.record(&Watermark::default()).unwrap();
        put(&other, b"another writer's file");
        let (from, to) = match case {
            "replaced" => (other.clone(), path.clone()),
            _ => (path.clone(), aside.clone()),
        };
        let mut done = false;
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Create && !done {
                    std::fs::rename(&from, &to).unwrap();
                    done = true;
                }
            }),
        }));
        let recorded = log.record(&marks).map_err(|error| error.kind());
        SCRIPT.set(None);
        assert_eq!(recorded, Ok(()), "{case}");
        assert!(
            std::fs::read(&path).unwrap() == converted(),
            "{case}: the path"
        );
        for name in [&path, &aside, &other] {
            std::fs::remove_file(name).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// The record of a converting reload renames, in the directory the writer opens, only where the record's name
/// there links the file the reload read. With the log's directory replaced behind the reload's read by one that
/// holds another log's file under the name, or none, the record is refused `NotFound`: the other directory keeps
/// its file, bytes and inode, and gains no entry, and the file read stands where its directory went. With the
/// directory as it stood the same record converts the file. The case drives the reload's record, `written` with
/// the file read, since the reload has no seam between its look at the path and the writer's open of the
/// directory.
#[test]
fn a_converting_reload_s_record_is_refused_in_a_directory_whose_entry_is_not_the_file_read() {
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-parent", 0o700);
    let [held, moved, theirs] = ["log", "moved", "theirs"].map(|name| root.join(name));
    let path = held.join("mark");
    let other = Watermark::default().encode().unwrap();
    // Each case: whether the directory is replaced, and whether the one put in its place holds a file under the
    // record's name.
    for (case, replaced, named) in [
        ("another file", true, true),
        ("no file", true, false),
        ("the directory as it stood", false, false),
    ] {
        for directory in [&held, &theirs] {
            std::fs::create_dir(directory).unwrap();
        }
        put(&path, V2);
        if named {
            put(&theirs.join("mark"), &other);
        }
        // What the reload holds behind its checks: the file it read, open for writing, its marks and slot count.
        let read = std::fs::File::options()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let (marks, _, slots, _) = Watermark::decode_slots(V2).unwrap();
        if replaced {
            std::fs::rename(&held, &moved).unwrap();
            std::fs::rename(&theirs, &held).unwrap();
        }
        let stood = named.then(|| inode(&path));
        let recorded = super::written(&path, &marks, slots, Some(&read))
            .map(drop)
            .map_err(super::unconverted)
            .map_err(|error| error.kind());
        let entries = std::fs::read_dir(&held).unwrap();
        let mut entries: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
        entries.sort();
        match replaced {
            true => {
                assert_eq!(recorded, Err(std::io::ErrorKind::NotFound), "{case}");
                let kept = named.then(|| std::ffi::OsString::from("mark"));
                assert_eq!(entries, Vec::from_iter(kept), "{case}: the directory");
                if named {
                    let file = (std::fs::read(&path).unwrap() == other, Some(inode(&path)));
                    assert_eq!(file, (true, stood), "{case}: the other log's file");
                }
                let source = std::fs::read(moved.join("mark")).unwrap() == V2;
                let staged = moved.join("mark.tmp").exists();
                assert_eq!((source, staged), (true, false), "{case}: the file read");
            }
            false => {
                assert_eq!(recorded, Ok(()), "{case}");
                assert_eq!(entries, [std::ffi::OsString::from("mark")], "{case}");
                let wrote = std::fs::read(&path).unwrap();
                assert!(wrote == converted(), "{case}: the path");
                assert_eq!(Watermark::decode(&wrote), Ok(marks), "{case}");
            }
        }
        for directory in [&held, &moved, &theirs] {
            std::fs::remove_dir_all(directory).ok();
        }
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// Each refusal the reload makes of a format 3 file it makes of a format 2 file, ahead of its record: the file's
/// mode and kind, a link at the path, its size, its decode, a second name, and a path that names the file no
/// longer behind the read. Each leaves the file's bytes under the name that holds them and stages nothing. A path
/// that stops naming the file the reload read while the record stages its file refuses the reload `NotFound`
/// ahead of the record's rename: a file renamed aside stays under its new name with nothing put at the path, and
/// a file another writer renamed over the path stays in place. That holds where the path changes ahead of the
/// staged file's create and where it changes behind the staged file's write, at its sync: the writer looks at
/// the name behind that sync. A file renamed over the path behind the writer's look at the name it renamed onto
/// refuses the reload `NotFound` as well, since a later load of the path reads that file. The control reloads
/// and leaves the format 3 file.
///
/// One row holds the conversion's stated limit. The writer's look at the record's name and its rename are two
/// calls: another log's file renamed over the path between them is replaced by the rename, the reload returns
/// `Ok` with the marks it read, the format 3 file stands at the path and the other file is gone. A writer that
/// exchanges the staging name with the record's name and looks at the displaced entry refuses there and keeps
/// the other file; this writer renames.
#[test]
fn each_refusal_of_the_reload_stands_ahead_of_the_record_of_a_format_2_file() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::FileTypeExt;

    use super::{DECODED, Linked};
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    use std::io::ErrorKind::{InvalidData, NotFound};

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-refused", 0o700);
    let [path, aside, other, staged] =
        ["mark", "aside", "other", "mark.tmp"].map(|name| directory.join(name));
    let expected = unobserved(&committed());
    let mut theirs = Watermark::default();
    let page = Key::Page(shard(9), 0);
    assert_eq!(
        theirs.observe(page, (Version::new(5).unwrap(), (7, 0))),
        Ok(true)
    );
    let mut torn = V2.to_vec();
    torn[SLOT + ENTRY - 1] ^= 1;
    // Each case with the bytes it writes at the path.
    let cases = [
        ("mode", V2),
        ("fifo", V2),
        ("link", V2),
        ("size", V2),
        ("decode", &torn[..]),
        ("second name", V2),
        ("renamed aside", V2),
        ("aside ahead", V2),
        ("replaced ahead", V2),
        ("aside at the sync", V2),
        ("replaced at the sync", V2),
        ("replaced at the rename", V2),
        ("renamed over", V2),
        ("control", V2),
    ];
    let mut seen = Vec::new();
    for (case, wrote) in cases {
        put(&path, wrote);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        match case {
            "mode" => file
                .set_permissions(PermissionsExt::from_mode(0o640))
                .unwrap(),
            "fifo" => {
                std::fs::rename(&path, &aside).unwrap();
                let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
                // SAFETY: `name` is a NUL-terminated path; the call keeps no pointer.
                assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            }
            "link" => {
                std::fs::rename(&path, &aside).unwrap();
                std::os::unix::fs::symlink(&aside, &path).unwrap();
            }
            "size" => file.set_len(LOAD_LIMIT + 1).unwrap(),
            "second name" => std::fs::hard_link(&path, &aside).unwrap(),
            "renamed aside" => {
                let (from, to) = (path.clone(), aside.clone());
                DECODED.set(Some(Box::new(move || std::fs::rename(&from, &to).unwrap())));
            }
            "aside ahead"
            | "replaced ahead"
            | "aside at the sync"
            | "replaced at the sync"
            | "replaced at the rename"
            | "renamed over" => {
                // The rename each case makes and the record's step it makes it at. The record's create stands
                // ahead of its look at the name it renames onto, and so does its file sync, behind the staged
                // file's write; its rename step stands between that look and the rename itself, and its
                // directory open behind its look at the name it renamed onto.
                let (from, to, at) = match case {
                    "aside ahead" => (&path, &aside, RecordStep::Create),
                    "replaced ahead" => (&other, &path, RecordStep::Create),
                    "aside at the sync" => (&path, &aside, RecordStep::FileSync),
                    "replaced at the sync" => (&other, &path, RecordStep::FileSync),
                    "replaced at the rename" => (&other, &path, RecordStep::Rename),
                    _ => (&other, &path, RecordStep::DirectoryOpen),
                };
                if from == &other {
                    FileLog::new(other.clone())
                        .unwrap()
                        .record(&theirs)
                        .unwrap();
                }
                let (from, to, mut done) = (from.clone(), to.clone(), false);
                SCRIPT.set(Some(Script {
                    outcomes: Vec::new(),
                    reached: Vec::new(),
                    observe: Box::new(move |step| {
                        if step == at && !done {
                            std::fs::rename(&from, &to).unwrap();
                            done = true;
                        }
                    }),
                }));
            }
            _ => {}
        }
        let reloaded = FileLog::new(path.clone()).unwrap().reload();
        SCRIPT.set(None);
        assert!(
            DECODED.take().is_none(),
            "{case}: the reload decoded the file"
        );
        assert!(!other.exists(), "{case}: the other writer's rename ran");
        // An open that refuses a link at the path has `ELOOP` and no stable kind.
        let reloaded = reloaded.map(|mark| mark == expected).map_err(|error| {
            let link = error.raw_os_error() == Some(libc::ELOOP);
            ((!link).then_some(error.kind()), Linked::of(&error))
        });
        // The file the case wrote, byte for byte: for the size case its bytes and then zeros to one byte past
        // the longest file the log reads.
        let as_written = |bytes: &[u8]| match case {
            "size" => {
                let rest = bytes.strip_prefix(wrote);
                let zeros = rest.is_some_and(|rest| rest.iter().all(|&byte| byte == 0));
                zeros && bytes.len() as u64 == LOAD_LIMIT + 1
            }
            _ => bytes == wrote,
        };
        // The name that holds the file the case wrote.
        let held = if aside.exists() { &aside } else { &path };
        let bytes = std::fs::read(held).unwrap();
        let kept = as_written(&bytes);
        let named = match std::fs::symlink_metadata(&path) {
            Err(_) => "nothing",
            Ok(meta) if meta.file_type().is_fifo() => "a fifo",
            Ok(meta) if meta.file_type().is_symlink() => "a link",
            Ok(_) => {
                let named = match held == &path {
                    true => bytes,
                    false => std::fs::read(&path).unwrap(),
                };
                match named {
                    bytes if bytes == converted() => "format 3",
                    bytes if Ok(&bytes) == theirs.encode().as_ref() => "theirs",
                    bytes if as_written(&bytes) => "as written",
                    _ => "other bytes",
                }
            }
        };
        seen.push((case, reloaded, kept, staged.exists(), named));
        for name in [&path, &aside, &other] {
            std::fs::remove_file(name).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
    let refused = |kind| Err((Some(kind), false));
    let linked = Err((Some(InvalidData), true));
    assert_eq!(
        seen,
        [
            ("mode", refused(InvalidData), true, false, "as written"),
            ("fifo", refused(InvalidData), true, false, "a fifo"),
            ("link", Err((None, false)), true, false, "a link"),
            ("size", refused(InvalidData), true, false, "as written"),
            ("decode", refused(InvalidData), true, false, "as written"),
            ("second name", linked, true, false, "as written"),
            ("renamed aside", refused(NotFound), true, false, "nothing"),
            ("aside ahead", refused(NotFound), true, false, "nothing"),
            ("replaced ahead", refused(NotFound), false, false, "theirs"),
            (
                "aside at the sync",
                refused(NotFound),
                true,
                false,
                "nothing"
            ),
            (
                "replaced at the sync",
                refused(NotFound),
                false,
                false,
                "theirs"
            ),
            ("replaced at the rename", Ok(true), false, false, "format 3"),
            ("renamed over", refused(NotFound), false, false, "theirs"),
            ("control", Ok(true), false, false, "format 3"),
        ],
        "each case: the reload, with its error's kind, none for a link at the path, and whether it names a \
         second hard link; whether the file the case wrote keeps its bytes; whether a staged sibling stands; \
         and what the path names behind the reload"
    );
}
