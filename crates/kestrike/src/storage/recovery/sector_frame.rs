//! Sector frames: a delta block as eight frames of one 512-byte sector each, so that a seal writes the block's
//! next frames and no byte of a frame written before, and the codec that packs membership records into frames
//! and reads a unit back as its frames.
//!
//! The module holds the frames' codec alone. The suffix log, the volume's delta writer and the warm load write
//! and read whole blocks through `delta`.
//!
//! Invariants owned by this module:
//!
//! - FRAME-IDENTITY: a frame carries its shard, its writing session, its block's LSN and its own index among the
//!   block's [`FRAMES`], and a crc32c over every other byte of its sector. [`open`] admits a sector only as the
//!   frame it is asked for, so a frame of an earlier tenure that the unit still holds at a sector this tenure has
//!   not written, a frame at another place than its own and a sector that tore each read as no frame of the
//!   block.
//! - PREFIX: [`prefix`] admits the longest run of a unit's frames from index 0 that open. A writer that seals
//!   frame `k` of a block only behind the persisted write of every frame below `k` leaves no block with a frame
//!   above a sector that does not open, so `prefix` reports such a frame and does not admit it.
//! - NO-REWRITE: a frame is one whole sector and [`seal`] writes every byte of it, so a writer sends the seal of
//!   frame `k` as the sectors of its own frames and no byte of a frame below `k`. On a device whose torn write
//!   changes only the sectors it was sent, a torn landing of that seal leaves the frames below `k`, and their
//!   records, as they stood.
//! - PARTS: a frame's payload is a delta block's part stream under the same part header, and a record that does
//!   not fit a frame's room continues in the next frame as it continues in the next block, so `delta`'s
//!   `Assembler` and `Record::decode` read a frame's parts as they read a block's.
//!
//! Layout of a frame, every multibyte field little-endian but the shard: `0..8` the magic, `8..12` the shard
//! big-endian, `12..16` the crc32c of the sector's other bytes, `16..24` the session, `24..32` the LSN, `32` the
//! frame's index, `33` zero, `34..36` the part count, `36..38` the parts' bytes, `38..40` zero, `40..48` the
//! first part's sequence, then the parts and zeros to the sector's end.

use std::collections::VecDeque;

use super::delta::{Block, Head, PART_HEADER, Part, UNIT_LEN};
use super::sector::SECTOR;
use crate::net::ownership::Shard;
use crate::storage::record::Crc32c;

/// Frames of one block.
pub(crate) const FRAMES: usize = UNIT_LEN / SECTOR;

const MAGIC: [u8; 8] = *b"IMGCKDF1";
const SHARD_AT: usize = 8;
const CRC_AT: usize = 12;
const SESSION_AT: usize = 16;
const LSN_AT: usize = 24;
const INDEX_AT: usize = 32;
const COUNT_AT: usize = 34;
const LEN_AT: usize = 36;
const FIRST_AT: usize = 40;
/// The bytes before a frame's parts.
const HEADER: usize = 48;

/// The part bytes of one frame.
pub(crate) const FRAME_ROOM: usize = SECTOR - HEADER;

/// The parts of one frame as its packer sealed them: the first part's sequence, the part count and the parts'
/// bytes, at most [`FRAME_ROOM`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Payload {
    first: u64,
    count: u16,
    parts: Vec<u8>,
}

/// Packs records into frame payloads in push order, as `delta::Packer` packs them into block payloads: a payload
/// seals once it has room for no body byte behind a part header.
#[derive(Debug, Default)]
pub(crate) struct FramePacker {
    /// The payload that takes the next part, `None` until a part opens one.
    open: Option<Payload>,
    /// The sealed payloads, oldest first.
    pub(crate) sealed: VecDeque<Payload>,
}

