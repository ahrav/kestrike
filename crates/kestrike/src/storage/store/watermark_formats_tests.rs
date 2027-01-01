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

use super::{
    ATTEMPTS_MAX, ENTRY, Entry, FORMAT, FREE, FileLog, LOAD_LIMIT, MIN_SLOTS, Mark, Presence, Seen,
    Watermark, sealed, slot,
};
use crate::bind::fixture::temp_base;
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

/// The format 2 file of `watermark`'s marks.
pub(in crate::storage::store) fn in_format_2(watermark: &Watermark) -> Vec<u8> {
    let entries = (watermark.marks.iter()).map(|(entry, mark)| entry_of(*entry, mark));
    format2(entries, MIN_SLOTS)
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

/// The decode returns each mark's slot index for a file of the format this build writes in place, which a reload
/// keeps for in-place raises, and no index for a file of the other format it reads, which a reload replaces
/// whole. The two committed files hold the same marks. The committed file of the written format is this
/// build's encoding of them, as the case on that file holds, and an encoding lays its marks in key order from
/// the first slot, so each key's index there is its place in key order.
#[test]
fn the_decode_keeps_slot_indices_for_a_file_of_the_written_format_alone() {
    let marks = committed().len();
    for file in [V2, V3] {
        let (decoded, indices, _, version) = Watermark::decode_slots(file).unwrap();
        assert_eq!(decoded.marks.len(), marks, "format {version}: its marks");
        let slots: Vec<(Entry, usize)> = indices.into_iter().collect();
        let kept: Vec<(Entry, usize)> = match version == FORMAT {
            true => decoded.marks.keys().copied().zip(0..).collect(),
            false => Vec::new(),
        };
        assert_eq!(slots, kept, "format {version}: each key's slot index");
    }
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

/// Whether `path` names an entry, with no link followed: a link whose target is gone is an entry, which
/// `Path::exists` reads as none.
fn stands(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => panic!("the look at {}: {error}", path.display()),
    }
}

/// Gives the file at `path` the process's effective group. A directory can hand its group down to the files
/// made in it, and a change of mode clears the set-group-ID bit on a file whose group the caller is no member
/// of, so a case that sets that bit puts its file in a group of the caller's first.
pub(crate) fn in_own_group(path: &Path) {
    // SAFETY: `getegid` takes no argument and cannot fail.
    let group = unsafe { libc::getegid() };
    std::os::unix::fs::chown(path, None, Some(group)).unwrap();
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
    let generation = u64::from(n % 7) + 1;
    let adopted = n.is_multiple_of(4).then_some((generation, named));
    let held = mark(u64::from(n), (generation, n % 5), adopted);
    (Entry::Shard(shard(n)), held, seen[n as usize % 3])
}

/// A load reads a format 2 file and writes nothing. A reload records its marks whole in format 3, each presence
/// not observed, in a table of the source's slot count, and keeps the written file with the slot of each mark for
/// in-place raises. The source holds forty marks in seventy slots, against key order: a table an in-place raise
/// filled past half, which a whole record of forty marks would spread over eighty slots.
#[test]
fn the_reload_of_a_format_2_file_leaves_a_whole_format_3_file_of_the_source_s_slot_count_with_no_presence()
 {
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-writer", 0o700);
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
    let marks = reloaded.iter().flat_map(|mark| mark.marks.values());
    let kept = marks.filter(|mark| mark.seen.0.is_some()).count();
    assert_eq!(
        kept, 0,
        "the reload observes no presence in a format 2 file"
    );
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
    assert_eq!(lengths, (WIDE * 71, false), "a copy in the file's place");
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn a_start_loads_a_mark_whose_adopted_checkpoint_lies_above_its_generation_in_both_formats() {
    use crate::failover::records::ShardRecord;
    use crate::storage::store::Client;
    use crate::storage::store_tests::seeded;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-adopted-above", 0o700);
    let named = NamedCheckpoint {
        slot: 1,
        session: (4 << 32) | 2,
        capture: 1,
        units: 4,
    };
    // The seeded store supplies the generation 3 record for this shard.
    let held = crate::storage::store_tests::shard();
    let above = mark(1, (3, 0), Some((4, named)));
    let marks = [(Entry::Shard(held), above, Observed::No)];
    let expected = watermark(&marks);
    let (format2, format3) = (encoded2(&marks, 64), encoded3(&marks, 64));
    let [narrow, wider] = ["narrow", "wider"].map(|name| directory.join(name));
    put(&narrow, &format2);
    put(&wider, &format3);
    let kind = |error: std::io::Error| error.kind();
    let start = |path: &Path| FileLog::new(path.to_path_buf()).unwrap().reload();
    let loaded = [&wider, &narrow, &narrow].map(|path| start(path).map_err(kind));
    let recorded = std::fs::read(&narrow).unwrap() == format3;
    let opened = Client::open(seeded(), FileLog::new(narrow.clone()).unwrap());
    let read = opened.map_err(kind).map(|mut client| {
        let read = client.read::<ShardRecord>(Key::Shard(held));
        read.map(|read| read.value().generation.get())
    });
    std::fs::remove_dir_all(&directory).unwrap();
    let each = Ok(expected);
    assert_eq!(
        loaded,
        [each.clone(), each.clone(), each],
        "the start over the format 3 file, the converting start over the format 2 file, and the start behind it"
    );
    assert!(
        recorded,
        "the conversion records the format 3 file of the mark"
    );
    assert_eq!(
        read,
        Ok(Ok(3)),
        "the client's open and its read of the record"
    );
}

#[test]
fn a_flip_s_record_over_a_mark_adopted_above_its_generation_is_refused_at_each_start_s_read() {
    use crate::failover::records::ShardRecord;
    use crate::storage::store::{Client, Regression, StoreError};
    use crate::storage::store_tests::{client, seeded, stored};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-adopted-flip", 0o700);
    let named = NamedCheckpoint {
        slot: 1,
        session: (4 << 32) | 2,
        capture: 1,
        units: 4,
    };
    let held = crate::storage::store_tests::shard();
    // The seeded record stands at generation 3, and the flip commits generation 4 at `E = 0` with no checkpoint.
    let store = seeded();
    let mut reconciler = client(&store);
    let read = reconciler.read::<ShardRecord>(Key::Shard(held)).unwrap();
    reconciler.flip(&read).unwrap();
    let flipped = stored(&store).1;
    let [marked, unadopted, later, log, displaced] =
        ["marked", "unadopted", "later", "log", "log.displaced"].map(|name| directory.join(name));
    for (path, adopted) in [
        (&marked, Some((4, named))),
        (&unadopted, None),
        (&later, Some((5, named))),
        (&log, Some((5, named))),
        (&displaced, Some((4, named))),
    ] {
        let marks = [(Entry::Shard(held), mark(1, (3, 0), adopted), Observed::No)];
        put(path, &watermark(&marks).encode().unwrap());
    }
    let start = |path: &Path| {
        let log = FileLog::new(path.to_path_buf()).unwrap();
        let mut client = Client::open(store.clone(), log).expect("the log loads");
        let read = client.read::<ShardRecord>(Key::Shard(held));
        read.map(|read| *read.value())
    };
    let starts = [
        start(&marked),
        start(&marked),
        start(&unadopted),
        start(&later),
    ];
    let read = || [&log, &displaced].map(|name| std::fs::read(name).ok());
    let laid = read();
    let pair = Client::open(store.clone(), FileLog::new(log.clone()).unwrap()).map(drop);
    let (pair, left) = (pair.map_err(|error| error.kind()), read());
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        (
            flipped.generation.get(),
            flipped.attempts,
            flipped.checkpoint
        ),
        (4, 0, None),
        "the flip's record: the adopted generation, `E = 0`, no checkpoint"
    );
    let refused = || Err(StoreError::Regression(Regression::Checkpoint(held)));
    assert_eq!(
        starts,
        [refused(), refused(), Ok(flipped), Ok(flipped)],
        "two starts over the mark that adopted at generation 4, one over the mark with no adoption, and one over the \
         mark that adopted at generation 5"
    );
    assert_eq!(
        (pair, left),
        (Err(std::io::ErrorKind::AlreadyExists), laid),
        "the log that adopted at generation 5 beside a file of the same mark that adopted at generation 4"
    );
}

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
            let directory = crate::scratch::own_dir(&temp_base(), "watermark-umask", 0o700);
            let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
            put(&path, V2);
            let source = std::fs::metadata(&path).unwrap().mode() & 0o7777;
            assert_eq!(source, 0o600, "the format 3 file's mode");
            // The mask narrows a create in this directory: its default ACL is gone, and a file created under the
            // mask reads mode 0400.
            crate::bind::mappings_tests::narrowing_mask(&directory);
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

            let directory = crate::scratch::own_dir(&temp_base(), "watermark-mode-kept", 0o700);
            let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
            put(&path, V2);
            let read = inode(&path);
            // The mask narrows a create in this directory, as in the control.
            crate::bind::mappings_tests::narrowing_mask(&directory);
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
/// changes, between the writer's link of the staging name and its publication is published as the change left
/// it, and the
/// call returns `PermissionDenied` with no cause of the writer's. The new file stands at the path as the change
/// left it, a file the log's own reload refuses. The next record replaces it and succeeds. The count read is
/// the new file's: a record over a file that has a second name succeeds and leaves that name its file.
#[test]
fn a_recorded_file_with_a_second_name_or_another_mode_at_written_s_look_is_refused_and_the_next_record_replaces_it()
 {
    use std::io::ErrorKind::{InvalidData, PermissionDenied};

    use crate::bind::{LINKED, Unconfirmed};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-looked", 0o700);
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

#[test]
fn a_recorded_file_of_another_owner_than_the_one_handed_to_written_is_refused_with_the_new_file_in_place()
 {
    use std::io::ErrorKind::PermissionDenied;

    use crate::bind::Unconfirmed;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-owned", 0o700);
    let [path, staged, displaced] =
        ["mark", "mark.tmp", "mark.displaced"].map(|name| directory.join(name));
    let (marks, _, slots, _) = Watermark::decode_slots(V2).unwrap();
    for call in ["record", "reload"] {
        for own in [false, true] {
            put(&path, V2);
            let read = std::fs::File::options()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            let user = read.metadata().unwrap().uid();
            let owner = if own { user } else { user.wrapping_add(1) };
            let file = (call == "reload").then_some(&read);
            let recorded = crate::bind::HeldDirectory::containing(&path)
                .and_then(|(dir, name)| {
                    super::written(
                        &dir,
                        name,
                        &marks,
                        slots,
                        file.map_or(super::Published::Replace, super::Published::Over),
                        owner,
                    )
                })
                .map(drop)
                .map_err(|error| (error.kind(), Unconfirmed::of(&error)));
            let refusal = (!own).then_some((PermissionDenied, None));
            assert_eq!(
                recorded.err(),
                refusal,
                "{call}, the file's own owner {own}: the refusal"
            );
            let meta = std::fs::metadata(&path).ok();
            let left = (
                std::fs::read(&path).ok().map(|held| held == converted()),
                meta.map(|meta| (meta.nlink(), meta.mode() & 0o7777, meta.uid() == user)),
                stands(&staged),
                stands(&displaced),
            );
            assert_eq!(
                left,
                (Some(true), Some((1, 0o600, true)), false, false),
                "{call}, the file's own owner {own}: the new file at the path"
            );
            std::fs::remove_file(&path).unwrap();
        }
    }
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

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-uncleared", 0o700);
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
            .1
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

/// What a name of a log's directory holds: one of the two committed files, another log's file `theirs`, other
/// bytes, or nothing. The name is looked at with no link followed, and only a name that links no entry is
/// nothing: an entry that is no regular file, and a file whose read fails, each read as themselves, which no
/// row of a case expects.
fn held(path: &Path, theirs: &[u8]) -> &'static str {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return "nothing",
        Err(_) => return "a name whose look fails",
        Ok(entry) if !entry.is_file() => return "an entry that is no regular file",
        Ok(_) => {}
    }
    match std::fs::read(path) {
        Err(_) => "a file whose read fails",
        Ok(bytes) if bytes == converted() => "format 3",
        Ok(bytes) if bytes == V2 => "format 2",
        Ok(bytes) if bytes == theirs => "theirs",
        Ok(_) => "other bytes",
    }
}

fn another_log() -> (Watermark, Vec<u8>) {
    let mut theirs = Watermark::default();
    let page = Key::Page(shard(9), 0);
    assert_eq!(
        theirs.observe(page, (Version::new(5).unwrap(), (7, 0))),
        Ok(true)
    );
    let bytes = theirs.encode().unwrap();
    (theirs, bytes)
}

#[test]
fn a_file_another_party_publishes_at_the_path_during_the_record_s_publication_is_never_replaced() {
    use std::io::ErrorKind::NotFound;

    use crate::bind::Unconfirmed;
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-exchange", 0o700);
    let [path, other, staged, displaced] =
        ["mark", "other", "mark.tmp", "mark.displaced"].map(|name| directory.join(name));
    let (theirs, bytes) = another_log();
    // Each row: the step ahead of which the other party renames its file over the path, the cause of the
    // reload's refusal, and whether that file holds the bytes of the file the reload read. In four rows it
    // is another log's, so its bytes differ from the file read. In the fifth it holds that file's bytes
    // under an inode of its own, published ahead of the exchange: the writer tells the file read by its
    // inode, so it swaps this one back as it does another log's, where a look that compared contents would
    // unlink it as the file read and publish over it.
    for (at, cause, same) in [
        (RecordStep::Rename, Some(Unconfirmed::Displaced), false),
        (RecordStep::Exchange, Some(Unconfirmed::Displaced), false),
        (RecordStep::Probe, None, false),
        (RecordStep::Unlink, Some(Unconfirmed::Installed), false),
        (RecordStep::Exchange, Some(Unconfirmed::Displaced), true),
    ] {
        let row = format!("{at:?}, a file of the read file's bytes {same}");
        put(&path, V2);
        match same {
            true => put(&other, V2),
            false => FileLog::new(other.clone())
                .unwrap()
                .record(&theirs)
                .unwrap(),
        }
        let stood = inode(&other);
        let (from, to, mut done) = (other.clone(), path.clone(), false);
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
        let mut log = FileLog::new(path.clone()).unwrap();
        let refused = log.reload();
        SCRIPT.set(None);
        assert!(!stands(&other), "{row}: the other party's rename ran");
        let refused = refused
            .map(drop)
            .map_err(|error| (error.kind(), Unconfirmed::of(&error)));
        assert_eq!(refused, Err((NotFound, cause)), "{row}");
        let left = [&path, &displaced].map(|name| held(name, &bytes));
        let kept = match cause {
            Some(_) => &path,
            None => &displaced,
        };
        let published = match same {
            true => "format 2",
            false => "theirs",
        };
        assert_eq!(
            (left, inode(kept) == stood, stands(&staged)),
            (
                match cause {
                    Some(_) => [published, "nothing"],
                    None => ["format 2", published],
                },
                true,
                false
            ),
            "{row}: the bytes at the path and at the displaced name, whether the other party's file keeps its \
             inode, the staging name"
        );
        let loaded = log.load().map_err(|error| error.kind());
        let ours = unobserved(&committed());
        let marks = match (cause, same) {
            (Some(_), false) => &theirs,
            _ => &ours,
        };
        assert_eq!(loaded.as_ref(), Ok(marks), "{row}: a load of the path");
        for name in [&path, &displaced] {
            std::fs::remove_file(name).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// Two files that two parties publish at the log's path inside one converting reload: the first ahead of the
/// record's exchange, which displaces it, and the second ahead of the swap back, which displaces that one in
/// its turn and puts the first party's file back at the path. The path then names another file than the one
/// the reload read, a state of the log: the reload refuses `NotFound`, with the writer's text that names
/// where the second entry stands. The first party's file stands at the path and the second party's at the
/// displaced name, each by its inode with its bytes, nothing stands at the staging name, the reload returns
/// no marks, and a load of the path reads the first party's.
#[test]
fn two_files_published_at_the_path_inside_one_converting_reload_refuse_it_as_not_found_and_both_stand()
 {
    use std::io::ErrorKind::NotFound;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-second", 0o700);
    let [path, first, second, staged, displaced] =
        ["mark", "first", "second", "mark.tmp", "mark.displaced"].map(|name| directory.join(name));
    let (theirs, bytes) = another_log();
    let later = Watermark::default().encode().unwrap();
    put(&path, V2);
    FileLog::new(first.clone())
        .unwrap()
        .record(&theirs)
        .unwrap();
    put(&second, &later);
    let stood = [inode(&first), inode(&second)];
    // The record makes two exchanges, the publication's and the swap back: ahead of each, the next party's
    // file is renamed over the path.
    let (mut published, to) = ([first.clone(), second.clone()].into_iter(), path.clone());
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::Exchange
                && let Some(from) = published.next()
            {
                std::fs::rename(&from, &to).unwrap();
            }
        }),
    }));
    let mut log = FileLog::new(path.clone()).unwrap();
    let refused = log.reload();
    SCRIPT.set(None);
    let renamed = [stands(&first), stands(&second)];
    assert_eq!(renamed, [false, false], "both parties' renames ran");
    let refused = refused.map(drop).map_err(|error| {
        let text = error.to_string();
        let named = text.contains("stood at the record's name behind the exchange")
            && text.contains("it stands at the displaced name \"mark.displaced\"");
        (error.kind(), named)
    });
    assert_eq!(
        refused,
        Err((NotFound, true)),
        "the reload's kind, and whether its text names the second entry"
    );
    let left = (
        (inode(&path) == stood[0], held(&path, &bytes)),
        (
            inode(&displaced) == stood[1],
            std::fs::read(&displaced).unwrap() == later,
        ),
        stands(&staged),
    );
    assert_eq!(
        left,
        ((true, "theirs"), (true, true), false),
        "the first party's file at the path, the second party's at the displaced name, the staging name"
    );
    let loaded = log.load().map_err(|error| error.kind());
    assert_eq!(loaded.as_ref(), Ok(&theirs), "a load of the path");
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn a_converting_reload_whose_exchange_is_refused_leaves_the_file_read_and_falls_back_to_no_rename()
{
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};
    use crate::bind::{EXCHANGE_ERRNO, Unconfirmed};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-refused", 0o700);
    let [path, other, staged, displaced] =
        ["mark", "other", "mark.tmp", "mark.displaced"].map(|name| directory.join(name));
    let expected = unobserved(&committed());
    let (theirs, bytes) = another_log();
    let kind = |errno| std::io::Error::from_raw_os_error(errno).kind();
    let behind_the_link = |reached: &[(RecordStep, Option<Scripted>)]| -> Vec<RecordStep> {
        let steps = reached.iter().map(|(step, _)| *step);
        steps
            .skip_while(|step| *step != RecordStep::Link)
            .skip(1)
            .collect()
    };

    put(&path, V2);
    let read = inode(&path);
    EXCHANGE_ERRNO.set(Some(libc::EINVAL));
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(|_| ()),
    }));
    let mut log = FileLog::new(path.clone()).unwrap();
    let refused = log.reload();
    let reached = SCRIPT.take().unwrap().reached;
    assert_eq!(
        EXCHANGE_ERRNO.take(),
        None,
        "the record reached its exchange"
    );
    let refused = refused.map(drop).map_err(|error| {
        let named = error.to_string().contains("RENAME_EXCHANGE");
        (error.kind(), Unconfirmed::of(&error), named)
    });
    assert_eq!(refused, Err((kind(libc::EINVAL), None, true)));
    let left = (
        inode(&path) == read,
        held(&path, &bytes),
        stands(&staged),
        stands(&displaced),
    );
    assert_eq!(left, (true, "format 2", false, false), "no exchange");
    assert_eq!(
        behind_the_link(&reached),
        [RecordStep::Rename, RecordStep::Exchange],
        "the move of the staged file, the refused exchange, and no rename behind it"
    );
    let next = log.reload().map_err(|error| error.kind());
    assert_eq!(next.as_ref(), Ok(&expected), "the next reload");
    assert_eq!(held(&path, &bytes), "format 3", "the converted file");
    std::fs::remove_file(&path).unwrap();

    put(&path, V2);
    let (gone, mut done) = (path.clone(), false);
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::Exchange && !done {
                std::fs::remove_file(&gone).unwrap();
                done = true;
            }
        }),
    }));
    let absent = FileLog::new(path.clone()).unwrap().reload();
    SCRIPT.set(None);
    let absent = absent
        .map(drop)
        .map_err(|error| (error.kind(), Unconfirmed::of(&error)));
    let displaced_cause = Some(Unconfirmed::Displaced);
    assert_eq!(absent, Err((std::io::ErrorKind::NotFound, displaced_cause)));
    let entries = std::fs::read_dir(&directory).unwrap().count();
    assert_eq!(entries, 0, "the path stays absent and nothing is left");

    put(&path, V2);
    FileLog::new(other.clone())
        .unwrap()
        .record(&theirs)
        .unwrap();
    let (from, to, mut done) = (other.clone(), path.clone(), false);
    SCRIPT.set(Some(Script {
        outcomes: vec![
            (RecordStep::Exchange, Scripted::Pass),
            (RecordStep::Exchange, Scripted::Errno(libc::EIO)),
        ],
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::Exchange && !done {
                std::fs::rename(&from, &to).unwrap();
                done = true;
            }
        }),
    }));
    let unrestored = FileLog::new(path.clone()).unwrap().reload();
    SCRIPT.set(None);
    let unrestored = unrestored.map(drop).map_err(|error| {
        let named = error
            .to_string()
            .contains("the swap back of the record's name");
        (error.kind(), Unconfirmed::of(&error), named)
    });
    assert_eq!(unrestored, Err((kind(libc::EIO), None, true)));
    let left = (
        held(&path, &bytes),
        stands(&staged),
        held(&displaced, &bytes),
    );
    assert_eq!(left, ("format 3", false, "theirs"), "a failed swap back");
    std::fs::remove_dir_all(&directory).unwrap();
}

