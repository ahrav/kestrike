//! Two clients keep an object of five pieces at a planned owner over simulated links: one saves it and one reads it.
//!
//! A [`Naming`] forms every key. The head holds the object's version, its length and the size of its pieces, each a
//! little-endian `u64`. A save puts the pieces and then the head. A key that the version before used as well is purged
//! through that version ahead of its put. A read gets the head and then the pieces, which it counts and names by the
//! head alone, and it gives no byte where their joined length is not the head's.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;

use sha2::{Digest, Sha256};

use super::{LARGEST, Round, SLOTS, Upload, Volume, WINDOW, get, lab, put, tenure};
use crate::host::Exit;
use crate::host::recover::Role;
use crate::net::link::LinkEnd;
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::net::{Client, GET_WINDOW, Kind, Outcome as Fetched, RequestId, UploadOutcome};

const PIECES: u64 = 5;

/// Four pieces of the largest object's size and a shorter fifth.
const LENGTH: usize = 4 * LARGEST + 100_001;

const NAME: &[u8] = b"an object above the largest";

/// What [`untagged`] digests for piece 0 of the object [`NAME`] at version 1.
const LIKE_A_PIECE: &[u8] = b"an object above the largest\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

#[derive(Clone, Copy)]
struct Object {
    name: &'static [u8],
    version: u8,
    /// The bytes of each piece but the last.
    size: usize,
}

const FIRST: Object = Object {
    name: NAME,
    version: 1,
    size: LARGEST,
};

const SECOND: Object = Object {
    version: 2,
    ..FIRST
};

/// The bytes of [`FIRST`] in pieces of another size, which are five as well.
const RECUT: Object = Object {
    size: 230_000,
    ..FIRST
};

impl Object {
    /// Two versions of one name differ at every byte, and so do the two names of the cases at one version.
    fn bytes(self) -> Vec<u8> {
        let shift = self.version + self.name.len() as u8;
        let byte = |at: usize| (at / 8_192 + at % 251) as u8;
        (0..LENGTH).map(|at| byte(at).wrapping_add(shift)).collect()
    }
}

enum Record {
    Head,
    /// The piece of these three: the object's version, the size of its pieces and the index.
    Piece([u64; 3]),
}

/// The key of a record of the object of a name.
type Naming = fn(&[u8], Record) -> [u8; 32];

fn digest(parts: &[&[u8]]) -> [u8; 32] {
    Sha256::digest(parts.concat()).into()
}

/// The first byte tells a head from a piece, and the fields of a fixed width stand ahead of the name, so two records
/// that differ give the digest two inputs.
fn tagged(name: &[u8], record: Record) -> [u8; 32] {
    match record {
        Record::Head => digest(&[&[1], name]),
        Record::Piece(fields) => digest(&[&[2], fields.map(u64::to_le_bytes).as_flattened(), name]),
    }
}

/// [`tagged`] with one number in the place of every version.
fn without_the_version(name: &[u8], record: Record) -> [u8; 32] {
    match record {
        Record::Head => tagged(name, Record::Head),
        Record::Piece([_, size, index]) => tagged(name, Record::Piece([0, size, index])),
    }
}

/// A head under the bare name, and a piece under the name with the version and the index behind it.
fn untagged(name: &[u8], record: Record) -> [u8; 32] {
    match record {
        Record::Head => digest(&[name]),
        Record::Piece([version, _, index]) => {
            digest(&[name, &version.to_le_bytes(), &index.to_le_bytes()])
        }
    }
}