impl FramePacker {
    /// Appends record `seq` of kind byte `kind` and body `body`, a part in each frame the body reaches.
    ///
    /// # Panics
    ///
    /// Where the body takes more than `u16::MAX` parts.
    pub(crate) fn push(&mut self, seq: u64, kind: u8, body: &[u8]) {
        let whole = FRAME_ROOM - PART_HEADER;
        let first = match &self.open {
            Some(open) if FRAME_ROOM - open.parts.len() > PART_HEADER => {
                FRAME_ROOM - open.parts.len() - PART_HEADER
            }
            _ => whole,
        };
        let later = body.len().saturating_sub(first).div_ceil(whole);
        let count = u16::try_from(1 + later).expect("a body's parts fit their count");
        let mut rest = body;
        for index in 0..count {
            if (self.open.as_ref()).is_some_and(|open| FRAME_ROOM - open.parts.len() <= PART_HEADER)
            {
                self.seal();
            }
            let open = self.open.get_or_insert_with(|| Payload {
                first: seq,
                count: 0,
                parts: Vec::with_capacity(FRAME_ROOM),
            });
            let take = rest.len().min(FRAME_ROOM - open.parts.len() - PART_HEADER);
            // The kind byte, a zero byte, the length, the sequence, the index and the count, as a block's part.
            let places = u128::from(take as u16) << 16
                | u128::from(seq) << 32
                | u128::from(index) << 96
                | u128::from(count) << 112;
            open.parts
                .extend_from_slice(&(u128::from(kind) | places).to_le_bytes());
            open.parts.extend_from_slice(&rest[..take]);
            open.count += 1;
            rest = &rest[take..];
        }
    }

    /// Closes the open payload when it holds a part.
    pub(crate) fn seal(&mut self) {
        self.sealed.extend(self.open.take());
    }
}

/// Encodes frame `index` of `block` with `payload` into `sector`, every byte of it.
///
/// # Panics
///
/// Where `index` is no frame of a block or the payload exceeds [`FRAME_ROOM`].
pub(crate) fn seal(
    crc: Crc32c,
    (block, index): (Block, usize),
    payload: &Payload,
    sector: &mut [u8; SECTOR],
) {
    assert!(index < FRAMES, "a block holds its frames");
    assert!(payload.parts.len() <= FRAME_ROOM, "a frame holds its parts");
    sector.fill(0);
    sector[..SHARD_AT].copy_from_slice(&MAGIC);
    sector[SHARD_AT..CRC_AT].copy_from_slice(&block.shard.get().to_be_bytes());
    sector[SESSION_AT..LSN_AT].copy_from_slice(&block.session.to_le_bytes());
    sector[LSN_AT..INDEX_AT].copy_from_slice(&block.lsn.to_le_bytes());
    sector[INDEX_AT] = index as u8;
    sector[COUNT_AT..LEN_AT].copy_from_slice(&payload.count.to_le_bytes());
    sector[LEN_AT..LEN_AT + 2].copy_from_slice(&(payload.parts.len() as u16).to_le_bytes());
    sector[FIRST_AT..HEADER].copy_from_slice(&payload.first.to_le_bytes());
    sector[HEADER..HEADER + payload.parts.len()].copy_from_slice(&payload.parts);
    let checksum = sum(crc, sector);
    sector[CRC_AT..SESSION_AT].copy_from_slice(&checksum.to_le_bytes());
}

/// The crc32c of every byte of `sector` outside its crc field.
fn sum(crc: Crc32c, sector: &[u8; SECTOR]) -> u32 {
    let mut running = crc.start();
    running.update(&sector[..CRC_AT]);
    running.update(&sector[SESSION_AT..]);
    running.finish()
}

/// Why a sector is no frame a reader admits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameHole {
    /// The sector names another magic, shard, session, LSN or index than the frame asked for: the tenure did not
    /// write this frame here, whatever else the sector holds.
    Absent,
    /// The sector names the frame and its crc32c differs.
    Torn,
    /// The crc32c holds and the parts are malformed: a length or a count past the frame, a part out of its
    /// record's order, or a nonzero byte behind the last part.
    Content,
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

