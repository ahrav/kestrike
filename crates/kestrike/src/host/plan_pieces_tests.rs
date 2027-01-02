//! Two clients keep an object of five pieces at a planned owner over simulated links: one saves it and one reads it.
//!
//! The head stands under the object's name and holds the object's version and its length. Each piece stands under a key
//! of its own, which a [`Naming`] forms. A save puts the pieces and then the head. A key that the version before used as
//! well is purged through that version ahead of its put. A read gets the head and then the pieces.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;

use sha2::{Digest, Sha256};

use super::{LARGEST, Round, SLOTS, Upload, Volume, WINDOW, get, lab, put, tenure};
use crate::host::Exit;
use crate::host::recover::Role;
use crate::net::link::LinkEnd;
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::net::{Client, GET_WINDOW, Kind, Outcome as Fetched, RequestId, UploadOutcome};

const PIECES: usize = 5;

/// Four pieces of the largest object's size and a shorter fifth.
const LENGTH: usize = 4 * LARGEST + 100_001;

const NAME: &[u8] = b"an object above the largest";

/// The key of the piece at an index of the object at a version.
type Naming = fn(u64, usize) -> [u8; 32];

fn with_the_version(version: u64, index: usize) -> [u8; 32] {
    Sha256::digest([NAME, &version.to_le_bytes(), &index.to_le_bytes()].concat()).into()
}

fn without_the_version(_: u64, index: usize) -> [u8; 32] {
    Sha256::digest([NAME, &index.to_le_bytes()].concat()).into()
}

fn head_key() -> [u8; 32] {
    Sha256::digest(NAME).into()
}

/// The object's bytes at `version`. Two versions differ at every byte.
fn object(version: u8) -> Vec<u8> {
    let byte = |at: usize| (at / 8_192 + at % 251) as u8;
    (0..LENGTH)
        .map(|at| byte(at).wrapping_add(version))
        .collect()
}

#[derive(Clone, Copy)]
enum Act {
    Save(u8),
    /// The first step of a read.
    Head,
    /// The second step of a read, or a part of it: the gets of the pieces that it lacks below this index, which leave
    /// in one round.
    Pieces(usize),
}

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

fn save(naming: Naming, version: u8) -> VecDeque<Write> {
    let (object, version) = (object(version), u64::from(version));
    let head = [version.to_le_bytes(), (LENGTH as u64).to_le_bytes()].concat();
    let keys = |index| (naming(version, index), naming(version - 1, index));
    let pieces = object.chunks(LARGEST).enumerate();
    let pieces = pieces.map(|(index, piece)| (keys(index), piece.to_vec()));
    let writes = pieces.chain([((head_key(), head_key()), head)]);
    let writes = writes.map(|((key, before), bytes)| Write {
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
        "the gets of one step leave in one round"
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

struct Seen {
    /// The bytes of each read, its pieces joined in the order of their indexes.
    reads: Vec<Vec<u8>>,
    /// Whether the link lost each receipt that the reader sent.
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
    let (mut writes, mut upload) = (VecDeque::new(), None);
    let (mut lanes, mut head, mut next) = (Vec::new(), (0, 0), 0);
    let mut seen = Seen {
        reads: Vec::new(),
        receipts: Vec::new(),
    };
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
            Some(&Act::Save(version)) => {
                if writes.is_empty() {
                    writes = save(naming, version);
                }
                write(writer, &mut writes, &mut upload, now)
            }
            Some(Act::Head) => {
                if lanes.is_empty() {
                    lanes.push(Lane::of(head_key()));
                }
                let got = read(reader, &mut lanes, now);
                if let Some(bytes) = &got {
                    let (words, rest) = bytes.as_chunks::<8>();
                    assert_eq!((words.len(), rest.len()), (2, 0));
                    let length = u64::from_le_bytes(words[1]) as usize;
                    (head, next) = ((u64::from_le_bytes(words[0]), length), 0);
                    seen.reads.push(Vec::new());
                }
                got.is_some()
            }
            Some(&Act::Pieces(until)) => {
                let (version, length) = head;
                if lanes.is_empty() {
                    let until = until.min(length.div_ceil(LARGEST));
                    let keys = (next..until).map(|index| naming(version, index));
                    lanes.extend(keys.map(Lane::of));
                    next = until;
                }
                let got = read(reader, &mut lanes, now);
                let whole = seen.reads.last_mut().expect("a head stands ahead");
                whole.extend(got.iter().flatten());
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
    let acts = [Act::Save(1), Act::Head, Act::Pieces(PIECES)];
    for lossy in [false, true] {
        let seen = seen(with_the_version, &acts, lossy);
        assert!(seen.reads == [object(1)], "lossy: {lossy}");
        assert!(
            seen.receipts.len() > PIECES && seen.receipts.iter().all(|lost| *lost == lossy),
            "premise, lossy {lossy}: six receipts or more, each lost or each delivered: {:?}",
            seen.receipts
        );
    }
}

/// A read whose first `ahead` pieces stand ahead of the save of version 2, and a read behind that save.
fn around_a_save(ahead: usize) -> [Act; 7] {
    [
        Act::Save(1),
        Act::Head,
        Act::Pieces(ahead),
        Act::Save(2),
        Act::Pieces(PIECES),
        Act::Head,
        Act::Pieces(PIECES),
    ]
}

#[test]
fn a_save_between_the_head_and_its_pieces_leaves_the_read_one_whole_version() {
    for ahead in 0..PIECES {
        let seen = seen(with_the_version, &around_a_save(ahead), false);
        assert!(
            seen.reads == [object(1), object(2)],
            "{ahead} pieces ahead of the save"
        );
    }
}

/// The control of the case above: its acts with one piece ahead of the save, under names that leave out the version.
#[test]
fn pieces_whose_names_leave_out_the_version_give_one_read_bytes_of_both_versions() {
    let seen = seen(without_the_version, &around_a_save(1), false);
    let mixed = [&object(1)[..LARGEST], &object(2)[LARGEST..]].concat();
    assert!(seen.reads == [mixed, object(2)]);
}
