//! The owner sends the optional session, endpoint, and epoch to the checking thread in a `HitNote`. The thread returns a `HitResult` with the epoch and the command's check values.

use super::auth::{BodyKeys, KeyRing};
use super::body_check::worker::Source;
use super::data_hash::DataHash;
use super::datagram::PeerId;
use super::frame::DATA_DIGEST_LEN;
use super::walk::{Session, Walks};
use crate::storage::{Crc32c, HitChunk, HitFold, HitNote, HitResult, HitTaker, ReadOp};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Default)]
pub(crate) struct Hashed {
    tag: AtomicU64,
    crc: AtomicU64,
}

impl Hashed {
    pub(crate) fn read(&self) -> (u64, u64) {
        let (tag, crc) = (&self.tag, &self.crc);
        (tag.load(Ordering::Relaxed), crc.load(Ordering::Relaxed))
    }
}

pub(super) const FRAGMENTS: usize = 32;
const SESSION: u64 = 1 << 63;
const CRCS: usize = 2;

const _: () = assert!(crate::storage::result_words(FRAGMENTS) == crate::storage::RESULT_WORDS);
const _: () = assert!(DATA_DIGEST_LEN == 16 && crate::storage::NOTE_WORDS == 6);
const _: () = assert!(crate::storage::CUT_EDGE == super::geometry::FRAGMENT_LEN as u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Named {
    pub(super) session: Option<Session>,
    pub(super) endpoint: u32,
    pub(super) epoch: u32,
}

fn words(bytes: [u8; 16]) -> [u64; 2] {
    let joined = u128::from_le_bytes(bytes);
    [joined as u64, (joined >> 64) as u64]
}

fn bytes(words: [u64; 2]) -> [u8; 16] {
    (u128::from(words[0]) | u128::from(words[1]) << 64).to_le_bytes()
}

impl Named {
    pub(super) fn note(&self) -> HitNote {
        let (peer, nonces) = self.session.unwrap_or((PeerId(0), ([0; 16], [0; 16])));
        let flag = if self.session.is_some() { SESSION } else { 0 };
        let (first, second) = (words(nonces.0), words(nonces.1));
        [
            flag | u64::from(peer.0) | u64::from(self.endpoint) << 16,
            u64::from(self.epoch),
            first[0],
            first[1],
            second[0],
            second[1],
        ]
    }

    pub(super) fn of(note: &HitNote) -> Self {
        let nonces = (bytes([note[2], note[3]]), bytes([note[4], note[5]]));
        Self {
            session: (note[0] & SESSION != 0).then_some((PeerId(note[0] as u16), nonces)),
            endpoint: (note[0] >> 16) as u32,
            epoch: note[1] as u32,
        }
    }
}

/// Where the digests of a result of `count` fragments begin, behind two checksums a word.
const fn digests_at(count: usize) -> usize {
    crate::storage::result_words(count) - 2 * count
}

fn write(result: &mut HitResult, epoch: u32, whole: u64, crcs: &[u32], digests: &[[u8; 16]]) {
    let count = crcs.len().min(FRAGMENTS);
    result[0] = count as u64 | u64::from(epoch) << 32;
    result[1] = whole;
    for (at, pair) in crcs[..count].chunks(2).enumerate() {
        let high = pair.get(1).copied().unwrap_or(0);
        result[CRCS + at] = u64::from(pair[0]) | u64::from(high) << 32;
    }
    let first = digests_at(count);
    for (at, digest) in digests.iter().take(count).enumerate() {
        [result[first + 2 * at], result[first + 2 * at + 1]] = words(*digest);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Made<'r>(pub(super) &'r HitResult);

impl Made<'_> {
    pub(super) fn count(&self) -> usize {
        usize::from(self.0[0] as u8)
    }

    pub(super) fn epoch(&self) -> u32 {
        (self.0[0] >> 32) as u32
    }

    pub(super) fn whole(&self) -> u64 {
        self.0[1]
    }

    pub(super) fn crc(&self, at: usize) -> u32 {
        (self.0[CRCS + at / 2] >> (32 * (at % 2))) as u32
    }

    pub(super) fn digest(&self, at: usize) -> [u8; DATA_DIGEST_LEN] {
        let first = digests_at(self.count()) + 2 * at;
        bytes([self.0[first], self.0[first + 1]])
    }

    pub(super) fn joined(&self, rest: Made<'_>) -> HitResult {
        let (first, later) = (self.count(), rest.count());
        let count = first + later;
        let mut joined = [0; crate::storage::RESULT_WORDS];
        let made = first > 0 && later > 0 && self.epoch() == rest.epoch();
        if !made || count > FRAGMENTS {
            return joined;
        }
        joined[0] = count as u64 | u64::from(self.epoch()) << 32;
        joined[1] = self.whole() | rest.whole() << first;
        let digests = digests_at(count);
        for to in 0..count {
            let (from, at) = if to < first {
                (*self, to)
            } else {
                (rest, to - first)
            };
            joined[CRCS + to / 2] |= u64::from(from.crc(at)) << (32 * (to % 2));
            joined[digests + 2 * to..][..2].copy_from_slice(&words(from.digest(at)));
        }
        joined
    }
}

pub(crate) trait DataKeys {
    fn with_data_hash<R>(
        &self,
        keyed: (PeerId, u32),
        endpoint: u32,
        nonces: ([u8; 16], [u8; 16]),
        run: impl FnOnce(&DataHash) -> R,
    ) -> Option<R>;
}

impl DataKeys for KeyRing {
    fn with_data_hash<R>(
        &self,
        (peer, key_epoch): (PeerId, u32),
        endpoint: u32,
        nonces: ([u8; 16], [u8; 16]),
        run: impl FnOnce(&DataHash) -> R,
    ) -> Option<R> {
        if key_epoch != self.epoch() {
            return None;
        }
        KeyRing::with_data_hash(self, peer, endpoint, nonces, run)
    }
}

pub(crate) struct ThreadWalk {
    crc: Crc32c,
    walks: Walks,
    job: u64,
    start: u64,
    bare: u64,
    told: Arc<Hashed>,
}

impl ThreadWalk {
    pub(crate) fn new(crc: Crc32c) -> Self {
        Self {
            crc,
            walks: Walks::new(crc, 1, FRAGMENTS),
            job: 0,
            start: 0,
            bare: 0,
            told: Arc::default(),
        }
    }

    pub(crate) fn told(&self) -> Arc<Hashed> {
        Arc::clone(&self.told)
    }

    fn tell(&self) {
        let (tag, crc) = self.walks.hashed();
        self.told.tag.store(tag, Ordering::Relaxed);
        let crc = crc.saturating_add(self.bare);
        self.told.crc.store(crc, Ordering::Relaxed);
    }
}

pub(crate) struct Keyed<'k, K> {
    pub(crate) walk: &'k mut ThreadWalk,
    pub(crate) keys: &'k K,
}