#[derive(Clone, Copy)]
enum Act {
    Save(Object),
    /// A save whose reader asks for the head in each round. It ends where the reader has the head, and the rest of the
    /// save does not follow.
    Watched(Object),
    /// The first step of a read.
    Head(&'static [u8]),
    /// The second step of a read, or a part of it: the gets of the pieces that it lacks below this index, which are
    /// submitted in one round.
    Pieces(u64),
}

/// Every piece that the head counts.
const ALL: u64 = u64::MAX;

#[derive(PartialEq)]
enum Purge {
    Owed,
    Sent,
    Done,
}

struct Write {
    key: [u8; 32],
    version: u64,
    bytes: Vec<u8>,
    purge: Purge,
}

fn save(naming: Naming, object: Object) -> VecDeque<Write> {
    let version = u64::from(object.version);
    let (bytes, size) = (object.bytes(), object.size as u64);
    let head = [version, bytes.len() as u64, size].map(u64::to_le_bytes);
    let head = ([naming(object.name, Record::Head); 2], head.concat());
    let key = |version, index| naming(object.name, Record::Piece([version, size, index]));
    let keys = |index| [key(version, index), key(version - 1, index)];
    let pieces = (0..).zip(bytes.chunks(object.size));
    let pieces = pieces.map(|(index, piece)| (keys(index), piece.to_vec()));
    let writes = pieces.chain([head]);
    let writes = writes.map(|([key, before], bytes)| Write {
        key,
        version,
        bytes,
        purge: match version > 1 && key == before {
            true => Purge::Owed,
            false => Purge::Done,
        },
    });
    writes.collect()
}

/// One round of a save. Returns whether the save has ended.
fn write<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    writes: &mut VecDeque<Write>,
    upload: &mut Upload,
    now: u64,
) -> bool {
    let Some(next) = writes.front_mut() else {
        return true;
    };
    let through = next.version - 1;
    if next.purge == Purge::Owed && client.invalidate(next.key, 1, through).is_ok() {
        next.purge = Purge::Sent;
    }
    while let Some(done) = client.take_invalidated() {
        assert_eq!((done.key, done.low, done.high), (next.key, 1, through));
        next.purge = Purge::Done;
    }
    if next.purge == Purge::Done {
        let named = (next.key, next.version);
        if let Some(outcome) = put(client, upload, named, &next.bytes, now).0 {
            assert_eq!(outcome, UploadOutcome::Published);
            writes.pop_front();
        }
    }
    writes.is_empty()
}

struct Lane {
    key: [u8; 32],
    fetch: Option<(RequestId, Vec<u8>)>,
    got: Option<Vec<u8>>,
}

impl Lane {
    fn of(key: [u8; 32]) -> Self {
        Self {
            key,
            fetch: None,
            got: None,
        }
    }
}

/// One round of the gets of `lanes`. Returns their bytes in the order of the lanes once every get has ended.
fn read<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    lanes: &mut Vec<Lane>,
    now: u64,
) -> Option<Vec<u8>> {
    for lane in lanes.iter_mut().filter(|lane| lane.got.is_none()) {
        if let Some((outcome, bytes)) = get(client, &mut lane.fetch, lane.key, now) {
            assert_eq!(outcome, Fetched::Complete);
            lane.got = Some(bytes);
        }
    }
    assert!(
        (lanes.iter()).all(|lane| lane.fetch.is_some() || lane.got.is_some()),
        "the gets of one step are submitted in one round"
    );
    if lanes.iter().any(|lane| lane.got.is_none()) {
        return None;
    }
    Some(
        lanes
            .drain(..)
            .filter_map(|lane| lane.got)
            .flatten()
            .collect(),
    )
}

/// A read behind its first step.
struct Reading {
    name: &'static [u8],
    /// The version, the length and the size of the pieces.
    head: [u64; 3],
    /// The index of the first piece that it has not asked for.
    next: u64,
    bytes: Vec<u8>,
}

impl Reading {
    fn behind(name: &'static [u8], head: &[u8]) -> Self {
        let (words, rest) = head.as_chunks::<8>();
        assert_eq!((words.len(), rest.len()), (3, 0));
        Self {
            name,
            head: [0, 1, 2].map(|at| u64::from_le_bytes(words[at])),
            next: 0,
            bytes: Vec::new(),
        }
    }
}