/// The image a crash leaves at each step of the converting reload's record, as the writer's text lists them:
/// what the log's path, its staging name and its displaced name hold when each step is reached, read in the
/// running process ahead of the step's call. The first run publishes: the staged file is linked, moved to the
/// displaced name, exchanged with the path, and the file the reload read is unlinked at the displaced name.
/// The second run meets another party's file at the path at its exchange and swaps it back, with the unlink
/// of its own file failing, so the names stand as a crash between the swap back and that unlink leaves them.
#[test]
fn a_crash_at_each_step_of_the_converting_record_leaves_the_image_the_writer_names_and_the_next_open_takes_it()
 {
    use std::cell::RefCell;
    use std::io::ErrorKind::{AlreadyExists, NotFound};
    use std::os::fd::AsFd;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    use crate::bind::{CLEANUP_UNLINK_ERRNO, Unconfirmed};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-images", 0o700);
    let names = ["mark", "mark.tmp", "mark.displaced"].map(|name| directory.join(name));
    let [path, _, displaced] = names.clone();
    let other = directory.join("other");
    let expected = unobserved(&committed());
    let (theirs, bytes) = another_log();
    let image = {
        let (names, bytes) = (names.clone(), bytes.clone());
        move || names.each_ref().map(|name| held(name, &bytes))
    };
    let (old, new, none) = ("format 2", "format 3", "nothing");

    let seen = Rc::new(RefCell::new(Vec::new()));
    let (images, read) = (Rc::clone(&seen), image.clone());
    put(&path, V2);
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            let staged = matches!(
                step,
                RecordStep::Create | RecordStep::Write | RecordStep::FileSync
            );
            if !staged {
                images.borrow_mut().push((step, read()));
            }
        }),
    }));
    let reloaded = FileLog::new(path.clone()).unwrap().reload();
    SCRIPT.set(None);
    let reloaded = reloaded.map_err(|error| error.kind());
    assert_eq!(reloaded.as_ref(), Ok(&expected), "the reload");
    assert_eq!(
        *seen.borrow(),
        [
            (RecordStep::DirectoryOpen, [old, none, none]),
            (RecordStep::DirectorySync, [old, none, none]),
            (RecordStep::Link, [old, none, none]),
            (RecordStep::Rename, [old, new, none]),
            (RecordStep::Exchange, [old, none, new]),
            (RecordStep::Probe, [new, none, old]),
            (RecordStep::Unlink, [new, none, old]),
            (RecordStep::DirectoryOpen, [new, none, none]),
            (RecordStep::DirectorySync, [new, none, none]),
        ],
        "a record that publishes: the path, the staging name and the displaced name ahead of each step"
    );
    assert_eq!(image(), [new, none, none], "behind the directory sync");
    std::fs::remove_file(&path).unwrap();

    put(&path, V2);
    FileLog::new(other.clone())
        .unwrap()
        .record(&theirs)
        .unwrap();
    seen.borrow_mut().clear();
    let (images, read) = (Rc::clone(&seen), image.clone());
    let (from, to, mut done) = (other.clone(), path.clone(), false);
    CLEANUP_UNLINK_ERRNO.set(Some(libc::EROFS));
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::Exchange && !done {
                std::fs::rename(&from, &to).unwrap();
                done = true;
            }
            if matches!(step, RecordStep::Exchange | RecordStep::Probe) {
                images.borrow_mut().push((step, read()));
            }
        }),
    }));
    let refused = FileLog::new(path.clone()).unwrap().reload();
    SCRIPT.set(None);
    assert_eq!(
        CLEANUP_UNLINK_ERRNO.take(),
        None,
        "the cleanup reached its unlink"
    );
    let refused = refused
        .map(drop)
        .map_err(|error| (error.kind(), Unconfirmed::of(&error)));
    let failed = std::io::Error::from_raw_os_error(libc::EROFS).kind();
    let uncleared = Some(Unconfirmed::DisplacedUncleared(failed));
    assert_eq!(refused, Err((NotFound, uncleared)), "the displaced record");
    assert_eq!(
        *seen.borrow(),
        [
            (RecordStep::Exchange, ["theirs", none, new]),
            (RecordStep::Probe, [new, none, "theirs"]),
            (RecordStep::Exchange, [new, none, "theirs"]),
        ],
        "a record that displaces another party's file: the three names ahead of each step"
    );
    let swapped = ["theirs", none, new];
    assert_eq!(
        image(),
        swapped,
        "behind the swap back, ahead of the record's own unlink"
    );
    for name in &names {
        std::fs::remove_file(name).ok();
    }

    type Laid<'a> = [Option<&'a [u8]>; 3];
    type Answer<'a> = Result<&'a Watermark, &'a std::io::ErrorKind>;
    let foreign = encoded2(&[numbered(7)], 64);
    let rows: [(&str, Laid<'_>, Answer<'_>, [&str; 3]); 8] = [
        (
            "ahead of the link",
            [Some(V2), None, None],
            Ok(&expected),
            [new, none, none],
        ),
        (
            "behind the link, ahead of the move",
            [Some(V2), Some(converted()), None],
            Ok(&expected),
            [new, none, none],
        ),
        (
            "behind the move, ahead of the exchange",
            [Some(V2), None, Some(converted())],
            Ok(&expected),
            [new, none, none],
        ),
        (
            "behind the exchange, ahead of the unlink",
            [Some(converted()), None, Some(V2)],
            Ok(&expected),
            [new, none, none],
        ),
        (
            "behind the look at another file, ahead of the swap back",
            [Some(converted()), None, Some(&bytes)],
            Err(&AlreadyExists),
            [new, none, "theirs"],
        ),
        (
            "behind the swap back, ahead of the record's own unlink",
            [Some(&bytes), None, Some(converted())],
            Err(&AlreadyExists),
            ["theirs", none, new],
        ),
        (
            "behind the swap back, over a format 2 file",
            [Some(&foreign), None, Some(converted())],
            Err(&AlreadyExists),
            ["other bytes", none, new],
        ),
        (
            "behind the unlink",
            [Some(converted()), None, None],
            Ok(&expected),
            [new, none, none],
        ),
    ];
    for (what, files, answer, left) in rows {
        for (name, file) in names.iter().zip(files) {
            if let Some(file) = file {
                put(name, file);
            }
        }
        let stood = files[2].map(|_| inode(&displaced));
        let opened = std::fs::File::open(&directory).unwrap();
        let mut log = FileLog::new(path.clone()).unwrap();
        let kept = log.swept(opened.as_fd()).1.len();
        assert_eq!(kept, 0, "{what}: the entries the sweep kept");
        let reloaded = log.reload();
        let named = reloaded.as_ref().err().map(|error| {
            let text = error.to_string();
            text.contains("\"mark.displaced\" holds an entry, and this write changed nothing")
        });
        assert_eq!(
            named,
            answer.err().map(|_| true),
            "{what}: the refusal's text"
        );
        let reloaded = reloaded.map_err(|error| error.kind());
        assert_eq!(reloaded.as_ref(), answer, "{what}: the next open's reload");
        assert_eq!(image(), left, "{what}: the names behind the next open");
        if answer.is_err() {
            // A refused open changes nothing: the path's file holds the bytes laid there, whatever log's.
            let kept = std::fs::read(&path).ok();
            assert!(
                kept.as_deref() == files[0],
                "{what}: the path's file behind the refused open, byte for byte"
            );
        }
        if reloaded.is_ok() {
            log.record(&expected).unwrap();
            assert_eq!(image(), [new, none, none], "{what}: behind a record");
        } else {
            let stands = files[2].map(|_| inode(&displaced));
            assert_eq!(stands, stood, "{what}: the displaced name's file");
        }
        for name in &names {
            std::fs::remove_file(name).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A log whose name is unlinked behind its record's publication is told as a lost log. With the path removed
/// behind the writer's exchange, ahead of its look at the name it published at, the converting reload returns
/// `NotFound` with the writer's `Absent`, and the path stays absent. The controls stand in the same table.
/// Another log's file renamed over the path at that point refuses `NotFound` with `Installed`, the refusal
/// of a mismatch. A staging entry removed behind the writer's link returns kind `Other` with no cause of the
/// writer's, and a directory open that finds no entry returns kind `Other` with the unconfirmed sync as its
/// cause: each states nothing of the log, and a file stands at the path. A directory sync that fails behind
/// the removal of the path returns the sync's error, ahead of the lost log's cause.
#[test]
fn a_path_unlinked_behind_the_record_s_publication_is_a_lost_log_and_a_failed_sync_comes_first() {
    use std::io::ErrorKind::{NotFound, Other};

    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};
    use crate::bind::{LINKED, Unconfirmed, Unsynced};

    #[derive(Clone, Copy, PartialEq)]
    enum Act {
        Unlinked,
        Replaced,
        Kept,
    }
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-absent", 0o700);
    let [path, staged, displaced, other] =
        ["mark", "mark.tmp", "mark.displaced", "other"].map(|name| directory.join(name));
    let (theirs, bytes) = another_log();
    let failed = std::io::Error::from_raw_os_error(libc::EIO).kind();
    // Each row: what another party does to the path behind the exchange; the step that fails, with its
    // errno; whether the staging entry is removed behind its link; the reload's kind, its cause of the
    // writer's and whether it carries an unconfirmed sync; and what the path holds behind it.
    let rows = [
        (
            "the path unlinked",
            Act::Unlinked,
            None,
            false,
            (NotFound, Some(Unconfirmed::Absent), false),
            "nothing",
        ),
        (
            "the path replaced",
            Act::Replaced,
            None,
            false,
            (NotFound, Some(Unconfirmed::Installed), false),
            "theirs",
        ),
        (
            "the staging entry removed",
            Act::Kept,
            None,
            true,
            (Other, None, false),
            "format 2",
        ),
        (
            "the directory's open finds no entry",
            Act::Kept,
            Some((RecordStep::DirectoryOpen, libc::ENOENT)),
            false,
            (Other, None, true),
            "format 3",
        ),
        (
            "the path unlinked and the directory's sync fails",
            Act::Unlinked,
            Some((RecordStep::DirectorySync, libc::EIO)),
            false,
            (failed, None, true),
            "nothing",
        ),
    ];
    for (row, act, fails, unstaged, answer, left) in rows {
        put(&path, V2);
        FileLog::new(other.clone())
            .unwrap()
            .record(&theirs)
            .unwrap();
        if unstaged {
            let sibling = staged.clone();
            LINKED.set(Some(Box::new(move || {
                std::fs::remove_file(&sibling).unwrap()
            })));
        }
        let (at, from, mut done) = (path.clone(), other.clone(), false);
        SCRIPT.set(Some(Script {
            outcomes: (fails.iter())
                .flat_map(|(step, errno)| {
                    [(*step, Scripted::Pass), (*step, Scripted::Errno(*errno))]
                })
                .collect(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Unlink && !done {
                    match act {
                        Act::Unlinked => std::fs::remove_file(&at).unwrap(),
                        Act::Replaced => std::fs::rename(&from, &at).unwrap(),
                        Act::Kept => {}
                    }
                    done = true;
                }
            }),
        }));
        let refused = FileLog::new(path.clone()).unwrap().reload();
        let unreached = SCRIPT.take().unwrap().outcomes.len();
        assert_eq!(unreached, 0, "{row}: the record reached the failing step");
        assert!(LINKED.take().is_none(), "{row}: the record linked its file");
        let refused = refused.map(drop).map_err(|error| {
            let unsynced = Unsynced::of(&error);
            (error.kind(), Unconfirmed::of(&error), unsynced)
        });
        assert_eq!(refused, Err(answer), "{row}");
        let names = (held(&path, &bytes), stands(&staged), stands(&displaced));
        assert_eq!(
            names,
            (left, false, false),
            "{row}: the path, the staging name, the displaced name"
        );
        for name in [&path, &other] {
            std::fs::remove_file(name).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// The sweep of a log's open leaves the log's displaced name alone. Behind [`FileLog::swept`] the file there
/// holds its bytes, and the name links the file laid there, by a descriptor of it that the case holds across
/// the sweep, with its one name. A watch on that file, read ahead of the case's own read of it, shows that
/// the sweep opens it for no data: a sweep that read the entry and dropped its bytes would leave it standing.
#[test]
fn the_sweep_of_a_log_s_open_leaves_a_whole_file_at_the_log_s_displaced_name_and_reports_nothing() {
    use std::os::fd::AsFd;

    use crate::bind::record_step::{RecordStep, scripted_run};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-displaced", 0o700);
    let [path, staged, displaced] =
        ["mark", "mark.tmp", "mark.displaced"].map(|name| directory.join(name));
    let empty = Watermark::default().encode().unwrap();
    let unlinked = [
        RecordStep::Unlink,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ];
    let written_back = [
        RecordStep::Write,
        RecordStep::FileSync,
        RecordStep::Unlink,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ];
    // Each row: the bytes under the displaced name, whether the same bytes stand under the staging name, and
    // the steps of that staged file's removal, behind the log's write-back and sync where it holds marks.
    for (what, bytes, stage, steps) in [
        ("a file that holds marks", V3, true, &written_back[..]),
        ("a file that holds none", &empty[..], true, &unlinked[..]),
        ("a file of the older format", V2, false, &[][..]),
    ] {
        put(&path, V3);
        if stage {
            put(&staged, bytes);
        }
        put(&displaced, bytes);
        let laid = std::fs::File::open(&displaced).unwrap();
        let held = std::fs::File::open(&directory).unwrap();
        let log = FileLog::new(path.clone()).unwrap();
        let mut swept = None;
        let opened = crate::bind::fixture::data_opened(&displaced, || {
            swept = Some(scripted_run(&[], |_| (), || log.swept(held.as_fd()).1));
        });
        let (kept, reached) = swept.expect("the sweep ran");
        let kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
        let reached: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
        assert_eq!(kept, Vec::<String>::new(), "{what}: the sweep's report");
        assert_eq!(reached, steps, "{what}: the steps the sweep reached");
        assert!(!stands(&staged), "{what}: the staging name links nothing");
        let left = (
            std::fs::read(&displaced).ok().map(|read| read == bytes),
            crate::bind::fixture::laid(&displaced, &laid),
        );
        assert_eq!(
            left,
            (Some(true), Some((true, 1))),
            "{what}: the displaced name's file: its bytes, and whether the name links the file laid there \
             with its one name"
        );
        let control = crate::bind::fixture::data_opened(&displaced, || {
            drop(std::fs::read(&displaced));
        });
        assert_eq!(
            (opened, control),
            (false, true),
            "{what}: (whether the sweep opened the displaced name's file for data, control: whether the \
             watch reports a read of the file)"
        );
        let log_left = std::fs::read(&path).ok().map(|read| read == V3);
        assert_eq!(log_left, Some(true), "{what}: the log");
        for name in [&path, &displaced] {
            std::fs::remove_file(name).unwrap();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn the_reload_of_the_largest_format_2_file_that_loads_keeps_every_mark_in_a_table_of_its_slots() {
    const MARKS: u32 = 524_288;
    let scratch = Removed(crate::scratch::own_dir(
        &temp_base(),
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
    // A load reads the 128 MiB file whole. The bytes this thread holds at their most during it are the file and
    // the marks.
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
        reload_most < load_most + source_bytes + (32 << 20),
        "a load held {load_most} bytes at its most and the reload {reload_most}"
    );
    let converted = std::fs::read(&path).unwrap();
    assert_eq!(converted.len(), 128 << 20, "the source's slot count");
    assert_eq!(converted[..WIDE], header(3, MOST)[..]);
    assert!(Watermark::decode(&converted).as_ref() == Ok(&expected));
    drop(converted);
    assert!(log.load().ok().as_ref() == Some(&expected));
    let standing = || (inode(&path), std::fs::metadata(&path).unwrap().len());
    let stood = standing();
    let again = FileLog::new(path.clone()).unwrap().reload();
    assert!(again.ok().as_ref() == Some(&expected));
    let copied = standing();
    assert_eq!(
        (copied.0 != stood.0, copied.1),
        (true, stood.1),
        "a copy in the file's place"
    );
    let stood = copied;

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

#[test]
fn the_sweep_holds_a_marked_staged_watermark_no_longer_than_its_decode() {
    use std::os::fd::AsFd;

    const SLOTS: usize = (8 << 20) / WIDE - 1;
    let scratch = Removed(crate::scratch::own_dir(
        &temp_base(),
        "watermark-sweep-peak",
        0o700,
    ));
    let (path, staged) = (scratch.0.join("mark"), scratch.0.join("mark.tmp"));
    let mut marked = Watermark::default();
    let page = Key::Page(shard(9), 0);
    assert_eq!(
        marked.observe(page, (Version::new(5).unwrap(), (7, 0))),
        Ok(true)
    );
    let file = marked.encoded(SLOTS);
    let bytes = file.len();
    assert_eq!(bytes, 8 << 20, "each file's length");
    put(&path, &file);
    put(&staged, &file);
    drop(file);
    let held = std::fs::File::open(&scratch.0).unwrap();
    let log = FileLog::new(path).unwrap();
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    let kept = log.swept(held.as_fd()).1;
    let most = crate::instrument::peak_bytes().wrapping_sub(live);
    let kept = crate::bind::KeptStaging::joined(&kept, &scratch.0, crate::bind::KEPT_ACT);
    assert_eq!(kept, "", "the entries the sweep kept");
    assert!(!staged.exists(), "the sweep removed the staged file");
    assert!(most >= bytes, "the sweep read a file whole: {most} bytes");
    assert!(
        most < 2 * bytes,
        "the sweep held {most} bytes at its most, and the staged file and the log hold {bytes} each"
    );
}

#[test]
fn a_new_mark_behind_the_reload_of_a_full_format_2_table_replaces_the_file_whole() {
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-full", 0o700);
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
/// file the log reads, by its size: neither call takes a buffer of that file's length.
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
        &temp_base(),
        "watermark-over",
        0o700,
    ));
    let path = scratch.0.join("mark");
    let invalid = Err(std::io::ErrorKind::InvalidData);
    let mut free: Vec<u8> = (0..=MOST)
        .flat_map(|index| narrow(index, &[FREE]))
        .collect();
    let (entry, first, _) = numbered(1);
    let held = unobserved(&[numbered(1)]);
    free[..SLOT].copy_from_slice(&narrow(0, &entry_of(entry, &first)));
    for (what, slots, expected) in [
        ("the most", MOST, Ok(true)),
        ("one more", MOST + 1, invalid),
    ] {
        put(&path, &header(2, slots));
        let mut file = std::fs::File::options().append(true).open(&path).unwrap();
        file.write_all(&free[..SLOT * slots]).unwrap();
        drop(file);
        let mut log = FileLog::new(path.clone()).unwrap();
        let empty = |mark: Watermark| mark == held;
        let read = |error: std::io::Error| error.kind();
        // The longer file is no longer than the longest file the log reads, so its size admits it and its
        // count of slots refuses it.
        assert!(std::fs::metadata(&path).unwrap().len() <= LOAD_LIMIT);
        let loaded = [log.load(), log.reload()].map(|mark| mark.map(empty).map_err(read));
        assert_eq!(loaded, [expected, expected], "format 2, {what} slots");
        std::fs::remove_file(&path).unwrap();
    }
    drop(free);
    put(&path, &header(3, MOST + 1));
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_len((WIDE * (2 + MOST)) as u64).unwrap();
    let mut log = FileLog::new(path.clone()).unwrap();
    // The file's size refuses it: each call, read apart, takes no buffer of the file's length.
    for call in ["load", "reload"] {
        let before = crate::instrument::allocated_bytes();
        let sized = match call {
            "load" => log.load(),
            _ => log.reload(),
        };
        let taken = crate::instrument::allocated_bytes().wrapping_sub(before);
        let sized = sized.map(|_| true).map_err(|error| error.kind());
        assert_eq!(sized, invalid, "format 3: the {call}");
        assert!(taken < 1 << 20, "format 3: the {call} took {taken} bytes");
    }
}

#[test]
fn a_crash_or_a_failure_inside_the_reload_s_record_leaves_a_whole_file_that_loads_the_marks() {
    use std::cell::RefCell;
    use std::os::fd::AsFd;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-crash", 0o700);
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
    let source = (RecordStep::DirectoryOpen, (Some(V2.to_vec()), None));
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
        [source, before, behind],
        "the path's file and its sibling: at the sync of the source's directory, which stands ahead of the \
         staged file's link, at the rename and at the sync behind it"
    );

    // The images a stop inside the record leaves under the two names, and beside the whole staged file four
    // staged files that no stop of this writer leaves, since it writes and syncs an unnamed file and links its
    // staging name to it only then: one cut inside its first slot and one still empty, as a stop inside the
    // write leaves them in a build whose record writer creates its staging file by name, a whole file of no
    // mark, and a whole file of another log's mark, which the log holds none of and no load may take for the
    // log's. Each with whether the sweep of an open takes the staged file away, and whether it reaches its
    // file sync on the way, the one step by which a sweep syncs a file, which is the log's (the order of that
    // sync and the unlink is held by the sweep's own cases): it keeps a file that is not empty and does not
    // decode, and it takes a file that holds marks away only behind a load and a sync of the log beside it.
    let mut foreign = Watermark::default();
    let page = Key::Page(shard(9), 0);
    let theirs = (Version::new(5).unwrap(), (7, 0));
    assert_eq!(foreign.observe(page, theirs), Ok(true));
    assert_eq!(expected.held(&page), None, "the log holds no such mark");
    let foreign = foreign.encode().unwrap();
    let unmarked = Watermark::default().encode().unwrap();
    let held = std::fs::File::open(&directory).unwrap();
    for (what, file, sibling, removed, synced) in [
        ("before", V2, Some(converted()), true, true),
        (
            "a cut sibling",
            V2,
            Some(&converted()[..WIDE + 1]),
            false,
            false,
        ),
        ("an empty sibling", V2, Some(&converted()[..0]), true, false),
        ("a sibling of no mark", V2, Some(&unmarked[..]), true, false),
        ("another log's sibling", V2, Some(&foreign[..]), true, true),
        ("behind", converted(), None, true, false),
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
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(|_| ()),
        }));
        let kept = log.swept(held.as_fd()).1.len();
        let reached = SCRIPT.take().expect("the script of the sweep").reached;
        let log_synced = (reached.iter()).any(|(step, _)| *step == RecordStep::FileSync);
        assert_eq!(
            log_synced, synced,
            "{what}: whether the sweep reached its file sync"
        );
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

    let steps = [
        (RecordStep::FileSync, 0, false),
        (RecordStep::DirectoryOpen, 0, false),
        (RecordStep::DirectorySync, 0, false),
        (RecordStep::Create, 0, false),
        (RecordStep::Write, 0, false),
        (RecordStep::FileSync, 1, false),
        (RecordStep::Link, 0, false),
        (RecordStep::Rename, 0, false),
        (RecordStep::Exchange, 0, false),
        (RecordStep::Probe, 0, false),
        (RecordStep::DirectoryOpen, 1, true),
        (RecordStep::DirectorySync, 1, true),
    ];
    for (step, passed, renamed) in steps {
        std::fs::remove_file(&path).unwrap();
        put(&path, V2);
        let mut outcomes = vec![(step, Scripted::Pass); passed];
        outcomes.push((step, Scripted::Errno(libc::EIO)));
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(|_| ()),
        }));
        let failed = FileLog::new(path.clone()).unwrap().reload();
        SCRIPT.set(None);
        // A step ahead of the publication's end fails with its own error, and the directory's with the
        // unconfirmed sync.
        let failed = failed.map_err(|error| {
            let unsynced = crate::bind::Unsynced::of(&error);
            (unsynced, error.raw_os_error())
        });
        let error = (renamed, (!renamed).then_some(libc::EIO));
        let case = format!("{step:?} behind {passed} of its kind");
        assert_eq!(failed, Err(error), "{case}");
        let file = if renamed { converted() } else { V2 };
        let left = (
            std::fs::read(&path).unwrap() == file,
            stands(&staged),
            stands(&directory.join("mark.displaced")),
        );
        assert_eq!(left, (true, false, false), "{case}: one whole file stands");
        let next = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
        assert_eq!(next.as_ref(), Ok(&expected), "{case}: the next reload");
    }

    std::fs::remove_file(&path).unwrap();
    put(&path, V2);
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::Unlink, Scripted::Errno(libc::EIO))],
        reached: Vec::new(),
        observe: Box::new(|_| ()),
    }));
    let failed = FileLog::new(path.clone()).unwrap().reload();
    SCRIPT.set(None);
    let failed = failed.map(drop).map_err(|error| {
        let text = error.to_string();
        let named =
            text.contains("stands at the displaced name \"mark.displaced\": its unlink failed");
        (error.kind(), crate::bind::Unsynced::of(&error), named)
    });
    let unlink = std::io::Error::from_raw_os_error(libc::EIO).kind();
    assert_eq!(failed, Err((unlink, false, true)), "Unlink");
    let displaced = directory.join("mark.displaced");
    let stands = || {
        (
            std::fs::read(&path).unwrap() == converted(),
            stands(&staged),
            std::fs::read(&displaced).ok().as_deref() == Some(V2),
        )
    };
    assert_eq!(
        stands(),
        (true, false, true),
        "Unlink: the format 3 file at the path, nothing staged, the file read at the displaced name"
    );
    let next = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
    assert_eq!(next.as_ref(), Ok(&expected), "Unlink: the next reload");
    assert_eq!(
        stands(),
        (true, false, false),
        "Unlink: the three names behind the next reload"
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn a_sync_of_the_source_refused_with_enoent_returns_as_kind_other_and_leaves_the_format_2_file() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-source-sync", 0o700);
    let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
    let steps = [
        RecordStep::FileSync,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ];
    let seen = steps.map(|step| {
        put(&path, V2);
        SCRIPT.set(Some(Script {
            outcomes: vec![(step, Scripted::Errno(libc::ENOENT))],
            reached: Vec::new(),
            observe: Box::new(|_| ()),
        }));
        let failed = FileLog::new(path.clone()).unwrap().reload();
        let reached = SCRIPT.take().expect("the script of the reload").reached;
        let failed = failed.map(|_| ()).map_err(|error| {
            let cause = error.get_ref();
            let system = cause.and_then(|cause| cause.downcast_ref::<std::io::Error>());
            (error.kind(), system.and_then(std::io::Error::raw_os_error))
        });
        let created = (reached.iter()).any(|(step, _)| *step == RecordStep::Create);
        let left = (std::fs::read(&path).unwrap() == V2, staged.exists());
        std::fs::remove_file(&path).unwrap();
        (step, failed, created, left)
    });
    std::fs::remove_dir_all(&directory).unwrap();
    let refused = Err((std::io::ErrorKind::Other, Some(libc::ENOENT)));
    assert_eq!(
        seen,
        steps.map(|step| (step, refused, false, (true, false))),
        "each step of the source's sync: the reload's error with its cause's errno, whether the record created \
         its file, and (the format 2 file stands, a staged sibling stands)"
    );
}

