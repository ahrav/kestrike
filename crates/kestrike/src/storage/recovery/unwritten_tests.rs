//! Fixtures for never-written blocks of an `Atomic` area that hold seeded bytes behind a reader's magic.
//!
//! [`led_root`] and [`led_unit`] give seeded blocks recognizable magic so [`armed`] can exercise a reader that admits blocks on magic alone.

use super::super::device::{BlockWrite, PersistenceProfile};
use super::super::record::Crc32c;
use super::super::seeded::SplitMix64;
use super::super::volume_fixture::{BUFFER, facts};
use super::block::{Layout, PAYLOAD, TRAILER};
use super::delta::{Block, BlockHole, UNIT_LEN, decode};
use super::layout::Slot;
use super::root::{self, Probe, Probed};
use super::sealed_tests::magic_alone;
use super::{Area, BLOCK_VERSION};

pub(crate) fn seed(words: &mut SplitMix64, bytes: &mut [u8]) {
    for word in bytes.as_chunks_mut::<8>().0 {
        *word = words.next_u64().to_le_bytes();
    }
}

/// `led_root` sets the root magic, `BLOCK_VERSION`, and layout fields while preserving the seeded bytes at `10..12`.
pub(crate) fn led_root(words: &mut SplitMix64, layout: Layout) -> Vec<u8> {
    let mut block = vec![0; layout.unit as usize];
    seed(words, &mut block);
    block[..8].copy_from_slice(b"IMGCMETA");
    block[8..10].copy_from_slice(&BLOCK_VERSION.to_le_bytes());
    block[12..16].copy_from_slice(&layout.unit.to_le_bytes());
    block[16..24].copy_from_slice(&layout.metadata_units.to_le_bytes());
    block[PAYLOAD..PAYLOAD + 24].fill(0);
    let trailer = block.len() - TRAILER;
    block[trailer..].fill(0);
    block
}

pub(crate) fn led_unit(words: &mut SplitMix64) -> Box<[u8; UNIT_LEN]> {
    let mut unit = Box::new([0; UNIT_LEN]);
    seed(words, &mut unit[..]);
    unit[..8].copy_from_slice(b"IMGCREC1");
    unit
}

pub(crate) fn atomic_area(metadata_units: u64) -> Area {
    let profile = PersistenceProfile::derive(&facts(BUFFER)).expect("the fixture facts derive");
    Area::new(profile, metadata_units, BlockWrite::Atomic).expect("the area admits the prefix")
}

pub(crate) fn probed(area: &Area, block: &[u8], slot: Slot) -> Probed {
    match root::probe(Crc32c::detect(), area, block, slot, true) {
        Probe::Decoded(decoded) => Some(decoded),
        Probe::Read(wide) => panic!("a wider read was asked for: {wide:?}"),
    }
}

pub(crate) fn hole(expected: Block, unit: &[u8; UNIT_LEN]) -> Option<BlockHole> {
    let crc = Crc32c::detect();
    decode(crc, expected, expected.session, unit, Vec::new()).err()
}

/// `armed` returns the panic identity that `caught` reports for `case` under `Plant::MagicAlone`, and panics when `case` returns.
pub(crate) fn armed(case: impl FnOnce()) -> String {
    let ended = crate::sim::unwind::caught(|| {
        let _planted = magic_alone();
        case();
    });
    ended.expect_err("the case passes under a reader that admits a block on its magic alone")
}