/// The parts of `sector` read as frame `index` of `expected`, in order.
///
/// # Errors
///
/// `Absent` for another frame's identity, then `Torn`, then `Content` unless at least one part lies inside the
/// frame, each continues the one before it or opens the next sequence at index 0, a part short of its record
/// reaches the frame's end, and the bytes behind the last part are zero.
pub(crate) fn open(
    crc: Crc32c,
    (expected, index): (Block, usize),
    sector: &[u8; SECTOR],
) -> Result<Vec<Part<'_>>, FrameHole> {
    let shard = Shard::new(u32::from_be_bytes(
        sector[SHARD_AT..CRC_AT].try_into().expect("four bytes"),
    ));
    let named = sector[..SHARD_AT] == MAGIC
        && shard == Some(expected.shard)
        && u64_at(sector, SESSION_AT) == expected.session
        && u64_at(sector, LSN_AT) == expected.lsn
        && usize::from(sector[INDEX_AT]) == index;
    if !named {
        return Err(FrameHole::Absent);
    }
    if sum(crc, sector).to_le_bytes() != sector[CRC_AT..SESSION_AT] {
        return Err(FrameHole::Torn);
    }
    let (count, len) = (
        u16_at(sector, COUNT_AT),
        usize::from(u16_at(sector, LEN_AT)),
    );
    let zeros = sector[INDEX_AT + 1] == 0 && sector[LEN_AT + 2..FIRST_AT] == [0; 2];
    let payload = (sector.get(HEADER..HEADER + len)).filter(|_| zeros && count > 0);
    let payload = payload.ok_or(FrameHole::Content)?;
    let mut parts: Vec<Part<'_>> = Vec::with_capacity(usize::from(count));
    let (mut at, mut unfinished) = (0, false);
    for _ in 0..count {
        let raw = payload.get(at..at + PART_HEADER);
        let raw = raw.ok_or(FrameHole::Content)?;
        let head = Head {
            kind: raw[0],
            seq: u64_at(raw, 4),
            index: u16_at(raw, 12),
            count: u16_at(raw, 14),
        };
        let body = payload.get(at + PART_HEADER..at + PART_HEADER + usize::from(u16_at(raw, 2)));
        let body = body.ok_or(FrameHole::Content)?;
        let continues = match parts.last() {
            Some((last, _)) => head.index == 0 && last.seq.checked_add(1) == Some(head.seq),
            None => head.seq == u64_at(sector, FIRST_AT),
        };
        let framed = raw[1] == 0 && head.index < head.count && !body.is_empty();
        if unfinished || !framed || !continues {
            return Err(FrameHole::Content);
        }
        unfinished = head.index + 1 < head.count;
        at += PART_HEADER + body.len();
        parts.push((head, body));
    }
    let tail = &sector[HEADER + len..];
    if at != len || unfinished && len != FRAME_ROOM || tail.iter().any(|&byte| byte != 0) {
        return Err(FrameHole::Content);
    }
    Ok(parts)
}

/// What a reader takes from one unit of the delta region read as block `expected`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Prefix {
    /// The frames from index 0 that open, each behind the one below it (PREFIX).
    pub(crate) frames: usize,
    /// What ended the prefix, `None` where every frame of the block opened.
    pub(crate) ended: Option<FrameHole>,
    /// Whether a sector above the prefix's end opens as a frame of the block, which no order of the writer's
    /// seals leaves.
    pub(crate) above: bool,
}