#[test]
fn a_refusal_of_the_reload_s_record_over_its_staging_entry_is_told_from_a_refusal_of_the_log() {
    use std::io::ErrorKind::{NotFound, Other};
    use std::os::fd::AsFd;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    use crate::bind::{LINKED, Unconfirmed};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-staging", 0o700);
    let [path, staged, other, aside] =
        ["mark", "mark.tmp", "other", "mark.displaced"].map(|name| directory.join(name));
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
            (NotFound, None, None),
            V2,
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
        let displaced = std::fs::read(&aside).ok();
        let swapped = (case == "swapped").then_some(&theirs);
        assert!(displaced.as_ref() == swapped, "{case}: the displaced name");
        std::fs::remove_file(&aside).ok();
        if named == V2 {
            // The writer leaves an entry at the staging name that is not its file; the opener's sweep takes it
            // away ahead of the reload, as at each open of the log.
            let held = std::fs::File::open(&directory).unwrap();
            let mut next = FileLog::new(path.clone()).unwrap();
            let kept = next.swept(held.as_fd()).1.len();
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
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-owner", 0o700);
    let path = directory.join("mark");
    put(&path, V3);
    let meta = std::fs::metadata(&path).unwrap();
    assert_eq!(meta.mode() & 0o7777, 0o600, "the file's mode");
    assert!(super::private(&meta, meta.uid()), "its owner's log");
    let other = meta.uid().wrapping_add(1);
    assert!(!super::private(&meta, other), "another user's log");
    std::fs::remove_dir_all(&directory).unwrap();
}

/// Each row of the log's mode table, on the rule itself. A file of the log's user is private at mode 0600 and
/// at no other: not with a bit of the group or of others, not with an owner's bit more or less, and not with
/// a set-user-ID, a set-group-ID or a sticky bit beside mode 0600. Each mode is set on the opened file and
/// read back there, on a file put in the process's effective group first, so that the change of mode keeps
/// the set-group-ID bit whatever group the scratch directory hands down.
#[test]
fn the_log_s_rule_of_owner_and_mode_admits_mode_0600_and_no_special_bit() {
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-mode", 0o700);
    let path = directory.join("mark");
    put(&path, V3);
    in_own_group(&path);
    let file = std::fs::File::open(&path).unwrap();
    let modes = [
        0o600, 0o640, 0o604, 0o660, 0o606, 0o700, 0o400, 0o200, 0o1600, 0o2600, 0o4600,
    ];
    let seen = modes.map(|mode| {
        file.set_permissions(PermissionsExt::from_mode(mode))
            .unwrap();
        let meta = file.metadata().unwrap();
        (
            mode,
            meta.mode() & 0o7777,
            super::private(&meta, meta.uid()),
        )
    });
    std::fs::remove_dir_all(&directory).unwrap();
    let expected = modes.map(|mode| (mode, mode, mode == 0o600));
    assert_eq!(
        seen, expected,
        "(the mode set, the mode read back, whether the file is private)"
    );
}

/// A log file with a special bit is refused at each reader of the log's admission. Over a format 3 file of
/// the log's user with mode 0600 and a sticky, a set-group-ID or a set-user-ID bit, a load and a reload
/// refuse `InvalidData` and leave the file's bytes, inode and mode. The sweep of the log's open, which
/// reads the log beside a staged file that holds marks, takes it for no log that loads: it keeps that stage
/// and names it. With the bit cleared the load returns the marks, and the sweep removes the stage. The log's
/// file is put in the process's effective group first, so that the change of mode keeps the set-group-ID bit
/// whatever group the scratch directory hands down.
#[test]
fn a_log_file_with_a_special_bit_is_refused_by_the_load_the_reload_and_the_sweep_s_read_of_the_log()
{
    use std::io::ErrorKind::InvalidData;
    use std::os::fd::AsFd;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-special", 0o700);
    let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
    let expected = watermark(&committed());
    let kind = |error: std::io::Error| error.kind();
    for bit in [0o1000, 0o2000, 0o4000] {
        put(&path, V3);
        in_own_group(&path);
        put(&staged, V2);
        let set = |mode: u32| {
            std::fs::set_permissions(&path, PermissionsExt::from_mode(mode)).unwrap();
            std::fs::metadata(&path).unwrap().mode() & 0o7777
        };
        assert_eq!(
            set(0o600 | bit),
            0o600 | bit,
            "premise: the bit {bit:o} is set"
        );
        let stood = inode(&path);
        let mut log = FileLog::new(path.clone()).unwrap();
        let held = std::fs::File::open(&directory).unwrap();
        let refused = [log.load().map_err(kind), log.reload().map_err(kind)];
        assert_eq!(refused, [Err(InvalidData), Err(InvalidData)], "{bit:o}");
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        assert!(
            matches!(&kept[..], [line] if line.starts_with("kept the staging entry \"mark.tmp\": ")
                && line.contains("does not load")),
            "{bit:o}: {kept:?}"
        );
        let meta = std::fs::metadata(&path).unwrap();
        let left = (
            std::fs::read(&path).unwrap() == V3,
            meta.ino() == stood,
            meta.mode() & 0o7777,
            std::fs::read(&staged).unwrap() == V2,
        );
        assert_eq!(
            left,
            (true, true, 0o600 | bit, true),
            "{bit:o}: the log and the stage"
        );

        assert_eq!(set(0o600), 0o600);
        let loaded = log.load().map_err(kind);
        assert_eq!(
            loaded.as_ref(),
            Ok(&expected),
            "{bit:o}: a load at mode 0600"
        );
        let kept = log.swept(held.as_fd()).1.len();
        assert_eq!(
            (kept, stands(&staged)),
            (0, false),
            "{bit:o}: the sweep at mode 0600"
        );
        std::fs::remove_file(&path).unwrap();
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A load and a reload look up the user the log runs as ahead of the log's open. A lookup that fails with `ENOENT`
/// over an intact format 3 file returns as kind `Other` with the lookup's error as its cause; the file keeps its
/// bytes and its inode, and loads its marks once the lookup passes. A load of a path that names no file returns
/// `NotFound`, the kind that states a lost log.
#[test]
fn a_failed_lookup_of_the_log_s_user_is_told_from_a_lost_log_and_leaves_the_file() {
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-lookup", 0o700);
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

/// A record looks up the user the log runs as ahead of its write, for the look behind the write, which holds
/// the new file's owner to that user. A lookup that fails refuses a record, and a raise that falls to a
/// record, with the lookup's error, kind `Other` over its `ENOENT`: the writer reaches no step, nothing is
/// staged, and the log's file stands with its bytes and its inode. With the lookup passing, the same call
/// replaces the file. The record writes another log's marks, which a record may put over whatever its path
/// names. The raise runs over the log's own table: the case reloads the fixture, which converts it, so the
/// log holds its open file, and raises the fixture's marks with two pages more, whose two new entries no
/// write in place takes, so the raise falls to a whole record; behind it the log loads every mark of the
/// fixture and both pages. A reload replaces the log's file, so the row reads the file's inode behind each.
#[test]
fn a_record_whose_lookup_of_the_log_s_user_fails_is_refused_ahead_of_its_write_with_nothing_staged()
{
    use crate::bind::record_step::{SCRIPT, Script};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-record-lookup", 0o700);
    let path = directory.join("mark");
    let (theirs, bytes) = another_log();
    let first = unobserved(&committed());
    let pages = [Key::Page(shard(9), 0), Key::Page(shard(9), 1)];
    let mut raised = first.clone();
    for page in pages {
        let at = (Version::new(5).unwrap(), (7, 0));
        assert_eq!(raised.observe(page, at), Ok(true), "premise: a new page");
    }
    for call in ["record", "raise"] {
        put(&path, V2);
        let mut log = FileLog::new(path.clone()).unwrap();
        // What the path holds ahead of the write, and its inode: the fixture, or for the raise the file the
        // reload converted it to.
        let reloaded = |log: &mut FileLog| {
            let marks = log.reload().map_err(|error| error.kind());
            assert_eq!(marks.as_ref(), Ok(&first), "premise: the fixture reloads");
            inode(&path)
        };
        let (stands_as, stood) = match call {
            "record" => ("format 2", inode(&path)),
            _ => ("format 3", reloaded(&mut log)),
        };
        let marks = match call {
            "record" => &theirs,
            _ => &raised,
        };
        let write = |log: &mut FileLog| match call {
            "record" => log.record(marks),
            _ => log.raise(marks, &pages),
        };
        super::OWNER_ERRNO.set(Some(libc::ENOENT));
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(|_| ()),
        }));
        let refused = write(&mut log);
        let reached = SCRIPT.take().unwrap().reached.len();
        assert_eq!(super::OWNER_ERRNO.take(), None, "{call}: the lookup ran");
        let refused = refused.map_err(|error| {
            let cause = error.get_ref();
            let system = cause.and_then(|cause| cause.downcast_ref::<std::io::Error>());
            (error.kind(), system.and_then(std::io::Error::raw_os_error))
        });
        let lookup = Err((std::io::ErrorKind::Other, Some(libc::ENOENT)));
        assert_eq!(refused, lookup, "{call}");
        assert_eq!(reached, 0, "{call}: the steps of the writer");
        let entries = std::fs::read_dir(&directory).unwrap().count();
        let left = (held(&path, &bytes), inode(&path) == stood, entries);
        assert_eq!(left, (stands_as, true, 1), "{call}: the log as it stood");

        // The raise gets its table again where the refused write left the log with no open file.
        let stood = match call {
            "record" => stood,
            _ => reloaded(&mut log),
        };
        assert_eq!(write(&mut log).map_err(|error| error.kind()), Ok(()));
        let loaded = log.load().map_err(|error| error.kind());
        let left = (loaded.as_ref() == Ok(marks), inode(&path) == stood);
        assert_eq!(
            left,
            (true, false),
            "{call}: with the lookup passing: the log loads the marks written, from a new file"
        );
        std::fs::remove_file(&path).unwrap();
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn a_failed_lookup_of_the_log_s_user_in_the_sweep_keeps_the_marked_stage_and_names_the_lookup() {
    use std::os::fd::AsFd;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-swept", 0o700);
    let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
    put(&path, V2);
    put(&staged, V2);
    let held = std::fs::File::open(&directory).unwrap();
    let log = FileLog::new(path.clone()).unwrap();
    super::OWNER_ERRNO.set(Some(libc::ENOENT));
    let kept: Vec<String> = log
        .swept(held.as_fd())
        .1
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(super::OWNER_ERRNO.take(), None, "the lookup ran");
    let stands = [&path, &staged].map(|file| std::fs::read(file).unwrap() == V2);
    let cleared = log.swept(held.as_fd()).1.len();
    let left = (staged.exists(), std::fs::read(&path).unwrap() == V2);
    std::fs::remove_dir_all(&directory).unwrap();
    let named = "kept the staging entry \"mark.tmp\": its read failed: it holds marks and the lookup of the log's \
                 user at /proc/self failed: No such file or directory (os error 2)";
    assert_eq!(
        (kept, stands),
        (vec![named.to_owned()], [true, true]),
        "(the reports, the log and the stage hold their bytes)"
    );
    assert_eq!(
        (cleared, left),
        (0, (false, true)),
        "control: the sweep behind a lookup that passes"
    );
}

/// A reload reads its file as a load does: a read that returns fewer bytes than the length looked at ahead of
/// it refuses the file `InvalidData`. The file here holds a whole format 3 table and one byte more, which no
/// decode takes, and loses that byte behind the reload's look at its length, so the bytes the read returns are
/// a whole table. The reload refuses them and writes nothing: the file keeps the table's bytes and its inode,
/// and no staged sibling stands. A load of the file as it then stands returns the marks, and so does the next
/// reload.
#[test]
fn a_file_that_loses_its_tail_between_the_reload_s_look_at_its_length_and_its_read_is_refused_and_left()
 {
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-short", 0o700);
    let path = directory.join("mark");
    let mut long = V3.to_vec();
    long.push(0);
    put(&path, &long);
    let read = inode(&path);
    let tail = std::fs::File::options().write(true).open(&path).unwrap();
    super::SIZED.set(Some(Box::new(move || {
        tail.set_len(V3.len() as u64).unwrap();
    })));
    let mut log = FileLog::new(path.clone()).unwrap();
    let kind = |error: std::io::Error| error.kind();
    let reloaded = log.reload().map_err(kind);
    assert!(
        super::SIZED.take().is_none(),
        "the reload looked at the file's length"
    );
    assert_eq!(reloaded, Err(std::io::ErrorKind::InvalidData), "the reload");
    let left = (
        std::fs::read(&path).unwrap() == V3,
        inode(&path) == read,
        directory.join("mark.tmp").exists(),
    );
    assert_eq!(
        left,
        (true, true, false),
        "the table's bytes, the file's inode, and whether a staged sibling stands"
    );
    let expected = watermark(&committed());
    assert_eq!(
        log.load().map_err(kind).as_ref(),
        Ok(&expected),
        "a load of the file as it stands"
    );
    assert_eq!(
        log.reload().map_err(kind).as_ref(),
        Ok(&expected),
        "the next reload"
    );
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A whole record replaces whatever file its path names at its rename: the look at the record's name that a
/// converting reload asks of the writer is that reload's alone. A record over a path that another writer's file
/// took while the record staged its own, and one over a path renamed aside in the same window, return `Ok` and
/// leave the recorded marks at the path, where the reload of a format 2 file refuses both.
#[test]
fn a_record_replaces_whatever_file_its_path_names_at_its_rename() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-record", 0o700);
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

/// The record of a converting reload publishes, in the directory the writer opens, only where the record's name
/// there links the file the reload read. With the log's directory replaced behind the reload's read by one that
/// holds another log's file under the name, or none, the record is refused `NotFound`: the other directory keeps
/// its file, bytes and inode, and gains no entry, and the file read stands where its directory went. With the
/// directory as it stood the same record converts the file. The case drives the reload's record, `written` with
/// the file read, since the reload has no seam between its look at the path and the writer's open of the
/// directory.
#[test]
fn a_converting_reload_s_record_is_refused_in_a_directory_whose_entry_is_not_the_file_read() {
    let root = crate::scratch::own_dir(&temp_base(), "watermark-parent", 0o700);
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
        let owner = read.metadata().unwrap().uid();
        let recorded = crate::bind::HeldDirectory::containing(&path)
            .and_then(|(dir, name)| {
                super::written(
                    &dir,
                    name,
                    &marks,
                    slots,
                    super::Published::Over(&read),
                    owner,
                )
            })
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
/// the name behind that sync. The file each case wrote is read through a descriptor opened ahead of the reload
/// and keeps its bytes in every row, also where no name holds it behind the reload: behind a reload that
/// converted, and behind another writer's file renamed over the path. In the two rows of a file renamed over
/// the path ahead of the record's rename, the path names the other writer's file, by its inode and by its
/// contents. A file renamed over the path behind the
/// writer's look at the name it published at
/// refuses the reload `NotFound` as well, since a later load of the path reads that file. The control reloads
/// and leaves the format 3 file.
///
/// One row holds the window between the writer's look at the record's name and its publication. Another
/// log's file renamed over the path there, at the writer's rename step, is not replaced: the writer exchanges
/// its file with the entry at the path, finds the entry it displaced to be another file than the one the
/// reload read, and swaps the two names back. The reload refuses `NotFound`, the other file stands at the path
/// and nothing is staged.
#[test]
fn each_refusal_of_the_reload_stands_ahead_of_the_record_of_a_format_2_file() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::FileTypeExt;

    use super::{DECODED, Linked};
    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    use std::io::ErrorKind::{InvalidData, NotFound};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-refused", 0o700);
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
        let file = std::fs::File::options()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        // The inode of the other writer's file, where the case renames one over the path.
        let mut theirs_file = None;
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
                // file's write; its rename step stands between that look and its exchange with that name, and
                // its directory open behind its look at the name it published at.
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
                    theirs_file = Some(inode(&other));
                }
                let (from, to) = (from.clone(), to.clone());
                let (mut staging, mut done) = (false, false);
                let published = case == "renamed over";
                SCRIPT.set(Some(Script {
                    outcomes: Vec::new(),
                    reached: Vec::new(),
                    observe: Box::new(move |step| {
                        staging |= step == RecordStep::Create;
                        if staging && step == at && !done {
                            let converted =
                                std::fs::read(&to).is_ok_and(|bytes| bytes == converted());
                            assert_eq!(converted, published, "the path holds the converted file");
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
        // The file the case wrote, read through the descriptor opened ahead of the reload, whatever name holds
        // it behind the reload and where none does: a reload that converts unlinks it, and so does another
        // writer's file renamed over the path. Where the other writer's file took the path ahead of the
        // record's rename, the path is held to that file by its inode, apart from its contents.
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut &file, &mut bytes).unwrap();
        let kept = as_written(&bytes);
        drop(bytes);
        if matches!(case, "replaced ahead" | "replaced at the sync") {
            let named = Some(inode(&path));
            assert_eq!(named, theirs_file, "{case}: the file the path names");
        }
        let named = match std::fs::symlink_metadata(&path) {
            Err(_) => "nothing",
            Ok(meta) if meta.file_type().is_fifo() => "a fifo",
            Ok(meta) if meta.file_type().is_symlink() => "a link",
            Ok(_) => match std::fs::read(&path).unwrap() {
                bytes if bytes == converted() => "format 3",
                bytes if Ok(&bytes) == theirs.encode().as_ref() => "theirs",
                bytes if as_written(&bytes) => "as written",
                _ => "other bytes",
            },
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
            ("replaced ahead", refused(NotFound), true, false, "theirs"),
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
                true,
                false,
                "theirs"
            ),
            (
                "replaced at the rename",
                refused(NotFound),
                true,
                false,
                "theirs"
            ),
            ("renamed over", refused(NotFound), true, false, "theirs"),
            ("control", Ok(true), true, false, "format 3"),
        ],
        "each case: the reload, with its error's kind, none for a link at the path, and whether it names a \
         second hard link; whether the file the case wrote keeps its bytes; whether a staged sibling stands; \
         and what the path names behind the reload"
    );
}

#[test]
fn a_stop_inside_the_reload_s_record_of_a_table_filled_past_half_leaves_a_sibling_the_next_open_clears()
 {
    use std::cell::RefCell;
    use std::os::fd::AsFd;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-stop", 0o700);
    let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
    let marks: Vec<_> = (1..=40).rev().map(numbered).collect();
    let expected = unobserved(&marks);
    let source = encoded2(&marks, 70);
    let kind = |error: std::io::Error| error.kind();
    put(&path, &source);
    let sibling = Rc::new(RefCell::new(None));
    let (seen, named) = (Rc::clone(&sibling), staged.clone());
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if matches!(step, RecordStep::Rename) {
                *seen.borrow_mut() = std::fs::read(&named).ok();
            }
        }),
    }));
    let reloaded = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
    SCRIPT.set(None);
    assert_eq!(reloaded.as_ref(), Ok(&expected), "the reload");
    let sibling = sibling.borrow_mut().take();
    let sibling = sibling.expect("the staged sibling stands at the rename");
    let whole = expected.encode().unwrap();
    assert_eq!(
        (sibling.len(), whole.len()),
        (WIDE * (1 + 70), WIDE * (1 + 80)),
        "premise: the sibling keeps the source's slot count, which no whole record gives forty marks"
    );

    // The two files a stop between the link and the rename leaves.
    std::fs::remove_file(&path).unwrap();
    put(&path, &source);
    put(&staged, &sibling);
    let held = std::fs::File::open(&directory).unwrap();
    let mut log = FileLog::new(path.clone()).unwrap();
    let kept = log.swept(held.as_fd()).1.len();
    assert_eq!(
        (kept, staged.exists()),
        (0, false),
        "the sweep of the next open"
    );
    assert_eq!(
        log.reload().map_err(kind).as_ref(),
        Ok(&expected),
        "the reload behind the sweep"
    );
    let left = (std::fs::read(&path).unwrap() == sibling, staged.exists());
    assert_eq!(left, (true, false), "the file behind the reload");
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn the_table_a_reload_converts_at_an_odd_slot_count_or_under_half_full_decodes_and_loads() {
    let kind = |error: std::io::Error| error.kind();
    for (held, slots) in [(40, 71), (40, 81), (10, 100), (0, MIN_SLOTS)] {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-odd", 0o700);
        let path = directory.join("mark");
        let marks: Vec<_> = (1..=held).rev().map(numbered).collect();
        let expected = unobserved(&marks);
        put(&path, &encoded2(&marks, slots));
        let mut log = FileLog::new(path.clone()).unwrap();
        let reloaded = log.reload().map_err(kind);
        let converted = std::fs::read(&path).unwrap();
        let decoded = Watermark::decode(&converted);
        let loaded = log.load().map_err(kind);
        let again = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
        std::fs::remove_dir_all(&directory).unwrap();
        let case = format!("{held} marks in {slots} slots");
        assert_eq!(reloaded.as_ref(), Ok(&expected), "the reload: {case}");
        assert_eq!(
            (converted.len(), &converted[..WIDE]),
            (WIDE * (1 + slots), &header(3, slots)[..]),
            "a format 3 file of the source's slot count: {case}"
        );
        assert_eq!(decoded.as_ref(), Ok(&expected), "the decoder: {case}");
        assert_eq!(loaded.as_ref(), Ok(&expected), "a load: {case}");
        assert_eq!(again.as_ref(), Ok(&expected), "a second reload: {case}");
    }
}

#[test]
fn a_table_of_no_mark_decodes_at_the_count_a_record_writes_and_at_no_other_in_either_format() {
    let kind = |error: std::io::Error| error.kind();
    let directory = Removed(crate::scratch::own_dir(
        &temp_base(),
        "watermark-free",
        0o700,
    ));
    let path = directory.0.join("mark");
    let free2 = |slots: usize| -> Vec<u8> {
        let table = (0..slots).flat_map(|index| narrow(index, &[FREE]));
        header(2, slots).into_iter().chain(table).collect()
    };
    let least = format3([], MIN_SLOTS);
    let mut log = FileLog::new(path.clone()).unwrap();
    log.record(&Watermark::default()).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), least, "a record of no mark");
    let (entry, held, _) = numbered(1);
    let key = Key::Shard(shard(1));
    let mut raised = Watermark::default();
    assert_eq!(raised.observe(key, (held.version, held.value)), Ok(true));
    log.raise(&raised, &[key]).unwrap();
    let in_place = std::fs::read(&path).unwrap();
    assert_eq!(
        (
            in_place.len(),
            Watermark::decode(&in_place).map(|mark| mark.marks.contains_key(&entry))
        ),
        (least.len(), Ok(true)),
        "a raise over the table of no mark keeps its count and fills a slot"
    );
    std::fs::remove_file(&path).unwrap();
    put(&path, &free2(MIN_SLOTS));
    let converted = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
    assert_eq!(converted, Ok(Watermark::default()), "the conversion");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        least,
        "a conversion of a source of no mark keeps the source's count"
    );
    let refused = Err(CodecError::Length);
    for slots in [MIN_SLOTS + 1, 2 * MIN_SLOTS] {
        assert_eq!(
            Watermark::decode(&free2(slots)),
            refused,
            "format 2, {slots} free slots"
        );
        assert_eq!(
            Watermark::decode(&format3([], slots)),
            refused,
            "format 3, {slots} free slots"
        );
    }
    std::fs::remove_file(&path).unwrap();
    let over = free2(MIN_SLOTS + 1);
    put(&path, &over);
    let unconverted = FileLog::new(path.clone()).unwrap().reload().map_err(kind);
    assert_eq!(unconverted, Err(std::io::ErrorKind::InvalidData));
    assert_eq!(
        std::fs::read(&path).unwrap(),
        over,
        "the refused source stands"
    );
}