#[derive(Default)]
struct Seen {
    /// The words of the head of each read that ended.
    heads: Vec<[u64; 3]>,
    /// The bytes of each read, its pieces joined in the order of their indexes, or the joined length where it is not
    /// the head's.
    reads: Vec<Result<Vec<u8>, usize>>,
    /// The gets of a [`Act::Watched`] that ended `Missing`.
    misses: usize,
    /// Whether the link's rules chose each receipt of the reader for loss.
    receipts: Vec<bool>,
}

/// Runs `acts` one behind another. With `lossy`, the link loses every receipt of the reader.
fn seen(naming: Naming, acts: &[Act], lossy: bool) -> Seen {
    let (config, plan) = lab();
    SLOTS.set(Some(PIECES as u32 + 1));
    WINDOW.set(Some(GET_WINDOW));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let receipt = Selector::All(vec![Selector::Toward(1), Selector::Kind(Kind::Ack)]);
    let rules = match lossy {
        true => vec![Rule::new(receipt, Effect::Drop)],
        false => Vec::new(),
    };
    let taps = [rules.len()];
    let mut chain = Some(Chain::new(rules, &taps, &MANIFEST).expect("a chain within the manifest"));
    let mut acts = acts.iter().copied().peekable();
    let (mut writes, mut upload) = (None, None);
    let (mut lanes, mut look, mut reading) = (Vec::new(), None, None);
    let mut seen = Seen::default();
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        let [reader, writer] = &mut round.clients[..] else {
            panic!("two clients");
        };
        if let Some(chain) = chain.take() {
            round.nets[0].borrow_mut().set_rules(chain);
        }
        let ended = match acts.peek() {
            None => {
                let net = round.nets[0].borrow();
                assert_eq!(net.rules().overflow(), None, "each frame is captured");
                let sent = net.rules().captures().iter();
                let sent = sent.filter(|frame| frame.toward == 1 && frame.kind == Some(Kind::Ack));
                seen.receipts = sent.map(|frame| frame.decision.drop.is_some()).collect();
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            Some(&Act::Save(object)) => {
                let left = writes.get_or_insert_with(|| save(naming, object));
                let ended = write(writer, left, &mut upload, now);
                if ended {
                    writes = None;
                }
                ended
            }
            Some(&Act::Watched(object)) => {
                let left = writes.get_or_insert_with(|| save(naming, object));
                write(writer, left, &mut upload, now);
                match get(reader, &mut look, naming(object.name, Record::Head), now) {
                    None => false,
                    Some((Fetched::Missing, _)) => {
                        seen.misses += 1;
                        false
                    }
                    Some((outcome, bytes)) => {
                        assert_eq!(outcome, Fetched::Complete);
                        reading = Some(Reading::behind(object.name, &bytes));
                        true
                    }
                }
            }
            Some(&Act::Head(name)) => {
                if lanes.is_empty() {
                    lanes.push(Lane::of(naming(name, Record::Head)));
                }
                let got = read(reader, &mut lanes, now);
                if let Some(bytes) = &got {
                    reading = Some(Reading::behind(name, bytes));
                }
                got.is_some()
            }
            Some(&Act::Pieces(until)) => {
                let reading = reading.as_mut().expect("a head stands ahead");
                let [version, length, size] = reading.head;
                let count = length.div_ceil(size);
                if lanes.is_empty() {
                    let until = until.min(count);
                    let fields = (reading.next..until).map(|index| [version, size, index]);
                    let keys = fields.map(|fields| naming(reading.name, Record::Piece(fields)));
                    lanes.extend(keys.map(Lane::of));
                    reading.next = until;
                }
                let got = read(reader, &mut lanes, now);
                reading.bytes.extend(got.iter().flatten());
                if got.is_some() && reading.next == count {
                    let joined = reading.bytes.len();
                    seen.heads.push(reading.head);
                    seen.reads.push(match joined as u64 == length {
                        true => Ok(std::mem::take(&mut reading.bytes)),
                        false => Err(joined),
                    });
                }
                got.is_some()
            }
        };
        if ended {
            acts.next();
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (2, true), script);
    SLOTS.set(None);
    WINDOW.set(None);
    assert_eq!(exit, Exit::Stopped);
    seen
}

#[test]
fn an_object_of_five_pieces_is_read_whole_in_two_steps_also_where_each_receipt_is_lost() {
    for (object, lossy) in [(FIRST, false), (FIRST, true), (RECUT, false)] {
        let acts = [Act::Save(object), Act::Head(NAME), Act::Pieces(ALL)];
        let (seen, bytes, size) = (seen(tagged, &acts, lossy), object.bytes(), object.size);
        assert_eq!(seen.heads, [[1, bytes.len() as u64, size as u64]]);
        assert!(seen.reads == [Ok(bytes)], "size {size}, lossy: {lossy}");
        assert!(
            seen.receipts.len() > PIECES as usize
                && seen.receipts.iter().all(|lost| *lost == lossy),
            "premise, lossy {lossy}: six receipts or more, each chosen for loss or none: {:?}",
            seen.receipts
        );
    }
}

/// A read whose first `ahead` pieces stand ahead of the save of `next`, and a read behind that save.
fn around_a_save(ahead: u64, next: Object) -> [Act; 7] {
    [
        Act::Save(FIRST),
        Act::Head(NAME),
        Act::Pieces(ahead),
        Act::Save(next),
        Act::Pieces(ALL),
        Act::Head(NAME),
        Act::Pieces(ALL),
    ]
}

/// The save is of the next version, or of the same version in pieces of another size.
#[test]
fn a_save_between_the_head_and_its_pieces_leaves_the_read_one_whole_version() {
    for next in [SECOND, RECUT] {
        for ahead in 0..PIECES {
            let seen = seen(tagged, &around_a_save(ahead, next), false);
            assert!(
                seen.reads == [Ok(FIRST.bytes()), Ok(next.bytes())],
                "{ahead} pieces ahead of the save of version {} at size {}",
                next.version,
                next.size
            );
        }
    }
}

/// The save stops where the reader has the head. So a save that put the head ahead of a piece would leave that piece
/// out, and the reader's get of it would end `Missing`.
#[test]
fn a_reader_that_asks_for_the_head_throughout_a_save_has_it_with_every_piece_in_place() {
    let seen = seen(tagged, &[Act::Watched(FIRST), Act::Pieces(ALL)], false);
    assert!(
        seen.misses > 0,
        "premise: a get of the head ahead of its put"
    );
    assert!(seen.reads == [Ok(FIRST.bytes())]);
}

/// Under names with no tag the head of the second object replaces piece 0 of the first. Every get of the first object
/// then ends `Complete`, and its joined length alone is wrong.
#[test]
fn an_object_named_like_a_piece_of_another_stands_beside_it_under_tagged_names() {
    let second = Object {
        name: LIKE_A_PIECE,
        ..FIRST
    };
    let acts = [
        Act::Save(FIRST),
        Act::Save(second),
        Act::Head(NAME),
        Act::Pieces(ALL),
        Act::Head(LIKE_A_PIECE),
        Act::Pieces(ALL),
    ];
    let own = || Ok(second.bytes());
    assert!(seen(tagged, &acts, false).reads == [Ok(FIRST.bytes()), own()]);
    let (head, rest) = (3 * size_of::<u64>(), LENGTH - LARGEST);
    assert!(seen(untagged, &acts, false).reads == [Err(head + rest), own()]);
}

/// The control of the save between the head and its pieces: its acts with one piece ahead of the save of version 2,
/// under names that leave out the version.
#[test]
fn pieces_whose_names_leave_out_the_version_give_one_read_bytes_of_both_versions() {
    let seen = seen(without_the_version, &around_a_save(1, SECOND), false);
    let mixed = [&FIRST.bytes()[..LARGEST], &SECOND.bytes()[LARGEST..]].concat();
    assert!(seen.reads == [Ok(mixed), Ok(SECOND.bytes())]);
}