/// Reads `unit` as block `expected`.
pub(crate) fn prefix(crc: Crc32c, expected: Block, unit: &[u8; UNIT_LEN]) -> Prefix {
    let sectors = unit.as_chunks::<SECTOR>().0;
    let read = |index: usize| open(crc, (expected, index), &sectors[index]).err();
    let frames = (0..FRAMES).find(|&index| read(index).is_some());
    let frames = frames.unwrap_or(FRAMES);
    Prefix {
        frames,
        ended: (frames < FRAMES).then(|| read(frames)).flatten(),
        above: (frames + 1..FRAMES).any(|index| read(index).is_none()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::delta::{Assembler, Cause, Record, identity_of};
    use super::super::delta_tests::{SESSION, block, fed, remove, shard, wide};
    use super::*;
    use crate::storage::seeded::SplitMix64;

    /// An INSERT, a REMOVE or a REPLACE over slot `slot`, its entry of 1 to `extents` extents.
    fn drawn(rng: &mut SplitMix64, slot: usize, extents: u64) -> Record {
        let entry = wide(slot, 1000 * slot as u64, 1 + rng.below(extents) as usize);
        match rng.below(3) {
            0 => Record::Insert(entry),
            1 => remove(&entry, Cause::Invalidate),
            _ => Record::Replace {
                old: identity_of(&wide(slot, 7, 1)),
                cause: Cause::Evict,
                new: entry,
            },
        }
    }

    /// `records` packed in order, the packer sealed behind each record whose index `seals` names.
    fn packed(records: &[Record], seals: impl Fn(usize) -> bool) -> Vec<Payload> {
        let mut packer = FramePacker::default();
        for (seq, record) in records.iter().enumerate() {
            let (kind, body) = record.body().unwrap();
            packer.push(seq as u64, kind, &body);
            if seals(seq) {
                packer.seal();
            }
        }
        packer.seal();
        packer.sealed.into()
    }

    /// The frames of `payloads` over consecutive blocks from `first`, eight a block, each unit holding `stale`
    /// at every sector no frame takes.
    fn written(
        first: Block,
        payloads: &[Payload],
        stale: &[u8; UNIT_LEN],
    ) -> Vec<Box<[u8; UNIT_LEN]>> {
        let crc = Crc32c::detect();
        let blocks = payloads.chunks(FRAMES).zip(first.lsn..);
        let unit = |(frames, lsn): (&[Payload], u64)| {
            let mut unit = Box::new(*stale);
            let sectors = unit.as_chunks_mut::<SECTOR>().0.iter_mut();
            for (index, (payload, sector)) in frames.iter().zip(sectors).enumerate() {
                seal(crc, (Block { lsn, ..first }, index), payload, sector);
            }
            unit
        };
        blocks.map(unit).collect()
    }

    /// The records of the frames [`prefix`] admits in `units`, read as consecutive blocks from `first`, up to
    /// the first block whose prefix is short of its frames.
    fn read(first: Block, units: &[Box<[u8; UNIT_LEN]>]) -> Vec<Record> {
        let crc = Crc32c::detect();
        let (mut assembler, mut records) = (Assembler::default(), Vec::new());
        for (unit, lsn) in units.iter().zip(first.lsn..) {
            let expected = Block { lsn, ..first };
            let admitted = prefix(crc, expected, unit).frames;
            for (index, sector) in unit.as_chunks::<SECTOR>().0[..admitted].iter().enumerate() {
                let parts = open(crc, (expected, index), sector).unwrap();
                assembler.admit(&parts).unwrap();
                for part in parts {
                    records.extend(fed(&mut assembler, part).unwrap());
                }
            }
            if admitted < FRAMES {
                break;
            }
        }
        records
    }

    /// A unit that an earlier tenure filled with the frames of its own block, as the unit of LSN `L - J` holds
    /// them when this tenure reaches LSN `L`.
    fn earlier() -> Box<[u8; UNIT_LEN]> {
        let old = Block {
            session: SESSION - 1,
            ..block(3)
        };
        let records: Vec<_> = (0..FRAMES)
            .map(|slot| remove(&wide(slot, 0, 1), Cause::Evict))
            .collect();
        let mut units = written(old, &packed(&records, |_| true), &[0; UNIT_LEN]);
        assert_eq!(prefix(Crc32c::detect(), old, &units[0]).frames, FRAMES);
        units.remove(0)
    }

    #[test]
    fn records_round_trip_through_frames_whatever_the_split() {
        for seed in 0..8 {
            let mut rng = SplitMix64::new(seed);
            let count = 1 + rng.below(60) as usize;
            let records: Vec<_> = (0..count).map(|slot| drawn(&mut rng, slot, 120)).collect();
            let cuts: Vec<_> = (0..count).map(|_| rng.below(3) == 0).collect();
            let payloads = packed(&records, |seq| cuts[seq]);
            let units = written(block(40), &payloads, &earlier());
            assert_eq!(read(block(40), &units), records, "seed {seed}");
            assert!(
                payloads
                    .iter()
                    .all(|payload| payload.parts.len() <= FRAME_ROOM)
            );
        }
    }

    /// REMOVE bodies take 57 bytes and an INSERT's 72 and 8 for each extent (`delta`'s body layouts), and a part
    /// header 16, so a frame's 464 bytes hold a lone INSERT of 47 extents and not one of 48, and a REPLACE of one
    /// extent takes 16 + 57 + 80 = 153 of them.
    #[test]
    fn a_change_sealed_alone_takes_one_frame_up_to_the_frame_s_room() {
        assert_eq!((FRAMES, FRAME_ROOM), (8, 464));
        let insert = |extents| [Record::Insert(wide(1, 0, extents))];
        assert_eq!(packed(&insert(47), |_| true).len(), 1);
        assert_eq!(packed(&insert(48), |_| true).len(), 2);
        let replace = |slot| Record::Replace {
            old: identity_of(&wide(slot, 7, 1)),
            cause: Cause::Evict,
            new: wide(slot, 9, 1),
        };
        let nine: Vec<_> = (0..9).map(replace).collect();
        let alone = packed(&nine, |_| true);
        assert!(alone.iter().all(|payload| payload.parts.len() == 153));
        assert_eq!(written(block(1), &alone[..8], &[0; UNIT_LEN]).len(), 1);
        assert_eq!(written(block(1), &alone, &[0; UNIT_LEN]).len(), 2);
        // Three share a frame and the fourth opens the next: 3 * 153 = 459, and 5 bytes hold no part header.
        let shared = packed(&nine, |_| false);
        let held: Vec<_> = shared.iter().map(|payload| payload.count).collect();
        assert_eq!(held, [3, 3, 3]);
    }

    /// The landings of a seal that tore over a unit an earlier tenure wrote: the frames below it stand, and its
    /// own sector holds a damaged byte, zeros, the earlier tenure's frame, or the seal's first 64 bytes over the
    /// earlier frame's rest.
    #[test]
    fn a_seal_that_tore_ends_the_prefix_at_its_frame_and_keeps_the_frames_below() {
        let crc = Crc32c::detect();
        let records: Vec<_> = (0..FRAMES)
            .map(|slot| Record::Insert(wide(slot, 5, 1)))
            .collect();
        let payloads = packed(&records, |_| true);
        let stale = earlier();
        for torn in 0..FRAMES {
            let whole = written(block(11), &payloads[..=torn], &stale).remove(0);
            assert_eq!(prefix(crc, block(11), &whole).frames, torn + 1);
            let at = SECTOR * torn;
            type Landing<'a> = &'a dyn Fn(&mut [u8]);
            let landings: [(Landing<'_>, FrameHole); 4] = [
                (&|sector| sector[300] ^= 1, FrameHole::Torn),
                (&|sector| sector.fill(0), FrameHole::Absent),
                (
                    &|sector| sector.copy_from_slice(&stale[at..at + SECTOR]),
                    FrameHole::Absent,
                ),
                (
                    &|sector| sector[64..].copy_from_slice(&stale[at + 64..at + SECTOR]),
                    FrameHole::Torn,
                ),
            ];
            for (landing, hole) in landings {
                let mut unit = whole.clone();
                landing(&mut unit[at..at + SECTOR]);
                let expected = Prefix {
                    frames: torn,
                    ended: Some(hole),
                    above: false,
                };
                assert_eq!(prefix(crc, block(11), &unit), expected, "frame {torn}");
                assert_eq!(read(block(11), &[unit]), records[..torn]);
            }
        }
    }

    #[test]
    fn a_frame_above_a_sector_that_does_not_open_is_reported_and_not_admitted() {
        let crc = Crc32c::detect();
        let records: Vec<_> = (0..FRAMES)
            .map(|slot| Record::Insert(wide(slot, 5, 1)))
            .collect();
        let whole = written(block(11), &packed(&records, |_| true), &earlier()).remove(0);
        for damaged in 0..FRAMES {
            let mut unit = whole.clone();
            unit[SECTOR * damaged + HEADER] ^= 0x80;
            let expected = Prefix {
                frames: damaged,
                ended: Some(FrameHole::Torn),
                above: damaged + 1 < FRAMES,
            };
            assert_eq!(prefix(crc, block(11), &unit), expected);
            assert_eq!(read(block(11), &[unit]), records[..damaged]);
        }
    }

    #[test]
    fn a_sector_opens_only_as_the_frame_its_identity_names() {
        let crc = Crc32c::detect();
        let payload = &packed(&[Record::Insert(wide(4, 5, 2))], |_| true)[0];
        let mut sector = [0xa5; SECTOR];
        seal(crc, (block(5), 2), payload, &mut sector);
        assert_eq!(
            open(crc, (block(5), 2), &sector).map(|parts| parts.len()),
            Ok(1)
        );
        let other_session = Block {
            session: SESSION + 1,
            ..block(5)
        };
        let other_shard = Block {
            shard: Shard::new(shard().get() + 1).unwrap(),
            ..block(5)
        };
        for asked in [
            (block(5), 3),
            (block(6), 2),
            (other_session, 2),
            (other_shard, 2),
        ] {
            assert_eq!(
                open(crc, asked, &sector),
                Err(FrameHole::Absent),
                "{asked:?}"
            );
        }
        // A sealed sector's every byte lies under its crc32c.
        for at in (0..SECTOR)
            .filter(|at| !(SHARD_AT..CRC_AT).contains(at) && !(SESSION_AT..=INDEX_AT).contains(at))
        {
            let mut damaged = sector;
            damaged[at] ^= 1;
            let hole = if at < SHARD_AT {
                FrameHole::Absent
            } else {
                FrameHole::Torn
            };
            assert_eq!(open(crc, (block(5), 2), &damaged), Err(hole), "byte {at}");
        }
        // A nonzero byte behind the parts under a crc32c that holds is malformed content.
        let mut padded = sector;
        padded[SECTOR - 1] = 1;
        let mut running = crc.start();
        running.update(&padded[..CRC_AT]);
        running.update(&padded[SESSION_AT..]);
        padded[CRC_AT..SESSION_AT].copy_from_slice(&running.finish().to_le_bytes());
        assert_eq!(open(crc, (block(5), 2), &padded), Err(FrameHole::Content));
    }

    /// Generated histories over a region an earlier tenure wrote. A writer seals frame after frame, each behind
    /// the persisted write of the one before it, and a crash cuts the write of one seal, which landed whole,
    /// tore or left its sector as the earlier tenure wrote it. A load reads the records whose every part lies
    /// in a frame that landed whole, in their order, and no other.
    #[test]
    fn a_crash_at_any_seal_keeps_every_record_sealed_below_it() {
        let stale = earlier();
        for seed in 0..16 {
            let mut rng = SplitMix64::new(0x5ec7 + seed);
            let count = 8 + rng.below(40) as usize;
            let records: Vec<_> = (0..count).map(|slot| drawn(&mut rng, slot, 90)).collect();
            // The payload that holds each record's last part: the open one behind the record's push.
            let (mut packer, mut last) = (FramePacker::default(), Vec::new());
            for (seq, record) in records.iter().enumerate() {
                let (kind, body) = record.body().unwrap();
                packer.push(seq as u64, kind, &body);
                last.push(packer.sealed.len());
                if rng.below(2) == 0 {
                    packer.seal();
                }
            }
            packer.seal();
            let payloads: Vec<_> = packer.sealed.into();
            for cut in 0..payloads.len() {
                for landing in ["whole", "torn", "unwritten"] {
                    let sealed = cut + usize::from(landing != "unwritten");
                    let mut region = vec![stale.clone(); payloads.len() / FRAMES + 2];
                    let units = written(block(20), &payloads[..sealed], &stale);
                    region[..units.len()].clone_from_slice(&units);
                    if landing == "torn" {
                        let at = 1 + rng.below(SECTOR as u64 - 1) as usize;
                        region[cut / FRAMES][SECTOR * (cut % FRAMES) + at] ^= 4;
                    }
                    let whole = cut + usize::from(landing == "whole");
                    let kept = last.iter().take_while(|&&at| at < whole).count();
                    let read = read(block(20), &region);
                    assert_eq!(read, records[..kept], "seed {seed}, {landing} at {cut}");
                }
            }
        }
    }

    /// Payloads no packer seals, each under a crc32c that holds: a part count the parts do not fill or
    /// overrun, a first sequence the first part does not carry, a part past its record's count, a record left
    /// open short of the frame's end, a second record that skips a sequence, a body of no byte and a nonzero
    /// byte in a part header's zero place.
    #[test]
    fn a_frame_whose_parts_leave_the_stream_s_order_is_malformed() {
        let crc = Crc32c::detect();
        let two = [
            remove(&wide(1, 0, 1), Cause::Evict),
            remove(&wide(2, 0, 1), Cause::Evict),
        ];
        let good = packed(&two, |_| false).remove(0);
        let sealed = |payload: &Payload| {
            let mut sector = [0; SECTOR];
            seal(crc, (block(9), 0), payload, &mut sector);
            open(crc, (block(9), 0), &sector).map(|parts| parts.len())
        };
        assert_eq!(sealed(&good), Ok(2));
        let second = PART_HEADER + 57;
        type Edit<'a> = &'a dyn Fn(&mut Payload);
        let edits: [Edit<'_>; 8] = [
            &|payload| payload.count = 1,
            &|payload| payload.count = 3,
            &|payload| payload.first = 1,
            &|payload| payload.parts[12] = 1,
            &|payload| payload.parts[second + 14] = 2,
            &|payload| payload.parts[second + 4] = 2,
            &|payload| {
                payload.parts.truncate(second + PART_HEADER);
                payload.parts[second + 2] = 0;
            },
            &|payload| payload.parts[1] = 1,
        ];
        for (at, edit) in edits.iter().enumerate() {
            let mut payload = good.clone();
            edit(&mut payload);
            assert_eq!(sealed(&payload), Err(FrameHole::Content), "edit {at}");
        }
    }
}