/// `FileLog::swept` removes the stage when a format 2 or format 3 log has the same marks and slot count. When the
/// marks or slot count differ, the sweep keeps the stage and reports its name.
#[test]
fn the_sweep_keeps_a_stage_in_a_converted_table_s_layout_beside_a_log_of_other_marks_or_another_slot_count()
 {
    use std::os::fd::AsFd;

    let marks: Vec<_> = (1..=40).map(numbered).collect();
    let stage = unobserved(&marks).encoded(70);
    let mut raised = marks.clone();
    raised[7].1.version = Version::new(900).unwrap();
    let rows = [
        ("the same marks in format 2", encoded2(&marks, 70), true),
        ("the same marks in format 3", stage.clone(), true),
        ("one mark fewer", encoded2(&marks[..39], 70), false),
        ("one mark at a later version", encoded2(&raised, 70), false),
        ("two slots more", encoded2(&marks, 72), false),
    ];
    for (case, beside, removed) in rows {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-beside", 0o700);
        let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
        put(&path, &beside);
        put(&staged, &stage);
        let held = std::fs::File::open(&directory).unwrap();
        let log = FileLog::new(path.clone()).unwrap();
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let left = (staged.exists(), std::fs::read(&path).unwrap() == beside);
        std::fs::remove_dir_all(&directory).unwrap();
        let named = "kept the staging entry \"mark.tmp\": bytes its record's proof refuses";
        let expected = match removed {
            true => (Vec::new(), (false, true)),
            false => (vec![named.to_owned()], (true, true)),
        };
        assert_eq!(
            (kept, left),
            expected,
            "(the reports, (the stage stands, the log holds its bytes)): {case}"
        );
    }
}

