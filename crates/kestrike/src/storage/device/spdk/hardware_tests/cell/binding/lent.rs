use std::ops::Range;
use std::ptr::NonNull;

use super::super::arrival::{Place, Pushed};
use crate::net::body_check::{Checkers, Held, Job};
use crate::net::{
    Direction, HEADER_LEN, HEADER_TAG_LEN, Header, KeyEntry, KeyRing, Kind, PeerId, encode, seal,
};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{
    Crc32c, Disk, EngineBudget, HoldError, NicHold, ReceiveError, SourceRange, WorkBudget,
    WritableFill,
};

pub(crate) const BODY_AT: usize = HEADER_LEN + HEADER_TAG_LEN;
pub(crate) const CHECK: &str = "tag and crc32c";
const PEER: PeerId = PeerId(0);
const PRINCIPAL: u32 = 1;
const EPOCH: u32 = 1;
const ENDPOINT: u32 = 1;
const KEY: [u8; 32] = [0x6b; 32];

pub(crate) struct Frames {
    ring: KeyRing,
}

impl Frames {
    pub(crate) fn keyed() -> Result<Self, String> {
        let entry = KeyEntry {
            principal: PRINCIPAL,
            key: &KEY,
        };
        let ring = KeyRing::load(
            &[PRINCIPAL],
            &[entry],
            EPOCH,
            &mut EngineBudget::new(1 << 20),
        );
        let ring = ring.map_err(|error| format!("arrival: the checker's key: {error:?}"))?;
        Ok(Self { ring })
    }

    pub(crate) fn sealed(&self, crc: Crc32c, body: &[u8], into: &mut [u8]) -> bool {
        self.header(crc, body).is_some_and(|header| {
            into.fill(0);
            into.get_mut(..HEADER_LEN)
                .map(|to| to.copy_from_slice(&header))
                .is_some()
        })
    }

    fn header(&self, crc: Crc32c, body: &[u8]) -> Option<[u8; HEADER_LEN]> {
        let len = u32::try_from(body.len()).ok()?;
        let header = Header {
            kind: Kind::PutData,
            principal: PRINCIPAL,
            key_epoch: EPOCH,
            owner_nonce: [0x6f; 16],
            client_nonce: [0x63; 16],
            request: 1,
            sequence: 1,
            allocation: 1,
            total: u64::from(len),
            metadata_len: 0,
            body_len: len,
            index: 0,
            count: 1,
            offset: 0,
            datagram_len: len,
            grant: 0,
            status: 0,
            remaining_ms: 0,
            key: [0; 32],
            epoch: 1,
            tag: [0; 16],
        };
        let mut encoded = [0u8; HEADER_LEN];
        encode(crc, &header, [body, &[]], &mut encoded).ok()?;
        let unsealed = encoded;
        let mut digest = [0; 16];
        let travels = (ENDPOINT, Direction::ClientToOwner);
        let input = (self.ring).mac_input(PEER, &unsealed, [body, &[]], travels, &mut digest)?;
        seal(&mut encoded, self.ring.tag(PEER, &input)?);
        Some(encoded)
    }
}

struct Lies {
    at: NonNull<u8>,
    len: usize,
}

// SAFETY: The buffer handle must outlive `Lies` and keep its entire byte range readable.
unsafe impl Held for Lies {
    fn bytes(&self) -> &[u8] {
        // SAFETY: The range must lie within a buffer whose handle outlives the `Lies` instance.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.len) }
    }
}

pub(crate) struct Checks {
    set: Checkers<Lies, Place>,
}

impl Checks {
    pub(crate) fn started(jobs: u32, cpu: Option<usize>, frames: &Frames) -> Result<Self, String> {
        let set = Checkers::start(jobs.max(1), cpu.as_slice(), &frames.ring);
        let set = set.map_err(|error| format!("arrival: the body checker: {error}"))?;
        Ok(Self { set })
    }

    pub(crate) unsafe fn push(&mut self, held: &[u8], body: Range<usize>, place: Place) -> Pushed {
        let lies = Lies {
            at: NonNull::from(held).cast(),
            len: held.len(),
        };
        let Some(job) = Job::new(place, PEER, EPOCH, ENDPOINT, &lies, 0..HEADER_LEN, body) else {
            return Pushed::Unread;
        };
        match self.set.push(lies, job) {
            Ok(()) => Pushed::Out,
            Err(refused) => match self.set.check_here(&refused) {
                Some(verdict) => Pushed::Here(verdict.passed.then_some(verdict.checksum)),
                None => Pushed::Unread,
            },
        }
    }

    pub(crate) fn take(&mut self) -> Option<(Place, Option<u32>)> {
        let verdict = self.set.take()?;
        Some((verdict.place, verdict.passed.then_some(verdict.checksum)))
    }

    pub(crate) fn out(&self) -> u32 {
        self.set.out()
    }
}

pub(crate) fn lends<'s, 'a, D: Disk>(
    fill: &WritableFill<'s, 'a, TestPlatform>,
    volume: &RigVolume<'s, 'a, D>,
) -> Option<usize> {
    fill.lends(volume)
}

pub(crate) fn lend_offer<'s, 'a, D: Disk>(
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    volume: &mut RigVolume<'s, 'a, D>,
    pieces: &mut impl Iterator<Item = (NicHold<'a>, u32)>,
    io: &mut WorkBudget,
) -> (usize, Option<ReceiveError>) {
    match fill.lend_offer(volume, pieces, io) {
        Ok(taken) => (taken, None),
        Err((taken, _, refusal)) => (taken, Some(refusal)),
    }
}

pub(crate) fn verified(
    fill: &mut WritableFill<'_, '_, TestPlatform>,
    place: u64,
    sum: u32,
) -> bool {
    fill.verified(place, sum)
}

pub(crate) fn refuted(fill: &mut WritableFill<'_, '_, TestPlatform>) {
    fill.refuted();
}

pub(crate) fn stands(refusal: &ReceiveError) -> bool {
    use ReceiveError::{Bootstrapping, Budget, Owed, PoolExhausted, TableFull};
    matches!(
        refusal,
        PoolExhausted | TableFull | Bootstrapping | Budget(_) | Owed
    )
}

pub(crate) unsafe fn hold_edged<'a>(
    source: &SourceRange<'_, 'a>,
    front: u32,
) -> Result<NicHold<'a>, HoldError> {
    unsafe { source.hold_edged(front) }
}

pub(crate) fn lists<D: Disk>(volume: &RigVolume<'_, '_, D>) -> (u64, u64) {
    let counters = volume.counters();
    (counters.write_lists, counters.write_lists_copied)
}

pub(crate) fn waited<D: Disk>(volume: &RigVolume<'_, '_, D>) -> u64 {
    volume.counters().lends_checked
}

pub(crate) fn sends_ahead<D: Disk>(volume: &mut RigVolume<'_, '_, D>) {
    volume.lend_ahead(true);
    volume.certify_to(0);
}