impl<K: DataKeys> HitFold for Keyed<'_, K> {
    fn fold(&mut self, chunk: HitChunk<'_>, result: &mut HitResult) -> u32 {
        let Self { walk, keys } = self;
        let last = chunk.part + 1 == chunk.parts;
        let Some(note) = chunk.note else {
            let sum = walk.crc.checksum(chunk.bytes);
            walk.bare = walk.bare.saturating_add(chunk.bytes.len() as u64);
            if last {
                walk.tell();
            }
            return sum;
        };
        let named = Named::of(note);
        if chunk.part == 0 {
            walk.job += 1;
            walk.start = chunk.at;
        }
        let op = ReadOp {
            slot: 0,
            generation: walk.job,
        };
        let session = named.session;
        let mut running = walk.crc.start();
        let keyed = walk.walks.begin(op, chunk.at, true, || session);
        let folded = keyed.and_then(|(peer, nonces)| {
            keys.with_data_hash((peer, named.epoch), named.endpoint, nonces, |hash| {
                walk.walks
                    .fold(op, chunk.at, chunk.bytes, &mut running, Some(hash))
            })
        });
        if folded.is_none() {
            walk.walks
                .fold(op, chunk.at, chunk.bytes, &mut running, None);
        }
        if last {
            let range = walk.start..chunk.at + chunk.bytes.len() as u64;
            if let Some((peer, nonces)) = session {
                keys.with_data_hash((peer, named.epoch), named.endpoint, nonces, |hash| {
                    walk.walks.seal(op, &range, chunk.total, hash)
                });
            }
            let taken = walk.walks.take(op, &range, session);
            write(
                result,
                named.epoch,
                taken.whole,
                taken.body_crcs,
                taken.digests,
            );
            walk.tell();
        }
        running.finish()
    }
}

impl DataKeys for BodyKeys {
    fn with_data_hash<R>(
        &self,
        keyed: (PeerId, u32),
        endpoint: u32,
        nonces: ([u8; 16], [u8; 16]),
        run: impl FnOnce(&DataHash) -> R,
    ) -> Option<R> {
        BodyKeys::with_data_hash(self, keyed, endpoint, nonces, run)
    }
}

/// The checking thread's second source of work: each call folds one chunk of a handed hit under the thread's keys.
pub(crate) struct Hits {
    taker: HitTaker,
    walk: ThreadWalk,
    #[cfg(test)]
    left: Option<Arc<std::sync::atomic::AtomicBool>>,
}

#[cfg(test)]
thread_local! {
    pub(crate) static LEAVES_HITS: std::cell::RefCell<Option<Arc<std::sync::atomic::AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

impl Hits {
    pub(crate) fn new(taker: HitTaker, crc: Crc32c) -> Self {
        Self {
            taker,
            walk: ThreadWalk::new(crc),
            #[cfg(test)]
            left: LEAVES_HITS.with_borrow(Clone::clone),
        }
    }

    pub(crate) fn hashed(&self) -> Arc<Hashed> {
        self.walk.told()
    }
}

impl Source for Hits {
    fn take_one(&mut self, keys: &BodyKeys) -> bool {
        #[cfg(test)]
        if let Some(left) = &self.left {
            left.fetch_or(self.taker.waits(), std::sync::atomic::Ordering::AcqRel);
            return false;
        }
        let walk = &mut self.walk;
        self.taker.take_one_with(&mut Keyed { walk, keys })
    }
}