#[test]
fn the_open_takes_a_stage_that_a_writer_of_format_2_left_and_keeps_every_observation() {
    use std::os::fd::AsFd;

    let marks: Vec<_> = (1..=40).map(numbered).collect();
    let earlier = &marks[..38];
    let (wide, narrow) = (encoded3(&marks, 70), encoded2(&marks, 70));
    let rows = [
        (
            "a conversion stopped behind its stage's link",
            wide.clone(),
            ("mark.tmp", narrow.clone()),
            Ok(watermark(&marks)),
        ),
        (
            "a conversion stopped behind its move, ahead of its exchange",
            wide.clone(),
            ("mark.displaced", narrow.clone()),
            Ok(watermark(&marks)),
        ),
        (
            "a conversion stopped behind its exchange, ahead of its unlink",
            narrow,
            ("mark.displaced", wide),
            Err(std::io::ErrorKind::AlreadyExists),
        ),
        (
            "a record stopped behind its stage's link",
            encoded2(earlier, 76),
            ("mark.tmp", encoded2(&marks, 80)),
            Ok(unobserved(earlier)),
        ),
    ];
    let observed = |mark: &Watermark| {
        let marks = mark.marks.values();
        marks.filter(|mark| mark.seen.0.is_some()).count()
    };
    assert_eq!(
        (rows.each_ref()).map(|row| row.3.as_ref().map_or(0, observed)),
        [27, 27, 0, 0],
        "premise: the observations each open returns"
    );
    for (case, beside, (name, left_behind), expected) in rows {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-bridge-stage", 0o700);
        let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
        put(&path, &beside);
        put(&directory.join(name), &left_behind);
        let held = std::fs::File::open(&directory).unwrap();
        let mut log = FileLog::new(path.clone()).unwrap();
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let swept = (kept, staged.exists());
        let reloaded = log.reload().map_err(|error| error.kind());
        let left = std::fs::read(&path).unwrap();
        let aside = std::fs::read(directory.join(name)).ok();
        let entries = std::fs::read_dir(&directory).unwrap().count();
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(swept, (Vec::new(), false), "{case}: the sweep");
        assert_eq!(reloaded, expected, "{case}: the reload");
        let Ok(expected) = expected else {
            // The file that holds the observations stands beside the log, each with the bytes laid there.
            assert_eq!((left, aside), (beside, Some(left_behind)), "{case}");
            continue;
        };
        assert_eq!(
            (Watermark::decode(&left).as_ref(), &left[4..6], entries),
            (Ok(&expected), &[0, 3][..], 1),
            "{case}: the log's marks, its format version, the directory's entries"
        );
    }
}

/// The removal cases model `mark.tmp` left by an interrupted format 3 record or conversion.
#[test]
fn the_sweep_removes_a_format_3_stage_in_a_layout_its_writer_stages_and_keeps_any_other() {
    use std::os::fd::AsFd;

    use crate::bind::record_step::{RecordStep, scripted_run};

    let marks: Vec<_> = (1..=40).map(numbered).collect();
    let earlier = &marks[..38];
    let reversed: Vec<_> = marks.iter().rev().cloned().collect();
    let unobserved: Vec<_> = marks
        .iter()
        .map(|(entry, mark, _)| (*entry, mark.clone(), Observed::No))
        .collect();
    let (recorded, converted) = (encoded3(&marks, 80), encoded3(&unobserved, 70));
    let observed = encoded3(&marks, 70);
    let named_alone: Vec<_> = (1..=40)
        .map(|n| {
            let (entry, mark, _) = numbered(n);
            let named = NamedCheckpoint {
                slot: n,
                session: u64::from(n) << 32,
                capture: n,
                units: 1,
            };
            (entry, mark, Observed::Named(n, named))
        })
        .collect();
    let unnamed_alone: Vec<_> = marks
        .iter()
        .zip(1..)
        .map(|((entry, mark, _), n)| (*entry, mark.clone(), Observed::Unnamed(n, n % 2)))
        .collect();
    let (named_alone, unnamed_alone) = (encoded3(&named_alone, 70), encoded3(&unnamed_alone, 70));
    let attempts = |attempts: u32| {
        let mut table = marks.clone();
        table[1].2 = Observed::Unnamed(2, attempts);
        encoded3(&table, 80)
    };
    let (most, excess) = (attempts(ATTEMPTS_MAX), attempts(ATTEMPTS_MAX + 1));
    for (what, table) in [
        ("named observations alone", &named_alone),
        ("unnamed observations alone", &unnamed_alone),
        ("one attempt above a shard record's most", &excess),
    ] {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-live", 0o700);
        put(&directory.join("mark"), table);
        let loaded = FileLog::new(directory.join("mark")).unwrap().load();
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(
            loaded
                .map(|mark| mark.unobserved())
                .map_err(|error| error.to_string()),
            Ok(watermark(&unobserved)),
            "premise: as a live log, the table of {what} loads the forty marks"
        );
    }
    let mut unadopted = marks.clone();
    assert!(
        unadopted[3].1.adopted.take().is_some(),
        "the fourth mark adopted a checkpoint"
    );
    let mut torn = recorded.clone();
    torn[WIDE + 20] ^= 1;
    let mut later = recorded.clone();
    later[..SLOT].copy_from_slice(&header(4, 80)[..SLOT]);
    let rows = [
        (
            "a stopped record's table beside a format 3 log of earlier marks",
            recorded.clone(),
            encoded3(earlier, 76),
            true,
        ),
        (
            "a stopped record's table beside a format 2 log of earlier marks",
            recorded,
            encoded2(earlier, 76),
            true,
        ),
        (
            "a stopped conversion's seventy slots beside the format 2 log of these marks in seventy slots",
            converted.clone(),
            encoded2(&marks, 70),
            true,
        ),
        (
            "seventy slots that hold observations beside the format 2 log of these marks in seventy slots",
            observed,
            encoded2(&marks, 70),
            false,
        ),
        (
            "seventy slots whose observations are all named beside the format 2 log of these marks",
            named_alone,
            encoded2(&marks, 70),
            false,
        ),
        (
            "seventy slots whose observations are all unnamed beside the format 2 log of these marks",
            unnamed_alone,
            encoded2(&marks, 70),
            false,
        ),
        (
            "seventy slots beside a format 2 log of these marks with one adopted checkpoint gone",
            converted.clone(),
            encoded2(&unadopted, 70),
            false,
        ),
        (
            "seventy slots beside a format 2 log of other marks in seventy slots",
            converted.clone(),
            encoded2(earlier, 70),
            false,
        ),
        (
            "seventy slots beside the format 2 log of these marks in seventy-two slots",
            converted,
            encoded2(&marks, 72),
            false,
        ),
        (
            "a record's table whose observation holds the most attempts a shard record can",
            most,
            encoded2(earlier, 76),
            true,
        ),
        (
            "a record's table whose observation holds one attempt more than a shard record can",
            excess,
            encoded2(earlier, 76),
            false,
        ),
        (
            "a record's table with its marks against key order",
            encoded3(&reversed, 80),
            encoded2(earlier, 76),
            false,
        ),
        (
            "a record's table with one changed byte in its first slot",
            torn,
            encoded2(earlier, 76),
            false,
        ),
        (
            "a record's table under a header of version 4",
            later,
            encoded2(earlier, 76),
            false,
        ),
    ];
    for (case, stage, beside, removed) in rows {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-other", 0o700);
        let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
        put(&path, &beside);
        put(&staged, &stage);
        let held = std::fs::File::open(&directory).unwrap();
        let log = FileLog::new(path.clone()).unwrap();
        let (kept, reached) = scripted_run(&[], |_| (), || log.swept(held.as_fd()).1);
        let kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
        let reached: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
        let stands = std::fs::read(&staged).ok().map(|bytes| bytes == stage);
        let left = (stands, std::fs::read(&path).unwrap() == beside);
        std::fs::remove_dir_all(&directory).unwrap();
        let named = "kept the staging entry \"mark.tmp\": bytes its record's proof refuses";
        let written_back = vec![
            RecordStep::Write,
            RecordStep::FileSync,
            RecordStep::Unlink,
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync,
        ];
        let expected = match removed {
            true => (Vec::new(), written_back, (None, true)),
            false => (vec![named.to_owned()], Vec::new(), (Some(true), true)),
        };
        assert_eq!(
            (kept, reached, left),
            expected,
            "(the reports, the steps in order, (the stage holds its bytes, the log holds its bytes)): {case}"
        );
    }
}

#[test]
fn a_staged_log_whose_mount_is_not_the_directory_s_is_kept_with_nothing_read_or_written() {
    use std::os::fd::AsFd;

    use crate::bind::record_step::scripted_run;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-stage-mount", 0o700);
    let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
    put(&path, V2);
    put(&staged, V2);
    let held = std::fs::File::open(&directory).unwrap();
    let log = FileLog::new(path.clone()).unwrap();
    let sweep = || {
        let (kept, reached) = scripted_run(&[], |_| (), || log.swept(held.as_fd()).1);
        let misplaced: Vec<_> = kept
            .iter()
            .map(crate::bind::KeptStaging::misplaced)
            .collect();
        (misplaced, reached.is_empty(), staged.exists())
    };
    crate::bind::UNREAD.set(Some(libc::EIO));
    let unread = sweep();
    let untaken = crate::bind::UNREAD.take();
    let placed = sweep();
    let stands = std::fs::read(&path).unwrap() == V2;
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        untaken, None,
        "premise: the sweep's look at the stage compared the mounts"
    );
    assert_eq!(
        (unread, placed, stands),
        ((vec![true], true, true), (Vec::new(), false, false), true),
        "a sweep whose comparison of the stage's mount fails, and one whose comparison passes: (each kept entry, \
         as whether its placement kept it; whether the sweep reached no write, sync or unlink; whether the \
         stage stands); whether the log keeps its bytes"
    );
}

/// `FileLog::load` and `FileLog::reload` attach `UnreadFormat` when a complete header has the expected magic, a
/// valid digest, and version 1 or 4.
#[test]
fn a_load_and_a_reload_name_an_unread_version_behind_the_header_s_digest_and_magic_alone() {
    use std::os::fd::AsFd;

    use super::UnreadFormat;

    let under = |file: &[u8], version: u16| {
        let mut out = file.to_vec();
        out[..SLOT].copy_from_slice(&header(version, 64)[..SLOT]);
        out
    };
    let mut field = V2.to_vec();
    field[5] = 4;
    let mut magic = b"WMRX".to_vec();
    magic.extend(4u16.to_be_bytes());
    magic.extend(64u32.to_be_bytes());
    magic.resize(32, 0);
    let digest = Sha256::digest(&magic);
    magic.extend(digest);
    magic.extend(&V3[SLOT..]);
    let above = "format version 4, this build reads versions 2 and 3";
    let below = "format version 1, this build reads versions 2 and 3";
    let rows = [
        ("a format 3 file under version 4", under(V3, 4), Some(above)),
        ("a format 2 file under version 1", under(V2, 1), Some(below)),
        (
            "the header of version 4 alone",
            header(4, 64)[..SLOT].to_vec(),
            Some(above),
        ),
        ("version 4 under the digest of version 2", field, None),
        ("version 4 under its digest and another magic", magic, None),
        (
            "a format 2 file cut inside its header",
            V2[..63].to_vec(),
            None,
        ),
    ];
    for (case, file, unread) in rows {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-unread", 0o700);
        let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
        put(&path, &file);
        let mut log = FileLog::new(path.clone()).unwrap();
        let told = |error: std::io::Error| {
            let cause = UnreadFormat::of(&error).map(|cause| cause.to_string());
            let condition = super::Unloaded::of(&error);
            (error.kind(), cause, condition, error.to_string())
        };
        let loaded = log.load().map_err(told);
        let reloaded = log.reload().map_err(told);
        put(&staged, V2);
        let held = std::fs::File::open(&directory).unwrap();
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let stands = (
            std::fs::read(&path).unwrap() == file,
            std::fs::read(&staged).unwrap() == V2,
        );
        std::fs::remove_dir_all(&directory).unwrap();
        let text = unread.unwrap_or("invalid data").to_owned();
        let refused = Err((
            std::io::ErrorKind::InvalidData,
            unread.map(str::to_owned),
            unread.is_none().then_some(super::Unloaded::Decode),
            text.clone(),
        ));
        let report = format!(
            "kept the staging entry \"mark.tmp\": its read failed: it holds marks and the log \"mark\" beside \
             it does not load: {text}"
        );
        assert_eq!(
            (loaded, reloaded, kept, stands),
            (refused.clone(), refused, vec![report], (true, true)),
            "(the load, the reload, the sweep's reports, (the log and the stage hold their bytes)): {case}"
        );
    }
}

/// For files larger than `LOAD_LIMIT`, `FileLog::load` and `FileLog::reload` give an unread format version in the
/// header precedence over the size error.
#[test]
fn a_log_past_the_longest_read_file_names_an_unread_version_from_its_header() {
    use std::os::fd::AsFd;

    use super::UnreadFormat;

    let above = "format version 4, this build reads versions 2 and 3";
    let mut field = header(2, 64)[..SLOT].to_vec();
    field[5] = 4;
    let mut magic = b"WMRX".to_vec();
    magic.extend(4u16.to_be_bytes());
    magic.extend(64u32.to_be_bytes());
    magic.resize(32, 0);
    let digest = Sha256::digest(&magic);
    magic.extend(digest);
    let rows = [
        ("version 4", header(4, 64)[..SLOT].to_vec(), Some(above)),
        ("version 3", header(3, 64)[..SLOT].to_vec(), None),
        ("version 2", header(2, 64)[..SLOT].to_vec(), None),
        ("version 4 under the digest of version 2", field, None),
        ("version 4 under its digest and another magic", magic, None),
    ];
    for (version, headed_by, unread) in rows {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-long", 0o700);
        let path = directory.join("mark");
        put(&path, &headed_by);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_len(LOAD_LIMIT + 1).unwrap();
        drop(file);
        let mut log = FileLog::new(path.clone()).unwrap();
        let told = |error: std::io::Error| {
            let cause = UnreadFormat::of(&error).map(|cause| cause.to_string());
            (error.kind(), cause, super::Unloaded::of(&error))
        };
        let before = crate::instrument::allocated_bytes();
        let loaded = log.load().map(|_| ()).map_err(told);
        let reloaded = log.reload().map(|_| ()).map_err(told);
        let taken = crate::instrument::allocated_bytes().wrapping_sub(before);
        let length = std::fs::metadata(&path).unwrap().len();
        let mut head = [0; SLOT];
        let read = std::fs::File::open(&path).unwrap();
        std::os::unix::fs::FileExt::read_exact_at(&read, &mut head, 0).unwrap();
        let headed = head[..] == headed_by[..];
        put(&directory.join("mark.tmp"), V2);
        let held = std::fs::File::open(&directory).unwrap();
        let swept: Vec<String> = (log.swept(held.as_fd()).1.iter())
            .map(ToString::to_string)
            .collect();
        std::fs::remove_dir_all(&directory).unwrap();
        let refused = Err((
            std::io::ErrorKind::InvalidData,
            unread.map(str::to_owned),
            unread.is_none().then_some(super::Unloaded::Length),
        ));
        assert_eq!(
            (loaded, reloaded, length, headed),
            (refused.clone(), refused, LOAD_LIMIT + 1, true),
            "(the load, the reload, the file's length, the header holds its bytes): {version}"
        );
        let report = format!(
            "kept the staging entry \"mark.tmp\": its read failed: it holds marks and the log \"mark\" beside \
             it does not load: {}",
            unread.unwrap_or("invalid data")
        );
        assert_eq!(
            swept,
            [report],
            "the sweep's report of a marked stage beside the log: {version}"
        );
        assert!(
            taken < 1 << 20,
            "{version}: the two calls took {taken} bytes"
        );
    }
}

#[test]
fn a_failed_header_read_of_a_log_past_the_longest_read_file_is_a_read_failure_and_a_cut_file_keeps_the_size_refusal()
 {
    use super::{HEADER_ERRNO, SIZED, Unloaded, UnreadFormat};

    let long = |name: &str| {
        let directory = crate::scratch::own_dir(&temp_base(), name, 0o700);
        let path = directory.join("mark");
        put(&path, &header(4, 64)[..SLOT]);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_len(LOAD_LIMIT + 1).unwrap();
        (directory, path, file)
    };
    let told = |error: std::io::Error| {
        let cause = (Unloaded::of(&error), UnreadFormat::of(&error).is_some());
        (error.kind(), error.raw_os_error(), cause)
    };
    let unread = std::io::Error::from_raw_os_error(libc::EIO).kind();
    let other = std::io::ErrorKind::Other;
    for (errno, kind, carried) in [
        (libc::EIO, unread, Some(libc::EIO)),
        (libc::ENOENT, other, None),
    ] {
        let (directory, path, _file) = long("watermark-long-header");
        let mut log = FileLog::new(path.clone()).unwrap();
        HEADER_ERRNO.set(Some(errno));
        let loaded = log.load().map(|_| ()).map_err(told);
        let read = HEADER_ERRNO.take().is_none();
        HEADER_ERRNO.set(Some(errno));
        let reloaded = log.reload().map(|_| ()).map_err(told);
        let length = std::fs::metadata(&path).unwrap().len();
        std::fs::remove_dir_all(&directory).unwrap();
        let failure = Err((kind, carried, (None, false)));
        assert_eq!(
            (read, loaded, reloaded, length),
            (true, failure, failure, LOAD_LIMIT + 1),
            "(the load read the header, the load, the reload, the file's length): errno {errno}"
        );
    }
    let (directory, path, file) = long("watermark-long-cut");
    SIZED.set(Some(Box::new(move || {
        file.set_len(SLOT as u64 / 2).unwrap()
    })));
    let mut log = FileLog::new(path.clone()).unwrap();
    let reloaded = log.reload().map(|_| ()).map_err(told);
    let looked = SIZED.take().is_none();
    let length = std::fs::metadata(&path).unwrap().len();
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        (looked, reloaded, length),
        (
            true,
            Err((
                std::io::ErrorKind::InvalidData,
                None,
                (Some(Unloaded::Length), false)
            )),
            SLOT as u64 / 2
        ),
        "(the reload looked at the length, the reload, the cut file's length)"
    );
}

#[test]
fn a_log_restored_during_a_reload_stands_at_the_displaced_name_and_refuses_each_later_start() {
    use std::io::ErrorKind::{AlreadyExists, NotFound};
    use std::os::fd::AsFd;

    use crate::bind::record_step::{RecordStep, scripted_run};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-restored", 0o700);
    let [path, staged, displaced, restored] =
        ["mark", "mark.tmp", "mark.displaced", "restored"].map(|name| directory.join(name));
    let marked = |version: u32| {
        let at = (Version::new(version.into()).unwrap(), (1, version));
        let mut marks = Watermark::default();
        assert_eq!(marks.observe(Key::Shard(shard(1)), at), Ok(true));
        marks.encode().unwrap()
    };
    let (older, newer) = (marked(3), marked(4));
    put(&path, &older);
    put(&restored, &newer);
    let stood = inode(&restored);
    let start = || {
        let held = std::fs::File::open(&directory).unwrap();
        let mut log = FileLog::new(path.clone()).unwrap();
        let kept = log.swept(held.as_fd()).1.len();
        let refused = log.reload().map(drop).map_err(|error| {
            let named = error
                .to_string()
                .contains("the displaced name \"mark.displaced\"");
            (error.kind(), named)
        });
        let stands = displaced.exists() && inode(&displaced) == stood;
        let bytes = [&path, &displaced].map(|name| std::fs::read(name).ok());
        (kept, refused, stands, bytes, staged.exists())
    };
    let (from, to, mut once) = (restored.clone(), path.clone(), true);
    let restore = move |step| {
        if step == RecordStep::Probe && std::mem::take(&mut once) {
            std::fs::rename(&from, &to).unwrap();
        }
    };
    let (first, _) = scripted_run(&[], restore, start);
    let later = [start(), start()];
    std::fs::remove_dir_all(&directory).unwrap();
    let left = || (true, [Some(older.clone()), Some(newer.clone())], false);
    let row = |kind| {
        let (stands, bytes, staged) = left();
        (0, Err((kind, true)), stands, bytes, staged)
    };
    assert_eq!(
        first,
        row(NotFound),
        "the start inside whose reload the restore lands"
    );
    assert_eq!(
        later,
        [row(AlreadyExists), row(AlreadyExists)],
        "each later start: (the entries its sweep keeps; its refusal, and whether the text names the displaced \
         name; whether the restored log stands there by its inode; the bytes at the log's name and at the \
         displaced name; whether a staging entry stands)"
    );
}

/// The file that a reload read is synced ahead of every step that gives up what it holds: the removal of the displaced
/// file, and the link of the copy or of the conversion's stage. A raise cut ahead of its own sync leaves a slot that
/// the page cache alone holds, and a copy that is synced by itself would then stand beside an older slot on the device.
/// No other file is open at the first step, so its sync is that file's. Where it fails the open ends there, with both
/// files as they were laid.
#[test]
fn the_file_a_reload_read_is_synced_ahead_of_the_displaced_file_s_removal_and_of_its_own_copy() {
    use crate::bind::record_step::{
        RecordStep::{
            self, Create, DirectoryOpen, DirectorySync, Exchange, FileSync, Link, Probe, Rename,
            Unlink, Write,
        },
        Scripted, scripted_run,
    };

    let rows: [(&str, &[u8], &[RecordStep]); 2] = [
        (
            "format 3",
            V3,
            &[
                FileSync,
                Unlink,
                Create,
                Write,
                FileSync,
                Link,
                Exchange,
                Probe,
                Unlink,
                DirectoryOpen,
                DirectorySync,
            ],
        ),
        (
            "format 2",
            V2,
            &[
                FileSync,
                Unlink,
                DirectoryOpen,
                DirectorySync,
                Create,
                Write,
                FileSync,
                Link,
                Rename,
                Exchange,
                Probe,
                Unlink,
                DirectoryOpen,
                DirectorySync,
            ],
        ),
    ];
    for (format, log, steps) in rows {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-source", 0o700);
        let [path, displaced] = ["mark", "mark.displaced"].map(|name| directory.join(name));
        put(&path, log);
        put(&displaced, log);
        let reload = || FileLog::new(path.clone()).unwrap().reload().ok();
        let failed = [(FileSync, Scripted::Errno(libc::EIO))];
        let (refused, reached) = scripted_run(&failed, |_| (), reload);
        let reached = reached.into_iter().map(|(step, _)| step);
        let left = [&path, &displaced].map(|name| std::fs::read(name).unwrap() == log);
        assert_eq!(
            (refused, reached.collect::<Vec<_>>(), left),
            (None, vec![FileSync], [true; 2]),
            "{format}: a sync that fails"
        );
        let (reloaded, reached) = scripted_run(&[], |_| (), reload);
        let reached: Vec<_> = reached.into_iter().map(|(step, _)| step).collect();
        std::fs::remove_dir_all(&directory).unwrap();
        assert!(reloaded.is_some(), "{format}: the reload");
        assert_eq!(reached, steps, "{format}: the reload's steps");
    }
}

/// PRESENCE-KEPT over the stops of an open, its sweep and its reload, from a log of each format. The open is stopped
/// ahead of each of its steps, where the three names hold what a crash there leaves, and it is run with each of its
/// steps failing, those among them that it takes behind an earlier failure alone. Each set of files found that way is
/// opened in turn, until no open gives a new one; a power cut ahead of the directory's sync leaves an earlier one of
/// these sets. In every set the file at the displaced name holds the log's marks, and the log's observations or none.
/// Each open that returns a log, a step failed or not, returns the log's marks and leaves the log alone in the
/// directory, so no raise of a client meets a displaced file.
#[test]
fn each_stop_of_an_open_leaves_a_displaced_file_with_the_log_s_observations_or_none() {
    use std::cell::RefCell;
    use std::os::fd::AsFd;
    use std::rc::Rc;

    use crate::bind::record_step::{Scripted, scripted_run};

    type Files = [Option<Vec<u8>>; 3];
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-stops", 0o700);
    let names = ["mark", "mark.tmp", "mark.displaced"].map(|name| directory.join(name));
    let look = {
        let names = names.clone();
        move || -> Files { names.each_ref().map(|name| std::fs::read(name).ok()) }
    };
    let lay = |files: &Files| {
        for (name, file) in names.iter().zip(files) {
            std::fs::remove_file(name).ok();
            file.iter().for_each(|bytes| put(name, bytes));
        }
    };
    let open = || {
        let held = std::fs::File::open(&directory).unwrap();
        let mut log = FileLog::new(names[0].clone()).unwrap();
        let kept = log.swept(held.as_fd()).1;
        kept.is_empty().then(|| log.reload().ok()).flatten()
    };
    // The files by what they hold: format 2, format 3 with the observations, and the conversion's format 3.
    let told = |files: &Files| {
        files.each_ref().map(|file| match file.as_deref() {
            None => "-",
            Some(V2) => "2",
            Some(V3) => "3",
            Some(bytes) if bytes == converted() => "converted",
            Some(_) => "other",
        })
    };
    let rows = [
        (V3, vec![["3", "-", "-"], ["3", "-", "3"]]),
        (
            V2,
            vec![
                ["2", "-", "-"],
                ["2", "-", "converted"],
                ["2", "converted", "-"],
                // The removal of the displaced file failed, and the open was stopped behind its stage's link.
                ["2", "converted", "converted"],
                ["converted", "-", "-"],
                ["converted", "-", "2"],
                ["converted", "-", "converted"],
            ],
        ),
    ];
    for (log, expected) in rows {
        let mut found: Vec<Files> = vec![[Some(log.to_vec()), None, None]];
        let mut next = 0;
        while let Some(files) = found.get(next).cloned() {
            next += 1;
            let seen = Rc::new(RefCell::new(Vec::new()));
            let run = |outcomes: &[_]| {
                lay(&files);
                let (seen, look) = (Rc::clone(&seen), look.clone());
                scripted_run(outcomes, move |_| seen.borrow_mut().push(look()), open)
            };
            let held = Watermark::decode(files[0].as_ref().unwrap()).unwrap();
            // Each play scripts the steps up to its last failure, and the next ones fail a later step of its trace.
            let mut plays: Vec<Vec<(_, Scripted)>> = vec![Vec::new()];
            while let Some(play) = plays.pop() {
                let (opened, steps) = run(&play);
                let left = look();
                let taken = told(&left)[1..] != ["-", "-"];
                assert!(
                    opened.is_some() || !play.is_empty(),
                    "{:?}: the open with no step failed",
                    told(&files)
                );
                if let Some(opened) = opened {
                    assert_eq!(opened, held, "{:?}, {play:?}: the marks", told(&files));
                    assert!(!taken, "{:?}, {play:?}: {:?}", told(&files), told(&left));
                }
                seen.borrow_mut().push(left);
                let passed = |(step, outcome): &(_, Option<Scripted>)| {
                    (*step, outcome.unwrap_or(Scripted::Pass))
                };
                for at in play.len()..steps.len() {
                    let mut next: Vec<_> = steps[..at].iter().map(passed).collect();
                    next.push((steps[at].0, Scripted::Errno(libc::EIO)));
                    plays.push(next);
                }
            }
            for files in seen.take() {
                if !found.contains(&files) {
                    found.push(files);
                }
            }
        }
        for files in &found {
            let [Some(log), _, Some(displaced)] = files else {
                continue;
            };
            let [log, displaced] = [log, displaced].map(|file| Watermark::decode(file).unwrap());
            let marks = log.unobserved();
            assert_eq!(
                displaced.unobserved(),
                marks,
                "{:?}: the marks",
                told(files)
            );
            assert!(
                displaced == log || displaced == marks,
                "{:?}: the displaced file's observations",
                told(files)
            );
        }
        let mut found: Vec<_> = found.iter().map(told).collect();
        found.sort_unstable();
        assert_eq!(
            found, expected,
            "the files at the log's name, its staging name and its displaced name"
        );
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// PRESENCE-KEPT over the log and the file at its displaced name, which hold one shard record's mark and no
/// adopted checkpoint. Where the displaced file holds an observation that the log does not hold at the same
/// version, two starts in a row refuse, and both files stand as they were laid: the log holds none or another one,
/// or one at a later version, or is of format 2. Otherwise the start loads the log's own mark and removes the
/// displaced file, whose observation is the log's or none.
#[test]
fn a_displaced_log_stands_while_it_holds_an_observation_that_the_log_lacks() {
    use std::io::ErrorKind::AlreadyExists;
    use std::os::fd::AsFd;

    let one = |version, observed| {
        let held = mark(version, (4, 6), None);
        [(Entry::Shard(shard(2)), held, observed)]
    };
    let log = |version, observed| encoded3(&one(version, observed), 64);
    let named = |slot| {
        let checkpoint = NamedCheckpoint {
            slot,
            session: (4 << 32) | 2,
            capture: 1,
            units: 4,
        };
        Observed::Named(4, checkpoint)
    };
    let (none, unnamed) = (Observed::No, Observed::Unnamed(4, 6));
    let rows = [
        (
            "a named one, and none",
            log(3, none),
            log(3, named(1)),
            false,
        ),
        (
            "an unnamed one, and none",
            log(3, none),
            log(3, unnamed),
            false,
        ),
        (
            "another than the log's",
            log(3, named(2)),
            log(3, named(1)),
            false,
        ),
        (
            "an unnamed one of another E than the log's, each beside the same mark",
            log(3, Observed::Unnamed(4, 1)),
            log(3, unnamed),
            false,
        ),
        (
            "none, and one in the log",
            log(3, named(1)),
            log(3, none),
            true,
        ),
        ("the log's own", log(3, named(1)), log(3, named(1)), true),
        (
            "one of an earlier version, and none",
            log(4, none),
            log(3, named(1)),
            false,
        ),
        (
            "one of an earlier version, and another in the log",
            log(4, named(1)),
            log(3, unnamed),
            false,
        ),
        (
            "one of an earlier version, and the same one in the log",
            log(4, named(1)),
            log(3, named(1)),
            false,
        ),
        (
            "none of an earlier version, and one in the log",
            log(4, named(1)),
            log(3, none),
            true,
        ),
        (
            "one beside a log of format 2",
            encoded2(&one(3, none), 64),
            log(3, named(1)),
            false,
        ),
        (
            "one beside a log of format 2 at a later version",
            encoded2(&one(4, none), 64),
            log(3, named(1)),
            false,
        ),
        (
            "none, beside a log of format 2",
            encoded2(&one(3, none), 64),
            log(3, none),
            true,
        ),
    ];
    for (case, live, aside, clears) in rows {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-recalled", 0o700);
        let [path, displaced] = ["mark", "mark.displaced"].map(|name| directory.join(name));
        put(&path, &live);
        put(&displaced, &aside);
        let laid = [&path, &displaced].map(|name| inode(name));
        let start = || {
            let held = std::fs::File::open(&directory).unwrap();
            let mut log = FileLog::new(path.clone()).unwrap();
            let kept = log.swept(held.as_fd()).1.len();
            (kept, log.reload().map_err(|error| error.kind()))
        };
        let starts = match clears {
            true => vec![start()],
            false => vec![start(), start()],
        };
        let left = [&path, &displaced].map(|name| std::fs::read(name).ok());
        let files = [&path, &displaced].map(|name| stands(name).then(|| inode(name)));
        std::fs::remove_dir_all(&directory).unwrap();
        let expected = match clears {
            true => vec![(0, Ok(Watermark::decode(&live).unwrap()))],
            false => vec![(0, Err(AlreadyExists)), (0, Err(AlreadyExists))],
        };
        assert_eq!(
            starts, expected,
            "{case}: (the entries the sweep keeps, the reload)"
        );
        match clears {
            true => assert_eq!(left[1], None, "{case}: the displaced name holds nothing"),
            false => assert_eq!(
                (left, files),
                ([Some(live), Some(aside)], laid.map(Some)),
                "{case}: the bytes at the log's name and at the displaced name, and the files laid there"
            ),
        }
    }
}

/// An older log is put back at the log's name behind a reload's read of the log's file and ahead of its clearing.
/// The file at the displaced name holds a mark between the two, and the log that covered it is gone: the reload
/// refuses and removes neither file that is left. The control is the same reload with nothing put back, which
/// removes the displaced file.
#[test]
fn a_log_put_back_behind_a_reload_s_read_leaves_the_displaced_log_in_place() {
    use std::io::ErrorKind::AlreadyExists;

    let log = |version| {
        encoded3(
            &[(
                Entry::Shard(shard(2)),
                mark(version, (4, 6), None),
                Observed::No,
            )],
            64,
        )
    };
    let [older, between, newer] = [2, 3, 4].map(log);
    for restores in [true, false] {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-put-back", 0o700);
        let [path, displaced, copy] =
            ["mark", "mark.displaced", "copy"].map(|name| directory.join(name));
        for (name, bytes) in [(&path, &newer), (&displaced, &between), (&copy, &older)] {
            put(name, bytes);
        }
        let mut log = FileLog::new(path.clone()).unwrap();
        let read = log.admitted().unwrap();
        if restores {
            std::fs::rename(&copy, &path).unwrap();
        }
        let finished = log.finished(read).map_err(|error| error.kind());
        let left = [&path, &displaced].map(|name| std::fs::read(name).ok());
        std::fs::remove_dir_all(&directory).unwrap();
        let expected = match restores {
            true => (
                Err(AlreadyExists),
                [Some(older.clone()), Some(between.clone())],
            ),
            false => (
                Ok(Watermark::decode(&newer).unwrap()),
                [Some(newer.clone()), None],
            ),
        };
        assert_eq!(
            (finished, left),
            expected,
            "an older log put back: {restores}: (the reload, the files at the log's name and the displaced name)"
        );
    }
}

/// A converting reload stages its marks with no observation, and a log that was converted since and has observed
/// holds every mark of such a stage. The sweep removes the stage and leaves the log's observations.
#[test]
fn the_sweep_removes_a_conversion_s_stage_beside_the_log_that_has_observed_since() {
    use std::os::fd::AsFd;

    let marks: Vec<_> = (1..=40).map(numbered).collect();
    let (stage, live) = (encoded3(&bare(&marks), 70), encoded3(&marks, 70));
    assert_ne!(stage, live, "premise: the log holds observations");
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-observed", 0o700);
    let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
    put(&path, &live);
    put(&staged, &stage);
    let held = std::fs::File::open(&directory).unwrap();
    let kept = FileLog::new(path.clone())
        .unwrap()
        .swept(held.as_fd())
        .1
        .len();
    let left = (staged.exists(), std::fs::read(&path).unwrap() == live);
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        (kept, left),
        (0, (false, true)),
        "(the entries kept, (the stage stands, the log holds its bytes))"
    );
}

#[test]
fn a_format_2_log_removed_behind_a_reload_s_looks_is_told_as_a_lost_log() {
    use crate::bind::Unconfirmed;
    use crate::bind::record_step::{RecordStep, scripted_run};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-lost", 0o700);
    let path = directory.join("mark");
    put(&path, V2);
    let lost = path.clone();
    let remove = move |step| {
        if step == RecordStep::Unlink {
            std::fs::remove_file(&lost).unwrap();
        }
    };
    let mut log = FileLog::new(path.clone()).unwrap();
    let (reloaded, _) = scripted_run(&[], remove, || log.reload());
    let refused = reloaded
        .map(drop)
        .map_err(|error| (error.kind(), Unconfirmed::of(&error)));
    let left = std::fs::read_dir(&directory).unwrap().count();
    std::fs::remove_dir_all(&directory).unwrap();
    let absent = (std::io::ErrorKind::NotFound, Some(Unconfirmed::Absent));
    assert_eq!(
        (refused, left),
        (Err(absent), 0),
        "(the reload; the entries left)"
    );
}

#[test]
fn the_sweep_keeps_an_unmarked_stage_beside_a_log_of_an_unread_version_or_one_whose_read_fails() {
    use std::os::fd::AsFd;

    use super::READ_ERRNO;

    let unmarked = Watermark::default().encode().unwrap();
    let unread = header(4, 64)[..SLOT].to_vec();
    let unproved = "bytes its record's proof refuses";
    let failed =
        "its read failed: the log \"mark\" beside it was not read: Input/output error (os error 5)";
    type Row<'a> = (&'a str, Option<&'a [u8]>, bool, Option<&'a str>);
    let rows: [Row<'_>; 4] = [
        ("a log this build reads", Some(V2), false, None),
        ("no log", None, false, None),
        ("a log of version 4", Some(&unread), false, Some(unproved)),
        (
            "a log whose read fails with EIO",
            Some(V2),
            true,
            Some(failed),
        ),
    ];
    for (case, file, fault, kept) in rows {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-unmarked-stage", 0o700);
        let (path, staged) = (directory.join("mark"), directory.join("mark.tmp"));
        if let Some(file) = file {
            put(&path, file);
        }
        put(&staged, &unmarked);
        let log = FileLog::new(path.clone()).unwrap();
        let held = std::fs::File::open(&directory).unwrap();
        READ_ERRNO.set(fault.then_some(libc::EIO));
        let (_, retained) = log.swept(held.as_fd());
        let reports: Vec<String> = retained.iter().map(ToString::to_string).collect();
        let took = READ_ERRNO.take().is_none();
        let stands = (
            file.is_none_or(|file| std::fs::read(&path).unwrap() == file),
            std::fs::read(&staged).ok(),
        );
        std::fs::remove_dir_all(&directory).unwrap();
        let expected = match kept {
            Some(cause) => (
                vec![format!("kept the staging entry \"mark.tmp\": {cause}")],
                (true, Some(unmarked.clone())),
            ),
            None => (Vec::new(), (true, None)),
        };
        assert_eq!(
            (reports, stands, took),
            (expected.0, expected.1, true),
            "(the sweep's reports, (the log holds its bytes, the stage's bytes where it stands), the sweep's \
             load took the fault): {case}"
        );
    }
}

#[test]
fn a_load_s_error_reads_as_a_known_state_an_unread_version_a_misplaced_file_or_a_failed_read() {
    use super::{LogReading, OWNER_ERRNO, READ_ERRNO, UnreadFormat};

    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        None,
        Read,
        Lookup,
        MountId,
        Link,
    }
    let mut torn = V2.to_vec();
    torn[70] ^= 1;
    let unread = header(4, 64)[..SLOT].to_vec();
    let version = LogReading::Unread(UnreadFormat { found: 4 });
    type Row<'a> = (&'a str, Option<&'a [u8]>, u32, Fault, LogReading);
    let rows: [Row<'_>; 9] = [
        ("no file", None, 0o600, Fault::None, LogReading::Known),
        (
            "a changed byte in a slot",
            Some(&torn),
            0o600,
            Fault::None,
            LogReading::Known,
        ),
        ("mode 0644", Some(V2), 0o644, Fault::None, LogReading::Known),
        (
            "a header of version 4",
            Some(&unread),
            0o600,
            Fault::None,
            version,
        ),
        (
            "a header of version 4 at mode 0644",
            Some(&unread),
            0o644,
            Fault::None,
            version,
        ),
        (
            "a read that fails with EIO",
            Some(V2),
            0o600,
            Fault::Read,
            LogReading::Failed,
        ),
        (
            "a lookup of the log's user that fails with ENOENT",
            Some(V2),
            0o600,
            Fault::Lookup,
            LogReading::Failed,
        ),
        (
            "a symbolic link at the log's name",
            Some(V2),
            0o600,
            Fault::Link,
            LogReading::Failed,
        ),
        (
            "a mount ID the kernel omits",
            Some(V2),
            0o600,
            Fault::MountId,
            LogReading::Misplaced,
        ),
    ];
    for (case, file, mode, fault, reading) in rows {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-reading", 0o700);
        let (path, target) = (directory.join("mark"), directory.join("target"));
        if let Some(file) = file {
            let placed = if fault == Fault::Link { &target } else { &path };
            put(placed, file);
            std::fs::set_permissions(placed, PermissionsExt::from_mode(mode)).unwrap();
        }
        if fault == Fault::Link {
            std::os::unix::fs::symlink(&target, &path).unwrap();
        }
        let mut log = FileLog::new(path.clone()).unwrap();
        let set = || match fault {
            Fault::Read => READ_ERRNO.set(Some(libc::EIO)),
            Fault::Lookup => OWNER_ERRNO.set(Some(libc::ENOENT)),
            Fault::MountId => crate::bind::UNREPORTED.set(libc::STATX_MNT_ID),
            Fault::None | Fault::Link => (),
        };
        let read = |loaded: std::io::Result<Watermark>| {
            let taken = (READ_ERRNO.take(), OWNER_ERRNO.take()) == (None, None);
            crate::bind::UNREPORTED.set(0);
            (
                loaded.map(|_| ()).map_err(|error| LogReading::of(&error)),
                taken,
            )
        };
        set();
        let loaded = read(log.load());
        set();
        let reloaded = read(log.reload());
        let entry = match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "none",
            Ok(entry) if entry.is_symlink() => "link",
            Ok(entry) if entry.is_file() => "file",
            _ => "other",
        };
        let expected = match (file, fault) {
            (None, _) => "none",
            (Some(_), Fault::Link) => "link",
            (Some(_), _) => "file",
        };
        let linked = fault != Fault::Link || std::fs::read_link(&path).unwrap() == target;
        let placed = if fault == Fault::Link { &target } else { &path };
        let stands = file.is_none_or(|file| std::fs::read(placed).unwrap() == file);
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(
            (loaded, reloaded, (entry, linked, stands)),
            (
                (Err(reading), true),
                (Err(reading), true),
                (expected, true, true)
            ),
            "((the load's reading, the load took the fault), the same of the reload, (the entry at the log's \
             name behind both calls, a link names its target, the file holds its bytes)): {case}"
        );
    }
}
